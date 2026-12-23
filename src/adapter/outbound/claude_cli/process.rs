//! `claude` 프로세스 하나의 입출력과 종료를 맡는다. 줄의 뜻은 해석하지 않는다.
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::subprocess::{self, ManagedChild};

const POLL_INTERVAL: Duration = Duration::from_millis(100);
/// 프로세스가 끝난 뒤 남은 출력을 기다리는 시간이다. 자손이 stdout 을 쥐고 있어도 여기서 끝낸다.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
/// Claude 가 자기 셸 명령을 끝내고 나갈 시간이다. 지나면 강제로 끝낸다.
#[cfg(unix)]
const GRACEFUL_STOP_TIMEOUT: Duration = Duration::from_secs(5);
const LINE_QUEUE_CAPACITY: usize = 64;
const MAX_LINE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_STDERR_BYTES: u64 = 2 * 1024;

pub(super) enum ProcessOutput {
    Line(Vec<u8>),
    Idle,
    Ended(Option<ExitStatus>),
}

pub(super) struct ClaudeProcess {
    child: ManagedChild,
    lines: Receiver<std::io::Result<Vec<u8>>>,
    stderr: Receiver<String>,
    exited: Option<(ExitStatus, Instant)>,
    /// 강제로 끝내고 회수했다. 이때는 `exited` 가 비어 있다.
    #[cfg(unix)]
    terminated: bool,
}

impl ClaudeProcess {
    /// 프롬프트는 stdin 으로 준다. 인자로 주면 프로세스 목록에 보이고 길이 제한에 걸린다.
    pub(super) fn spawn(mut command: Command, prompt: &str) -> Result<Self> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = subprocess::spawn(&mut command).context("failed to start `claude`")?;
        let mut stdin = child.take_stdin().context("claude stdin is unavailable")?;
        let stdout = child
            .take_stdout()
            .context("claude stdout is unavailable")?;
        let stderr = child
            .take_stderr()
            .context("claude stderr is unavailable")?;

        let prompt = prompt.to_string();
        // 프롬프트가 pipe 보다 크면 쓰기가 막힌다. 프로세스를 끝내면 이 스레드도 끝난다.
        thread::spawn(move || {
            let _ = stdin.write_all(prompt.as_bytes());
        });
        let (sender, lines) = sync_channel(LINE_QUEUE_CAPACITY);
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            while let Some(line) = read_line(&mut reader).transpose() {
                let failed = line.is_err();
                if sender.send(line).is_err() || failed {
                    break;
                }
            }
        });
        let (stderr_sender, stderr_head) = sync_channel(1);
        thread::spawn(move || {
            let mut stderr = stderr;
            let _ = stderr_sender.send(read_stderr_head(&mut stderr));
            // 나머지를 버리면서 읽어야 프로세스가 stderr 쓰기에서 멈추지 않는다.
            let _ = std::io::copy(&mut stderr, &mut std::io::sink());
        });
        Ok(Self {
            child,
            lines,
            stderr: stderr_head,
            exited: None,
            #[cfg(unix)]
            terminated: false,
        })
    }

    pub(super) fn next(&mut self) -> Result<ProcessOutput> {
        match self.lines.recv_timeout(POLL_INTERVAL) {
            Ok(line) => Ok(ProcessOutput::Line(
                line.context("failed to read claude output")?,
            )),
            Err(RecvTimeoutError::Timeout) => {
                self.observe_exit()?;
                match self.exited {
                    Some((status, at)) if at.elapsed() >= DRAIN_TIMEOUT => {
                        Ok(ProcessOutput::Ended(Some(status)))
                    }
                    _ => Ok(ProcessOutput::Idle),
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                let closed_at = Instant::now();
                while self.exited.is_none() && closed_at.elapsed() < DRAIN_TIMEOUT {
                    self.observe_exit()?;
                    if self.exited.is_none() {
                        thread::sleep(POLL_INTERVAL);
                    }
                }
                self.terminate();
                Ok(ProcessOutput::Ended(self.exited.map(|(status, _)| status)))
            }
        }
    }

    fn observe_exit(&mut self) -> Result<()> {
        if self.exited.is_none()
            && let Some(status) = self
                .child
                .try_wait()
                .context("failed to observe the claude process")?
        {
            self.exited = Some((status, Instant::now()));
            // 남은 자손이 작업 공간을 계속 바꾸면 안 된다.
            self.terminate();
        }
        Ok(())
    }

    /// 회수한 PID 는 다른 프로세스가 다시 쓸 수 있다. 그 뒤에는 신호를 보내지 않는다.
    #[cfg(unix)]
    fn owns_pid(&self) -> bool {
        self.exited.is_none() && !self.terminated
    }

    /// Claude 는 셸 명령을 자기와 다른 세션에서 띄운다. macOS 에서는 process group 을 끝내도 그 명령이 남아서,
    /// 먼저 SIGTERM 으로 Claude 가 직접 정리하게 한다.
    pub(super) fn stop(&mut self) {
        #[cfg(unix)]
        if self.owns_pid() {
            // SAFETY: 아직 회수하지 않은 자식이므로 이 PID 는 다른 프로세스가 될 수 없다.
            unsafe { libc::kill(self.child.id() as libc::pid_t, libc::SIGTERM) };
            let deadline = Instant::now() + GRACEFUL_STOP_TIMEOUT;
            while self.exited.is_none() && Instant::now() < deadline {
                // 출력이 막히면 Claude 가 끝나지 못한다.
                while self.lines.try_recv().is_ok() {}
                if self.observe_exit().is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
        self.terminate();
    }

    fn terminate(&mut self) {
        #[cfg(unix)]
        {
            self.terminated = true;
        }
        if let Err(error) = self.child.terminate_and_wait() {
            tracing::warn!(error = %error, "claude process containment cleanup failed");
        }
    }

    /// 시작하지 못한 실행의 원인을 보일 때만 쓴다.
    pub(super) fn stderr_head(&mut self) -> String {
        self.stop();
        self.stderr.recv_timeout(DRAIN_TIMEOUT).unwrap_or_default()
    }
}

impl Drop for ClaudeProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

fn read_line(reader: &mut impl BufRead) -> std::io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    reader
        .by_ref()
        .take(MAX_LINE_BYTES)
        .read_until(b'\n', &mut line)?;
    if line.len() as u64 == MAX_LINE_BYTES && !line.ends_with(b"\n") {
        return Err(std::io::Error::other(
            "claude output line exceeds the size limit",
        ));
    }
    Ok((!line.is_empty()).then_some(line))
}

fn read_stderr_head(stderr: &mut impl Read) -> String {
    let mut head = Vec::new();
    let _ = stderr.take(MAX_STDERR_BYTES).read_to_end(&mut head);
    String::from_utf8_lossy(&head).trim().to_string()
}

/// 작업 폴더가 요청과 같은 실제 폴더인지 본다. macOS 의 `/var` 같은 symlink 는 같은 폴더이다.
pub(super) fn ensure_same_directory(requested: &str, observed: &str) -> Result<()> {
    let same = requested == observed
        || matches!(
            (std::fs::canonicalize(requested), std::fs::canonicalize(observed)),
            (Ok(requested), Ok(observed)) if requested == observed
        );
    if !same {
        bail!("claude did not start in the leased worktree");
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_forced_stop_ends_the_ownership_of_the_pid() {
        let mut command = Command::new("sleep");
        command.arg("30");
        let mut process = ClaudeProcess::spawn(command, "").unwrap();
        assert!(process.owns_pid());

        process.terminate();

        assert!(process.exited.is_none());
        assert!(!process.owns_pid());
    }
}
