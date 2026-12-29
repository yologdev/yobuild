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
/// leave the terminal raw. When a signal ended it all the same (one it
/// cannot answer: SIGKILL, a crash), yobuild puts the terminal back as it
/// was ([`Terminal`]).
struct Child(tokio::process::Child, Terminal);

/// The terminal as it was before the program started, to put back when
/// the program was ended by a signal and so never did it itself.
struct Terminal {
    /// The keyboard and its settings: stdin when it is a terminal, else
    /// `/dev/tty`, which the program reads then. None for a headless run,
    /// which takes no keyboard.
    #[cfg(unix)]
    keyboard: Option<(Keyboard, libc::termios)>,
    /// Put back already: once is enough.
    restored: bool,
}

/// Where the program reads the keyboard.
#[cfg(unix)]
enum Keyboard {
    Stdin,
    Tty(std::fs::File),
}

#[cfg(unix)]
impl Keyboard {
    fn fd(&self) -> libc::c_int {
        use std::os::fd::AsRawFd;
        match self {
            Keyboard::Stdin => libc::STDIN_FILENO,
            Keyboard::Tty(tty) => tty.as_raw_fd(),
        }
    }

    /// Its settings now, if it is a terminal.
    fn settings(&self) -> Option<libc::termios> {
        // SAFETY: `termios` is plain data, read only when `tcgetattr`
        // filled it (it returned 0), on a descriptor open here.
        let mut settings: libc::termios = unsafe { std::mem::zeroed() };
        match unsafe { libc::tcgetattr(self.fd(), &mut settings) } {
            0 => Some(settings),
            _ => None,
        }
    }
}

/// What undoes the modes the program turns on in a terminal (pi-tui's:
/// bracketed paste, the kitty keyboard flags it pushed, modifyOtherKeys,
/// the hidden cursor), then a new line: its last one was cut short.
#[cfg(unix)]
const MODES_OFF: &[u8] = b"\x1b[?2004l\x1b[<u\x1b[>4;0m\x1b[?25h\r\n";

impl Terminal {
    /// The terminal's settings now, before the program changes them;
    /// nothing for a `headless` run.
    fn now(headless: bool) -> Terminal {
        #[cfg(not(unix))]
        let _ = headless;
        Terminal {
            #[cfg(unix)]
            keyboard: match headless {
                true => None,
                false => Keyboard::Stdin
                    .settings()
                    .map(|s| (Keyboard::Stdin, s))
                    .or_else(|| {
                        let tty = std::fs::OpenOptions::new()
                            .read(true)
                            .write(true)
                            .open("/dev/tty")
                            .ok()?;
                        let keyboard = Keyboard::Tty(tty);
                        let settings = keyboard.settings()?;
                        Some((keyboard, settings))
                    }),
            },
            restored: false,
        }
    }

    /// Put the terminal back if a signal ended the program: an exit of
    /// its own (any code) restored it first, and undoing its modes twice
    /// would take the shell's own keyboard flags off.
    fn after(&mut self, status: &std::process::ExitStatus) {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            if status.signal().is_none() || self.restored {
                return;
            }
            self.restored = true;
            let Some((keyboard, settings)) = &self.keyboard else {
                return;
            };
            // A program ended before it took the keyboard (a Ctrl+C as it
            // started) turned no mode on: nothing to undo, and undoing
            // would take the shell's own keyboard flags off.
            let taken = libc::ICANON | libc::ECHO;
            if keyboard.settings().map(|now| now.c_lflag & taken) == Some(settings.c_lflag & taken)
            {
                return;
            }
            // SAFETY: plain calls on descriptors open here, with the
            // settings `tcgetattr` filled. SIGTTOU is blocked meanwhile:
            // from a background process group `tcsetattr` would stop
            // this process with it, and blocked it goes through.
            unsafe {
                let mut block: libc::sigset_t = std::mem::zeroed();
                let mut before: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut block);
                libc::sigaddset(&mut block, libc::SIGTTOU);
                libc::pthread_sigmask(libc::SIG_BLOCK, &block, &mut before);
                libc::tcsetattr(keyboard.fd(), libc::TCSANOW, settings);
                if libc::isatty(libc::STDOUT_FILENO) == 1 {
                    use std::io::Write;
                    let mut out = std::io::stdout();
                    let _ = out.write_all(MODES_OFF);
                    let _ = out.flush();
                }
                libc::pthread_sigmask(libc::SIG_SETMASK, &before, std::ptr::null_mut());
            }
            tracing::warn!("the terminal UI was ended by a signal ({status}): terminal restored");
        }
        #[cfg(not(unix))]
        let _ = (status, &mut self.restored);
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        match self.0.try_wait() {
            Ok(None) => self.leave(),
            // Ended by a signal with nobody looking yet (a start cut
            // short): the terminal is put back here.
            Ok(Some(status)) => self.1.after(&status),
            Err(_) => {}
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
        let status = match tokio::time::timeout(LEAVE_TIME, self.0.wait()).await {
            Ok(status) => status,
            Err(_) => {
                let _ = self.0.kill().await;
                self.0.wait().await
            }
        };
        if let Ok(status) = status {
            self.1.after(&status);
        }
    }

    /// Its exit status if it has ended, the terminal put back when a
    /// signal ended it.
    fn exited(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        let status = self.0.try_wait()?;
        if let Some(status) = &status {
            self.1.after(status);
        }
        Ok(status)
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
        let terminal = Terminal::now(demo.is_some());
        let mut child = Child(
            command
                .spawn()
                .map_err(|e| format!("the terminal UI could not be started: {e}"))?,
            terminal,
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
            if let Some(status) = child.exited()? {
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
        match self.child.exited() {
            Ok(None) => None,
            Ok(Some(status)) => Some(format!("it ended ({status})")),
            Err(e) => Some(format!("it cannot be looked at: {e}")),
        }
    }

    /// Wait for it to leave — the session ended, which it was told — and
    /// end it if it does not: the terminal is the caller's again after.
    pub async fn stop(mut self) {
        match tokio::time::timeout(STOP_TIME, self.child.0.wait()).await {
            Ok(Ok(status)) => self.child.1.after(&status),
            Ok(Err(_)) => {}
            Err(_) => {
                tracing::warn!(
                    "the terminal UI did not leave within {} s: told to",
                    STOP_TIME.as_secs()
                );
                self.child.end().await;
            }
        }
    }
}
