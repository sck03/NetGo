//! Fixed-load measurements of production queues, without a display or network.
//! Run with `scripts/run-local.ps1 cargo run --release -p netgo-desktop --example remote-pipeline`.
use netgo_core::remote::input::{InputQueue, Submission};
use netgo_domain::RemoteInput;
use netgo_media::Frame;
use serde_json::{Value, json};
use std::{hint::black_box, sync::Arc, time::Instant};

// Compile the production handoff directly; do not maintain a benchmark copy.
#[path = "../../apps/desktop/src/runtime/frames.rs"]
mod frames;

const INPUT_SAMPLES: usize = 200_000;
const SATURATION_ROUNDS: usize = 2_000;
const FRAME_SAMPLES: usize = 600;
const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;

fn distribution(mut ns: Vec<u64>) -> Value {
    ns.sort_unstable();
    let at = |p: usize| ns[((ns.len() - 1) * p).div_ceil(100)] as f64 / 1_000.;
    json!({"samples": ns.len(), "p50_us": at(50), "p95_us": at(95), "p99_us": at(99)})
}

fn elapsed_ns(start: Instant) -> u64 {
    start.elapsed().as_nanos().try_into().unwrap()
}

fn run(name: &str, f: impl FnOnce() -> Value) -> Value {
    let before = resources::snapshot();
    let start = Instant::now();
    let mut result = f();
    let wall_ms = start.elapsed().as_secs_f64() * 1_000.;
    let after = resources::snapshot();
    result["name"] = name.into();
    result["wall_ms"] = wall_ms.into();
    result["resources"] = resources::difference(before, after, wall_ms);
    result
}

fn key(down: bool) -> RemoteInput {
    RemoteInput::Key {
        code: 65,
        extended: false,
        down,
    }
}

fn one(queue: &InputQueue) -> Vec<RemoteInput> {
    let Some(Submission::Events(events)) = queue.take().unwrap() else {
        panic!("expected queued input");
    };
    events
}

fn input(json_boundary: bool, samples: usize) -> Value {
    let queue = InputQueue::default();
    let mut latency = Vec::with_capacity(samples);
    let event = json!({"type":"key", "code":65, "extended":false, "down":true});
    for _ in 0..samples {
        let start = Instant::now();
        if json_boundary {
            queue.push(event.clone()).unwrap();
        } else {
            queue.submit(vec![key(true)]).unwrap();
        }
        assert_eq!(black_box(one(&queue)), [key(true)]);
        latency.push(elapsed_ns(start));
    }
    assert!(queue.take().unwrap().is_none());
    json!({"submit_to_take": distribution(latency), "maximum_pending_events": 1})
}

fn saturation() -> Value {
    let queue = InputQueue::default();
    let mut recovery = Vec::with_capacity(SATURATION_ROUNDS);
    for _ in 0..SATURATION_ROUNDS {
        queue.submit(vec![key(true); 128]).unwrap();
        assert!(queue.submit(vec![key(true)]).is_err());
        let start = Instant::now();
        // Rejecting an up must invalidate queued downs and prioritize release.
        assert!(queue.submit(vec![key(false)]).is_err());
        assert_eq!(one(&queue), [RemoteInput::Release]);
        assert!(queue.take().unwrap().is_none());
        recovery.push(elapsed_ns(start));
    }
    let moves = 200_000u32;
    for i in 0..moves {
        queue
            .submit(vec![RemoteInput::Move { x: i as u16, y: 9 }])
            .unwrap();
    }
    assert_eq!(
        one(&queue),
        [RemoteInput::Move {
            x: (moves - 1) as u16,
            y: 9
        }]
    );
    assert!(queue.take().unwrap().is_none());
    json!({"rejected_up_to_release": distribution(recovery),
        "saturation_rounds": SATURATION_ROUNDS, "accepted_events_before_backpressure":128,
        "coalesced_move_submissions":moves, "pending_moves_after_coalescing":1})
}

fn frame(marker: u8, spare: Option<Vec<u8>>) -> Frame {
    Frame {
        width: WIDTH,
        height: HEIGHT,
        bytes: if let Some(mut bytes) = spare {
            bytes.fill(marker);
            bytes
        } else {
            vec![marker; (WIDTH * HEIGHT * 4) as usize]
        },
    }
}

fn video(reuse: bool) -> Value {
    let frames = Arc::new(frames::Frames::default());
    let changed = frames.subscribe();
    frames.request_display(Some(2));
    frames.mark_display(2);
    let publish = frames.clone().decoder();
    let mut prepare_and_publish = Vec::with_capacity(FRAME_SAMPLES);
    let mut publish_only = Vec::with_capacity(FRAME_SAMPLES);
    let mut take = Vec::with_capacity(FRAME_SAMPLES / 3);
    let mut spare: Option<Vec<u8>> = None;
    let mut recycled = 0;
    for i in 0..FRAME_SAMPLES {
        let all = Instant::now();
        recycled += usize::from(spare.is_some());
        let pixels = frame(i as u8, spare.take());
        let start = Instant::now();
        let previous = publish(pixels);
        if reuse {
            spare = previous;
        } else {
            drop(previous);
        }
        publish_only.push(elapsed_ns(start));
        prepare_and_publish.push(elapsed_ns(all));
        if i % 3 == 2 {
            let start = Instant::now();
            let latest = frames.take().unwrap();
            take.push(elapsed_ns(start));
            assert_eq!(latest.bytes[0], i as u8);
            assert!(!frames.switching());
            assert!(frames.take().is_none());
        }
    }
    let stalled = 120;
    for i in 0..stalled {
        let pixels = frame(i as u8, spare.take());
        let previous = publish(pixels);
        if reuse {
            spare = previous;
        }
    }
    let start = Instant::now();
    let recovered = frames.take().unwrap();
    let recovery_us = start.elapsed().as_secs_f64() * 1_000_000.;
    assert_eq!(recovered.bytes[0], (stalled - 1) as u8);
    assert!(frames.take().is_none());
    drop(recovered);
    let next = frames.clone().decoder();
    publish(frame(1, None));
    assert!(frames.take().is_none());
    next(frame(2, None));
    assert_eq!(frames.take().unwrap().bytes[0], 2);
    black_box(changed);
    json!({"width":WIDTH, "height":HEIGHT, "pixel_format":"BGRA8",
        "frame_bytes":WIDTH * HEIGHT * 4, "maximum_pending_frames":1,
        "recycled_buffers":recycled, "new_buffers":FRAME_SAMPLES - recycled,
        "publish_to_consume_ratio":3, "superseded_frames":FRAME_SAMPLES - FRAME_SAMPLES / 3,
        "allocate_fill_publish":distribution(prepare_and_publish),
        "publish_including_replaced_buffer_drop":distribution(publish_only),
        "take_ownership":distribution(take), "stalled_consumer_publishes":stalled,
        "resume_take_latest_us":recovery_us, "retired_decoder_rejected":true})
}

fn main() {
    if cfg!(debug_assertions) {
        eprintln!("Skipping performance measurements in debug mode; use the release example.");
        return;
    }
    let reverse = std::env::args().any(|arg| arg == "--reverse");
    let mut order = [false, true];
    if reverse {
        order.reverse();
    }
    // Warm both paths before either timer starts. On Windows, warming only
    // the first input path can measure process startup and heap state.
    for json in [false, true] {
        black_box(input(json, 2_000));
    }
    let inputs = order.map(|json| {
        let name = if json {
            "json_input_boundary"
        } else {
            "typed_input_queue"
        };
        run(name, || input(json, INPUT_SAMPLES))
    });
    let recovery = run("input_backpressure_and_recovery", saturation);
    let frames = order.map(|reuse| {
        let name = if reuse {
            "latest_frame_reuse"
        } else {
            "latest_frame_handoff"
        };
        run(name, || video(reuse))
    });
    let result = json!({
        "schema":1,
        "reverse":reverse,
        "kind":"synthetic_production_queue_microbenchmark",
        "profile":"release",
        "profile_note":"Optimization flags may be overridden at build time. See the recorded build command and Cargo configuration.",
        "os":std::env::consts::OS, "arch":std::env::consts::ARCH,
        "available_parallelism":std::thread::available_parallelism().map(|n| n.get()).ok(),
        "limits":"No socket, OS input injection, codec, color conversion, GPU upload, display presentation, mobile power or end-to-end latency is measured.",
        "phases":[inputs[0], inputs[1], recovery, frames[0], frames[1]]
    });
    println!("{}", serde_json::to_string_pretty(&result).unwrap());
}

#[cfg(windows)]
mod resources {
    use serde_json::{Value, json};
    use std::ffi::c_void;
    #[repr(C)]
    #[derive(Default)]
    struct Memory {
        cb: u32,
        faults: u32,
        peak_rss: usize,
        rss: usize,
        peak_paged: usize,
        paged: usize,
        peak_nonpaged: usize,
        nonpaged: usize,
        pagefile: usize,
        peak_pagefile: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetProcessTimes(
            process: *mut c_void,
            creation: *mut u64,
            exit: *mut u64,
            kernel: *mut u64,
            user: *mut u64,
        ) -> i32;
        fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut Memory, bytes: u32) -> i32;
    }
    pub struct Snapshot {
        cpu_ms: f64,
        rss: usize,
        peak_rss: usize,
    }
    pub fn snapshot() -> Snapshot {
        let (mut creation, mut exit, mut kernel, mut user) = (0, 0, 0, 0);
        let bytes = std::mem::size_of::<Memory>() as u32;
        let mut memory = Memory {
            cb: bytes,
            ..Memory::default()
        };
        // Read-only statistics for this benchmark process; no system configuration changes.
        unsafe {
            let process = GetCurrentProcess();
            assert_ne!(
                GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user),
                0
            );
            assert_ne!(K32GetProcessMemoryInfo(process, &mut memory, bytes), 0);
        }
        Snapshot {
            cpu_ms: (kernel + user) as f64 / 10_000.,
            rss: memory.rss,
            peak_rss: memory.peak_rss,
        }
    }
    pub fn difference(before: Snapshot, after: Snapshot, wall_ms: f64) -> Value {
        let cpu_ms = after.cpu_ms - before.cpu_ms;
        json!({"process_cpu_ms":cpu_ms, "cpu_percent_one_logical_core":cpu_ms / wall_ms * 100.,
            "rss_start_bytes":before.rss, "rss_end_bytes":after.rss,
            "process_lifetime_peak_rss_bytes":after.peak_rss})
    }
}

#[cfg(not(windows))]
mod resources {
    use serde_json::{Value, json};
    pub fn snapshot() {}
    pub fn difference(_: (), _: (), _: f64) -> Value {
        json!({"available":false})
    }
}
