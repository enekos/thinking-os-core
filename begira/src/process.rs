//! Keep both pipes draining while the UI handles input. Closing the reader
//! (including switching PRs) cancels and reaps any outstanding request.
use std::io::{self, Read};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};

#[derive(Debug)]
pub(crate) struct Request {
    child: Child,
    out: Vec<u8>,
    err: Vec<u8>,
    limit: usize,
    deadline: Instant,
}

impl Request {
    pub(crate) fn start(command: &mut Command, limit: usize, timeout: Duration) -> Result<Self> {
        Self::with_input(command, limit, timeout, Stdio::null())
    }

    pub(crate) fn with_input(
        command: &mut Command,
        limit: usize,
        timeout: Duration,
        input: Stdio,
    ) -> Result<Self> {
        let child = command
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| {
                format!(
                    "Could not start {}",
                    command.get_program().to_string_lossy()
                )
            })?;
        let req = Self {
            child,
            out: vec![],
            err: vec![],
            limit,
            deadline: Instant::now() + timeout,
        };
        for fd in [
            req.child.stdout.as_ref().map(std::os::fd::AsFd::as_fd),
            req.child.stderr.as_ref().map(std::os::fd::AsFd::as_fd),
        ]
        .into_iter()
        .flatten()
        {
            fcntl_setfl(fd, fcntl_getfl(fd)? | OFlags::NONBLOCK)?;
        }
        Ok(req)
    }

    pub(crate) fn poll(&mut self) -> Result<Option<String>> {
        ensure!(Instant::now() < self.deadline, "Request timed out");
        let done = drain(&mut self.child.stdout, &mut self.out, self.limit)?;
        let errors_done = drain(&mut self.child.stderr, &mut self.err, 32 * 1024)?;
        if !done || !errors_done {
            return Ok(None);
        }
        let Some(status) = self.child.try_wait()? else {
            return Ok(None);
        };
        if !status.success() {
            let msg = String::from_utf8_lossy(&self.err);
            let detail = msg.lines().next().unwrap_or("Command failed");
            bail!("{detail} ({status})");
        }
        Ok(Some(String::from_utf8_lossy(&self.out).into_owned()))
    }
}

fn drain(stream: &mut Option<impl Read>, bytes: &mut Vec<u8>, limit: usize) -> Result<bool> {
    let Some(reader) = stream else {
        return Ok(true);
    };
    let mut buffer = [0; 16384];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => return Ok(true),
            Ok(n) => {
                ensure!(
                    bytes.len().saturating_add(n) <= limit,
                    "Response exceeds {limit} bytes"
                );
                bytes.extend_from_slice(buffer.get(..n).context("invalid read size")?);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        }
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        // Both calls can race normal exit. A reaped child is harmless.
        drop(self.child.kill());
        drop(self.child.wait());
    }
}

pub(crate) fn run(command: &mut Command) -> Result<String> {
    let mut req = Request::start(command, 64 * 1024, Duration::from_secs(3))?;
    loop {
        if let Some(text) = req.poll()? {
            return Ok(text);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_or_hung_commands_are_bounded() -> Result<()> {
        let mut req = Request::start(
            Command::new("printf").arg("too long"),
            2,
            Duration::from_secs(2),
        )?;
        let err = loop {
            match req.poll() {
                Ok(None) => continue,
                other => break other.expect_err("oversize output"),
            }
        };
        assert!(err.to_string().contains("exceeds"));
        let mut req = Request::start(Command::new("sleep").arg("10"), 100, Duration::ZERO)?;
        assert!(req.poll().is_err());
        Ok(())
    }
}
