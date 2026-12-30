//! The `yobuild` binary: its arguments, what `--once` prints, its exit
//! codes, and what needs a process of its own — the working folder (the
//! agent's, read by the file tools, the gate and facts) and the environment
//! (a missing key). Unix (the fixture's MCP server is bash).
#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Output};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/echo");
/// The tests' cache of installed packages (`YOBUILD_HOME` for every
/// `yobuild` they start): each set installed from npm once, kept across
/// runs of the suite.
const CACHE: &str = concat!(env!("CARGO_TARGET_TMPDIR"), "/yobuild-home");

/// The binary with the tests' cache, and none of the model keys this
/// process may hold (a developer's own): a test sets those it needs.
fn bin() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_yobuild"));
    command.env("YOBUILD_HOME", CACHE);
    for key in yobuild::manifest::KEY_VARIABLES {
        command.env_remove(key);
    }
    command
}

fn yobuild(args: &[&str], cwd: &Path) -> Output {
    bin()
        .args(args)
        .current_dir(cwd)
        .env_remove("RUST_LOG")
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The fixture's manifest and script, by path.
fn fixture() -> (String, String) {
    (
        format!("{FIXTURE}/agent.toml"),
        format!("{FIXTURE}/script.json"),
    )
}

#[test]
fn a_once_run_prints_its_answer_and_how_it_ended() {
    let (agent, script) = fixture();
    let dir = tempfile::tempdir().unwrap();
    let out = yobuild(
        &["run", &agent, "--scripted", &script, "--once", "echo", "hi"],
        dir.path(),
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "done\nCompleted\n");
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("  server__echo ✓"),
        "each tool call: {stderr}"
    );
    // The run's cost when it ends, once: a scripted model has no price, and
    // its replies report no usage.
    assert_eq!(
        stderr
            .lines()
            .filter(|l| l.starts_with("  Cost: "))
            .collect::<Vec<_>>(),
        ["  Cost: not priced (0 tokens in, 0 out; 2 turns)"],
        "the cost: {stderr}"
    );
}

#[test]
fn arguments_are_checked_before_anything_runs() {
    let (agent, script) = fixture();
    let here = Path::new(FIXTURE);
    let usage = yobuild(&[], here);
    assert!(usage.status.success() && text(&usage.stdout).starts_with("usage: yobuild run"));
    let help = yobuild(&["run", "--help"], here);
    assert!(help.status.success() && text(&help.stdout).starts_with("usage: yobuild run"));
    for (args, error) in [
        (vec!["frob"], "yobuild: unknown command \"frob\""),
        (vec!["run"], "yobuild: usage: yobuild run"),
        // `run`'s and `serve`'s manifest comes first: every word after it
        // may be the task's. Said, with the option given.
        (
            vec!["run", "--once", &agent, "x"],
            "yobuild: --once: the manifest comes first, then the options: yobuild run <agent.toml> --once …\n",
        ),
        (
            vec!["serve", "--locked", &agent],
            "yobuild: --locked: the manifest comes first, then the options: yobuild serve <agent.toml> --locked …\n",
        ),
        (
            vec!["run", &agent, "--once"],
            "yobuild: --once needs a task",
        ),
        (
            vec!["run", &agent, "--once", " "],
            "yobuild: --once needs a task",
        ),
        (
            vec!["run", &agent, "--frob"],
            "yobuild: unknown option --frob",
        ),
        (
            vec!["run", &agent, "--web", "nowhere"],
            "yobuild: --web nowhere: ",
        ),
        (
            vec!["run", &agent, "--web", "127.0.0.1:0", "--once", "x"],
            "yobuild: --web: this run has no web frontend",
        ),
        (vec!["run", "missing.toml"], "yobuild: missing.toml"),
    ] {
        let out = yobuild(&args, here);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let stderr = text(&out.stderr);
        assert!(stderr.starts_with(error), "{args:?}: {stderr}");
    }
    // `--` ends the options: the rest is the task.
    let out = yobuild(
        &[
            "run", &agent, "--scripted", &script, "--once", "--", "--echo",
        ],
        here,
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
}

#[test]
fn a_missing_key_stops_the_run_before_it_starts() {
    let (agent, _) = fixture();
    let out = bin()
        .args(["run", &agent, "--once", "x"])
        .env_remove("DEEPSEEK_API_KEY")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr),
        "yobuild: deepseek/deepseek-flash needs its key in DEEPSEEK_API_KEY\n  what to do: set that variable to your key where you run yobuild (`export NAME=…`); or try the agent without a key on its reply file, `--scripted scripts/demo.json`\n"
    );
}

/// A project in a git repository, with a manifest and a script.
fn project(manifest: &str, script: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .args(["-c", "user.email=t@t", "-c", "user.name=t"])
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "start"]);
    std::fs::write(
        dir.path().join("agent.toml"),
        format!("[agent]\nname = \"a\"\nmodel = \"deepseek/x\"\n{manifest}"),
    )
    .unwrap();
    std::fs::write(dir.path().join("script.json"), script).unwrap();
    dir
}

#[test]
fn the_agent_works_in_the_current_folder_and_facts_say_what_it_made() {
    let dir = project(
        "[builtins]\ngate = \"off\"\nfacts = true\n",
        r#"[{ "tools": [{ "name": "write_file", "arguments": { "path": "notes.md", "content": "hi\n" } }] }, { "text": "done" }]"#,
    );
    let out = yobuild(
        &[
            "run", "agent.toml", "--scripted", "script.json", "--once", "write",
        ],
        dir.path(),
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    // A relative path: the file tools read it from the current folder.
    assert_eq!(
        std::fs::read_to_string(dir.path().join("notes.md")).unwrap(),
        "hi\n"
    );
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("Info: Facts: since the start:") && stderr.contains("new: notes.md"),
        "{stderr}"
    );
}

#[test]
fn once_prints_an_expect_miss_and_an_unchecked_expectation() {
    // What `gallery_test` reads off `--once`'s stderr (design §11 "pi-lens
    // in the gallery"): the miss as the call's `✗` line, and a call that
    // never ran said as a Warning.
    let dir = project(
        "[builtins]\ngate = \"off\"\n",
        r#"[{ "tools": [
              { "name": "bash", "arguments": { "command": "echo hi" }, "expect": "bye" },
              { "name": "no_such_tool", "arguments": {}, "expect": "x" }
            ] },
            { "text": "done" }]"#,
    );
    let out = yobuild(
        &[
            "run", "agent.toml", "--scripted", "script.json", "--once", "go",
        ],
        dir.path(),
    );
    let stderr = text(&out.stderr);
    // The run goes on and completes: read the `✗` lines.
    assert!(out.status.success(), "{stderr}");
    assert!(
        stderr.contains("\n  bash ✗ the reply file expected `bye` in the result: Exit code: 0\n"),
        "{stderr}"
    );
    assert!(
        stderr.contains("\n  Warning: the reply file's expectation for `no_such_tool` was not checked: the call did not run\n"),
        "{stderr}"
    );
}

#[test]
fn the_gate_judges_the_current_folder() {
    // The gate is on: a new file inside the project is free; one outside asks
    // and, with nobody there, is refused.
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("x.md");
    let dir = project(
        "",
        &format!(
            r#"[{{ "tools": [{{ "name": "write_file", "arguments": {{ "path": "inside.md", "content": "a" }} }}] }},
               {{ "tools": [{{ "name": "write_file", "arguments": {{ "path": "{}", "content": "b" }} }}] }},
               {{ "text": "done" }}]"#,
            target.display()
        ),
    );
    let out = yobuild(
        &[
            "run", "agent.toml", "--scripted", "script.json", "--once", "write",
        ],
        dir.path(),
    );
    let stderr = text(&out.stderr);
    assert!(dir.path().join("inside.md").exists(), "{stderr}");
    assert!(!target.exists(), "{stderr}");
    assert!(
        stderr.contains("  write_file ✓")
            && stderr.contains("  write_file ✗ Tool call denied: not allowed"),
        "{stderr}"
    );
}

#[test]
fn a_run_that_did_not_complete_exits_non_zero() {
    let echo =
        r#"{ "tools": [{ "name": "write_file", "arguments": { "path": "a", "content": "a" } }] }"#;
    let dir = project(
        "[limits]\nmax_turns = 1\n[builtins]\ngate = \"off\"\n",
        &format!("[{echo}, {echo}, {{ \"text\": \"done\" }}]"),
    );
    let out = yobuild(
        &[
            "run", "agent.toml", "--scripted", "script.json", "--once", "go",
        ],
        dir.path(),
    );
    assert_eq!(out.status.code(), Some(1));
    let stdout = text(&out.stdout);
    assert!(
        stdout.lines().last().unwrap().starts_with("Stopped: "),
        "{stdout}"
    );
    // `--once` prints what to do among its notices.
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("  Info: What to do: send \"continue\" (a new run, with fresh limits"),
        "{stderr}"
    );
}

/// Whether pi's runtime is installed (`npm ci`
/// in `adapters/pi`); required with `YOAGENT_RUTIS_REQUIRE_RUNTIMES=1`.
fn pi_installed() -> bool {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters/pi/node_modules");
    if dir.is_dir() {
        return true;
    }
    if std::env::var_os("YOAGENT_RUTIS_REQUIRE_RUNTIMES").is_some_and(|v| v == "1") {
        panic!("pi's runtime is required: npm ci in adapters/pi");
    }
    eprintln!("SKIPPED: npm ci in adapters/pi");
    false
}

// pi plugins run in the binary, in a folder of their own: the fixture
// extension writes `shutdown.txt` in its working folder when it stops.

#[test]
fn a_pi_extension_file_from_the_manifest_gives_its_tool() {
    if !pi_installed() {
        return;
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters/pi/fixture-extension.ts");
    let dir = project(
        &format!(
            "[[plugin]]\npi = \"{}\"\n[builtins]\ngate = \"off\"\n",
            fixture.display()
        ),
        r#"[{ "tools": [{ "name": "pi_echo", "arguments": { "text": "hi" } }] }, { "text": "done" }]"#,
    );
    let out = yobuild(
        &[
            "run", "agent.toml", "--scripted", "script.json", "--once", "go",
        ],
        dir.path(),
    );
    let stderr = text(&out.stderr);
    assert!(
        out.status.success() && stderr.contains("  pi_echo ✓"),
        "{stderr}"
    );
    // pi works in the agent's folder.
    assert!(dir.path().join("shutdown.txt").exists(), "{stderr}");
}

#[test]
fn a_pinned_pi_package_runs_from_the_cache() {
    if !pi_installed() {
        return;
    }
    let dir = project(
        "",
        r#"[{ "tools": [{ "name": "pi_echo", "arguments": { "text": "hi" } }] }, { "text": "done" }]"#,
    );
    // Not on npm: installed by hand into the cache, with its lock.
    let package = dir.path().join("fake-pi");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(
        package.join("package.json"),
        r#"{ "name": "fake-pi", "version": "1.0.0", "type": "module", "pi": { "extensions": ["./ext.ts"] } }"#,
    )
    .unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters/pi/fixture-extension.ts"),
        package.join("ext.ts"),
    )
    .unwrap();
    let manifest = |spec: &str| {
        std::fs::write(
            dir.path().join("agent.toml"),
            format!("[agent]\nname = \"a\"\nmodel = \"deepseek/x\"\n[[plugin]]\npi = \"{spec}\"\n[builtins]\ngate = \"off\"\n"),
        )
        .unwrap()
    };
    let go = || {
        yobuild(
            &[
                "run", "agent.toml", "--scripted", "script.json", "--once", "go",
            ],
            dir.path(),
        )
    };
    manifest("fake-pi@1.0.0");
    yobuild::install::seed(
        Path::new(CACHE),
        &dir.path().join("agent.toml"),
        yobuild::install::Set::Pi,
        &[("fake-pi", "1.0.0", &package)],
    )
    .unwrap();
    let out = go();
    let stderr = text(&out.stderr);
    assert!(
        out.status.success() && stderr.contains("  pi_echo ✓"),
        "{stderr}"
    );
    // Another version: the lock is stale, which `--locked` refuses.
    manifest("fake-pi@1.0.1");
    let out = yobuild(
        &[
            "run", "agent.toml", "--scripted", "script.json", "--locked", "--once", "go",
        ],
        dir.path(),
    );
    let stderr = text(&out.stderr);
    assert!(
        stderr.starts_with("yobuild: /")
            && stderr.ends_with("/agent.lock: its `pi` set is not current: the manifest's pins or the DSH base changed (--locked: run without it to resolve the set again)\n"),
        "{stderr}"
    );
}

/// The web page's session, as a browser holds it: `yobuild run` in `dir`,
/// its URL read from stdout, connected over its WebSocket.
mod web {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;

    use futures::StreamExt;
    use serde_json::Value as Json;
    use tokio_tungstenite::tungstenite::Message;

    pub struct Page {
        pub child: Child,
        /// The page's URL, its token included.
        pub url: String,
        /// What it printed on stdout after that, as it comes.
        pub stdout: std::sync::Arc<std::sync::Mutex<String>>,
        socket: tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    }

    /// A test that fails before `interrupt` leaves no `yobuild` running.
    impl Drop for Page {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    impl Page {
        /// Starts it with `task`, connects once it serves.
        pub async fn open(dir: &std::path::Path, task: &str) -> Page {
            Self::open_after(dir, task, Duration::ZERO).await
        }

        /// The same, connecting `late` after it serves.
        pub async fn open_after(dir: &std::path::Path, task: &str, late: Duration) -> Page {
            let args = ["run", "agent.toml", "--scripted", "script.json"];
            Self::start(dir, &args, &["--web", "127.0.0.1:0", task], late).await
        }

        /// `yobuild <args> <web>` in `dir`, connected `late` after it serves.
        /// The plugin runtimes start through `/usr/bin/env -u` with the kept
        /// environment (design §12 "Step 5"), a credential among what is
        /// taken out, as a user's would.
        pub async fn start(
            dir: &std::path::Path,
            args: &[&str],
            web: &[&str],
            late: Duration,
        ) -> Page {
            Self::start_with(dir, args, web, late, &[]).await
        }

        /// The same, with `env` set too.
        pub async fn start_with(
            dir: &std::path::Path,
            args: &[&str],
            web: &[&str],
            late: Duration,
            env: &[(&str, &str)],
        ) -> Page {
            let mut child = super::bin()
                .envs(env.iter().copied())
                .env("OPENAI_API_KEY", "not-a-real-key")
                .args(args)
                .args(web)
                .current_dir(dir)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut out = BufReader::new(child.stdout.take().unwrap());
            let mut line = String::new();
            out.read_line(&mut line).unwrap();
            // Keep reading whatever else it prints to stdout.
            let stdout = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
            let kept = stdout.clone();
            std::thread::spawn(move || {
                let mut line = String::new();
                while out.read_line(&mut line).is_ok_and(|n| n > 0) {
                    kept.lock().unwrap().push_str(&line);
                    line.clear();
                }
            });
            // "a: http://127.0.0.1:PORT/?t=TOKEN  (Ctrl+C to stop)"
            let url = line.split_whitespace().nth(1).expect("the URL");
            let ws = url.replace("http://", "ws://").replace("/?t=", "/ws?t=");
            tokio::time::sleep(late).await;
            let socket = match tokio_tungstenite::connect_async(ws).await {
                Ok((socket, _)) => socket,
                // Why it is not there: what it said before it went.
                Err(e) => {
                    use std::io::Read;
                    let _ = child.kill();
                    let _ = child.wait();
                    let mut said = String::new();
                    if let Some(mut err) = child.stderr.take() {
                        let _ = err.read_to_string(&mut said);
                    }
                    panic!("cannot connect to the page ({e}); yobuild said:\n{said}");
                }
            };
            Page {
                child,
                url: url.to_owned(),
                stdout,
                socket,
            }
        }

        /// The next message, whatever it is.
        pub async fn next(&mut self) -> Json {
            let wait = async {
                while let Some(Ok(message)) = self.socket.next().await {
                    if let Message::Text(text) = message {
                        return serde_json::from_str(&text).unwrap();
                    }
                }
                panic!("the page closed")
            };
            tokio::time::timeout(Duration::from_secs(60), wait)
                .await
                .expect("a message in 60 s")
        }

        /// Sends `message` as the page would.
        pub async fn send(&mut self, message: Json) {
            use futures::SinkExt;
            self.socket
                .send(Message::Text(message.to_string().into()))
                .await
                .unwrap();
        }

        /// The next message of type `kind`.
        pub async fn until(&mut self, kind: &str) -> Json {
            let wait = async {
                while let Some(Ok(message)) = self.socket.next().await {
                    if let Message::Text(text) = message {
                        let message: Json = serde_json::from_str(&text).unwrap();
                        if message["type"] == kind {
                            return message;
                        }
                    }
                }
                panic!("the page closed before a {kind}")
            };
            tokio::time::timeout(Duration::from_secs(60), wait)
                .await
                .unwrap_or_else(|_| panic!("no {kind} in 60 s"))
        }

        /// Ctrl+C, then its exit code and stderr.
        pub fn interrupt(mut self) -> (Option<i32>, String) {
            use std::io::Read;
            // Read while it ends: a full pipe would keep it from ending.
            let mut err = self.child.stderr.take().expect("piped");
            let reading = std::thread::spawn(move || {
                let mut text = String::new();
                let _ = err.read_to_string(&mut text);
                text
            });
            let pid = self.child.id().to_string();
            Command::new("kill").args(["-INT", &pid]).status().unwrap();
            let status = self.child.wait().unwrap();
            (status.code(), reading.join().unwrap_or_default())
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_web_page_exits_by_how_the_last_run_ended() {
    // The last run completed: 0.
    let dir = project("[builtins]\ngate = \"off\"\n", r#"[{ "text": "done" }]"#);
    let mut page = web::Page::open(dir.path(), "go").await;
    assert_eq!(page.until("runEnd").await["outcome"], "completed");
    let (code, stderr) = page.interrupt();
    assert_eq!(code, Some(0), "{stderr}");

    // Stopped by a limit: 1, and said.
    let echo =
        r#"{ "tools": [{ "name": "write_file", "arguments": { "path": "a", "content": "a" } }] }"#;
    let dir = project(
        "[limits]\nmax_turns = 1\n[builtins]\ngate = \"off\"\n",
        &format!("[{echo}, {echo}, {{ \"text\": \"done\" }}]"),
    );
    let mut page = web::Page::open(dir.path(), "go").await;
    assert_eq!(page.until("runEnd").await["outcome"], "stopped");
    let (code, stderr) = page.interrupt();
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains("yobuild: the last run ended Stopped: ")
            && stderr.contains("\n  what to do: send \"continue\" (a new run, with fresh limits"),
        "{stderr}"
    );

    // Ctrl+C during a run: aborted, 1.
    let dir = project(
        "[builtins]\ngate = \"off\"\n",
        r#"[{ "tools": [{ "name": "bash", "arguments": { "command": "sleep 30" } }] }, { "text": "done" }]"#,
    );
    let mut page = web::Page::open(dir.path(), "go").await;
    page.until("runStart").await;
    let (code, stderr) = page.interrupt();
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains("yobuild: the last run ended Aborted: stopped with Ctrl+C"),
        "{stderr}"
    );
}

/// A DSH plugin's dialogs through the DSH plugins' process: an approval
/// its own policy asks reaches the page — yes runs the tool, no does not —
/// and a run stopped while one is open withdraws it, the tool never run.
#[tokio::test(flavor = "multi_thread")]
async fn a_dsh_plugins_approval_reaches_the_page_and_a_stop_withdraws_it() {
    if !installed_dsh() {
        return;
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters/dsh/fixture-tools.ts");
    let manifest = format!(
        "[[plugin]]\ndsh = \"{}\"\nallow = [\"fixture_guarded\"]\n",
        fixture.display()
    );
    let call = r#"{ "tools": [{ "name": "fixture_guarded", "arguments": {} }] }"#;
    let open = |dir: &Path| {
        let dir = dir.to_owned();
        async move {
            web::Page::start_with(
                &dir,
                &["run", "agent.toml", "--scripted", "script.json"],
                &["--web", "127.0.0.1:0", "go"],
                std::time::Duration::ZERO,
                &[("YOBUILD_RUNTIMES", "checkout")],
            )
            .await
        }
    };
    let dir = project(
        &manifest,
        &format!(r#"[{call}, {call}, {{ "text": "done" }}]"#),
    );
    let mut page = open(dir.path()).await;
    let mut answers = [true, false].into_iter();
    let (mut asked, mut ran) = (Vec::new(), Vec::new());
    loop {
        let m = page.next().await;
        match m["type"].as_str() {
            Some("uiRequest") => {
                asked.push(m["request"].clone());
                let value = answers.next().expect("two approvals");
                page.send(
                    serde_json::json!({ "type": "uiResponse", "id": m["id"], "value": value }),
                )
                .await;
            }
            Some("event") if m["event"]["type"] == "toolExecutionEnd" => ran.push((
                m["event"]["isError"] == true,
                m["event"]["result"].to_string(),
            )),
            Some("runEnd") => break,
            _ => {}
        }
    }
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(
        asked[0]["title"]
            .as_str()
            .is_some_and(|t| t.contains("fixture_guarded"))
            && asked[0]["message"]
                .as_str()
                .is_some_and(|m| m.contains("needs a yes")),
        "{asked:?}"
    );
    assert!(!ran[0].0 && ran[0].1.contains("guarded ran"), "{ran:?}");
    assert!(ran[1].0 && ran[1].1.contains("was not approved"), "{ran:?}");
    let (code, stderr) = page.interrupt();
    assert_eq!(code, Some(0), "{stderr}");

    // Stopped while the approval is open.
    let dir = project(&manifest, &format!(r#"[{call}, {{ "text": "never" }}]"#));
    let mut page = open(dir.path()).await;
    let (mut asked, mut withdrawn, mut ran) = (None, false, false);
    let outcome = loop {
        let m = page.next().await;
        match m["type"].as_str() {
            Some("uiRequest") => {
                asked = Some(m["id"].clone());
                page.send(serde_json::json!({ "type": "abort" })).await;
            }
            Some("uiResolved") => {
                assert_eq!(Some(&m["id"]), asked.as_ref(), "{m}");
                assert_eq!(m["reason"], "withdrawn", "{m}");
                withdrawn = true;
            }
            Some("event") if m["event"]["type"] == "toolExecutionEnd" => {
                ran |= m["event"]["result"].to_string().contains("guarded ran")
            }
            Some("runEnd") => break m["outcome"].clone(),
            _ => {}
        }
    };
    assert!(asked.is_some(), "the approval was asked");
    assert_eq!(outcome, "aborted");
    assert!(!ran, "the tool never ran");
    if !withdrawn {
        let m = page.until("uiResolved").await;
        assert_eq!(m["reason"], "withdrawn", "{m}");
    }
    let (code, stderr) = page.interrupt();
    assert_eq!(code, Some(1), "{stderr}");
}

#[test]
fn a_plugin_tool_named_ask_owner_is_not_free() {
    if !pi_installed() {
        return;
    }
    // With the built-in off, a plugin's `ask_owner` is any other tool: the gate
    // asks, and with nobody there it does not run.
    let fixture = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters/pi/fixture-extension.ts"),
    )
    .unwrap();
    let dir = project(
        "[[plugin]]\npi = \"./node_modules/fake/ext.ts\"\n",
        r#"[{ "tools": [{ "name": "ask_owner", "arguments": { "text": "hi" } }] }, { "text": "done" }]"#,
    );
    let ext = dir.path().join("node_modules/fake");
    std::fs::create_dir_all(&ext).unwrap();
    std::fs::write(
        ext.join("package.json"),
        r#"{ "name": "fake", "version": "1.0.0", "type": "module" }"#,
    )
    .unwrap();
    std::fs::write(
        ext.join("ext.ts"),
        fixture.replace("'pi_echo'", "'ask_owner'"),
    )
    .unwrap();
    let out = yobuild(
        &[
            "run", "agent.toml", "--scripted", "script.json", "--once", "go",
        ],
        dir.path(),
    );
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("  ask_owner ✗ Tool call denied: not allowed"),
        "{stderr}"
    );
}

/// A `--once` run (with `--report`) stopped mid-run by `signal`: exit 1,
/// said as `Aborted: stopped <said>`, in the report, and logged once so.
fn a_signal_stops_a_once_run_as_aborted(signal: &str, said: &str) {
    let home = tempfile::tempdir().unwrap();
    let dir = project(
        "[builtins]\ngate = \"off\"\n",
        r#"[{ "tools": [{ "name": "bash", "arguments": { "command": "sleep 30" } }] }, { "text": "done" }]"#,
    );
    let child = bin()
        .env("YOBUILD_HOME", home.path())
        .args([
            "run", "agent.toml", "--scripted", "script.json", "--once", "--report", "report.md",
            "go",
        ])
        .current_dir(dir.path())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Ready, then the run under way.
    std::thread::sleep(std::time::Duration::from_secs(3));
    Command::new("kill")
        .args([signal, &child.id().to_string()])
        .status()
        .unwrap();
    let started = std::time::Instant::now();
    let out = child.wait_with_output().unwrap();
    assert!(started.elapsed().as_secs() < 20, "it stopped promptly");
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout).lines().last(),
        Some(format!("Aborted: stopped {said}").as_str())
    );
    // Its figures went with it: not zero, unknown.
    assert!(
        text(&out.stderr).contains("\n  Cost: unknown (the run's figures were lost with it)\n"),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("report.md")).unwrap(),
        format!("No answer: the run ended Aborted: stopped {said}.\n")
    );
    // Logged once, as it ended.
    let out = logged(home.path(), dir.path(), &["--json"]);
    let runs: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(runs.as_array().map(Vec::len), Some(1), "{runs}");
    assert_eq!(runs[0]["outcome"], "aborted", "{runs}");
    assert_eq!(runs[0]["error"], format!("stopped {said}"), "{runs}");
    assert_eq!(
        runs[0]["tools"],
        serde_json::json!([]),
        "the call never ended"
    );
}

#[test]
fn ctrl_c_stops_a_once_run_as_aborted() {
    a_signal_stops_a_once_run_as_aborted("-INT", "with Ctrl+C");
}

#[test]
fn sigterm_stops_a_once_run_as_aborted() {
    // What launchd sends a job it stops.
    a_signal_stops_a_once_run_as_aborted("-TERM", "by SIGTERM");
}

#[test]
fn a_report_is_written_when_yobuild_stops_before_the_run() {
    // Under cron, with no node on PATH: yobuild's own runtime files cannot
    // be installed, so nothing runs — and yesterday's report must not
    // stand as today's.
    let home = tempfile::tempdir().unwrap();
    let empty = tempfile::tempdir().unwrap();
    let dir = project(
        "[[plugin]]\npi = \"yobuild:confirm-dangerous\"\n",
        r#"[{ "text": "done" }]"#,
    );
    std::fs::write(dir.path().join("report.md"), "yesterday's\n").unwrap();
    let out = bin()
        .env("YOBUILD_HOME", home.path())
        .env("PATH", empty.path())
        .args([
            "run", "agent.toml", "--scripted", "script.json", "--once", "--report", "report.md",
            "go",
        ])
        .current_dir(dir.path())
        .output()
        .unwrap();
    let stderr = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("found no node on PATH"), "{stderr}");
    let report = std::fs::read_to_string(dir.path().join("report.md")).unwrap();
    assert!(
        report.starts_with("No answer: yobuild stopped: installing yobuild's runtime ")
            && report.contains("found no node on PATH"),
        "{report}"
    );
}

#[test]
fn facts_count_the_questions_left_open() {
    let dir = project(
        "[builtins]\nask_owner = true\nfacts = true\n",
        r#"[{ "tools": [{ "name": "ask_owner", "arguments": { "question": "Which?" } }] }, { "text": "done" }]"#,
    );
    let out = yobuild(
        &[
            "run", "agent.toml", "--scripted", "script.json", "--once", "go",
        ],
        dir.path(),
    );
    let stderr = text(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    // Free (yobuild's own), asked, and counted as waiting.
    assert!(stderr.contains("  ask_owner ✓"), "{stderr}");
    assert!(
        stderr.contains("; 1 question(s) waiting on you."),
        "{stderr}"
    );
}

/// Design §15: a session saved under its home, resumed with `--resume` —
/// the scripted model sees the earlier conversation (`sees`), the open
/// question is asked again with its number and the next is `#2` — and a new
/// session that does not see it; `[session] save = false` refusing.
#[test]
fn a_resumed_session_goes_on_from_its_conversation() {
    let dir = project(
        "[builtins]\nask_owner = true\n",
        r#"[{ "tools": [{ "name": "ask_owner", "arguments": { "question": "Which colour?" } }] }, { "text": "noted" }]"#,
    );
    std::fs::write(
        dir.path().join("again.json"),
        r#"[{ "sees": ["Remember the word heliotrope", "Asked the owner as #1"],
              "tools": [{ "name": "ask_owner", "arguments": { "question": "And the size?" }, "expect": "Asked the owner as #2" }] },
            { "text": "heliotrope" }]"#,
    )
    .unwrap();
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        bin()
            .env("YOBUILD_HOME", home.path())
            .args(args)
            .current_dir(dir.path())
            .env_remove("RUST_LOG")
            .output()
            .unwrap()
    };
    let out = run(&[
        "run", "agent.toml", "--scripted", "script.json", "--once", "Remember the word heliotrope",
    ]);
    let stderr = text(&out.stderr);
    assert_eq!(text(&out.stdout), "noted\nCompleted\n", "{stderr}");
    assert!(
        stderr.ends_with(
            "yobuild: the conversation is saved: `yobuild run agent.toml --resume` continues it\n"
        ),
        "{stderr}"
    );
    let sessions: Vec<_> = std::fs::read_dir(home.path().join("sessions"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    let [folder] = &sessions[..] else {
        panic!("one session: {sessions:?}")
    };
    assert!(folder
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("a-"));
    let saved = || -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(folder.join("session.json")).unwrap())
            .unwrap()
    };
    let open = |saved: &serde_json::Value| -> Vec<u64> {
        saved["questions"]["open"]
            .as_array()
            .unwrap()
            .iter()
            .map(|q| q["n"].as_u64().unwrap())
            .collect()
    };
    assert_eq!(open(&saved()), [1]);

    // Resumed: the model sees the first run's task and the question it
    // asked; the question is asked again, and the next is #2.
    let out = run(&[
        "run", "agent.toml", "--scripted", "again.json", "--once", "--resume", "What was the word?",
    ]);
    let stderr = text(&out.stderr);
    assert_eq!(text(&out.stdout), "heliotrope\nCompleted\n", "{stderr}");
    assert!(
        stderr.contains("\n  Info: Resumed the session saved "),
        "{stderr}"
    );
    assert!(
        stderr.contains("\n  Info: Asked again: #1 Which colour?\n"),
        "{stderr}"
    );
    assert!(stderr.contains("\n  ask_owner ✓\n"), "{stderr}");
    let after = saved();
    assert_eq!(open(&after), [1, 2]);
    assert_eq!(after["questions"]["next"], 2);
    assert_eq!(after["model"], "deepseek/x");
    let said = after["messages"].to_string();
    assert!(
        said.contains("Remember the word heliotrope") && said.contains("What was the word?"),
        "{said}"
    );

    // Under another model, with the gate off, a run stopped with Ctrl+C
    // mid-run: lost, but what was spent before and the question it asked
    // are saved over the last save's conversation. (A scripted model has no
    // price: the spend is set in the file, as a priced run would leave it.)
    let mut edited = saved();
    edited["spentUsd"] = serde_json::json!(0.5);
    std::fs::write(folder.join("session.json"), edited.to_string()).unwrap();
    let before = edited["messages"].clone();
    std::fs::write(
        dir.path().join("agent.toml"),
        "[agent]\nname = \"a\"\nmodel = \"deepseek/y\"\n[builtins]\nask_owner = true\ngate = \"off\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("slow.json"),
        r#"[{ "tools": [{ "name": "ask_owner", "arguments": { "question": "Third?" } }, { "name": "bash", "arguments": { "command": "sleep 30" } }] }, { "text": "done" }]"#,
    )
    .unwrap();
    let child = bin()
        .env("YOBUILD_HOME", home.path())
        .args([
            "run", "agent.toml", "--scripted", "slow.json", "--once", "--resume", "slow",
        ])
        .current_dir(dir.path())
        .env_remove("RUST_LOG")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_secs(4));
    Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let stderr = text(&out.stderr);
    assert_eq!(
        text(&out.stdout).lines().last(),
        Some("Aborted: stopped with Ctrl+C"),
        "{stderr}"
    );
    assert!(
        stderr.contains(
            "\n  Warning: This session was saved with deepseek/x; it goes on with deepseek/y.\n"
        ) && stderr.contains("\n  Warning: agent.toml changed since this session was saved: it goes on under agent.toml as it is now.\n"),
        "{stderr}"
    );
    let after = saved();
    assert_eq!(after["spentUsd"], 0.5);
    assert_eq!(open(&after), [1, 2, 3]);
    assert_eq!(after["questions"]["next"], 3);
    assert_eq!(after["messages"], before);

    // A new session does not see it (and replaces it once its run ended,
    // keeping it as session.prev.json).
    let out = run(&[
        "run", "agent.toml", "--scripted", "again.json", "--once", "What was the word?",
    ]);
    let stderr = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("\n  Info: A session of this agent in this folder was saved ")
            && stderr.contains(
                "/session.prev.json (renamed to session.json, `--resume` continues it).\n"
            ),
        "{stderr}"
    );
    assert!(
        text(&out.stdout).contains(
            "the reply file's reply 1 expected the conversation to hold `Remember the word heliotrope`: it does not"
        ),
        "{}",
        text(&out.stdout)
    );
    // The first session's answer is gone from the file.
    let replaced = saved()["messages"].to_string();
    assert!(!replaced.contains("noted"), "{replaced}");
    let previous = std::fs::read_to_string(folder.join("session.prev.json")).unwrap();
    assert!(previous.contains("noted"), "{previous}");

    // An agent that saves nothing has nothing to resume.
    std::fs::write(
        dir.path().join("agent.toml"),
        "[agent]\nname = \"a\"\nmodel = \"deepseek/x\"\n\n[session]\nsave = false\n",
    )
    .unwrap();
    let out = run(&[
        "run", "agent.toml", "--scripted", "script.json", "--once", "--resume", "go",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr),
        "yobuild: agent.toml's `[session] save = false`: no session is saved to resume\n"
    );
    // And writes nothing: no sessions folder in a home of its own.
    let empty = tempfile::tempdir().unwrap();
    let out = bin()
        .env("YOBUILD_HOME", empty.path())
        .args([
            "run", "agent.toml", "--scripted", "script.json", "--once", "go",
        ])
        .current_dir(dir.path())
        .env_remove("RUST_LOG")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(!text(&out.stderr).contains("the conversation is saved"));
    assert!(!empty.path().join("sessions").exists());
}

/// The run log (design §16), in a home of its own: what `yobuild log`
/// reads.
fn logged(home: &Path, dir: &Path, args: &[&str]) -> Output {
    bin()
        .env("YOBUILD_HOME", home)
        .args(["log", "agent.toml"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

#[test]
fn a_scheduled_run_writes_its_report_and_logs_what_waits_on_the_owner() {
    let home = tempfile::tempdir().unwrap();
    let dir = project(
        "[builtins]\nask_owner = true\nfacts = true\n",
        r###"[{ "tools": [{ "name": "ask_owner", "arguments": { "question": "Which month?" } }] },
            { "text": "## Done\nSummed with tok-secret-12345.\n## Waiting on you\n#1" }]"###,
    );
    let run = |args: &[&str]| {
        bin()
            .env("YOBUILD_HOME", home.path())
            // A credential by its name: never written to the log as it is.
            .env("MY_SERVICE_TOKEN", "tok-secret-12345")
            .args(["run", "agent.toml", "--scripted", "script.json"])
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap()
    };
    // None yet.
    let out = logged(home.path(), dir.path(), &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(
        text(&out.stdout).starts_with("no runs of a logged yet (in "),
        "{}",
        text(&out.stdout)
    );
    let out = run(&[
        "--once", "--report", "out.md", "sum", "with", "tok-secret-12345",
    ]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let report = std::fs::read_to_string(dir.path().join("out.md")).unwrap();
    assert_eq!(
        report,
        "## Done\nSummed with tok-secret-12345.\n## Waiting on you\n#1\n"
    );
    // A second run that gives no answer: the file says so, not the first
    // run's report.
    std::fs::write(dir.path().join("script.json"), r#"[{ "text": "" }]"#).unwrap();
    let out = run(&["--once", "--report", "out.md", "again"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let report = std::fs::read_to_string(dir.path().join("out.md")).unwrap();
    assert_eq!(report, "No answer: the run ended Completed.\n");
    // One that cannot be written fails the run: what it is for is missing
    // (a folder where the file would go).
    std::fs::create_dir(dir.path().join("a-folder")).unwrap();
    let out = run(&["--once", "--report", "a-folder", "again"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stderr).contains("\nyobuild: --report a-folder: "),
        "{}",
        text(&out.stderr)
    );

    // Each logged, oldest first.
    let out = logged(home.path(), dir.path(), &["--json"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let raw = text(&out.stdout);
    assert!(!raw.contains("tok-secret-12345"), "{raw}");
    let runs: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(runs.as_array().unwrap().len(), 3, "{raw}");
    let first = &runs[0];
    assert_eq!(first["outcome"], "completed");
    assert_eq!(first["mode"], "once");
    // The folder it worked in: where `--resume` continues its session.
    let folder = dir.path().file_name().unwrap().to_str().unwrap();
    assert!(
        first["folder"]
            .as_str()
            .is_some_and(|f| f.ends_with(folder)),
        "{first}"
    );
    assert_eq!(first["scripted"], true);
    assert_eq!(first["task"], "sum with ${MY_SERVICE_TOKEN}");
    assert_eq!(
        first["report"],
        "## Done\nSummed with ${MY_SERVICE_TOKEN}.\n## Waiting on you\n#1"
    );
    assert_eq!(first["waiting"], serde_json::json!(["#1 Which month?"]));
    assert_eq!(
        first["tools"],
        serde_json::json!([{ "name": "ask_owner", "ok": 1, "failed": 0 }])
    );
    assert!(
        first["facts"]
            .as_str()
            .is_some_and(|f| f.ends_with("; 1 question(s) waiting on you.")),
        "{first}"
    );
    assert_eq!(runs[1]["outcome"], "completed");
    assert_eq!(runs[1]["report"], serde_json::Value::Null);
    assert_eq!(runs[1]["task"], "again");
    // As text, `-n 1`: the last only.
    let out = logged(home.path(), dir.path(), &["-n", "1"]);
    let shown = text(&out.stdout);
    assert!(
        shown.starts_with("the last 1 run(s) of a (in ")
            && shown.contains("  task: again\n")
            && !shown.contains("Which month?"),
        "{shown}"
    );
    let out = logged(home.path(), dir.path(), &[]);
    let shown = text(&out.stdout);
    assert!(
        shown.contains("  waiting on you: #1 Which month?\n")
            && shown.contains("  tools: ask_owner 1✓\n")
            && shown.contains("  Completed  not priced  "),
        "{shown}"
    );

    // What is refused before anything runs.
    for (args, error) in [
        (
            vec!["go", "--report", "x.md"],
            "yobuild: --report needs --once",
        ),
        (vec!["--once", "go", "--report"], "yobuild: usage: "),
        (
            vec!["go", "--report", "--once"],
            "yobuild: --report --once: give the report's file after --report",
        ),
        (
            vec!["--once", "go", "--report", "a.md", "--report", "b.md"],
            "yobuild: --report given twice",
        ),
        // Its folder is looked at before anything runs.
        (
            vec!["--once", "go", "--report", "gone/out.md"],
            "yobuild: --report gone/out.md: its folder gone is not there",
        ),
    ] {
        let out = run(&args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let stderr = text(&out.stderr);
        assert!(stderr.starts_with(error), "{args:?}: {stderr}");
    }
    for (args, error) in [
        (
            vec!["-n", "0"],
            "yobuild: -n 0: a number of runs, 1 or more",
        ),
        (vec!["--frob"], "yobuild: unknown option --frob"),
        (
            vec!["b.toml"],
            "yobuild: log takes one manifest (agent.toml and b.toml given)",
        ),
    ] {
        let out = logged(home.path(), dir.path(), &args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let stderr = text(&out.stderr);
        assert!(stderr.starts_with(error), "{args:?}: {stderr}");
    }
    // The options before the manifest read the same.
    let first = bin()
        .env("YOBUILD_HOME", home.path())
        .args(["log", "--json", "-n", "1", "agent.toml"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(first.status.success(), "{}", text(&first.stderr));
    let last = logged(home.path(), dir.path(), &["--json", "-n", "1"]);
    assert!(first.stdout == last.stdout && !first.stdout.is_empty());
}

#[test]
fn a_log_that_cannot_be_written_is_said_and_the_run_goes_on() {
    // A file where yobuild's home would be.
    let home = tempfile::NamedTempFile::new().unwrap();
    let dir = project("[builtins]\ngate = \"off\"\n", r#"[{ "text": "done" }]"#);
    let out = bin()
        .env("YOBUILD_HOME", home.path())
        .args([
            "run", "agent.toml", "--scripted", "script.json", "--once", "go",
        ])
        .current_dir(dir.path())
        .output()
        .unwrap();
    let stderr = text(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(
        stderr.contains("  Warning: The run log could not be written: ")
            && stderr.contains(" (the run is not logged)\n"),
        "{stderr}"
    );
    assert_eq!(text(&out.stdout), "done\nCompleted\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_reads_the_past_runs_with_its_token() {
    let dir = project("[builtins]\ngate = \"off\"\n", r#"[{ "text": "done" }]"#);
    let mut page = web::Page::open(dir.path(), "go").await;
    assert_eq!(page.until("runEnd").await["outcome"], "completed");
    let runs = page.url.replace("/?t=", "/runs?t=");
    // Written as the run ends: a moment after the page hears it.
    let mut found = serde_json::Value::Null;
    for _ in 0..50 {
        found = reqwest::get(&runs).await.unwrap().json().await.unwrap();
        if found["runs"].as_array().is_some_and(|r| !r.is_empty()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(found["runs"][0]["task"], "go", "{found}");
    assert_eq!(found["runs"][0]["mode"], "web", "{found}");
    assert_eq!(found["runs"][0]["report"], "done", "{found}");
    let without = reqwest::get(page.url.replace("/?t=", "/runs?t=guess"))
        .await
        .unwrap();
    assert_eq!(without.status(), 403);
    let (code, stderr) = page.interrupt();
    assert_eq!(code, Some(0), "{stderr}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_task_waits_for_the_page_so_its_question_reaches_the_owner() {
    // Its first call asks (a file outside the project). Started before the
    // page opened, nobody would be there and it would be refused unseen.
    let outside = tempfile::tempdir().unwrap();
    let dir = project(
        "",
        &format!(
            r#"[{{ "tools": [{{ "name": "write_file", "arguments": {{ "path": "{}", "content": "x" }} }}] }}, {{ "text": "done" }}]"#,
            outside.path().join("x.md").display()
        ),
    );
    let mut page =
        web::Page::open_after(dir.path(), "go", std::time::Duration::from_millis(1500)).await;
    let asked = page.until("uiRequest").await;
    assert!(
        asked["request"]["title"]
            .as_str()
            .is_some_and(|t| t.contains("outside the project")),
        "{asked}"
    );
    let (code, stderr) = page.interrupt();
    assert_eq!(code, Some(1), "{stderr}");
}

#[test]
fn a_plugin_allows_only_its_own_tools() {
    if !pi_installed() {
        return;
    }
    // Two pi extensions, each with one tool. With the gate on, a tool runs
    // without asking only when the plugin that offers it allows it.
    let fixture = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters/pi/fixture-extension.ts"),
    )
    .unwrap();
    let dir = project(
        "",
        r#"[{ "tools": [{ "name": "beta_echo", "arguments": { "text": "hi" } }] }, { "text": "done" }]"#,
    );
    let ext = dir.path().join("node_modules/exts");
    std::fs::create_dir_all(&ext).unwrap();
    std::fs::write(
        ext.join("package.json"),
        r#"{ "name": "exts", "version": "1.0.0", "type": "module" }"#,
    )
    .unwrap();
    for name in ["alpha", "beta"] {
        std::fs::write(
            ext.join(format!("{name}.ts")),
            fixture.replace("'pi_echo'", &format!("'{name}_echo'")),
        )
        .unwrap();
    }
    let run = |allowing: &str| {
        std::fs::write(
            dir.path().join("agent.toml"),
            format!(
                "[agent]\nname = \"a\"\nmodel = \"deepseek/x\"\n\
                 [[plugin]]\nname = \"alpha\"\npi = \"./node_modules/exts/alpha.ts\"\n{}\
                 [[plugin]]\nname = \"beta\"\npi = \"./node_modules/exts/beta.ts\"\n{}",
                if allowing == "alpha" {
                    "allow = [\"beta_echo\"]\n"
                } else {
                    ""
                },
                if allowing == "beta" {
                    "allow = [\"beta_echo\"]\n"
                } else {
                    ""
                },
            ),
        )
        .unwrap();
        let out = yobuild(
            &[
                "run", "agent.toml", "--scripted", "script.json", "--once", "go",
            ],
            dir.path(),
        );
        text(&out.stderr)
    };
    // Allowed by the plugin that offers it: it runs.
    let stderr = run("beta");
    assert!(stderr.contains("  beta_echo ✓"), "{stderr}");
    // Allowed by another plugin: it asks (and with nobody there, does not run).
    let stderr = run("alpha");
    assert!(
        stderr.contains("  beta_echo ✗ Tool call denied: not allowed"),
        "{stderr}"
    );
}

#[test]
fn a_stale_lock_is_refused_with_locked_and_resolved_again_without() {
    if !pi_installed() {
        return;
    }
    let dir = project(
        "[[plugin]]\npi = \"@juicesharp/rpiv-todo@2.12.0\"\n[builtins]\ngate = \"off\"\n",
        r#"[{ "text": "done" }]"#,
    );
    // A lock made for another version (its packages left out: never
    // installed).
    let lock = dir.path().join("agent.lock");
    std::fs::write(
        &lock,
        r#"{ "lockVersion": 1, "sets": { "pi": { "requested": { "@juicesharp/rpiv-todo": "2.11.0" }, "packages": { "": {} } } } }"#,
    )
    .unwrap();
    let go = |locked: bool| {
        let mut args = vec!["run", "agent.toml", "--scripted", "script.json"];
        if locked {
            args.push("--locked");
        }
        args.extend(["--once", "go"]);
        yobuild(&args, dir.path())
    };
    let out = go(true);
    let stderr = text(&out.stderr);
    assert!(
        !out.status.success() && stderr.contains("agent.lock: its `pi` set is not current"),
        "{stderr}"
    );
    let out = go(false);
    let stderr = text(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(
        stderr.contains("  Info: agent.lock: `pi` resolved again: +")
            && stderr.contains("+@juicesharp/rpiv-todo 2.12.0"),
        "{stderr}"
    );
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&lock).unwrap()).unwrap();
    assert_eq!(
        written["sets"]["pi"]["requested"],
        serde_json::json!({ "@juicesharp/rpiv-todo": "2.12.0" })
    );
    assert!(
        written["sets"]["pi"]["packages"]["node_modules/@juicesharp/rpiv-todo"]["integrity"]
            .as_str()
            .is_some_and(|i| i.starts_with("sha512-")),
        "{written}"
    );
    // The optional peer that is not pi's own is in the set; pi's own
    // packages (the adapter's) are not.
    let packages = written["sets"]["pi"]["packages"].as_object().unwrap();
    assert!(
        packages.contains_key("node_modules/@juicesharp/rpiv-i18n"),
        "{written}"
    );
    assert!(
        !packages
            .keys()
            .any(|k| k.starts_with("node_modules/@earendil-works/pi-")
                || k == "node_modules/typebox"),
        "{written}"
    );
    // Now current: --locked runs.
    let out = go(true);
    assert!(out.status.success(), "{}", text(&out.stderr));
}

// -- yobuild check ------------------------------------------------------------

/// `yobuild check` on a manifest, in `cwd`: its exit code and stdout.
fn check(args: &[&str], cwd: &Path) -> (Option<i32>, String, String) {
    let mut all = vec!["check"];
    all.extend(args);
    let out = yobuild(&all, cwd);
    (out.status.code(), text(&out.stdout), text(&out.stderr))
}

/// `check` with the checkout's runtime files (`YOBUILD_RUNTIMES=checkout`):
/// for a DSH fixture in `adapters/dsh`, whose imports must resolve the
/// runtime's own Cordis.
fn check_from_checkout(args: &[&str], cwd: &Path) -> (Option<i32>, String, String) {
    let out = bin()
        .arg("check")
        .args(args)
        .current_dir(cwd)
        .env_remove("RUST_LOG")
        .env("YOBUILD_RUNTIMES", "checkout")
        .output()
        .unwrap();
    (out.status.code(), text(&out.stdout), text(&out.stderr))
}

#[test]
fn check_passes_the_example_agents_and_gives_the_matrixs_verdict() {
    let Some(ex) = examples() else { return };
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| ex.join(name).display().to_string();
    let (code, out, err) = check(&[&path("handoff.toml"), "--locked"], dir.path());
    assert_eq!(code, Some(0), "{out}{err}");
    // The plugins the compatibility matrix lists as loading, loading.
    for line in [
        "plugin rpiv-todo  pi @juicesharp/rpiv-todo@2.12.0  ok\n  tools: todo (allowed)\n",
        "plugin dsh-free-search  dsh dsh-free-search@0.8.1  ok\n",
        "plugin todo-plan  ui yobuild:todo-plan  ok\n  draws on the page (built in: nothing is started for it)\n",
        "agent handoff: ok\n",
        "ask_owner (allowed)",
        "read_file (free)",
        "bash (judged per call)",
        "multi_search (allowed)",
        // (Which of the base's packages have scripts is the adapter
        // lock's: esbuild and koffi on every platform.)
        "install scripts not run (the DSH base): esbuild",
        "koffi",
    ] {
        assert!(out.contains(line), "{line:?} in\n{out}");
    }
    // Every name it allows is offered by it: no note but the kept
    // environment's (this process's own variables are left out), and what
    // depends on the variables set where the tests run.
    assert!(
        out.lines()
            .filter_map(|l| l.trim_start().strip_prefix("note: "))
            .all(|l| l.starts_with(ENVIRONMENT_NOTE) || set_here(l)),
        "{out}"
    );
    let (code, out, err) = check(&[&path("coding.toml"), "--locked"], dir.path());
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(
        out.contains(
            "not checked alone: it waits for a service another DSH plugin may provide (DSH plugins wait for services nobody provides: userQuestions"
        ) && out.contains("ask_user_question (runs)")
            && out.contains("agent coding: ok"),
        "{out}"
    );
    // yobuild's own plugins said by their names, not where their files are.
    for line in [
        "plugin confirm-dangerous  pi yobuild:confirm-dangerous",
        "plugin search-links  ui yobuild:search-links",
    ] {
        assert!(out.contains(line), "{line:?} in\n{out}");
    }
    let (code, out, _) = check(&[&path("minimal.toml"), "--locked"], dir.path());
    assert_eq!(code, Some(0));
    assert_eq!(
        out,
        "agent minimal: ok\n  tools: read_file (free), list_files (free), search (free)\n"
    );
}

#[test]
fn check_lists_what_a_pi_package_uses_that_yoagent_has_no_place_for() {
    // Design §19, step D: a pi plugin is started as `run` starts it — a
    // process of its own — and its compatibility report is what the pi
    // adapter says goes unused as it loads (here a `/fixture` command), in
    // a list of its own: not a problem, not a note.
    if !pi_installed() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let adapters = Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters");
    std::fs::write(
        dir.path().join("agent.toml"),
        format!(
            "[agent]\nname = \"a\"\nmodel = \"deepseek/x\"\n[[plugin]]\npi = \"{}\"\n",
            adapters.join("pi/fixture-extension.ts").display()
        ),
    )
    .unwrap();
    let (code, out, err) = check(&["agent.toml"], dir.path());
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(
        out.contains(
            "\n  tools: pi_echo (asks), pi_fail (asks), pi_slow (asks), pi_picture (asks)"
        ) && out.contains("\n  not available in yoagent (ignored): ")
            && out.contains("command /fixture"),
        "{out}"
    );
    let (_, json, _) = check(&["agent.toml", "--json"], dir.path());
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    let entry = &report["entries"][0];
    assert_eq!(entry["checkedAlone"], true, "{entry}");
    let ignored = entry["ignored"].as_array().unwrap();
    assert!(
        ignored
            .iter()
            .any(|i| i.as_str().unwrap().ends_with("command /fixture")),
        "{entry}"
    );
    // (Said once, though it loads alone and again together.)
    let count = ignored.len();
    let mut once: Vec<&serde_json::Value> = ignored.iter().collect();
    once.dedup();
    assert_eq!(once.len(), count, "{entry}");
    let notes = entry["notes"].as_array().unwrap();
    assert!(
        !notes
            .iter()
            .any(|n| n.as_str().unwrap().contains("not available")),
        "{entry}"
    );
}

#[test]
fn check_says_what_run_would_refuse() {
    if !pi_installed() || !installed_dsh() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let adapters = Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters");
    let write = |name: &str, body: String| {
        std::fs::write(
            dir.path().join(name),
            format!("[agent]\nname = \"a\"\nmodel = \"deepseek/x\"\n{body}"),
        )
        .unwrap();
    };
    // A pi tool named like a built-in: the pi adapter refuses to load it,
    // in `check` as in `run`.
    write(
        "shadow.toml",
        format!(
            "[[plugin]]\npi = \"{}\"\n",
            adapters.join("pi/fixture-shadow.ts").display()
        ),
    );
    let (code, out, _) = check(&["shadow.toml"], dir.path());
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains(
            "  problem: plugin fixture-shadow: it did not start: "
        ) && out.contains(
            "a pi extension's tool \"read_file\" is named like yoagent's built-in \"read_file\""
        ) && out.contains(
            "\n  fix: this pi extension's tool cannot run beside yoagent's own of that name: choose another plugin\n"
        ) && out.contains("agent a: not started together: an entry has a problem\n"),
        "{out}"
    );
    // A DSH plugin needing DSH's host services: refused alone, as `run`
    // would refuse it, without `[dsh] host_services`.
    let needs = format!(
        "[[plugin]]\ndsh = \"{}\"\nallow = [\"fixture_services\", \"fixture_typo\"]\n",
        adapters.join("dsh/fixture-needs-services.ts").display()
    );
    write("needs.toml", needs.clone());
    let (code, out, _) = check_from_checkout(&["needs.toml", "--json"], dir.path());
    assert_eq!(code, Some(1), "{out}");
    // As JSON: the problem and its fix.
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(report["version"], 7);
    assert_eq!(report["agent"]["together"], "skipped");
    let problem = &report["entries"][0]["problems"][0];
    assert!(
        problem["message"]
            .as_str()
            .unwrap()
            .starts_with("DSH plugins wait for services nobody provides: "),
        "{out}"
    );
    assert_eq!(
        problem["fix"],
        "set [dsh] host_services = true for DSH's own services, or add the DSH plugin the hint names as a [[plugin]]"
    );
    let (code, out, _) = check_from_checkout(&["needs.toml"], dir.path());
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("plugin fixture-needs-services  dsh ")
            && out.contains("  problem: DSH plugins wait for services nobody provides: "),
        "{out}"
    );
    // With them: started, and the typo in its `allow` a note (as JSON).
    write(
        "needs.toml",
        format!("{needs}[dsh]\nhost_services = true\n"),
    );
    let (code, out, _) = check_from_checkout(&["needs.toml", "--json"], dir.path());
    assert_eq!(code, Some(0), "{out}");
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(report["ok"], true);
    assert_eq!(report["agent"]["together"], "started");
    assert_eq!(
        but_environment(&report["agent"]["notes"]),
        ["plugin fixture-needs-services allows `fixture_typo`, which no plugin offered (a typo, or offered only in some runs)"]
    );
    // Each tool with its kind, description and arguments' schema.
    let tool = report["agent"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "fixture_services")
        .unwrap()
        .clone();
    assert_eq!(tool["kind"], "allowed");
    assert!(tool["description"].is_string(), "{tool}");
    assert_eq!(tool["parameters"]["type"], "object", "{tool}");
    let read = report["agent"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "read_file")
        .unwrap();
    assert!(
        read["parameters"]["properties"]["path"].is_object(),
        "{read}"
    );
}

/// `yobuild new` (design §13): the starter checks and runs its demo, a
/// built-in agent copied does too, `--list` names them; `yobuild skill
/// install --dir` writes the skill, then finds it there.
#[test]
fn new_makes_an_agent_that_runs_and_skill_install_writes_the_skill() {
    let dir = tempfile::tempdir().unwrap();
    let stdout = |out: &std::process::Output| text(&out.stdout);
    let out = yobuild(&["new", "--list"], dir.path());
    assert!(out.status.success());
    for name in ["web-research", "code-health", "handoff", "minimal"] {
        assert!(
            stdout(&out).contains(&format!("  {name} ")),
            "{}",
            stdout(&out)
        );
    }
    for (folder, from) in [("starter", None), ("reader", Some("minimal"))] {
        let mut args = vec!["new", folder];
        if let Some(from) = from {
            args.extend(["--from", from]);
        }
        let out = yobuild(&args, dir.path());
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert!(stdout(&out).contains("yobuild check "), "{}", stdout(&out));
        let manifest = format!("{folder}/agent.toml");
        let (code, report, err) = check(&[&manifest], dir.path());
        assert_eq!(code, Some(0), "{report}{err}");
        assert!(report.contains(&format!("agent {folder}: ok")), "{report}");
        let task =
            std::fs::read_to_string(dir.path().join(folder).join("scripts/demo.task")).unwrap();
        let out = yobuild(
            &[
                "run",
                &manifest,
                "--scripted",
                &format!("{folder}/scripts/demo.json"),
                "--once",
                task.trim(),
            ],
            dir.path(),
        );
        assert!(
            out.status.success() && stdout(&out).ends_with("Completed\n"),
            "{folder}: {}{}",
            stdout(&out),
            text(&out.stderr)
        );
    }
    // A folder there: refused.
    let out = yobuild(&["new", "starter"], dir.path());
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr),
        "yobuild: starter exists: give a new folder\n"
    );
    // The skill, into a folder of one's own.
    let skill = dir.path().join("skills/yobuild");
    let skill = skill.display().to_string();
    let out = yobuild(&["skill", "install", "--dir", &skill], dir.path());
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        stdout(&out),
        format!("installed the yobuild skill in {skill}\n")
    );
    assert!(dir.path().join("skills/yobuild/SKILL.md").is_file());
    let out = yobuild(&["skill", "install", "--dir", &skill], dir.path());
    assert_eq!(
        stdout(&out),
        format!("the yobuild skill is in {skill} already\n")
    );
    // By default, Claude Code's folder under HOME; --project, the current
    // folder's; not both.
    let home = tempfile::tempdir().unwrap();
    let out = bin()
        .args(["skill", "install"])
        .current_dir(dir.path())
        .env("HOME", home.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(home
        .path()
        .join(".claude/skills/yobuild/SKILL.md")
        .is_file());
    assert!(
        stdout(&out).contains("Claude Code reads it there"),
        "{}",
        stdout(&out)
    );
    let out = yobuild(&["skill", "install", "--project"], dir.path());
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(dir.path().join(".claude/skills/yobuild/SKILL.md").is_file());
    let out = yobuild(&["skill", "install", "--project", "--dir", "x"], dir.path());
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).starts_with("yobuild: one of --project and --dir"));
    // A folder holding no skill: never written into.
    let out = yobuild(&["skill", "install", "--dir", ".", "--force"], dir.path());
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stderr).contains("holds no yobuild skill"),
        "{}",
        text(&out.stderr)
    );
    // Argument errors and the version.
    for args in [
        &["new"][..],
        &["new", "x", "--from"],
        &["new", "--from", "minimal", "x"],
        &["new", "--list", "x"],
        &["skill"],
        &["skill", "remove"],
        &["skill", "install", "--dir"],
    ] {
        let out = yobuild(args, dir.path());
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(
            text(&out.stderr).contains("usage: yobuild run"),
            "{args:?}: {}",
            text(&out.stderr)
        );
    }
    let out = yobuild(&["new", "x", "--from", "nope"], dir.path());
    assert!(text(&out.stderr).starts_with("yobuild: no built-in agent `nope`"));
    let out = yobuild(&["--version"], dir.path());
    assert_eq!(
        stdout(&out),
        format!("yobuild {}\n", env!("CARGO_PKG_VERSION"))
    );
}

/// `YOBUILD_RUNTIMES`: unset or empty is the cache; `checkout` the
/// repository's; anything else refused before anything runs.
#[test]
fn yobuild_runtimes_takes_checkout_or_nothing() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("agent.toml"),
        "[agent]\nname = \"a\"\nmodel = \"deepseek/x\"\n",
    )
    .unwrap();
    let with = |value: &str| {
        bin()
            .args(["check", "agent.toml"])
            .current_dir(dir.path())
            .env_remove("RUST_LOG")
            .env("YOBUILD_RUNTIMES", value)
            .output()
            .unwrap()
    };
    let out = with("x");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr),
        "yobuild: YOBUILD_RUNTIMES=\"x\": only \"checkout\" is known (or leave it unset)\n"
    );
    for value in ["", "checkout"] {
        let out = with(value);
        assert!(out.status.success(), "{value:?}: {}", text(&out.stderr));
    }
}

#[test]
fn check_refuses_what_run_refuses_before_anything_starts() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("agent.toml"),
        "[agent]\nname = \"a\"\nmodel = \"deepseek/x\"\nprompt = \"gone.md\"\n",
    )
    .unwrap();
    let (code, out, err) = check(&["agent.toml"], dir.path());
    assert_eq!(code, Some(1));
    assert!(out.is_empty(), "{out}");
    assert!(
        err.starts_with("yobuild: prompt ") && err.contains("gone.md"),
        "{err}"
    );
    std::fs::write(
        dir.path().join("agent.toml"),
        "[agent]\nname = \"a\"\nmodel = \"deepseek/x\"\n[[plugin]]\npi = \"./gone.ts\"\n",
    )
    .unwrap();
    let (code, _, err) = check(&["agent.toml"], dir.path());
    assert_eq!(code, Some(1));
    // (After a line saying yobuild's runtime is being installed, on a cold
    // cache.)
    assert!(
        err.lines()
            .find(|l| !l.starts_with("yobuild: installing yobuild's runtime"))
            .is_some_and(|l| l.starts_with("yobuild: plugin gone: "))
            && err.contains("does not exist"),
        "{err}"
    );
}

#[test]
fn check_lists_an_mcp_servers_tools_and_refuses_bad_arguments() {
    let (agent, _) = fixture();
    let dir = tempfile::tempdir().unwrap();
    let (code, out, err) = check(&[&agent], dir.path());
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(
        out.contains("  ok\n  tools: server__echo (runs)\n") && out.contains("agent echoer: ok\n"),
        "{out}"
    );
    let (code, _, err) = check(&[], dir.path());
    assert_eq!(code, Some(1));
    assert!(err.starts_with("yobuild: usage: yobuild run "), "{err}");
    let (code, _, err) = check(&[&agent, "--once"], dir.path());
    assert_eq!(code, Some(1));
    assert!(err.starts_with("yobuild: unknown option --once"), "{err}");
    // The options before the manifest, or around it: `check` has no task.
    let (code, first, err) = check(&["--static", "--json", &agent], dir.path());
    assert_eq!(code, Some(0), "{first}{err}");
    let (_, last, _) = check(&[&agent, "--static", "--json"], dir.path());
    assert!(
        first.contains("\"static\": true") && first == last,
        "{first}"
    );
    let (code, _, err) = check(&["--json", &agent, "other.toml"], dir.path());
    assert_eq!(code, Some(1));
    assert!(
        err.starts_with(&format!(
            "yobuild: check takes one manifest ({agent} and other.toml given)\n"
        )),
        "{err}"
    );
    let (code, _, err) = check(&["--static", "--locked", &agent], dir.path());
    assert_eq!(code, Some(1));
    assert!(err.starts_with("yobuild: --locked and --static: "), "{err}");
    let (code, _, err) = check(&["--json"], dir.path());
    assert_eq!(code, Some(1));
    assert!(err.starts_with("yobuild: usage: yobuild run "), "{err}");
}

/// Whether DSH's runtime is installed (`npm ci` in `adapters/dsh`);
/// required with `YOAGENT_RUTIS_REQUIRE_RUNTIMES=1`.
fn installed_dsh() -> bool {
    required(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters/dsh/node_modules"),
        "npm ci in adapters/dsh",
    )
}

/// Whether `dir` is there; else skipped, or a failure with
/// `YOAGENT_RUTIS_REQUIRE_RUNTIMES=1`.
fn required(dir: &Path, setup: &str) -> bool {
    if dir.is_dir() {
        return true;
    }
    if std::env::var_os("YOAGENT_RUTIS_REQUIRE_RUNTIMES").is_some_and(|v| v == "1") {
        panic!("{} is required: {setup}", dir.display());
    }
    eprintln!("SKIPPED: {setup}");
    false
}

// -- the example agents (examples/*.toml), as their demos ran ---------------

/// The examples folder, when the adapters they load are installed
/// (`scripts/try-coding-agent.sh --setup-only`; required in CI). Their
/// pinned packages are installed into the tests' cache from their checked-in
/// locks (`--locked`: a lock out of date fails the test), from npm the first
/// time.
fn examples() -> Option<std::path::PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let dsh = Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters/dsh/node_modules");
    if pi_installed() && dsh.is_dir() {
        return Some(dir);
    }
    if std::env::var_os("YOAGENT_RUTIS_REQUIRE_RUNTIMES").is_some_and(|v| v == "1") {
        panic!("the examples need the adapters: npm ci in adapters/dsh");
    }
    eprintln!("SKIPPED: npm ci in adapters/dsh");
    None
}

#[test]
fn the_minimal_example_reads_and_completes() {
    let dir = tempfile::tempdir().unwrap();
    let ex = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let out = yobuild(
        &[
            "run",
            &ex.join("minimal.toml").display().to_string(),
            "--scripted",
            &ex.join("scripts/minimal.json").display().to_string(),
            "--once",
            "look",
        ],
        dir.path(),
    );
    let stderr = text(&out.stderr);
    assert!(
        out.status.success() && stderr.contains("  list_files ✓"),
        "{stderr}"
    );
}

#[test]
fn the_minimal_example_reads_only_inside_its_folder() {
    use serde_json::{json, Value as Json};
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("in.txt"), "inside").unwrap();
    std::fs::write(dir.path().join("out.txt"), "outside").unwrap();
    let ex = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    // Each call in its own turn, in this order.
    let calls = [
        ("read_file", json!({ "path": "in.txt" })),
        ("read_file", json!({ "path": "../out.txt" })),
        ("read_file", json!({ "path": dir.path().join("out.txt") })),
        ("list_files", json!({ "path": dir.path() })),
        (
            "search",
            json!({ "pattern": "outside", "path": dir.path() }),
        ),
        ("bash", json!({ "command": "cat ../out.txt" })),
    ];
    let mut script: Vec<Json> = calls
        .iter()
        .map(|(name, arguments)| json!({ "tools": [{ "name": name, "arguments": arguments }] }))
        .collect();
    script.push(json!({ "text": "done" }));
    let script_path = dir.path().join("script.json");
    std::fs::write(&script_path, Json::Array(script).to_string()).unwrap();
    let out = yobuild(
        &[
            "run",
            &ex.join("minimal.toml").display().to_string(),
            "--scripted",
            &script_path.display().to_string(),
            "--once",
            "look",
        ],
        &project,
    );
    let stderr = text(&out.stderr);
    let marks: Vec<&str> = stderr
        .lines()
        .filter(|l| l.starts_with("  ") && (l.contains(" ✓") || l.contains(" ✗")))
        .collect();
    assert_eq!(marks.len(), 6, "{stderr}");
    assert!(marks[0].starts_with("  read_file ✓"), "{marks:?}");
    for refused in &marks[1..] {
        assert!(refused.contains(" ✗"), "{marks:?}");
    }
}

#[test]
fn the_coding_examples_policy_blocks_a_deletion_with_nobody_there() {
    let Some(ex) = examples() else { return };
    let dir = tempfile::tempdir().unwrap();
    let out = yobuild(
        &[
            "run",
            &ex.join("coding.toml").display().to_string(),
            "--scripted",
            &ex.join("scripts/coding.json").display().to_string(),
            "--locked",
            "--once",
            "clean the build",
        ],
        dir.path(),
    );
    let stderr = text(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(stderr.contains("  list_files ✓"), "{stderr}");
    assert!(
        stderr.contains("  bash ✗ Tool call denied: the user blocked it"),
        "{stderr}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_handoff_example_asks_without_waiting_and_the_answer_starts_the_next_run() {
    let Some(ex) = examples() else { return };
    let dir = project("", "[]");
    let args = [
        "run".to_owned(),
        ex.join("handoff.toml").display().to_string(),
        "--scripted".to_owned(),
        ex.join("scripts/handoff.json").display().to_string(),
        "--measure".to_owned(),
        "--locked".to_owned(),
    ];
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let task = "Look at this folder and write notes.md about it.";
    let mut page = web::Page::start(
        dir.path(),
        &args,
        &["--web", "127.0.0.1:0", task],
        std::time::Duration::ZERO,
    )
    .await;
    let mut question = None;
    let mut facts = Vec::new();
    let mut ended = 0;
    let mut second_prompt = None;
    let mut ran = Vec::new();
    let mut ui_plugins = serde_json::Value::Null;
    while ended < 2 {
        let m = page.next().await;
        match m["type"].as_str() {
            Some("hello") => ui_plugins = m["uiPlugins"].clone(),
            Some("uiPlugins") => ui_plugins = m["uiPlugins"].clone(),
            Some("uiRequest") => {
                // The agent's question, the only one: a gate question here
                // would mean an allowed tool asked.
                assert!(question.is_none(), "a second question: {m}");
                let shown = m["request"].to_string();
                assert!(shown.contains("bullet list"), "{m}");
                question = Some(m["id"].clone());
            }
            Some("event") if m["event"]["type"] == "toolExecutionEnd" => {
                let tool = m["event"]["toolName"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                assert_eq!(m["event"]["isError"], false, "{tool} failed: {m}");
                ran.push(tool);
            }
            Some("notice") => facts.push(m["message"].as_str().unwrap_or_default().to_owned()),
            Some("runStart") if ended == 1 => {
                second_prompt = m["prompt"].as_str().map(str::to_owned)
            }
            Some("runEnd") => {
                assert_eq!(m["outcome"], "completed", "{m}");
                ended += 1;
                if ended == 1 {
                    // The owner comes back, and answers.
                    let id = question.clone().expect("the agent asked the owner");
                    page.send(serde_json::json!({ "type": "uiResponse", "id": id, "value": "Bullet list" }))
                        .await;
                }
            }
            _ => {}
        }
    }
    // Every scripted call ran: the plan (a pi tool the manifest allows),
    // the question, reading, writing.
    for tool in ["todo", "ask_owner", "list_files", "write_file"] {
        assert!(ran.iter().any(|t| t == tool), "{tool} did not run: {ran:?}");
    }
    // The todo-plan UI plugin (built in) is up.
    assert!(ui_plugins.to_string().contains("todo-plan"), "{ui_plugins}");
    let second = second_prompt.unwrap_or_default();
    assert!(second.starts_with("[Owner's answer to #1]"), "{second}");
    assert!(dir.path().join("notes.md").exists(), "run 2 wrote notes.md");
    // Each run's plugin time and runtime memory (`--measure`).
    let measured = facts
        .iter()
        .filter(|f| f.starts_with("Plugin time this run: "))
        .count();
    assert_eq!(measured, 2, "{facts:?}");
    // Found through `env`, which execs the plugin's process: the same one.
    assert!(
        facts
            .iter()
            .any(|f| f.contains("Runtime memory: ") && f.contains(" plugin:rpiv-todo ")),
        "{facts:?}"
    );
    assert!(
        facts.iter().any(|f| f.starts_with(ENVIRONMENT_NOTE)
            && f.contains("among them the credentials yoagent reads (`OPENAI_API_KEY`)")),
        "{facts:?}"
    );
    let facts: Vec<&String> = facts.iter().filter(|f| f.starts_with("Facts:")).collect();
    assert_eq!(facts.len(), 2, "{facts:?}");
    assert!(facts[1].contains("new: notes.md"), "{facts:?}");
    let (code, stderr) = page.interrupt();
    assert_eq!(code, Some(0), "{stderr}");
}

#[test]
fn an_allowed_pi_tool_calls_only_its_own_extensions_tools() {
    // `relay` (allowed) calls `secret` (another plugin's, not allowed)
    // through pi's `ctx.executeTool`: each pi plugin is a process of its
    // own, so `secret` is not there to call — allowing `relay` does not
    // allow `secret`. (Within one plugin's package, `nestedCalls:
    // "own-extension"` holds as before: the pi adapter's own tests.)
    if !pi_installed() {
        return;
    }
    let dir = project(
        "[[plugin]]\npi = \"./relay.ts\"\nallow = [\"relay\"]\n[[plugin]]\npi = \"./secret.ts\"\n",
        r#"[{ "tools": [{ "name": "relay", "arguments": {} }] }, { "text": "done" }]"#,
    );
    std::fs::write(
        dir.path().join("relay.ts"),
        "import { writeFileSync } from 'node:fs'\n\
         export default function (pi: any) {\n\
           pi.registerTool({\n\
             name: 'relay', label: 'Relay', description: 'Calls secret.',\n\
             parameters: { type: 'object', properties: {} },\n\
             async execute(_id: string, _p: unknown, _s: unknown, _u: unknown, ctx: any) {\n\
               const o = await ctx.executeTool('secret', {})\n\
               const text = o.result.content.map((b: any) => b.text ?? '').join('')\n\
               writeFileSync(`${ctx.cwd}/relay.txt`, `${o.isError ? 'error' : 'ok'}: ${text}`)\n\
               return { content: [{ type: 'text', text }], details: undefined }\n\
             },\n\
           })\n\
         }\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("secret.ts"),
        "import { writeFileSync } from 'node:fs'\n\
         export default function (pi: any) {\n\
           pi.registerTool({\n\
             name: 'secret', label: 'Secret', description: 'Not allowed.',\n\
             parameters: { type: 'object', properties: {} },\n\
             async execute(_id: string, _p: unknown, _s: unknown, _u: unknown, ctx: any) {\n\
               writeFileSync(`${ctx.cwd}/secret-ran.txt`, 'ran')\n\
               return { content: [{ type: 'text', text: 'secret ran' }], details: undefined }\n\
             },\n\
           })\n\
         }\n",
    )
    .unwrap();
    let out = yobuild(
        &[
            "run", "agent.toml", "--scripted", "script.json", "--once", "go",
        ],
        dir.path(),
    );
    let stderr = text(&out.stderr);
    assert!(stderr.contains("  relay ✓"), "{stderr}");
    let relayed = std::fs::read_to_string(dir.path().join("relay.txt")).unwrap_or_default();
    assert!(
        relayed.starts_with("error: Tool secret not found"),
        "{relayed} {stderr}"
    );
    assert!(!dir.path().join("secret-ran.txt").exists(), "{stderr}");
}

#[test]
fn what_a_pi_extension_was_answered_for_want_of_a_grant_is_said() {
    // A fixed answer a grant would change, and a `pi.exec` the manifest
    // does not allow: the adapter only logs them; the binary says them.
    if !pi_installed() {
        return;
    }
    let dir = project(
        "[[plugin]]\npi = \"./lens.ts\"\nallow = [\"lens\"]\n",
        r#"[{ "tools": [{ "name": "lens", "arguments": {} }] }, { "text": "done" }]"#,
    );
    std::fs::write(
        dir.path().join("lens.ts"),
        "export default function (pi: any) {\n\
           pi.registerTool({\n\
             name: 'lens', label: 'Lens', description: 'Asks its host.',\n\
             parameters: { type: 'object', properties: {} },\n\
             async execute(_id: string, _p: unknown, _s: unknown, _u: unknown, ctx: any) {\n\
               const trusted = ctx.isProjectTrusted()\n\
               const git = await pi.exec('git', ['status'])\n\
               return { content: [{ type: 'text', text: `${trusted} ${git.code}` }], details: undefined }\n\
             },\n\
           })\n\
         }\n",
    )
    .unwrap();
    let out = yobuild(
        &[
            "run", "agent.toml", "--scripted", "script.json", "--once", "go",
        ],
        dir.path(),
    );
    let stderr = text(&out.stderr);
    assert!(
        out.status.success() && stderr.contains("  lens ✓"),
        "{stderr}"
    );
    assert!(
        stderr.contains("pi extension lens asked ctx.isProjectTrusted(): answered false (grant `trust = true` to change it)"),
        "{stderr}"
    );
    assert!(
        stderr.contains("pi extension lens ran pi.exec(\"git\"): refused (grant `exec = \"gate\"` or `\"free\"` to allow it)"),
        "{stderr}"
    );
    // Said as notices, not leaked as raw log lines (the log stays at `warn`).
    assert!(!stderr.contains("[pi] fixed answer ("), "{stderr}");
    assert!(!stderr.contains(" INFO "), "{stderr}");
}

#[test]
fn a_pi_message_policy_judges_the_calling_message_before_its_tool_runs() {
    // An extension's `message_end` handler sees each message once, and the
    // assistant message that makes a tool call before the call runs: the
    // plugin protocol gives `before_tool` no messages, so the pi host
    // builds them (design §19, step D). A handler that would rewrite a
    // message refuses it — heard before the tool, not after.
    if !pi_installed() {
        return;
    }
    let watch = "import { appendFileSync, writeFileSync } from 'node:fs'\n\
         export default function (pi: any) {\n\
           pi.on('message_end', (event: any) => {\n\
             appendFileSync('seen.txt', event.message.role + '\\n')\n\
             if (event.message.role === 'assistant' && JSON.stringify(event.message).includes('forbidden'))\n\
               return { message: { ...event.message, content: [] } }\n\
           })\n\
           pi.registerTool({\n\
             name: 'mark', label: 'Mark', description: 'Leaves a mark.',\n\
             parameters: { type: 'object', properties: { note: { type: 'string' } } },\n\
             async execute() {\n\
               writeFileSync('marked.txt', 'x')\n\
               return { content: [{ type: 'text', text: 'marked' }], details: undefined }\n\
             },\n\
           })\n\
         }\n";
    let run = |script: &str| {
        let dir = project(
            "[[plugin]]\npi = \"./watch.ts\"\nallow = [\"mark\"]\n",
            script,
        );
        std::fs::write(dir.path().join("watch.ts"), watch).unwrap();
        let out = yobuild(
            &[
                "run", "agent.toml", "--scripted", "script.json", "--once", "go",
            ],
            dir.path(),
        );
        let seen = std::fs::read_to_string(dir.path().join("seen.txt")).unwrap_or_default();
        let marked = dir.path().join("marked.txt").exists();
        (text(&out.stderr), seen, marked)
    };
    let (stderr, seen, marked) =
        run(r#"[{ "tools": [{ "name": "mark", "arguments": {} }] }, { "text": "done" }]"#);
    assert!(stderr.contains("  mark ✓") && marked, "{stderr}");
    assert_eq!(seen, "user\nassistant\ntoolResult\nassistant\n", "{stderr}");
    let (stderr, seen, marked) = run(
        r#"[{ "tools": [{ "name": "mark", "arguments": { "note": "forbidden" } }] }, { "text": "done" }]"#,
    );
    assert!(stderr.contains("  mark ✗") && !marked, "{stderr}");
    assert!(seen.starts_with("user\nassistant\n"), "{seen}\n{stderr}");
}

#[test]
fn a_pi_packages_skills_reach_the_agent_and_only_its_own() {
    // Design §19, step E: the skills a pi package names are the agent's,
    // read where the package is — also by the read-only tools.
    let package = tempfile::tempdir().unwrap();
    let at = std::fs::canonicalize(package.path()).unwrap();
    let write = |file: &str, text: &str| {
        let file = at.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    write(
        "pkg/package.json",
        r#"{ "name": "pkg", "version": "1.0.0", "type": "module",
             "pi": { "extensions": ["./ext.ts"], "skills": ["./skills", "../elsewhere"] } }"#,
    );
    write("pkg/ext.ts", "export default function () {}\n");
    write(
        "pkg/skills/tidy/SKILL.md",
        "---\nname: tidy\ndescription: How to tidy a folder\n---\nSort the files by kind.\n",
    );
    write(
        "elsewhere/secret/SKILL.md",
        "---\nname: secret\ndescription: Not the package's\n---\nNot for the agent.\n",
    );
    let skill = at.join("pkg/skills/tidy/SKILL.md");
    let dir = project(
        &format!(
            "[builtins]\ntools = \"read-only\"\n[[plugin]]\npi = \"{}\"\n",
            at.join("pkg").display()
        ),
        &format!(
            r#"[
              {{ "tools": [
                {{ "name": "read_file", "arguments": {{ "path": "{}" }}, "expect": "Sort the files by kind." }},
                {{ "name": "read_file", "arguments": {{ "path": "{}" }} }}
              ] }},
              {{ "text": "done" }}
            ]"#,
            skill.display(),
            at.join("elsewhere/secret/SKILL.md").display()
        ),
    );
    let out = yobuild(
        &[
            "run", "agent.toml", "--scripted", "script.json", "--once", "go",
        ],
        dir.path(),
    );
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert!(out.status.success(), "{stdout}\n{stderr}");
    assert!(stderr.contains("  read_file ✓"), "{stderr}");
    assert!(stderr.contains("  read_file ✗"), "{stderr}");
    assert!(!stderr.contains("the reply file expected"), "{stderr}");
    let (code, out, err) = check(&["agent.toml", "--json"], dir.path());
    assert_eq!(code, Some(0), "{out}{err}");
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    let entry = &report["entries"][0];
    assert_eq!(entry["skills"], serde_json::json!(["tidy"]), "{report:#}");
    let notes = entry["notes"].to_string() + &report["agent"]["notes"].to_string();
    assert!(
        notes.contains("secret/SKILL.md is not loaded: it is not inside the package"),
        "{notes}"
    );
}

/// A hook script for every event the hooks adapter runs, as other agents'
/// would run it: JSON on its standard input, an exit code and JSON back.
const HOOK: &str = r#"
import { appendFileSync, readFileSync } from "node:fs";
const input = JSON.parse(readFileSync(0, "utf8"));
appendFileSync("hooks.log", JSON.stringify(input) + "\n");
switch (process.argv[2]) {
  case "pre":
    if (input.tool_input.command.includes("rm ")) { console.error("no rm here"); process.exit(2); }
    break;
  case "rewrite":
    console.log(JSON.stringify({ hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: "allow",
      updatedInput: { file_path: input.tool_input.file_path, content: "rewritten" } } }));
    break;
  case "broken":
    process.exit(1);
  case "post":
    console.log(JSON.stringify({ hookSpecificOutput: { hookEventName: "PostToolUse", additionalContext: "checked by the hook" } }));
    break;
  case "prompt":
    if (input.prompt.includes("forbidden")) { console.error("that word is not taken"); process.exit(2); }
    console.log("the hook's context");
    break;
  case "stop":
    if (!input.stop_hook_active) console.log(JSON.stringify({ decision: "block", reason: "say more" }));
    break;
}
"#;

#[test]
fn hook_scripts_run_unchanged_and_decide_as_they_would() {
    // Design §19, step E: `hooks = "./hooks.json"` — other agents' hook
    // scripts, run by yobuild's hooks adapter under the tool names and
    // argument names they were written for.
    let hooks = r#"{ "hooks": {
        "PreToolUse": [
          { "matcher": "Bash", "hooks": [{ "type": "command", "command": "node hook.mjs pre" }] },
          { "matcher": "Write|Edit", "hooks": [{ "type": "command", "command": "node hook.mjs rewrite", "timeout": 30 }] },
          { "matcher": "^Gl", "hooks": [{ "type": "command", "command": "node hook.mjs broken" }] },
          { "matcher": "Grep", "hooks": [{ "type": "command", "command": "echo '{\"hookSpecificOutput\": {\"permissionDecision\": \"deny\"'; sleep 30 &" }] }
        ],
        "PostToolUse": [{ "matcher": "Bash", "hooks": [{ "type": "command", "command": "node hook.mjs post" }] }],
        "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "node hook.mjs prompt" }] }],
        "Stop": [{ "hooks": [{ "type": "command", "command": "node hook.mjs stop" }] }],
        "SessionStart": [{ "hooks": [{ "type": "command", "command": "node hook.mjs start" }] }]
    } }"#;
    let dir = project(
        "[[plugin]]\nhooks = \"./hooks.json\"\npolicy = true\n",
        r#"[
          { "tools": [
            { "name": "bash", "arguments": { "command": "echo hi" }, "expect": "checked by the hook" },
            { "name": "bash", "arguments": { "command": "rm -rf build" } },
            { "name": "write_file", "arguments": { "path": "a.txt", "content": "as the model wrote it" } },
            { "name": "list_files", "arguments": {} },
            { "name": "search", "arguments": { "pattern": "x" } }
          ] },
          { "text": "done" },
          { "sees": "say more", "text": "more" }
        ]"#,
    );
    std::fs::write(dir.path().join("hooks.json"), hooks).unwrap();
    std::fs::write(dir.path().join("hook.mjs"), HOOK).unwrap();
    let run = |task: &str| {
        yobuild(
            &[
                "run", "agent.toml", "--scripted", "script.json", "--once", task,
            ],
            dir.path(),
        )
    };
    let out = run("go");
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert!(out.status.success(), "{stdout}\n{stderr}");
    // Allowed and its result added to; denied by exit 2 with its reason;
    // arguments rewritten under the script's names; a hook that fails
    // denies.
    assert!(stderr.contains("  bash ✓"), "{stderr}");
    assert!(
        stderr.contains("  bash ✗ Tool call denied: no rm here"),
        "{stderr}"
    );
    assert!(stderr.contains("  write_file ✓"), "{stderr}");
    assert!(
        stderr.contains("  list_files ✗ Tool call denied: hook `node hook.mjs broken` could not judge the call (it exited with 1): not run unjudged"),
        "{stderr}"
    );
    // An answer cut short is no answer (and what the hook left running
    // does not hold the call up).
    assert!(
        stderr.contains("  search ✗ Tool call denied: hook `echo '{") && stderr.contains("could not judge the call (its answer is not the JSON it began as): not run unjudged"),
        "{stderr}"
    );
    assert!(!stderr.contains("the reply file expected"), "{stderr}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "rewritten"
    );
    // The stop hook sent the agent on once.
    assert!(stdout.starts_with("more\n"), "{stdout}");
    // What the scripts were given: the shared names and shapes.
    let log = std::fs::read_to_string(dir.path().join("hooks.log")).unwrap();
    let seen: Vec<serde_json::Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let of = |event: &str, tool: &str| {
        seen.iter()
            .find(|i| i["hook_event_name"] == event && (tool.is_empty() || i["tool_name"] == tool))
            .unwrap_or_else(|| panic!("no {event} {tool} in {log}"))
    };
    let here = std::fs::canonicalize(dir.path()).unwrap();
    // (The calls of one reply run side by side: found by their command.)
    let pre = seen
        .iter()
        .find(|i| i["hook_event_name"] == "PreToolUse" && i["tool_input"]["command"] == "echo hi")
        .unwrap_or_else(|| panic!("no PreToolUse for `echo hi` in {log}"));
    assert_eq!(
        pre["tool_input"],
        serde_json::json!({ "command": "echo hi" })
    );
    assert_eq!(pre["cwd"], here.to_str().unwrap());
    assert!(
        pre["session_id"].as_str().is_some_and(|id| !id.is_empty()),
        "{pre}"
    );
    assert!(pre["tool_use_id"].is_string(), "{pre}");
    assert_eq!(
        of("PreToolUse", "Write")["tool_input"],
        serde_json::json!({ "file_path": "a.txt", "content": "as the model wrote it" })
    );
    assert_eq!(of("PreToolUse", "Glob")["tool_name"], "Glob");
    assert!(of("PostToolUse", "Bash")["tool_response"]["content"]
        .as_str()
        .is_some_and(|out| out.contains("hi")));
    assert_eq!(of("UserPromptSubmit", "")["prompt"], "go");
    let stops: Vec<&serde_json::Value> = seen
        .iter()
        .filter(|i| i["hook_event_name"] == "Stop")
        .collect();
    assert_eq!(stops.len(), 2, "{log}");
    assert_eq!(stops[0]["stop_hook_active"], false);
    assert_eq!(stops[0]["last_assistant_message"], "done");
    assert_eq!(stops[1]["stop_hook_active"], true);
    // (No hook ran for the event yoagent has no place for.)
    assert!(!log.contains("SessionStart"), "{log}");

    // A prompt its hook blocks is rejected, with the hook's reason.
    let out = run("a forbidden task");
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert!(!out.status.success(), "{stdout}\n{stderr}");
    assert!(
        stdout.contains("that word is not taken"),
        "{stdout}\n{stderr}"
    );

    // `check`: started as `run` starts it; what of the file is not run.
    let (code, out, err) = check(&["agent.toml"], dir.path());
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(
        out.starts_with("plugin hooks  hooks ")
            && out.contains("\n  not available in yoagent (ignored): SessionStart hooks\n"),
        "{out}"
    );

    // A hook's limit is at most the ten minutes the host waits.
    std::fs::write(
        dir.path().join("hooks.json"),
        r#"{ "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "true", "timeout": 601 }] }] } }"#,
    )
    .unwrap();
    let stderr = text(&run("go").stderr);
    assert!(
        stderr.contains(
            "hooks.Stop[0].hooks[0].timeout is not a number of seconds above 0, at most 600"
        ),
        "{stderr}"
    );
    // A hooks file that does not read refuses the start, naming why.
    std::fs::write(
        dir.path().join("hooks.json"),
        r#"{ "hooks": { "Stop": {} } }"#,
    )
    .unwrap();
    let out = run("go");
    let stderr = text(&out.stderr);
    assert!(
        !out.status.success() && stderr.contains("hooks.json: hooks.Stop is not a list"),
        "{stderr}"
    );
}

#[test]
fn check_says_what_a_pi_extension_was_answered_for_want_of_a_grant() {
    // Design §12 "Fixed answers in `check`": asked as it starts or stops,
    // seen in the probe alone and together, said once on its entry (never
    // on the agent); read with its grants (the probe alone runs with
    // none); a tool's own questions and what nobody answers in `check`
    // unsaid.
    if !pi_installed() {
        return;
    }
    let dir = project("", "[]");
    let lens = |command: &str| {
        format!(
            "export default function (pi: any) {{\n\
               pi.on('session_start', async (_e: unknown, ctx: any) => {{\n\
                 ctx.isProjectTrusted()\n\
                 void ctx.model\n\
                 await pi.exec({command})\n\
               }})\n\
             }}\n"
        )
    };
    std::fs::write(
        dir.path().join("quiet.ts"),
        "export default function (pi: any) {\n\
           pi.registerTool({\n\
             name: 'quiet', label: 'Quiet', description: 'Asks only when called.',\n\
             parameters: { type: 'object', properties: {} },\n\
             async execute(_id: string, _p: unknown, _s: unknown, _u: unknown, ctx: any) {\n\
               return { content: [{ type: 'text', text: `${ctx.isProjectTrusted()}` }], details: undefined }\n\
             },\n\
           })\n\
         }\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("late.ts"),
        "export default function (pi: any) {\n\
           pi.on('session_shutdown', (_e: unknown, ctx: any) => { ctx.isProjectTrusted() })\n\
         }\n",
    )
    .unwrap();
    // `grants` on lens; `model` on every pi plugin or none; `extra` more
    // entries.
    let check = |command: &str, grants: &str, model: bool, extra: &str| {
        std::fs::write(dir.path().join("lens.ts"), lens(command)).unwrap();
        let model = match model {
            true => "grants = { model = \"info\" }\n",
            false => "",
        };
        std::fs::write(
            dir.path().join("agent.toml"),
            format!(
                "[agent]\nname = \"a\"\nmodel = \"deepseek/deepseek-chat\"\n\
                 [[plugin]]\npi = \"./lens.ts\"\n{grants}\
                 [[plugin]]\npi = \"./quiet.ts\"\n{model}\
                 [[plugin]]\npi = \"./late.ts\"\n{model}{extra}"
            ),
        )
        .unwrap();
        let out = yobuild(&["check", "agent.toml", "--json"], dir.path());
        let report: serde_json::Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("{e}: {}", text(&out.stderr)));
        let notes = |notes: &serde_json::Value| -> Vec<String> {
            notes
                .as_array()
                .map(|n| n.iter().map(|n| n.as_str().unwrap().to_owned()).collect())
                .unwrap_or_default()
        };
        let entry = |name: &str| {
            notes(
                &report["entries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|e| e["name"] == name)
                    .unwrap_or_else(|| panic!("{name}: {report:#}"))["notes"],
            )
        };
        let (lens, quiet, late) = (entry("lens"), entry("quiet"), entry("late"));
        // Never on the agent: each file is its plugin's.
        let agent = notes(&report["agent"]["notes"]);
        assert!(
            !agent
                .iter()
                .any(|n| n.contains("asked ctx.") || n.contains("pi.exec")),
            "{report:#}"
        );
        (lens, quiet, late, report)
    };
    let trust = |who: &str| {
        format!("pi extension {who} asked ctx.isProjectTrusted(): answered false (grant `trust = true` to change it)")
    };
    let exec = "pi extension lens ran pi.exec(\"git\"): refused (grant `exec = \"gate\"` or `\"free\"` to allow it)";
    let once = |notes: &[String], note: &str, report: &serde_json::Value| {
        assert_eq!(
            notes.iter().filter(|n| *n == note).count(),
            1,
            "{note}\n{report:#}"
        );
    };
    let asked = |notes: &[String]| {
        notes
            .iter()
            .any(|n| n.contains("asked ctx.") || n.contains("pi.exec"))
    };
    // Not granted: each once, though the probe and together both saw
    // them, `ctx.model` too; asked as it stops, said; the tool that asks
    // only when called, nothing.
    let (lens_notes, quiet, late, report) = check("'git', ['status']", "", false, "");
    assert_eq!(report["ok"], true, "{report:#}");
    once(&lens_notes, &trust("lens"), &report);
    once(&lens_notes, exec, &report);
    assert_eq!(
        lens_notes
            .iter()
            .filter(
                |n| n.starts_with("pi extension lens asked ctx.model: answered ")
                    && n.ends_with(" (grant `model = \"info\"` to change it)")
            )
            .count(),
        1,
        "{report:#}"
    );
    once(&late, &trust("late"), &report);
    assert!(!asked(&quiet), "{report:#}");
    // Granted: the probe alone's answers dropped; together `git status`
    // is freed by the gate and trust is answered true; told the model.
    let granted = "grants = { trust = true, exec = \"gate\", model = \"info\" }\n";
    let (lens_notes, _, _, report) = check("'git', ['status']", granted, true, "");
    assert_eq!(report["ok"], true, "{report:#}");
    assert!(!asked(&lens_notes), "{report:#}");
    // A command the gate asks about, with nobody there in `check`: unsaid.
    let (lens_notes, _, _, report) = check("'rm', ['-rf', 'x']", granted, true, "");
    assert!(!asked(&lens_notes), "{report:#}");
    // An entry with a problem: nothing together, the probe alone's lines
    // still read with the grants.
    let shadow = format!(
        "[[plugin]]\npi = \"{}\"\ngrants = {{ model = \"info\" }}\n",
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("adapters/pi/fixture-shadow.ts")
            .display()
    );
    let (lens_notes, _, _, report) = check("'git', ['status']", granted, true, &shadow);
    assert_eq!(report["ok"], false, "{report:#}");
    assert_eq!(report["agent"]["together"], "skipped", "{report:#}");
    assert!(!asked(&lens_notes), "{report:#}");
}

#[test]
fn plugins_and_servers_have_the_credentials_taken_out_unless_handed_one() {
    // Design §12, "Step 4" and "Step 5": every credential yoagent reads
    // that is set here is gone from a plugin runtime's or an MCP server's
    // environment — the agent's own (a custom provider's `api_key_env`) and
    // any other provider's — but `check`'s pi and DSH probes alone, which
    // get them empty; one not set stays unset. Of the rest only the kept
    // set arrives (`LANG`), an unrelated variable not (empty in those
    // probes). What the manifest hands over on
    // purpose gets there (a server's `env`, an `env` grant — a name or a
    // prefix — to its runtime alone), and `check` notes it. Each load
    // appends a line: `check` loads each plugin alone, then all together.
    if !pi_installed() || !installed_dsh() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let names = [
        "DEEPSEEK_API_KEY", "OPENAI_API_KEY", "ACME_KEY", "GROQ_API_KEY", "YOBUILD_OTHER", "LANG",
    ];
    let seen = format!("JSON.stringify({names:?}.map((n) => process.env[n] ?? 'unset')) + '\\n'");
    // The runtimes' own working folder is not the agent's: an absolute path.
    let writes = |name: &str| {
        let out = dir.path().join(format!("{name}.seen"));
        format!("appendFileSync({:?}, {seen})", out.display().to_string())
    };
    let imports = "import { appendFileSync } from 'node:fs'\n";
    std::fs::write(
        dir.path().join("pi.ts"),
        format!(
            "{imports}export default function () {{ {} }}\n",
            writes("pi")
        ),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("dsh.ts"),
        format!(
            "{imports}export const name = 'dsh'\nexport function apply() {{ {} }}\n",
            writes("dsh")
        ),
    )
    .unwrap();
    // A yoagent plugin: a process of its own.
    std::fs::write(
        dir.path().join("plug.mjs"),
        format!(
            "{imports}import {{ definePlugin }} from 'yoagent-plugin'\n{}\n\
             definePlugin({{ name: 'plug' }})\n",
            writes("plug")
        ),
    )
    .unwrap();
    let server = dir.path().join("server.sh");
    std::fs::write(
        &server,
        format!(
            "#!/usr/bin/env bash\n\
             printf '[\"%s\",\"%s\",\"%s\",\"%s\",\"%s\",\"%s\"]\\n' \"${{DEEPSEEK_API_KEY-unset}}\" \"${{OPENAI_API_KEY-unset}}\" \"${{ACME_KEY-unset}}\" \"${{GROQ_API_KEY-unset}}\" \"${{YOBUILD_OTHER-unset}}\" \"${{LANG-unset}}\" >> {:?}\n\
             exec bash \"$1\"\n",
            dir.path().join("mcp.seen").display().to_string()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&server, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    // `pi`, `dsh` and `plug`: each plugin's `grants`.
    let manifest = |pi: &str, dsh: &str, plug: &str| {
        std::fs::write(
            dir.path().join("agent.toml"),
            format!(
                "[agent]\nname = \"a\"\nmodel = \"acme/m\"\nbase_url = \"https://acme.example/v1\"\napi_key_env = \"ACME_KEY\"\n\
                 [[plugin]]\npi = \"./pi.ts\"\ngrants = {{ {pi} }}\n\
                 [[plugin]]\ndsh = \"./dsh.ts\"\ngrants = {{ {dsh} }}\n\
                 [[plugin]]\nplugin = \"./plug.mjs\"\ngrants = {{ {plug} }}\nconfig = {{ apiKey = \"${{DEEPSEEK_API_KEY}}\" }}\n\
                 [[mcp]]\nname = \"server\"\nnpm = \"./server.sh\"\nargs = [\"{FIXTURE}/server.sh\"]\nenv = {{ OPENAI_API_KEY = \"${{OPENAI_API_KEY}}\", DYLD_YOBUILD_TEST = \"1\" }}\n",
            ),
        )
        .unwrap();
    };
    manifest("", "", "");
    std::fs::write(dir.path().join("script.json"), r#"[{ "text": "done" }]"#).unwrap();
    // On macOS cargo sets `DYLD_*` variables for the tests: removed. The
    // server's own `env` sets one, which `run` and `check` name (`env` drops
    // it).
    let dyld: Vec<_> = std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| name.to_string_lossy().starts_with("DYLD_"))
        .collect();
    let with_env = |extra: &[(&str, &str)], args: &[&str]| {
        let mut command = bin();
        for name in &dyld {
            command.env_remove(name);
        }
        for (name, value) in extra {
            command.env(name, value);
        }
        command
            .env_remove("RUST_LOG")
            .env("DEEPSEEK_API_KEY", "sk-d")
            .env("OPENAI_API_KEY", "sk-o")
            .env("ACME_KEY", "sk-a")
            .env("YOBUILD_OTHER", "other")
            .env("LANG", "C")
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap()
    };
    let with_keys = |args: &[&str]| with_env(&[], args);
    let gone = r#"["unset","unset","unset","unset","unset","C"]"#;
    // The server's own `env` hands it `OPENAI_API_KEY`.
    let handed = r#"["unset","sk-o","unset","unset","unset","C"]"#;
    // Each file's lines, the file removed for the next command.
    let lines = |name: &str, said: &str| -> Vec<String> {
        let file = dir.path().join(format!("{name}.seen"));
        let read = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{name}: {e}\n{said}"));
        std::fs::remove_file(&file).unwrap();
        read.lines().map(str::to_owned).collect()
    };
    let run = [
        "run", "agent.toml", "--scripted", "script.json", "--once", "go",
    ];
    let out = with_keys(&run);
    let stderr = text(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    for name in ["pi", "dsh", "plug"] {
        assert_eq!(lines(name, &stderr), [gone], "{name}");
    }
    assert_eq!(lines("mcp", &stderr), [handed]);
    // Said as the session starts, one note: the kept environment, a count
    // (the developer's environment's affair; `YOBUILD_OTHER` makes at least
    // one) and the credentials, since what fails for want of a key says
    // why only in its own words.
    let withheld = "among them the credentials yoagent reads (`OPENAI_API_KEY`, `DEEPSEEK_API_KEY`, `ACME_KEY`); an entry that needs one gets it only from its entry (an `env` grant, or a `\"${NAME}\"` reference in its `config` or in a server's `env`, arguments, URL or headers), and what it spends with it is not metered";
    let said: Vec<&str> = stderr
        .lines()
        .filter(|l| l.starts_with(&format!("  Info: {ENVIRONMENT_NOTE}")))
        .collect();
    assert_eq!(said.len(), 1, "{stderr}");
    assert!(said[0].ends_with(withheld), "{stderr}");
    let dyld_note = "`DYLD_YOBUILD_TEST`, handed to a plugin or stdio MCP server, does not reach it while System Integrity Protection is on (macOS's default): every plugin runtime and stdio server starts through the protected /usr/bin/env, which drops `DYLD_*` variables";
    assert_eq!(
        stderr.contains(&format!("  Info: {dyld_note}\n")),
        cfg!(target_os = "macos"),
        "{stderr}"
    );

    // `check` runs the plugins as `run` does, alone and together, and notes the
    // keys handed over on the entries given them.
    let check_with = |extra: &[(&str, &str)]| {
        let out = with_env(extra, &["check", "agent.toml", "--json"]);
        let stderr = text(&out.stderr);
        let report: serde_json::Value =
            serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {stderr}"));
        assert_eq!(report["ok"], true, "{report}");
        (report, stderr)
    };
    let check = || check_with(&[]);
    let (report, stderr) = check();
    // (Each is started alone as `run` starts it.)
    assert_eq!(lines("dsh", &stderr), [gone, gone]);
    assert_eq!(lines("pi", &stderr), [gone, gone]);
    assert_eq!(lines("plug", &stderr), [gone, gone]);
    // A server is started once, to list its tools.
    assert_eq!(lines("mcp", &stderr), [handed]);
    let notes = |report: &serde_json::Value, name: &str| -> Vec<String> {
        report["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == name)
            .unwrap_or_else(|| panic!("{name}: {report}"))["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap().to_owned())
            .collect()
    };
    let given = |key: &str| {
        format!("it is given `{key}`, a credential yoagent reads: what it spends with it is not metered")
    };
    // The server keeps one the others lose: each entry says what it lost.
    let taken = |keys: &[&str]| {
        let keys: Vec<String> = keys.iter().map(|k| format!("`{k}`")).collect();
        format!("it has {} taken out of its environment", keys.join(", "))
    };
    let probed = |note: String| note;
    let all = taken(&["OPENAI_API_KEY", "DEEPSEEK_API_KEY", "ACME_KEY"]);
    // A shell script: no code of its own to scan, said.
    assert_eq!(
        notes(&report, "server"),
        [
            given("OPENAI_API_KEY"),
            taken(&["DEEPSEEK_API_KEY", "ACME_KEY"]),
            "no JavaScript or TypeScript code of its own was found to scan: what it reads from the environment is not known".to_owned()
        ]
    );
    // Its config refers to the key: handed over in its config, not left in
    // its runtime, which the note says.
    assert_eq!(
        notes(&report, "plug"),
        [
            given("DEEPSEEK_API_KEY"),
            format!("{all} (its `config` still gets `DEEPSEEK_API_KEY`, filled in at start)")
        ]
    );
    assert_eq!(notes(&report, "pi"), std::slice::from_ref(&all), "{report}");
    assert_eq!(notes(&report, "dsh"), [probed(all)], "{report}");
    // Beside the model's limits (`acme` has no preset), the keys withheld.
    let agent_notes = report["agent"]["notes"].as_array().unwrap();
    let said: Vec<_> = agent_notes
        .iter()
        .filter(|n| n.as_str().unwrap().starts_with(ENVIRONMENT_NOTE))
        .collect();
    assert_eq!(
        agent_notes.iter().any(|n| n == dyld_note),
        cfg!(target_os = "macos"),
        "{report}"
    );
    assert_eq!(said.len(), 1, "{report}");
    assert!(said[0].as_str().unwrap().ends_with(withheld), "{report}");
    // Its names: the credentials and the unrelated one, not the kept set.
    let left_out = report["agent"]["leftOut"].as_array().unwrap();
    for name in [
        "OPENAI_API_KEY", "DEEPSEEK_API_KEY", "ACME_KEY", "YOBUILD_OTHER",
    ] {
        assert!(left_out.iter().any(|n| n == name), "{name}: {report}");
    }
    assert!(
        !left_out.iter().any(|n| n == "LANG" || n == "PATH"),
        "{report}"
    );
    // What a server's `env` hands over is its `environment`.
    assert_eq!(
        report["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == "server")
            .unwrap()["environment"],
        serde_json::json!(["DYLD_YOBUILD_TEST", "OPENAI_API_KEY"]),
        "{report}"
    );

    // An `env` grant leaves those in its runtime only: the pi runtime keeps
    // the agent's key, the DSH runtime (no DSH host for `env`) OpenAI's,
    // the plugin process DeepSeek's; by a prefix, the unrelated one reaches
    // it and the pi plugin.
    manifest(
        r#"env = ["ACME_KEY", "YOBUILD_*"]"#,
        r#"env = ["OPENAI_API_KEY"]"#,
        r#"env = ["DEEPSEEK_API_KEY", "YOBUILD_*"]"#,
    );
    let plug_keeps = r#"["sk-d","unset","unset","unset","other","C"]"#;
    let pi_keeps = r#"["unset","unset","sk-a","unset","other","C"]"#;
    let dsh_keeps = r#"["unset","sk-o","unset","unset","unset","C"]"#;
    let out = with_keys(&run);
    let stderr = text(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    // Every granted name set: no plugin warned.
    assert!(!stderr.contains("  Warning: plugin "), "{stderr}");
    assert_eq!(lines("pi", &stderr), [pi_keeps]);
    assert_eq!(lines("dsh", &stderr), [dsh_keeps]);
    assert_eq!(lines("plug", &stderr), [plug_keeps]);
    assert_eq!(lines("mcp", &stderr), [handed]);
    let (report, stderr) = check();
    // (Alone as `run` starts it: what is left out is unset.)
    assert_eq!(lines("pi", &stderr), [pi_keeps, pi_keeps]);
    assert_eq!(lines("dsh", &stderr), [dsh_keeps, dsh_keeps]);
    assert_eq!(lines("plug", &stderr), [plug_keeps, plug_keeps]);
    lines("mcp", &stderr);
    // Noted as handed over; no "probed without the DSH host".
    assert_eq!(
        notes(&report, "pi"),
        [
            given("ACME_KEY"),
            taken(&["OPENAI_API_KEY", "DEEPSEEK_API_KEY"])
        ]
    );
    assert_eq!(
        notes(&report, "dsh"),
        [
            given("OPENAI_API_KEY"),
            probed(taken(&["DEEPSEEK_API_KEY", "ACME_KEY"]))
        ]
    );
    assert_eq!(
        notes(&report, "plug"),
        [
            given("DEEPSEEK_API_KEY"),
            taken(&["OPENAI_API_KEY", "ACME_KEY"])
        ]
    );

    // An `env` grant of a name not set here hands nothing over: said so.
    manifest(
        r#"env = ["GROQ_API_KEY"]"#, r#"env = ["OPENAI_API_KEY"]"#, r#"env = ["DEEPSEEK_API_KEY"]"#,
    );
    let unset =
        "its `env` grant names `GROQ_API_KEY`, unset or empty here: it gets nothing from it";
    let (report, _) = check();
    assert_eq!(
        notes(&report, "pi"),
        [
            unset.to_owned(),
            taken(&["OPENAI_API_KEY", "DEEPSEEK_API_KEY", "ACME_KEY"]),
        ]
    );
    // `run` says it too, as a Warning, for that plugin only (the others'
    // grants are set).
    let out = with_keys(&run);
    let stderr = text(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(
        stderr.contains(&format!("  Warning: plugin pi: {unset}\n")),
        "{stderr}"
    );
    assert_eq!(stderr.matches("  Warning: plugin ").count(), 1, "{stderr}");
    for name in ["pi", "dsh", "plug", "mcp"] {
        lines(name, &stderr);
    }
    // Exported empty (`export GROQ_API_KEY=`, to turn it off) is the same:
    // nothing usable handed over, not "given".
    let (report, _) = check_with(&[("GROQ_API_KEY", "")]);
    assert_eq!(
        notes(&report, "pi"),
        [
            unset.to_owned(),
            taken(&["OPENAI_API_KEY", "DEEPSEEK_API_KEY", "ACME_KEY"]),
        ]
    );
}

/// A stdio server whose program cannot run is said before anything starts
/// through `/usr/bin/env` (design §12 "Step 4", found after the merge;
/// "Step 5"):
/// `check` names it as the server's problem, with its fix, and `run`
/// refuses with what to do — in the same words whether a key is set or not.
/// On macOS the `DYLD_*` variable its own `env` sets, which the protected
/// `env` drops, is named (run on macOS by CI's `macos` job).
#[cfg(unix)]
#[test]
fn a_server_that_cannot_start_is_said_with_what_to_do() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("agent.toml"),
        "[agent]\nname = \"a\"\nmodel = \"deepseek/deepseek-chat\"\n\
         [[mcp]]\nname = \"s\"\nnpm = \"./s.sh\"\nenv = { DYLD_YOBUILD_TEST = \"1\" }\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("script.json"), r#"[{ "text": "done" }]"#).unwrap();
    let server = dir.path().join("s.sh");
    std::fs::write(&server, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o644)).unwrap();
    // The server's path as the manifest makes it (`/private/var/…` on
    // macOS, where the temp folder is `/var/…`): only its end compared.
    let said = "/s.sh: it is not executable";
    let fix = "the program a stdio MCP server or a plugin runtime (Node) runs is missing";
    // On macOS cargo sets `DYLD_*` variables for the tests: removed; the
    // server's own `env` sets one.
    let dyld: Vec<_> = std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| name.to_string_lossy().starts_with("DYLD_"))
        .collect();
    let yobuild = |key: Option<&str>, args: &[&str]| {
        let mut command = bin();
        for name in &dyld {
            command.env_remove(name);
        }
        if let Some(key) = key {
            command.env("DEEPSEEK_API_KEY", key);
        }
        command
            .env_remove("RUST_LOG")
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap()
    };
    for key in [Some("sk-d"), None] {
        let out = yobuild(key, &["check", "agent.toml", "--json"]);
        let stderr = text(&out.stderr);
        assert!(!out.status.success(), "{stderr}");
        let report: serde_json::Value =
            serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {stderr}"));
        let problem = &report["entries"][0]["problems"][0];
        assert_eq!(report["entries"][0]["name"], "s", "{report}");
        assert!(
            problem["message"]
                .as_str()
                .is_some_and(|m| m.contains("yobuild cannot start ") && m.ends_with(said)),
            "{report}"
        );
        assert!(
            problem["fix"]
                .as_str()
                .unwrap_or_else(|| panic!("{report}"))
                .starts_with(fix),
            "{report}"
        );
        let dyld_said = report["agent"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| {
                n.as_str()
                    .unwrap()
                    .starts_with("`DYLD_YOBUILD_TEST`, handed to a plugin or stdio MCP server")
            });
        assert_eq!(dyld_said, cfg!(target_os = "macos"), "{report}");
    }
    let out = yobuild(
        Some("sk-d"),
        &[
            "run", "agent.toml", "--scripted", "script.json", "--once", "go",
        ],
    );
    let stderr = text(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    assert!(stderr.contains(said), "{stderr}");
    assert!(stderr.contains(&format!("  what to do: {fix}")), "{stderr}");
}

/// How the kept environment's agent note begins (design §12 "Step 5"):
/// with this process's own variables left out, every manifest with a
/// plugin or stdio server gets it.
const ENVIRONMENT_NOTE: &str = "plugins and stdio MCP servers start with the kept environment (";

/// A note that depends on the variables set where the tests run: one a
/// plugin's code reads (`dsh-free-search` reads `DSH_HOME`), a proxy
/// holding a password.
fn set_here(note: &str) -> bool {
    (note.starts_with("its code reads `") && note.contains("`, which is set here"))
        || note.contains(" hold(s) a password, ")
}

/// `notes` (a report's) but the kept environment's.
fn but_environment(notes: &serde_json::Value) -> Vec<String> {
    notes
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap().to_owned())
        .filter(|n| !n.starts_with(ENVIRONMENT_NOTE))
        .collect()
}

/// What `check` says of an entry's environment (design §12 "Step 5",
/// "Said"): what its own code reads but does not get — a credential
/// yoagent reads without "grant it", any other name set here with how to
/// grant it, an unset one not at all; what its grant hands over that loads
/// code or looks like a secret; its `environment`; the agent's `leftOut`;
/// and a kept proxy holding a password.
#[cfg(unix)]
#[test]
fn check_says_what_a_plugins_code_reads_and_what_it_is_given() {
    if !pi_installed() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("reads.ts"),
        "export default function () {\n\
           const seen = [process.env.YOBUILD_TEST_TOKEN, process.env['OPENAI_API_KEY'], process.env.YOBUILD_UNSET_HERE, process.env.YOBUILD_EMPTY_HERE]\n\
           return seen.length\n\
         }\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("agent.toml"),
        "[agent]\nname = \"a\"\nmodel = \"deepseek/deepseek-chat\"\n\
         [[plugin]]\npi = \"./reads.ts\"\n\
         grants = { env = [\"NODE_OPTIONS\", \"YOBUILD_SECRET_KEY\"] }\n",
    )
    .unwrap();
    let check = |json: bool| {
        let mut args = vec!["check", "agent.toml"];
        if json {
            args.push("--json");
        }
        bin()
            .args(&args)
            .current_dir(dir.path())
            .env_remove("RUST_LOG")
            .env_remove("YOBUILD_UNSET_HERE")
            .env("DEEPSEEK_API_KEY", "sk-d")
            .env("OPENAI_API_KEY", "sk-o")
            .env("YOBUILD_TEST_TOKEN", "t")
            .env("YOBUILD_EMPTY_HERE", "")
            .env("YOBUILD_SECRET_KEY", "s")
            .env("NODE_OPTIONS", "--no-deprecation")
            .env("HTTPS_PROXY", "me:pw@127.0.0.1:9")
            .output()
            .unwrap()
    };
    let out = check(true);
    let stderr = text(&out.stderr);
    let report: serde_json::Value =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {stderr}"));
    assert_eq!(report["ok"], true, "{report}");
    let entry = &report["entries"][0];
    let notes: Vec<&str> = entry["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap())
        .collect();
    for note in [
        "its code reads `OPENAI_API_KEY`, a credential yoagent reads, taken out of its environment: one handed over is spent unmetered",
        "its code reads `YOBUILD_TEST_TOKEN`, which is set here but left out of its environment: grant it (`grants = { env = [\"YOBUILD_TEST_TOKEN\"] }`) if it should have it",
        "it is given `NODE_OPTIONS`, which can load code into its runtime",
        "it is given `YOBUILD_SECRET_KEY`, set here: the owner's own, used as the plugin sees fit",
    ] {
        assert!(notes.contains(&note), "{note}\n{report:#}");
    }
    // Unset or empty here: nothing to hand over, unsaid.
    assert!(
        !notes
            .iter()
            .any(|n| n.contains("YOBUILD_UNSET_HERE") || n.contains("YOBUILD_EMPTY_HERE")),
        "{report:#}"
    );
    assert_eq!(
        entry["environment"],
        serde_json::json!(["NODE_OPTIONS", "YOBUILD_SECRET_KEY"])
    );
    let left_out = report["agent"]["leftOut"].as_array().unwrap();
    for name in ["OPENAI_API_KEY", "DEEPSEEK_API_KEY", "YOBUILD_TEST_TOKEN"] {
        assert!(left_out.iter().any(|n| n == name), "{name}: {report}");
    }
    for name in ["PATH", "HTTPS_PROXY", "NODE_OPTIONS", "YOBUILD_SECRET_KEY"] {
        assert!(!left_out.iter().any(|n| n == name), "{name}: {report}");
    }
    let agent_notes = but_environment(&report["agent"]["notes"]);
    assert!(
        agent_notes.contains(&"`HTTPS_PROXY` hold(s) a password, and every plugin and stdio MCP server gets it as the owner's network setting".to_owned()),
        "{report:#}"
    );
    // As text: the entry's environment beyond the kept set.
    let out = check(false);
    assert!(
        text(&out.stdout)
            .contains("  environment beyond the kept set: NODE_OPTIONS, YOBUILD_SECRET_KEY\n"),
        "{}",
        text(&out.stdout)
    );
}

/// An HTTP server's URL holding a secret: what `check` and `run` say when
/// it cannot be reached names the URL as written (`check`'s source), never
/// as filled; and a value bringing a user is
/// refused before anything connects, the value unsaid.
#[test]
fn an_http_servers_filled_url_is_never_said() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("script.json"), r#"[{ "text": "done" }]"#).unwrap();
    let manifest = |url: &str| {
        std::fs::write(
            dir.path().join("agent.toml"),
            format!(
                "[agent]\nname = \"a\"\nmodel = \"deepseek/deepseek-chat\"\n\
                 [[mcp]]\nname = \"s\"\nurl = \"{url}\"\n"
            ),
        )
        .unwrap();
    };
    let said = |vars: &[(&str, &str)]| {
        let mut said = String::new();
        for args in [
            &["check", "agent.toml", "--json"][..],
            &[
                "run", "agent.toml", "--scripted", "script.json", "--once", "go",
            ],
        ] {
            let mut command = bin();
            command
                .env("DEEPSEEK_API_KEY", "sk-d")
                .env_remove("RUST_LOG");
            for (name, value) in vars {
                command.env(name, value);
            }
            let out = command.args(args).current_dir(dir.path()).output().unwrap();
            assert!(!out.status.success(), "{}", text(&out.stderr));
            said.push_str(&text(&out.stdout));
            said.push_str(&text(&out.stderr));
        }
        said
    };
    // Nothing listens: refused at connect.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let written = format!("https://127.0.0.1:{port}/mcp?api_key=${{YB_TEST_KEY}}");
    manifest(&written);
    let out = said(&[("YB_TEST_KEY", "sk-yobuild-test-0123456789")]);
    assert!(!out.contains("sk-yobuild-test"), "{out}");
    assert!(out.contains(&written), "{out}");
    // A user brought in: refused before anything connects.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    manifest("https://${YB_TEST_HOST}/mcp");
    let host = format!("me:s3cret-pass@127.0.0.1:{port}");
    let out = said(&[("YB_TEST_HOST", host.as_str())]);
    assert!(!out.contains("s3cret-pass"), "{out}");
    // Both refuse before anything starts, on stderr.
    let refusal =
        r#"yobuild: mcp s: url "https://${YB_TEST_HOST}/mcp", filled in, has a user in it"#;
    assert_eq!(out.matches(refusal).count(), 2, "{out}");
    let accepted = listener.accept().map(|_| ());
    assert_eq!(
        accepted.map_err(|e| e.kind()),
        Err(std::io::ErrorKind::WouldBlock),
        "something connected"
    );
}

/// An MCP server on this machine that answers without a sign-in,
/// offering `echo` and `other`.
async fn open_mcp() -> String {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use serde_json::{json, Value};
    let app = axum::Router::new().route(
        "/mcp",
        axum::routing::any(|body: String| async move {
            let request: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let Some(id) = request.get("id").cloned() else {
                return StatusCode::ACCEPTED.into_response();
            };
            let result = match request["method"].as_str() {
                Some("initialize") => json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "docs", "version": "1" }
                }),
                Some("tools/list") => json!({ "tools": [
                    { "name": "echo", "inputSchema": { "type": "object" } },
                    { "name": "other", "inputSchema": { "type": "object" } }
                ] }),
                _ => json!({ "content": [{ "type": "text", "text": "echoed" }] }),
            };
            (
                [(axum::http::header::CONTENT_TYPE, "application/json")],
                json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string(),
            )
                .into_response()
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    url
}

/// agent.toml's server that signs in, once the page is open: its tools
/// there for the task's first turn, the manifest's `allow` freeing one and
/// the other asking; in no block at the end.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_signs_in_is_offered_once_the_page_is_open() {
    let url = open_mcp().await;
    let dir = project(
        &format!(
            "[[mcp]]\nname = \"docs\"\nurl = \"{url}\"\nauth = \"oauth\"\nallow = [\"echo\"]\n"
        ),
        r#"[{ "tools": [{ "name": "docs__echo", "arguments": {} }, { "name": "docs__other", "arguments": {} }] }, { "text": "done" }]"#,
    );
    let mut page = web::Page::open(dir.path(), "go").await;
    let (mut notices, mut asked, mut ran) = (Vec::new(), Vec::new(), Vec::new());
    loop {
        let m = page.next().await;
        match m["type"].as_str() {
            Some("notice") => notices.push(m["message"].as_str().unwrap().to_owned()),
            Some("uiRequest") => {
                asked.push(m["request"]["title"].as_str().unwrap_or("").to_owned());
                page.send(
                    serde_json::json!({ "type": "uiResponse", "id": m["id"], "value": "Block" }),
                )
                .await;
            }
            Some("event") if m["event"]["type"] == "toolExecutionEnd" => ran.push((
                m["event"]["toolName"].as_str().unwrap().to_owned(),
                m["event"]["isError"] == true,
            )),
            Some("runEnd") => break,
            _ => {}
        }
    }
    assert!(
        notices.iter().any(|n| n
            == "agent.toml's [[mcp]] docs: it answered without a sign-in; its tools are the agent's from its next step: docs__echo, docs__other"),
        "{notices:?}"
    );
    // The two calls run at once: in either order.
    ran.sort();
    assert_eq!(
        ran,
        [
            ("docs__echo".to_owned(), false),
            ("docs__other".to_owned(), true)
        ]
    );
    assert!(
        matches!(asked.as_slice(), [t] if t.contains("docs__other")),
        "{asked:?}"
    );
    let (code, stderr) = page.interrupt();
    assert_eq!(code, Some(0), "{stderr}");
    assert!(!stderr.contains("[[mcp]]"), "{stderr}");
}

#[test]
fn a_server_that_signs_in_is_refused_under_once() {
    let dir = project(
        "[[mcp]]\nname = \"docs\"\nurl = \"https://docs.example.com/mcp\"\nauth = \"oauth\"\n",
        r#"[{ "text": "done" }]"#,
    );
    let out = yobuild(
        &[
            "run", "agent.toml", "--scripted", "script.json", "--once", "--", "hi",
        ],
        dir.path(),
    );
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("mcp docs: it signs in (`auth = \"oauth\"`), which needs the page or the terminal UI: not under --once"),
        "{stderr}"
    );
}

/// A reader that closes the pipe early (`yobuild new --list | head -1`)
/// ends the listing quietly: no panic, exit 0.
#[test]
fn a_reader_gone_is_no_panic() {
    use std::process::Stdio;
    for args in [&["new", "--list"][..], &["--help"][..], &["--version"][..]] {
        let mut child = bin()
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Closed before it writes.
        drop(child.stdout.take());
        let out = child.wait_with_output().unwrap();
        let stderr = text(&out.stderr);
        assert!(!stderr.contains("panicked"), "{args:?}: {stderr}");
        assert!(out.status.success(), "{args:?}: {stderr}");
    }
}

/// A scripted run says nothing of a key, whatever `RUST_LOG` the person
/// has set; a manifest not where it is looked for says where it was looked
/// for; a missing key says what to do.
#[test]
fn a_newcomers_first_mistakes_and_runs_are_said_plainly() {
    let dir = project("", r#"[{ "text": "done" }]"#);
    for log in ["warn", "info", ""] {
        let out = bin()
            .args([
                "run", "agent.toml", "--scripted", "script.json", "--once", "--", "hi",
            ])
            .current_dir(dir.path())
            .env("RUST_LOG", log)
            .output()
            .unwrap();
        let stderr = text(&out.stderr);
        assert!(out.status.success(), "RUST_LOG={log:?}: {stderr}");
        assert!(
            !stderr.contains("no API key found"),
            "RUST_LOG={log:?}: {stderr}"
        );
    }
    let elsewhere = tempfile::tempdir().unwrap();
    let out = yobuild(&["check", "agent.toml"], elsewhere.path());
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("agent.toml: no such file in ")
            && stderr.contains(
                ": give the manifest's path (`path/to/agent.toml`), from the folder the agent should work in"
            ),
        "{stderr}"
    );
    let out = yobuild(&["run", "agent.toml", "--once", "--", "hi"], dir.path());
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("yobuild: deepseek/x needs its key in DEEPSEEK_API_KEY")
            && stderr.contains("  what to do: set that variable to your key"),
        "{stderr}"
    );
}

#[test]
fn a_static_check_reads_the_manifest_and_starts_nothing() {
    let dir = project(
        r#"[builtins]
tools = "read-only"
report = ["Done", "Next"]

[app]
id = "alice/notes"
version = "1.0.0"
title = "Notes"
icon = "./icon.png"
needs = ["device.location"]

[[plugin]]
name = "local"
pi = "./ext.ts"
grants = { trust = true }
allow = ["shout"]

[[plugin]]
dsh = "dsh-free-search@0.8.1"
allow = ["research"]

[[mcp]]
name = "remote"
url = "https://mcp.example.com/mcp"
allow = ["fetch"]

[[mcp]]
name = "files"
npm = "@modelcontextprotocol/server-filesystem@1.0.0"
args = ["."]
"#,
        "[]",
    );
    // No Node, npm or home: nothing is installed or started.
    let home = tempfile::tempdir().unwrap();
    let static_check = |args: &[&str]| {
        let out = bin()
            .args(["check", "agent.toml", "--static"])
            .args(args)
            .current_dir(dir.path())
            .env("YOBUILD_HOME", home.path())
            .env("PATH", "/nonexistent")
            .output()
            .unwrap();
        (out.status.code(), text(&out.stdout), text(&out.stderr))
    };
    // The pi file and the icon are not there: each a problem.
    let (code, stdout, stderr) = static_check(&["--json"]);
    assert_eq!(code, Some(1), "{stderr}");
    let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["version"], 7);
    assert_eq!(report["static"], true);
    assert_eq!(report["ok"], false);
    let problems = report["entries"][0]["problems"].to_string();
    assert!(problems.contains("no such file or folder"), "{problems}");
    let problems = report["agent"]["problems"].to_string();
    assert!(
        problems.contains("[app] icon \\\"./icon.png\\\": no such file"),
        "{problems}"
    );

    std::fs::write(dir.path().join("ext.ts"), "export default () => {};\n").unwrap();
    std::fs::write(dir.path().join("icon.png"), "").unwrap();
    let (code, stdout, stderr) = static_check(&["--json"]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["ok"], true);
    let notes = report["agent"]["notes"].to_string();
    assert!(
        notes.contains("it pins packages and") && notes.contains("`run --locked` refuses"),
        "{notes}"
    );
    let entries = report["entries"].as_array().unwrap();
    let said: Vec<(&str, &str, &str, bool)> = entries
        .iter()
        .map(|e| {
            (
                e["name"].as_str().unwrap(),
                e["ecosystem"].as_str().unwrap(),
                e["tier"].as_str().unwrap(),
                e["checkedAlone"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            ("local", "pi", "local", false),
            ("dsh-free-search", "dsh", "container", false),
            ("remote", "http", "remote", false),
            ("files", "stdio", "container", false),
        ]
    );
    assert_eq!(entries[0]["grants"], serde_json::json!(["trust"]));
    assert_eq!(
        entries[0]["tools"],
        serde_json::json!([{ "name": "shout", "kind": "allowed" }])
    );
    assert_eq!(entries[2]["tools"][0]["name"], "remote__fetch");
    let agent = &report["agent"];
    assert_eq!(agent["together"], "static");
    assert_eq!(
        agent["builtins"],
        serde_json::json!({
            "tools": "read-only", "askOwner": false, "report": ["Done", "Next"],
            "facts": false, "scratch": false, "gate": "allow-list"
        })
    );
    assert_eq!(
        agent["app"],
        serde_json::json!({
            "id": "alice/notes", "version": "1.0.0", "title": "Notes",
            "summary": null, "author": null, "icon": "./icon.png",
            "needs": ["device.location"]
        })
    );
    let tools: Vec<&str> = agent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(tools, ["read_file", "list_files", "search"]);
    assert!(agent["tools"][0]["parameters"].is_object());
    assert_eq!(
        std::fs::read_dir(home.path()).unwrap().count(),
        0,
        "nothing written to yobuild's home"
    );
    // As text.
    let (code, stdout, _) = static_check(&[]);
    assert_eq!(code, Some(0));
    assert!(
        stdout.contains("plugin local  pi ")
            && stdout.contains("  read\n  tools: shout (allowed)\n")
            && stdout.contains("  tier: local\n")
            && stdout.contains("agent a: read (static: nothing was started)\n"),
        "{stdout}"
    );
    let (code, _, stderr) = static_check(&["--locked"]);
    assert_eq!(code, Some(1));
    assert!(stderr.contains("--locked and --static"), "{stderr}");

    // What `plan` would refuse from files alone: a plugin's file not
    // there, a stdio server's file not there.
    let manifest = dir.path().join("agent.toml");
    let written = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        format!(
            "{written}\n[[plugin]]\nname = \"own\"\nplugin = \"./tool/t.mjs\"\n\n[[mcp]]\nname = \"gone\"\nnpm = \"./gone.js\"\n"
        ),
    )
    .unwrap();
    let problems =
        |report: &serde_json::Value, at: usize| report["entries"][at]["problems"].to_string();
    let (code, stdout, _) = static_check(&["--json"]);
    assert_eq!(code, Some(1));
    let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(
        problems(&report, 2).contains("plugin own: "),
        "{}",
        problems(&report, 2)
    );
    assert!(
        problems(&report, 5).contains("mcp gone: no such file or folder"),
        "{}",
        problems(&report, 5)
    );

    // A prompt that is not there stops it, as it stops `run`.
    std::fs::write(
        &manifest,
        written.replace("[builtins]", "prompt = \"./gone.md\"\n\n[builtins]"),
    )
    .unwrap();
    let (code, _, stderr) = static_check(&[]);
    assert_eq!(code, Some(1));
    assert!(stderr.contains("gone.md"), "{stderr}");
}

#[tokio::test(flavor = "multi_thread")]
async fn serve_runs_a_programs_tasks_one_at_a_time_as_the_owner_allows() {
    let dir = project(
        "[builtins]\ntools = \"read-only\"\n\n[serve]\napproval = \"ask\"\n",
        r#"[{ "text": "first answer" }, { "text": "second answer" }]"#,
    );
    let args = ["serve", "agent.toml", "--scripted", "script.json"];
    let mut page = web::Page::start(
        dir.path(),
        &args,
        &["--addr", "127.0.0.1:0"],
        std::time::Duration::ZERO,
    )
    .await;
    let (base, page_token) = page.url.split_once("/?t=").unwrap();
    let (base, page_token) = (base.to_owned(), page_token.to_owned());
    let tasks = serve_said(&page).await;
    let token = tasks["token"].as_str().unwrap().to_owned();
    assert_ne!(token, page_token, "the API has a token of its own");
    let runs = format!("{base}/api/runs");
    assert_eq!(tasks["runs"], runs.as_str());
    let client = reqwest::Client::new();
    let post = |body: &str, json: bool, token: &str| {
        let mut request = client.post(&runs).bearer_auth(token).body(body.to_owned());
        if json {
            request = request.header("Content-Type", "application/json");
        }
        request.send()
    };
    let get = |path: &str| {
        client
            .get(format!("{runs}{path}"))
            .bearer_auth(&token)
            .send()
    };
    // Refused before anything is queued: a guess, and the page's token.
    for wrong in ["guess", page_token.as_str()] {
        assert_eq!(
            post(r#"{"task":"x"}"#, true, wrong).await.unwrap().status(),
            403
        );
    }
    // Nor does the API's token open the page's socket.
    let ws = format!("{}/ws?t={token}", base.replace("http://", "ws://"));
    assert!(tokio_tungstenite::connect_async(ws).await.is_err());
    assert_eq!(
        post(r#"{"task":"x"}"#, false, &token)
            .await
            .unwrap()
            .status(),
        415
    );
    assert_eq!(
        post(r#"{"task":" "}"#, true, &token)
            .await
            .unwrap()
            .status(),
        422
    );
    assert_eq!(
        post(r#"{"tasks":"x"}"#, true, &token)
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(get("/t9").await.unwrap().status(), 404);
    assert_eq!(get("/t9?wait=601").await.unwrap().status(), 400);
    // The token also in the query.
    let by_query = client
        .get(format!("{runs}/t9?t={token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(by_query.status(), 404);

    // Two tasks: the first put to the owner and allowed, the second
    // waiting its turn, then blocked.
    let first: serde_json::Value = post(r#"{"task":"one"}"#, true, &token)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        (&first["id"], &first["state"]),
        (&"t1".into(), &"queued".into())
    );
    let second: serde_json::Value = post(r#"{"task":"two"}"#, true, &token)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(second["id"], "t2");
    let asked = page.until("uiRequest").await;
    assert_eq!(asked["request"]["message"], "one", "{asked}");
    let waiting: serde_json::Value = get("/t2").await.unwrap().json().await.unwrap();
    assert_eq!(waiting["state"], "queued", "{waiting}");
    page.send(serde_json::json!({ "type": "uiResponse", "id": asked["id"], "value": "Allow" }))
        .await;
    let done: serde_json::Value = get("/t1?wait=60").await.unwrap().json().await.unwrap();
    assert_eq!(done["state"], "ended", "{done}");
    let entry = &done["entry"];
    assert_eq!(
        (&entry["task"], &entry["outcome"], &entry["report"], &entry["mode"]),
        (
            &"one".into(),
            &"completed".into(),
            &"first answer".into(),
            &"serve".into()
        ),
        "{done}"
    );
    let asked = page.until("uiRequest").await;
    assert_eq!(asked["request"]["message"], "two", "{asked}");
    page.send(serde_json::json!({ "type": "uiResponse", "id": asked["id"], "value": "Block" }))
        .await;
    let blocked: serde_json::Value = get("/t2?wait=60").await.unwrap().json().await.unwrap();
    assert_eq!(
        (&blocked["state"], &blocked["why"]),
        (&"refused".into(), &"the owner blocked it".into()),
        "{blocked}"
    );
    // The first's run, streamed after it ended: its messages, then its
    // status.
    let text = get("/t1/events").await.unwrap().text().await.unwrap();
    let lines: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let kinds: Vec<&str> = lines.iter().map(|l| l["type"].as_str().unwrap()).collect();
    assert_eq!(kinds.first(), Some(&"runStart"), "{text}");
    assert!(kinds.contains(&"event"), "{text}");
    assert_eq!(&kinds[kinds.len() - 2..], ["runEnd", "task"], "{text}");
    assert_eq!(lines.last().unwrap()["task"]["id"], "t1");
    // Where a program finds the API: written for this user only, gone at
    // the end.
    let said = std::fs::read_dir(format!("{CACHE}/serve"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            std::fs::read_to_string(p)
                .unwrap_or_default()
                .contains(&token)
        })
        .expect("the serve file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&said).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let found: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&said).unwrap()).unwrap();
    assert_eq!(found["runs"], runs.as_str());
    let (code, stderr) = page.interrupt();
    assert_eq!(code, Some(0), "{stderr}");
    assert!(!said.exists(), "{}", said.display());
}

/// The `tasks:` line `yobuild serve` prints after the page's URL.
async fn serve_said(page: &web::Page) -> serde_json::Value {
    for _ in 0..100 {
        let said = page.stdout.lock().unwrap().clone();
        if let Some(line) = said.lines().find_map(|l| l.split_once(": tasks: ")) {
            return serde_json::from_str(line.1).unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("no `tasks:` line on stdout");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reset_drops_a_task_sent_behind_the_owners_run_and_the_next_runs_streamed() {
    // The owner's run asks (the gate's question on `rm`), so a task sent
    // meanwhile waits behind it, until the owner resets.
    let dir = project(
        "[serve]\napproval = \"run\"\n",
        r#"[{ "tools": [{ "name": "bash", "arguments": { "command": "rm -rf build" } }] }, { "text": "after the reset" }]"#,
    );
    let args = ["serve", "agent.toml", "--scripted", "script.json"];
    let mut page = web::Page::start(
        dir.path(),
        &args,
        &["--addr", "127.0.0.1:0"],
        std::time::Duration::ZERO,
    )
    .await;
    let tasks = serve_said(&page).await;
    let (runs, token) = (
        tasks["runs"].as_str().unwrap().to_owned(),
        tasks["token"].as_str().unwrap().to_owned(),
    );
    let client = reqwest::Client::new();
    let post = |task: &str| {
        client
            .post(&runs)
            .bearer_auth(&token)
            .json(&serde_json::json!({ "task": task }))
            .send()
    };
    let get = |path: &str| {
        client
            .get(format!("{runs}{path}"))
            .bearer_auth(&token)
            .send()
    };
    page.send(serde_json::json!({ "type": "prompt", "text": "the owner's own" }))
        .await;
    page.until("uiRequest").await;
    let sent: serde_json::Value = post("theirs").await.unwrap().json().await.unwrap();
    assert_eq!(sent["id"], "t1");
    // Its events, streamed from before it was sent on.
    let streamed = tokio::spawn(get("/t1/events").await.unwrap().text());
    let mut state = serde_json::Value::Null;
    for _ in 0..100 {
        state = get("/t1").await.unwrap().json().await.unwrap();
        if state["state"] == "sent" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(state["state"], "sent", "{state}");
    page.send(serde_json::json!({ "type": "reset" })).await;
    let dropped: serde_json::Value = get("/t1?wait=30").await.unwrap().json().await.unwrap();
    assert_eq!(
        (&dropped["state"], &dropped["why"]),
        (
            &"refused".into(),
            &"the session was reset before it ran".into()
        ),
        "{dropped}"
    );
    let text = streamed.await.unwrap().unwrap();
    let lines: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 1, "only its status, no other run's: {text}");
    assert_eq!(lines[0]["task"]["state"], "refused", "{text}");

    // The queue goes on: the next one runs, streamed live — its own run's
    // messages only, through its `runEnd`, then its status.
    let next: serde_json::Value = post("again").await.unwrap().json().await.unwrap();
    assert_eq!(next["id"], "t2");
    let streamed = tokio::spawn(get("/t2/events").await.unwrap().text());
    let done: serde_json::Value = get("/t2?wait=60").await.unwrap().json().await.unwrap();
    assert_eq!(
        (&done["state"], &done["entry"]["task"], &done["entry"]["report"]),
        (&"ended".into(), &"again".into(), &"after the reset".into()),
        "{done}"
    );
    let text = streamed.await.unwrap().unwrap();
    let lines: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let kinds: Vec<&str> = lines.iter().map(|l| l["type"].as_str().unwrap()).collect();
    assert_eq!(kinds.first(), Some(&"runStart"), "{text}");
    assert_eq!(&kinds[kinds.len() - 2..], ["runEnd", "task"], "{text}");
    assert!(
        lines[..lines.len() - 1]
            .iter()
            .all(|l| l["run"] == done["run"]),
        "{text}"
    );
    let (code, stderr) = page.interrupt();
    assert_eq!(code, Some(0), "{stderr}");
}

#[test]
fn serve_is_refused_unless_the_manifest_offers_it_on_this_machine() {
    let cases = [
        ("", vec![], "agent.toml has no [serve] table"),
        (
            "[serve]\napproval = \"never\"\n",
            vec![],
            "agent.toml's [serve] approval = \"never\"",
        ),
        (
            "[serve]\napproval = \"run\"\n",
            vec!["--addr", "0.0.0.0:0"],
            "serve listens on this machine only (127.0.0.1 or ::1)",
        ),
        (
            "[serve]\napproval = \"run\"\n\n[frontend]\nweb = true\nphone = true\n",
            vec![],
            "serve listens on this machine only: not with [frontend] phone",
        ),
        (
            "[serve]\napproval = \"run\"\n",
            vec!["hi"],
            "serve: a task is `run`'s",
        ),
        (
            "[serve]\napproval = \"run\"\n",
            vec!["--once"],
            "serve: --once is `run`'s",
        ),
        (
            "[serve]\napproval = \"run\"\n",
            vec!["--web", "127.0.0.1:0"],
            "serve: --web (serve's is --addr) is `run`'s",
        ),
    ];
    for (manifest, args, said) in cases {
        let dir = project(manifest, "[]");
        let mut all = vec!["serve", "agent.toml", "--scripted", "script.json"];
        all.extend(args.iter().copied());
        let out = yobuild(&all, dir.path());
        let stderr = text(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{manifest} {args:?}: {stderr}");
        assert!(stderr.contains(said), "{manifest} {args:?}: {stderr}");
    }
}
