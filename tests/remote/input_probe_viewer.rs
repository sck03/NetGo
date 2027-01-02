use netgo_core::remote::{
    device::Identity,
    engine::{Viewer, ViewerMode},
    input::InputQueue,
    ports::{Controller, Endpoint},
};
use netgo_domain::{CAP_INPUT, CAP_VIEW, Error, Result, crypto, media::Codec};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

const CAPS: u32 = CAP_VIEW | CAP_INPUT;

#[derive(Default)]
struct Probe {
    connected: AtomicBool,
    status: Mutex<String>,
    input: InputQueue,
    receipts: Mutex<Vec<Value>>,
    frames: AtomicUsize,
}

impl Endpoint for Probe {
    fn capabilities(&self) -> u32 {
        CAPS
    }
    fn active(&self) -> bool {
        true
    }
    fn status(&self, code: &str) {
        eprintln!("status: {code}");
        *self.status.lock().unwrap() = code.into();
        self.connected
            .store(code == "remote_connected", Ordering::Release);
    }
    fn control(&self, _: &str, _: &str, _: Option<Value>, _: &str) -> Result<Value> {
        Err(Error::Forbidden)
    }
}

impl Controller for Probe {
    fn event(&self, value: &Value) {
        if value["action"] == "input" {
            eprintln!("receipt: {value}");
            self.receipts.lock().unwrap().push(value.clone());
        }
    }
    fn sign(&self, _: &[u8]) -> Result<[u8; 64]> {
        Err(Error::Forbidden)
    }
    fn input(&self) -> &InputQueue { &self.input }
    fn supports_av1(&self) -> bool {
        false
    }
    fn format(&self, _: u32, _: u32, _: u32, caps: u32, _: Codec) -> Result<()> {
        if caps & CAPS != CAPS {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
    fn video(&self, _: &mut Vec<u8>, _: i64) -> Result<bool> {
        self.frames.fetch_add(1, Ordering::Relaxed);
        Ok(true)
    }
    fn audio(&self, _: Vec<u8>) {}
}

fn identity(root: &Path) -> std::result::Result<Arc<Identity>, Box<dyn std::error::Error>> {
    std::fs::create_dir_all(root)?;
    let path = root.join("viewer.seed");
    let seed = if path.exists() {
        std::fs::read(path)?
            .try_into()
            .map_err(|_| "invalid viewer seed")?
    } else {
        let seed = crypto::random_bytes::<32>();
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        use std::io::Write;
        options.open(path)?.write_all(&seed)?;
        seed
    };
    Ok(Identity::new(seed))
}

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() < 3 || !matches!(args[1].as_str(), "identity" | "run") {
        return Err("usage: remote-input-probe identity ROOT | run ROOT HOST_READY_JSON".into());
    }
    let root = Path::new(&args[2]);
    let identity = identity(root)?;
    if args[1] == "identity" {
        println!("{}", identity.code.to_str()?);
        return Ok(());
    }
    let mut ready: Value = serde_json::from_slice(&std::fs::read(
        args.get(3).ok_or("HOST_READY_JSON is required")?,
    )?)?;
    if ready["peer"].as_str() != Some(identity.code.to_str()?) {
        return Err("host fixture did not authorize this probe identity".into());
    }
    let mode = ViewerMode::direct(identity, ready["invitation"].as_str().ok_or("missing invitation")?)?;
    let targets: [[u16; 2]; 7] = serde_json::from_value(ready["targets"].take())?;
    let probe = Arc::new(Probe::default());
    let viewer = Viewer::new(probe.clone(), mode)?;
    let result = netgo_core::runtime().block_on(async {
        let worker = viewer.clone();
        let task = tokio::spawn(async move { worker.run().await });
        let outcome: std::result::Result<(), Box<dyn std::error::Error>> = async {
            let start = Instant::now();
            while !probe.connected.load(Ordering::Acquire) || probe.frames.load(Ordering::Acquire) == 0 {
                if task.is_finished() || start.elapsed() > Duration::from_secs(30) {
                    return Err(
                        format!("connection failed: {}", probe.status.lock().unwrap()).into(),
                    );
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let mut expected = Vec::new();
            let mut batch = Vec::new();
            for [x, y] in targets {
                batch.extend([
                    json!({"type":"move", "x":x, "y":y}),
                    json!({"type":"button", "button":1, "down":true}),
                    json!({"type":"button", "button":1, "down":false}),
                ]);
                expected.extend(["move", "button", "button"]);
            }
            probe.input.push(Value::Array(batch))?;
            probe.input.push(json!([
                {"type":"key", "code":135, "down":true, "extended":false},
                {"type":"key", "code":135, "down":false, "extended":false},
                {"type":"button", "button":2, "down":true},
                {"type":"button", "button":2, "down":false},
                {"type":"wheel", "delta":120, "horizontal":false},
                {"type":"text", "text":"远", "id":1},
                {"type":"key", "code":160, "down":true, "extended":false}
            ]))?;
            let sent = Instant::now();
            let mut released = false;
            expected.extend(["key", "key", "button", "button", "wheel", "text", "key", "key", "key"]);
            loop {
                {
                    let receipts = probe.receipts.lock().unwrap();
                    if let Some(failed) = receipts.iter().find(|r| r["error"].is_string() || r["ignored"] == true) {
                        return Err(format!("input rejected: {failed}").into());
                    }
                    if receipts.len() == expected.len() - 2 && !released {
                    // Release is an out-of-band interrupt with no success receipt.
                    // F23 must arrive *after* the synthesized Shift-up, before disconnect.
                    probe.input.push(json!({"type":"release"}))?;
                    probe.input.push(json!([
                        {"type":"key","code":134,"down":true,"extended":false},
                        {"type":"key","code":134,"down":false,"extended":false}
                    ]))?;
                        released = true;
                    }
                    if receipts.len() >= expected.len() && probe.frames.load(Ordering::Relaxed) > 0 {
                        let types: Vec<_> = receipts
                            .iter()
                            .map(|r| r["type"].as_str().unwrap_or(""))
                            .collect();
                        if types != expected {
                            return Err(format!("unexpected receipts: {types:?}").into());
                        }
                        break;
                    }
                }
                if task.is_finished() || sent.elapsed() > Duration::from_secs(10) {
                    return Err("missing input receipts or video before disconnect/timeout".into());
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Ok(())
        }
        .await;
        // The host also asserts real native events; receipts alone cannot prove OS delivery.
        viewer.stop.cancel();
        let stopped = tokio::time::timeout(Duration::from_secs(10), task).await;
        outcome?;
        stopped???;
        Ok::<_, Box<dyn std::error::Error>>(())
    });
    let report = json!({
        "success":result.is_ok(), "error":result.as_ref().err().map(ToString::to_string),
        "receipts":*probe.receipts.lock().unwrap(), "video_packets":probe.frames.load(Ordering::Relaxed)
    });
    std::fs::write(
        root.join("controller-result.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    println!("{report}");
    result
}
