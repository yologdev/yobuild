//! The terminal UI: `frontend/plugins/terminal-ui.ts`, a Node program
//! yobuild starts in its own terminal. It joins the session as any
//! frontend does — over the WebSocket the page uses (`web::serve` on this
//! machine, a port of its own, the token in the address) — so it has no
//! protocol of its own and no plugin host under it.

use std::net::SocketAddr;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use super::web::{self, Served};
use super::Session;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// The program's file under yobuild's frontend folder.
pub const FILE: &str = "plugins/terminal-ui.ts";
/// Where the program finds the session (the WebSocket's address, with its
/// token).
pub const URL: &str = "YOBUILD_UI_URL";
/// A prompt to run headless: the screen rendered into memory and printed
/// when the run ends.
pub const DEMO: &str = "YOBUILD_UI_DEMO";
/// How long the program has to join the session.
const START_TIME: Duration = Duration::from_secs(30);
/// How long it has to leave once the session ended, before it is killed.
const STOP_TIME: Duration = Duration::from_secs(3);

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
    child: tokio::process::Child,
    /// What it joined the session through: served while it runs.
    _served: Served,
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
        command.env(URL, url).kill_on_drop(true);
        if let Some(demo) = demo {
            command.env(DEMO, demo);
        }
        command
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        let before = session.frontends();
        let mut child = command
            .spawn()
            .map_err(|e| format!("the terminal UI could not be started: {e}"))?;
        let started = tokio::time::Instant::now();
        loop {
            if session.frontends() > before {
                break;
            }
            if let Some(status) = child.try_wait()? {
                return Err(format!("the terminal UI did not start: it ended ({status})").into());
            }
            if started.elapsed() > START_TIME {
                let _ = child.kill().await;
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
        match self.child.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) => Some(format!("it ended ({status})")),
            Err(e) => Some(format!("it cannot be looked at: {e}")),
        }
    }

    /// Wait for it to leave — the session ended, which it was told — and
    /// kill it if it does not: the terminal is the caller's again after.
    pub async fn stop(mut self) {
        if tokio::time::timeout(STOP_TIME, self.child.wait())
            .await
            .is_err()
        {
            tracing::warn!(
                "the terminal UI did not leave within {} s: killed",
                STOP_TIME.as_secs()
            );
            let _ = self.child.kill().await;
        }
    }
}
