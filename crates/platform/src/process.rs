//! Bounded system commands, called only from synchronous startup or blocking workers.
use netgo_domain::{Error, Result};
use std::{io, process::Output, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

const STDOUT_LIMIT: usize = 1024 * 1024;
const STDERR_LIMIT: usize = 64 * 1024;

async fn read(mut stream: impl AsyncRead + Unpin, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    (&mut stream)
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .await?;
    if bytes.len() > limit {
        return Err(io::Error::other("system command output limit exceeded"));
    }
    Ok(bytes)
}

/// The deadline covers stdin, both output streams and process exit together.
/// Do not call this blocking boundary from an asynchronous runtime worker.
pub fn run(
    mut command: std::process::Command,
    input: Option<&[u8]>,
    deadline: Duration,
) -> Result<Output> {
    use std::process::Stdio;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let program = command.get_program().to_string_lossy().into_owned();
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut command = tokio::process::Command::from(command);
            command.kill_on_drop(true);
            let mut child = command.spawn()?;
            let stdin = child.stdin.take();
            let stdout = child.stdout.take().expect("piped stdout");
            let stderr = child.stderr.take().expect("piped stderr");
            let result = tokio::time::timeout(deadline, async {
                let write = async {
                    if let Some(mut stdin) = stdin {
                        stdin.write_all(input.unwrap_or_default()).await?;
                        stdin.shutdown().await?;
                    }
                    Ok::<_, io::Error>(())
                };
                let (status, (), stdout, stderr) = tokio::try_join!(
                    child.wait(),
                    write,
                    read(stdout, STDOUT_LIMIT),
                    read(stderr, STDERR_LIMIT)
                )?;
                Ok::<_, io::Error>(Output {
                    status,
                    stdout,
                    stderr,
                })
            })
            .await
            .unwrap_or_else(|_| {
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "system command deadline exceeded",
                ))
            });
            if result.is_err() {
                let _ = child.start_kill();
                // Closing our pipes also prevents inherited pipe handles from
                // extending the execution deadline after the direct child exits.
                let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
            }
            result
        });
    let output = result.map_err(|error| Error::Platform(format!("{program}: {error}")))?;
    if !output.status.success() {
        let detail = if output.stderr.is_empty() {
            &output.stdout
        } else {
            &output.stderr
        };
        return Err(Error::Platform(format!(
            "{program} ({}): {}",
            output.status,
            String::from_utf8_lossy(detail).trim()
        )));
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, process::Command, time::Instant};

    #[test]
    fn command_fixture() {
        match std::env::var("NETGO_PROCESS_FIXTURE").as_deref() {
            Ok("sleep") => std::thread::sleep(Duration::from_secs(30)),
            Ok("output") => {
                let bytes = [b'x'; 8192];
                for _ in 0..256 {
                    let _ = std::io::stdout().write_all(&bytes);
                }
            }
            Ok("echo") => {
                use std::io::Read;
                let mut bytes = Vec::new();
                std::io::stdin().read_to_end(&mut bytes).unwrap();
                std::io::stdout().write_all(&bytes).unwrap();
            }
            _ => {}
        }
    }

    fn fixture(mode: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "process::tests::command_fixture", "--nocapture"])
            .env("NETGO_PROCESS_FIXTURE", mode);
        command
    }

    #[test]
    fn enforces_deadline_and_output_budget_and_drains_input() {
        let started = Instant::now();
        let error = run(fixture("sleep"), None, Duration::from_millis(100)).unwrap_err();
        assert!(matches!(error, Error::Platform(ref value) if value.contains("deadline")));
        assert!(started.elapsed() < Duration::from_secs(5));
        let error = run(fixture("output"), None, Duration::from_secs(5)).unwrap_err();
        assert!(matches!(error, Error::Platform(ref value) if value.contains("output limit")));
        let input = vec![b'z'; 128 * 1024];
        let output = run(fixture("echo"), Some(&input), Duration::from_secs(5)).unwrap();
        assert!(
            output
                .stdout
                .windows(input.len())
                .any(|bytes| bytes == input)
        );
    }
}
