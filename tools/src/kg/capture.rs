//! One reader for both child pipes. Keep the leader unreaped until its pipes
//! close so a timed out process group cannot be confused with a reused PID.
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::{Errno, read};
use rustix::process::{Pid, Signal, kill_process_group};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const MAX_OUTPUT: usize = 64 * 1024 * 1024;

pub fn run_capture(cmd: &mut Command, timeout: Duration) -> Result<String, String> {
    let mut child = cmd
        .process_group(0)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot spawn: {e}"))?;
    drop(child.stdin.take());
    let (out, err, status) = match capture(&mut child, timeout) {
        Ok(result) => result,
        Err(error) => {
            let _ = kill_process_group(Pid::from_child(&child), Signal::KILL);
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    if !status.success() {
        return Err(String::from_utf8_lossy(&err)
            .lines()
            .take(3)
            .collect::<Vec<_>>()
            .join(" ")
            .trim()
            .to_owned());
    }
    String::from_utf8(out).map_err(|e| e.to_string())
}

fn capture(
    child: &mut Child,
    timeout: Duration,
) -> Result<(Vec<u8>, Vec<u8>, std::process::ExitStatus), String> {
    let started = Instant::now();
    let remaining = || {
        timeout
            .checked_sub(started.elapsed())
            .ok_or_else(|| format!("timed out after {}s", timeout.as_secs()))
    };
    let stdout = child.stdout.take().ok_or("missing stdout")?;
    let stderr = child.stderr.take().ok_or("missing stderr")?;
    let mut pipes = vec![
        PollFd::new(&stdout, PollFlags::IN),
        PollFd::new(&stderr, PollFlags::IN),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut streams = vec![&mut out, &mut err];
    let mut buf = [0; 16 * 1024];
    while !pipes.is_empty() {
        let wait = Timespec::try_from(remaining()?).map_err(|_| "invalid timeout")?;
        match poll(&mut pipes, Some(&wait)) {
            Err(Errno::INTR) => continue,
            Err(e) => return Err(e.to_string()),
            Ok(_) => {}
        }
        for i in (0..pipes.len()).rev() {
            if pipes[i].revents().is_empty() {
                continue;
            }
            match read(&pipes[i], &mut buf) {
                Ok(0) => {
                    pipes.remove(i);
                    streams.remove(i);
                }
                Ok(n) => {
                    if streams[i].len() + n > MAX_OUTPUT {
                        return Err("command output exceeded 64 MiB".into());
                    }
                    streams[i].extend_from_slice(&buf[..n]);
                }
                Err(Errno::INTR) => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
    }
    // A program can close both pipes before exiting. Keep the same deadline.
    let mut delay = Duration::from_micros(100);
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok((out, err, status));
        }
        std::thread::sleep(delay.min(remaining()?));
        delay = (delay * 2).min(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drains_both_pipes_and_preserves_nonzero_exit() {
        let out = run_capture(
            Command::new("sh").args([
                "-c",
                "head -c 262144 /dev/zero >&2; head -c 262144 /dev/zero",
            ]),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(out.len(), 262144);
        assert_eq!(
            run_capture(
                Command::new("sh").args(["-c", "echo failed >&2; exit 2"]),
                Duration::from_secs(5)
            )
            .unwrap_err(),
            "failed"
        );
    }
    #[test]
    fn deadlines_cover_inherited_pipes_and_early_eof() {
        for script in ["sleep 5 & exit 0", "exec >/dev/null 2>&1; sleep 5"] {
            let start = Instant::now();
            let e = run_capture(
                Command::new("sh").args(["-c", script]),
                Duration::from_millis(100),
            )
            .unwrap_err();
            assert!(e.contains("timed out"), "{e}");
            assert!(start.elapsed() < Duration::from_secs(3));
        }
    }
}
