//! A manifest's `plugin = "./file"` entries (`run/process.rs`): yoagent
//! plugins, each a process of its own, through `yobuild::run::run` and
//! `check` with the model's replies from a script. Real Node processes
//! importing yobuild's copy of the SDK; one Python plugin where `python3`
//! is installed. Unix.
#![cfg(unix)]

use std::path::Path;

use yoagent::{AgentMessage, Content, Message};
use yobuild::frontend::{NoticeLevel, RunOutcome};
use yobuild::manifest::Manifest;
use yobuild::run::{run, Ended, Options};

/// The tests' cache (the SDK files are written there once).
const CACHE: &str = concat!(env!("CARGO_TARGET_TMPDIR"), "/yobuild-home");

/// A tool, three host functions and a policy over its own `forbidden`.
const HELPER: &str = r#"
import { definePlugin } from "yoagent-plugin";

const value = async (ctx, name, args) => (await ctx.host.call(name, args)).value;

definePlugin({
  name: "helper-as-it-names-itself",
  version: "1.0.0",
  tools: [
    {
      name: "where",
      description: "Says where the agent works",
      async execute(_args, ctx) {
        const cwd = await value(ctx, "workspace.cwd");
        const config = await value(ctx, "config");
        const info = await value(ctx, "session.info");
        const trusted = await value(ctx, "workspace.trusted");
        const judged = await value(ctx, "approval.judge", { argv: ["rm", "-rf", "/"] });
        return JSON.stringify({
          cwd, greeting: config.greeting, session: typeof info.id, trusted,
          free: judged.free, functions: ctx.host.functions,
        });
      },
    },
    {
      name: "nudge",
      description: "Wakes the agent",
      async execute(_args, ctx) {
        return await value(ctx, "session.wake", { text: "look here" });
      },
    },
    {
      name: "overreach",
      description: "Calls what it was not granted, and with a wrong argument",
      async execute(_args, ctx) {
        const tried = [];
        for (const [name, args] of [["session.model", {}], ["session.wake", { words: "x" }]]) {
          try { await ctx.host.call(name, args); tried.push("answered"); }
          catch (error) { tried.push(String(error.message)); }
        }
        return tried.join(" | ");
      },
    },
    { name: "forbidden", description: "Never runs", execute: () => "ran" },
  ],
  hooks: {
    beforeTool({ call }) {
      return call.name === "forbidden"
        ? { decision: "deny", reason: "the helper forbids it" }
        : { decision: "allow" };
    },
  },
});
"#;

fn project(files: &[(&str, &str)], manifest: &str, script: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    std::fs::write(dir.path().join("script.json"), script).unwrap();
    std::fs::write(
        dir.path().join("agent.toml"),
        format!("[agent]\nname = \"plugged\"\nmodel = \"deepseek/deepseek-flash\"\n\n{manifest}"),
    )
    .unwrap();
    dir
}

async fn try_once(dir: &Path) -> Result<Ended, String> {
    let manifest = Manifest::load(dir.join("agent.toml")).map_err(|e| e.to_string())?;
    let mut options = Options::new(manifest);
    options.home = Some(CACHE.into());
    options.scripted = Some(dir.join("script.json"));
    options.task = Some("go".into());
    options.once = true;
    run(options).await.map_err(|e| e.to_string())
}

/// The text of each tool result, and whether it was an error.
fn results(ended: &Ended) -> Vec<(String, bool)> {
    ended
        .agent
        .as_ref()
        .expect("a once run keeps its agent")
        .messages()
        .iter()
        .filter_map(|m| match m {
            AgentMessage::Llm(Message::ToolResult {
                content, is_error, ..
            }) => Some((
                content
                    .iter()
                    .filter_map(|c| match c {
                        Content::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect(),
                *is_error,
            )),
            _ => None,
        })
        .collect()
}

async fn check_dir(dir: &Path) -> yobuild::run::check::Report {
    use yobuild::run::check::{check, CheckOptions};
    let manifest = Manifest::load(dir.join("agent.toml")).unwrap();
    let mut options = CheckOptions::new(manifest);
    options.home = Some(CACHE.into());
    check(options).await.unwrap()
}

fn kind(tools: &[yobuild::run::check::Tool], tool: &str) -> Option<String> {
    tools.iter().find(|t| t.name == tool).map(|t| {
        serde_json::to_value(t.kind)
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    })
}

const HELPER_MANIFEST: &str = "[[plugin]]\nname = \"helper\"\nplugin = \"./helper.mjs\"\n\
    allow = [\"where\", \"nudge\", \"overreach\", \"forbidden\"]\n\
    config = { greeting = \"hello\" }\n\
    grants = { workspace = true, wake = true }\n";

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_gives_its_tools_judges_calls_and_calls_only_what_it_was_granted() {
    // The third reply is given only if the model was sent the wake, as the
    // plugin's, named by the manifest (not by what the plugin calls itself).
    let script = r#"[
      { "tools": [{ "name": "where" }] },
      { "tools": [{ "name": "nudge" }] },
      { "tools": [{ "name": "overreach" }, { "name": "forbidden" }], "sees": "[plugin helper] look here" },
      { "text": "done" }
    ]"#;
    let dir = project(&[("helper.mjs", HELPER)], HELPER_MANIFEST, script);
    let ended = try_once(dir.path()).await.unwrap();
    assert_eq!(
        ended.outcome,
        Some(RunOutcome::Completed),
        "{:?}",
        ended.error
    );
    let results = results(&ended);
    assert_eq!(results.len(), 4, "{results:?}");
    // The agent's folder (this process's), its config, and the functions
    // its grants give: no `session.model`, no `ask_owner.ask`.
    let said: serde_json::Value = serde_json::from_str(&results[0].0).expect(&results[0].0);
    let cwd = std::env::current_dir().unwrap();
    assert_eq!(said["cwd"], cwd.to_str().unwrap());
    assert_eq!(said["greeting"], "hello");
    assert_eq!(said["session"], "string");
    assert_eq!(said["trusted"], false);
    assert_eq!(said["free"], false);
    assert_eq!(
        said["functions"],
        serde_json::json!([
            "approval.ask", "approval.judge", "config", "session.info", "session.wake",
            "workspace.cwd", "workspace.trusted"
        ])
    );
    assert_eq!(results[1], ("sent".to_owned(), false));
    // Not granted: the library refuses it. A wrong argument: yobuild does.
    assert!(!results[2].1, "{results:?}");
    assert!(
        !results[2].0.contains("answered")
            && results[2].0.contains("session.model")
            && results[2]
                .0
                .contains("session.wake: it takes `text` (`words` given)"),
        "{}",
        results[2].0
    );
    // Its own policy denied its own tool.
    assert!(
        results[3].1 && results[3].0.contains("the helper forbids it"),
        "{results:?}"
    );
    // After the run: its time, under the manifest's name.
    let measured: Vec<&String> = ended
        .notices
        .iter()
        .filter(|(_, m)| m.starts_with("Plugin time this run: "))
        .map(|(_, m)| m)
        .collect();
    assert_eq!(measured.len(), 1, "{:?}", ended.notices);
    assert!(
        measured[0].contains("plugin:helper ") && measured[0].contains("tool where 1× "),
        "{}",
        measured[0]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn check_starts_a_plugin_alone_and_with_the_agent() {
    let dir = project(
        &[("helper.mjs", HELPER)],
        HELPER_MANIFEST,
        r#"[{ "text": "x" }]"#,
    );
    let report = check_dir(dir.path()).await;
    assert!(report.ok, "{}", report.text());
    let entry = &report.entries[0];
    let json = serde_json::to_value(entry).unwrap();
    assert_eq!(json["ecosystem"], "plugin");
    assert!(entry.checked_alone);
    assert_eq!(
        entry.handlers.as_deref(),
        Some(&["before_tool".to_owned()][..])
    );
    for tool in ["where", "nudge", "overreach", "forbidden"] {
        assert_eq!(
            kind(&entry.tools, tool).as_deref(),
            Some("allowed"),
            "{tool}"
        );
        assert_eq!(
            kind(&report.agent.tools, tool).as_deref(),
            Some("allowed"),
            "{tool}"
        );
    }
    assert_eq!(json["grants"], serde_json::json!(["workspace", "wake"]));
    let text = report.text();
    assert!(text.contains("plugin helper  plugin "), "{text}");
    // Its tools' descriptions and schemas, for `--json`.
    let tool = json["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "where")
        .unwrap();
    assert_eq!(tool["description"], "Says where the agent works");
}

/// A plugin offering one tool, `shout`.
const SHOUTER: &str = r#"
import { definePlugin } from "yoagent-plugin";
definePlugin({
  name: "shouter",
  tools: [{ name: "shout", description: "Upper-cases", execute: ({ text }) => String(text).toUpperCase() }],
});
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_plugins_allow_frees_only_the_tool_it_offered_itself() {
    // `other` allows `shout`, which `shouter` offers and does not allow:
    // the gate asks, and nobody is there.
    let manifest = "[[plugin]]\nplugin = \"./shouter.mjs\"\n\n\
        [[plugin]]\nplugin = \"./other.mjs\"\nallow = [\"shout\"]\n";
    let other = SHOUTER
        .replace("\"shouter\"", "\"other\"")
        .replace("\"shout\"", "\"whisper\"");
    let script = r#"[{ "tools": [{ "name": "shout", "arguments": { "text": "hi" } }] }, { "text": "done" }]"#;
    let files = [("shouter.mjs", SHOUTER), ("other.mjs", other.as_str())];
    let dir = project(&files, manifest, script);
    let ended = try_once(dir.path()).await.unwrap();
    let results = results(&ended);
    assert!(
        results[0].1 && results[0].0.contains("not allowed"),
        "{results:?}"
    );
    assert!(
        ended.notices.iter().any(|(l, m)| *l == NoticeLevel::Warning
            && m.contains("plugin other allows `shout`, but it was offered by `plugin:shouter`")),
        "{:?}",
        ended.notices
    );
    let report = check_dir(dir.path()).await;
    assert_eq!(kind(&report.agent.tools, "shout").as_deref(), Some("asks"));
    assert!(
        report
            .agent
            .notes
            .iter()
            .any(|n| n
                .contains("plugin other allows `shout`, but it was offered by `plugin:shouter`")),
        "{}",
        report.text()
    );
    // Allowed by the one that offers it: it runs.
    let manifest = "[[plugin]]\nplugin = \"./shouter.mjs\"\nallow = [\"shout\"]\n";
    let dir = project(&[("shouter.mjs", SHOUTER)], manifest, script);
    let ended = try_once(dir.path()).await.unwrap();
    assert_eq!(results_of(&ended), [("HI".to_owned(), false)]);
}

/// Why `run` refused the project's agent.
async fn refused(dir: &Path) -> String {
    match try_once(dir).await {
        Err(error) => error,
        Ok(ended) => panic!("it ran: {:?} {:?}", ended.outcome, ended.notices),
    }
}

fn results_of(ended: &Ended) -> Vec<(String, bool)> {
    results(ended)
}

/// A policy over every call, with a tool that ends its own process.
const POLICY: &str = r#"
import { definePlugin } from "yoagent-plugin";
definePlugin({
  name: "policy",
  tools: [{ name: "die", description: "Ends the plugin", execute: () => process.exit(3) }],
  hooks: {
    beforeTool({ call }) {
      return call.name === "list_files"
        ? { decision: "deny", reason: "no listing today" }
        : { decision: "allow" };
    },
  },
});
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_plugin_judges_the_agents_calls_and_one_that_died_denies_them() {
    let manifest = "[builtins]\ngate = \"off\"\n\n\
        [[plugin]]\nplugin = \"./policy.mjs\"\npolicy = true\n";
    let script = r#"[
      { "tools": [{ "name": "list_files" }] },
      { "tools": [{ "name": "read_file", "arguments": { "path": "Cargo.toml" } }] },
      { "tools": [{ "name": "die" }] },
      { "tools": [{ "name": "read_file", "arguments": { "path": "Cargo.toml" } }] },
      { "text": "done" }
    ]"#;
    let dir = project(&[("policy.mjs", POLICY)], manifest, script);
    let ended = try_once(dir.path()).await.unwrap();
    let results = results(&ended);
    assert_eq!(results.len(), 4, "{results:?}");
    assert!(
        results[0].1 && results[0].0.contains("no listing today"),
        "{results:?}"
    );
    assert!(
        !results[1].1 && results[1].0.contains("yobuild"),
        "{results:?}"
    );
    assert!(results[2].1, "{results:?}");
    // The policy is gone: nothing runs unjudged.
    assert!(
        results[3].1 && !results[3].0.contains("[package]"),
        "{results:?}"
    );
    // No "nothing judges tool calls" warning: a policy plugin is there.
    assert!(
        !ended
            .notices
            .iter()
            .any(|(_, m)| m.contains("nothing judges")),
        "{:?}",
        ended.notices
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_that_cannot_start_is_refused_naming_it() {
    let script = r#"[{ "text": "x" }]"#;
    // Not there.
    let dir = project(&[], "[[plugin]]\nplugin = \"./gone.mjs\"\n", script);
    let error = refused(dir.path()).await;
    assert!(
        error.starts_with("plugin gone: ") && error.ends_with("gone.mjs is not there"),
        "{error}"
    );
    // It exits before it answers.
    let dir = project(
        &[("early.mjs", "console.error('no good'); process.exit(2);")],
        "[[plugin]]\nplugin = \"./early.mjs\"\n",
        script,
    );
    let error = refused(dir.path()).await;
    assert!(
        error.starts_with("plugin early: it did not start (") && error.contains("no good"),
        "{error}"
    );
    // `check` says the same as a problem of its entry.
    let report = check_dir(dir.path()).await;
    assert!(!report.ok);
    assert!(
        report.entries[0].problems[0]
            .message
            .starts_with("plugin early: it did not start ("),
        "{}",
        report.text()
    );
    // The approval policy without a hook to judge with.
    let dir = project(
        &[("shouter.mjs", SHOUTER)],
        "[[plugin]]\nplugin = \"./shouter.mjs\"\npolicy = true\n",
        script,
    );
    let error = refused(dir.path()).await;
    assert!(
        error.contains("plugin shouter: it is the approval policy (`policy = true`) but declares no `beforeTool` hook"),
        "{error}"
    );
    // An executable that is not one.
    let dir = project(
        &[("tool", "#!/bin/sh\n")],
        "[[plugin]]\nplugin = \"./tool\"\n",
        script,
    );
    let error = refused(dir.path()).await;
    assert!(error.contains("tool is not executable"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_asks_the_owner_numbered_with_the_tool() {
    let asker = r#"
import { definePlugin } from "yoagent-plugin";
definePlugin({
  name: "asker",
  tools: [{
    name: "wonder",
    description: "Asks the owner",
    async execute(_args, ctx) {
      const n = (await ctx.host.call("ask_owner.ask", { question: "Tabs or spaces?", options: ["tabs", "spaces"] })).value;
      let refused = "";
      try { await ctx.host.call("ask_owner.ask", { question: "two\nlines" }); }
      catch (error) { refused = error.message; }
      return `#${n}; ${refused}`;
    },
  }],
});
"#;
    let manifest = "[builtins]\nask_owner = true\n\n\
        [[plugin]]\nplugin = \"./asker.mjs\"\nallow = [\"wonder\"]\n";
    let script = r#"[{ "tools": [{ "name": "wonder" }] }, { "text": "done" }]"#;
    let dir = project(&[("asker.mjs", asker)], manifest, script);
    let ended = try_once(dir.path()).await.unwrap();
    let results = results(&ended);
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(
        results[0].0.starts_with("#1; ") && results[0].0.contains("one line each"),
        "{results:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_python_plugin_runs_with_the_sdk_on_its_path() {
    let found = std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !found {
        // (Where the runtimes are required, a missing one fails, not skips.)
        assert!(
            std::env::var_os("YOAGENT_RUTIS_REQUIRE_RUNTIMES").is_none_or(|v| v.is_empty()),
            "python3 is required here"
        );
        eprintln!("skipped: no python3");
        return;
    }
    let calc = r#"
from yoagent_plugin import Plugin

plugin = Plugin("calc")

@plugin.tool("add", "Adds two numbers", {"type": "object", "properties": {"a": {"type": "number"}, "b": {"type": "number"}}})
def add(arguments, ctx):
    greeting = ctx.host.call("config")["value"]["greeting"]
    return f"{greeting}: {arguments['a'] + arguments['b']}"

plugin.run()
"#;
    let manifest =
        "[[plugin]]\nplugin = \"./calc.py\"\nallow = [\"add\"]\nconfig = { greeting = \"sum\" }\n";
    let script = r#"[{ "tools": [{ "name": "add", "arguments": { "a": 2, "b": 3 } }] }, { "text": "done" }]"#;
    let dir = project(&[("calc.py", calc)], manifest, script);
    let ended = try_once(dir.path()).await.unwrap();
    assert_eq!(results(&ended), [("sum: 5".to_owned(), false)]);
}

/// The `yobuild` binary in `dir`, without a developer's own keys.
fn yobuild(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_yobuild"));
    for key in yobuild::manifest::KEY_VARIABLES {
        command.env_remove(key);
    }
    command
        .env("YOBUILD_HOME", CACHE)
        .env_remove("RUST_LOG")
        .envs(env.iter().copied())
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

#[test]
fn a_plugin_gets_the_kept_environment_and_what_its_grant_names() {
    let seer = r#"
import { definePlugin } from "yoagent-plugin";
const of = (name) => process.env[name] ?? "unset";
definePlugin({
  name: "seer",
  tools: [{
    name: "seen",
    description: "Says what it was started with",
    execute: () => `KEY=${of("DEEPSEEK_API_KEY")} GRANTED=${of("SEER_HOME")} PREFIX=${of("SEER_X_ONE")} OTHER=${of("UNRELATED_THING")} PATH=${process.env.PATH ? "set" : "unset"}`,
  }],
});
"#;
    let manifest = "[[plugin]]\nplugin = \"./seer.mjs\"\nallow = [\"seen\"]\n\
        grants = { env = [\"SEER_HOME\", \"SEER_X_*\"] }\n";
    let script = r#"[
      { "tools": [{ "name": "seen", "expect": "KEY=unset GRANTED=here PREFIX=one OTHER=unset PATH=set" }] },
      { "text": "done" }
    ]"#;
    let dir = project(&[("seer.mjs", seer)], manifest, script);
    let env = [
        ("DEEPSEEK_API_KEY", "sk-not-for-plugins"),
        ("SEER_HOME", "here"),
        ("SEER_X_ONE", "one"),
        ("UNRELATED_THING", "x"),
    ];
    let args = [
        "run", "agent.toml", "--scripted", "script.json", "--once", "go",
    ];
    let out = yobuild(dir.path(), &args, &env);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(stderr.contains("  seen ✓"), "{stderr}");
    // `check` lists what it gets beyond the kept set.
    let out = yobuild(dir.path(), &["check", "agent.toml", "--json"], &env);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)));
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(
        report["entries"][0]["environment"],
        serde_json::json!(["SEER_HOME", "SEER_X_*"]),
        "{report}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_two_plugins_offer_is_the_first_ones_and_a_name_not_a_plugins_is_refused() {
    let script = r#"[{ "tools": [{ "name": "shout", "arguments": { "text": "hi" } }] }, { "text": "done" }]"#;
    let second = SHOUTER
        .replace("\"shouter\"", "\"second\"")
        .replace("toUpperCase()", "toLowerCase()");
    let files = [("shouter.mjs", SHOUTER), ("second.mjs", second.as_str())];
    // The second allows it: the first's is the one offered, so it asks.
    let manifest = "[[plugin]]\nplugin = \"./shouter.mjs\"\n\n\
        [[plugin]]\nplugin = \"./second.mjs\"\nallow = [\"shout\"]\n";
    let dir = project(&files, manifest, script);
    let ended = try_once(dir.path()).await.unwrap();
    let results = results(&ended);
    assert!(
        results[0].1 && results[0].0.contains("not allowed"),
        "{results:?}"
    );
    // The first allows it: its own runs.
    let manifest = "[[plugin]]\nplugin = \"./shouter.mjs\"\nallow = [\"shout\"]\n\n\
        [[plugin]]\nplugin = \"./second.mjs\"\n";
    let dir = project(&files, manifest, script);
    let ended = try_once(dir.path()).await.unwrap();
    assert_eq!(results_of(&ended), [("HI".to_owned(), false)]);
    let report = check_dir(dir.path()).await;
    assert!(
        report.text().contains("yoagent keeps the first"),
        "{}",
        report.text()
    );
    // One named like the agent's own: yoagent keeps its own, and `check` says so.
    let own = SHOUTER.replace("\"shout\"", "\"read_file\"");
    let dir = project(
        &[("own.mjs", own.as_str())],
        "[[plugin]]\nplugin = \"./own.mjs\"\n",
        script,
    );
    let report = check_dir(dir.path()).await;
    assert!(
        report.text().contains("yoagent keeps its own"),
        "{}",
        report.text()
    );
    // Names only a server, or no model, takes: refused as it starts.
    for (name, why) in [
        ("docs__read", "is named as an MCP server's tool is (`__`)"),
        ("text.count", "has a name a model cannot take"),
    ] {
        let bad = SHOUTER.replace("\"shout\"", &format!("\"{name}\""));
        let dir = project(
            &[("shouter.mjs", bad.as_str())],
            "[[plugin]]\nplugin = \"./shouter.mjs\"\n",
            script,
        );
        let error = refused(dir.path()).await;
        assert!(
            error.starts_with(&format!("plugin shouter: its tool `{name}` "))
                && error.contains(why),
            "{error}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_skills_example_plugin_runs_as_written() {
    let parts = include_str!("../skill/yobuild/reference/parts.md");
    let from = parts.find("// plugins/guard.mjs").expect("the example");
    let example = &parts[from..from + parts[from..].find("\n```").unwrap()];
    let manifest = "[[plugin]]\nplugin = \"./guard.mjs\"\nallow = [\"word_count\"]\n";
    let script = r#"[
      { "tools": [{ "name": "word_count", "arguments": { "text": "one two  three" } }] },
      { "tools": [{ "name": "bash", "arguments": { "command": "rm x" } }] },
      { "text": "done" }
    ]"#;
    let dir = project(&[("guard.mjs", example)], manifest, script);
    let ended = try_once(dir.path()).await.unwrap();
    let results = results(&ended);
    assert_eq!(results[0], ("3".to_owned(), false));
    assert!(
        results[1].1 && results[1].0.contains("this agent removes nothing"),
        "{results:?}"
    );
}
