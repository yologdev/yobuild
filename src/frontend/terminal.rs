//! The terminal UI: `frontend/plugins/terminal-ui.ts`, a Node program
//! yobuild starts in its own terminal. It joins the session as any
//! frontend does — over the WebSocket the page uses (`web::serve` on this
//! machine, a port of its own, the token in the address) — so it has no
//! protocol of its own and no plugin host under it.
//!
//! The address is as good as the keyboard (whoever has it answers the
//! gate's questions), so on unix it is handed over on a pipe only the
//! program inherits, never in its environment, which other processes of
//! the same user can read.

use std::net::SocketAddr;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use super::web::{self, Served};
use super::Session;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// The program's file under yobuild's frontend folder.
pub const FILE: &str = "plugins/terminal-ui.ts";
/// Off unix, where the program finds what [`HANDED`] holds elsewhere.
pub const URL: &str = "YOBUILD_UI_URL";
/// Off unix, a prompt to run headless.
pub const DEMO: &str = "YOBUILD_UI_DEMO";
/// The descriptor the program reads its start from, on unix: one JSON
/// object, `{"url": …, "demo": …}` — the WebSocket's address with its
/// token, and a prompt to run headless (the screen rendered into memory and
/// printed when the run ends) or null.
pub const HANDED: i32 = 3;
/// How long the program has to join the session.
const START_TIME: Duration = Duration::from_secs(30);
/// How long it has to leave once the session ended, before it is told to
/// (and then killed).
const STOP_TIME: Duration = Duration::from_secs(3);
/// How long it has to restore the terminal once told to leave.
const LEAVE_TIME: Duration = Duration::from_secs(1);

/// The command that starts the terminal UI from `frontend` (yobuild's
/// frontend folder): `node <frontend>/plugins/terminal-ui.ts`, as text —
/// for a caller that wraps it (the kept environment).
pub fn command(frontend: &Path) -> (String, Vec<String>) {
    (
        "node".into(),
        vec![frontend.join(FILE).display().to_string()],
    )
}

/// The running terminal UI.
pub struct TerminalUi {
    child: Child,
    /// What it joined the session through: served while it runs.
    _served: Served,
}

/// The program's process: told to leave (SIGTERM: it restores the terminal
/// first) when dropped while it runs — never killed outright, which would
/// leave the terminal raw.
struct Child(tokio::process::Child);

impl Drop for Child {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            self.leave();
        }
    }
}

impl Child {
    /// Ask it to leave.
    fn leave(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0.id() {
            // SAFETY: a signal to a child this process has not reaped yet
            // (`id()` is `None` once it was), so the pid is still its own.
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
        }
        #[cfg(not(unix))]
        let _ = self.0.start_kill();
    }

    /// Ask it to leave, and kill it if it has not within [`LEAVE_TIME`].
    async fn end(&mut self) {
        self.leave();
        if tokio::time::timeout(LEAVE_TIME, self.0.wait())
            .await
            .is_err()
        {
            let _ = self.0.kill().await;
        }
    }
}

/// A pipe whose reading end `command`'s program gets as [`HANDED`]; the
/// writing end. Both ends are close-on-exec here, so no other child has
/// them.
#[cfg(unix)]
fn handed(command: &mut tokio::process::Command) -> std::io::Result<std::io::PipeWriter> {
    use std::os::fd::AsRawFd;
    let (reader, writer) = std::io::pipe()?;
    let fd = reader.as_raw_fd();
    // SAFETY: only async-signal-safe calls between fork and exec (`dup2`,
    // `fcntl`), on a descriptor the closure keeps open.
    unsafe {
        command.pre_exec(move || {
            let reader = &reader;
            let done = if fd == HANDED {
                // Already there: only made inheritable.
                libc::fcntl(reader.as_raw_fd(), libc::F_SETFD, 0)
            } else {
                libc::dup2(fd, HANDED)
            };
            if done == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(writer)
}

impl TerminalUi {
    /// Start `command` (see [`command`]) in this process's terminal and
    /// process group — it reads the keyboard — and wait until it joined
    /// `session`. `demo`: run that prompt headless instead.
    pub async fn start(
        session: &Session,
        mut command: tokio::process::Command,
        demo: Option<&str>,
    ) -> Result<TerminalUi, BoxError> {
        let addr: SocketAddr = ([127, 0, 0, 1], 0).into();
        let served = web::serve(session.clone(), addr).await?;
        let url = format!("ws://{}/ws?t={}", served.addr(), served.token());
        command
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        #[cfg(unix)]
        let mut writer = handed(&mut command)?;
        #[cfg(not(unix))]
        {
            command.env(URL, &url);
            if let Some(demo) = demo {
                command.env(DEMO, demo);
            }
        }
        let before = session.frontends();
        let mut child = Child(
            command
                .spawn()
                .map_err(|e| format!("the terminal UI could not be started: {e}"))?,
        );
        // The closure that held the pipe's reading end here went with the
        // command's use; what is written is the program's alone.
        drop(command);
        #[cfg(unix)]
        {
            use std::io::Write;
            let start = serde_json::json!({ "url": url, "demo": demo }).to_string();
            // A program that ended first reads nothing: said below, as its end.
            let _ = writer.write_all(start.as_bytes());
            drop(writer);
        }
        let started = tokio::time::Instant::now();
        loop {
            if session.frontends() > before {
                break;
            }
            if let Some(status) = child.0.try_wait()? {
                return Err(format!("the terminal UI did not start: it ended ({status})").into());
            }
            if started.elapsed() > START_TIME {
                child.end().await;
                return Err(format!(
                    "the terminal UI did not join the session within {} s",
                    START_TIME.as_secs()
                )
                .into());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok(TerminalUi {
            child,
            _served: served,
        })
    }

    /// How it ended, if it has: its exit status in words.
    pub fn ended(&mut self) -> Option<String> {
        match self.child.0.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) => Some(format!("it ended ({status})")),
            Err(e) => Some(format!("it cannot be looked at: {e}")),
        }
    }

    /// Wait for it to leave — the session ended, which it was told — and
    /// end it if it does not: the terminal is the caller's again after.
    pub async fn stop(mut self) {
        if tokio::time::timeout(STOP_TIME, self.child.0.wait())
            .await
            .is_err()
        {
            tracing::warn!(
                "the terminal UI did not leave within {} s: told to",
                STOP_TIME.as_secs()
            );
            self.child.end().await;
        }
    }
}
