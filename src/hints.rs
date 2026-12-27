//! What to do about a failure (design §11, "Making failures actionable"):
//! one table, a pattern of the message → the fix, each hint scoped to
//! where its message is seen, so a fix is never given for another kind of
//! failure. Patterns are the messages' own fixed parts (yoagent's
//! `[Agent stopped: …]` and `[Extension failed: …]` markers included),
//! matched as written. Each hint has an id that the skill's
//! `reference/failures.md` names in a hint comment; a test keeps the two
//! in step both ways, and each hint is tested against the message as the
//! code makes it.

/// Where a message is seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    /// How a run ended `Stopped` (its error).
    Stop,
    /// How a run ended `Error` or `Rejected` (its error).
    Fail,
    /// A tool call refused (its result), which does not end the run.
    Call,
    /// A plugin refused at start: `check`'s problems, `run`'s refusals and
    /// its "A plugin stopped" Notices.
    Start,
}

/// One failure's fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hint {
    /// Named in `skill/yobuild/reference/failures.md`.
    pub id: &'static str,
    pub scope: Scope,
    /// The fixed text the message holds (matched as written).
    pub pattern: &'static str,
    pub fix: &'static str,
}

/// The fixes, most specific first within a scope (the first match wins).
pub(crate) const HINTS: &[Hint] = &[
    // How runs end: stopped.
    Hint {
        id: "max-turns",
        scope: Scope::Stop,
        pattern: "[Agent stopped: Max turns reached",
        fix: "send \"continue\" (a new run, with fresh limits; not under --once, which ends after one run), or raise [limits] max_turns",
    },
    Hint {
        id: "max-tokens",
        scope: Scope::Stop,
        pattern: "[Agent stopped: Max tokens reached",
        fix: "send \"continue\" (a new run, with fresh limits; not under --once), or raise [limits] max_tokens",
    },
    Hint {
        id: "max-duration",
        scope: Scope::Stop,
        pattern: "[Agent stopped: Max duration reached",
        fix: "send \"continue\" (a new run, with fresh limits; not under --once), or raise [limits] max_minutes",
    },
    Hint {
        id: "session-budget",
        scope: Scope::Stop,
        pattern: "[Agent stopped: session budget of",
        fix: "\"continue\" stops again at once (the session's total stays spent): restart without --resume, which starts a new conversation (a resumed one keeps its spend), or raise [limits] session_budget_usd",
    },
    Hint {
        id: "budget",
        scope: Scope::Stop,
        pattern: "[Agent stopped: budget of",
        fix: "send \"continue\" (each run has its own budget; not under --once), or raise [limits] budget_usd",
    },
    Hint {
        id: "loop",
        scope: Scope::Stop,
        pattern: "[Agent stopped: repeated tool call",
        fix: "change the prompt, or what the tool returns, so the agent does not call it the same way again; then send \"continue\"",
    },
    // How runs end: failed or rejected.
    Hint {
        id: "report",
        scope: Scope::Fail,
        pattern: "[Extension failed: report] the answer was still not accepted after",
        fix: "the last answer must name every [builtins] report section (anywhere, any case): a model that follows the prompt better, fewer and plainer sections, or remove report; a scripted run's last reply must name them",
    },
    Hint {
        id: "task-failed",
        scope: Scope::Fail,
        pattern: "the run ended unexpectedly: the agent task failed",
        fix: "the agent loop failed: the log says why; restart",
    },
    Hint {
        id: "host-down",
        scope: Scope::Fail,
        pattern: "input rejected: the plugin host is not running",
        fix: "the plugin host shut down: restart",
    },
    Hint {
        id: "auth",
        scope: Scope::Fail,
        pattern: "Auth error: ",
        fix: "the model's provider refused the key: check its variable (yobuild names it when missing) and that the key is valid for this model",
    },
    Hint {
        id: "rate-limited",
        scope: Scope::Fail,
        pattern: "Rate limited",
        fix: "the model's provider is rate-limiting (or out of capacity): wait, then send again",
    },
    // A tool call refused (the run goes on).
    Hint {
        id: "no-policy",
        scope: Scope::Call,
        pattern: "no plugin policy is loaded to judge this call",
        fix: "the policy plugin went away mid-session, so every call is denied: restart; the Error notice \"A plugin stopped: …\" and the log say why",
    },
    Hint {
        id: "handler-gone",
        scope: Scope::Call,
        pattern: "its plugin unloaded",
        fix: "a plugin's runtime died or it was unloaded: restart; the log says why",
    },
    Hint {
        id: "policy-timeout",
        scope: Scope::Call,
        pattern: "did not answer `before_tool` within",
        fix: "the policy plugin took longer than its wait (330 s): answer its question sooner; the plugin may hang",
    },
    Hint {
        id: "handler-failed",
        scope: Scope::Call,
        pattern: "a required plugin handler failed this run",
        fix: "a plugin's hook failed, so its calls are denied this run: the log says which; run yobuild check",
    },
    Hint {
        id: "host-down-call",
        scope: Scope::Call,
        pattern: "the plugin host is not running",
        fix: "the plugin host shut down: restart",
    },
    // `load_plugin`'s refusals the owner can lift (run/load.rs).
    Hint {
        id: "load-too-new",
        scope: Scope::Call,
        pattern: "is not loadable: no version was published",
        fix: "every version is newer than [extend] min_age_days: wait, or lower min_age_days (0 turns the guard off)",
    },
    Hint {
        id: "load-max-loads",
        scope: Scope::Call,
        pattern: "as many as it may ([extend] max_loads",
        fix: "raise [extend] max_loads (up to 5) and restart, or add the one you need to agent.toml (the [[mcp]] or [[plugin]] block the session printed)",
    },
    Hint {
        id: "load-max-attempts",
        scope: Scope::Call,
        pattern: "calls are spent ([extend] max_attempts",
        fix: "raise [extend] max_attempts (up to 10) and restart",
    },
    Hint {
        id: "load-name-in-use",
        scope: Scope::Call,
        pattern: "is in use by another plugin or server: pass another `name`",
        fix: "the agent can pass another `name`; or rename the manifest's entry of that name",
    },
    Hint {
        id: "load-remote-refused",
        scope: Scope::Call,
        pattern: "and offers no sign-in: it needs a credential yobuild was not given",
        fix: "set the server's key in an environment variable and name that variable at the credential question (load it again)",
    },
    Hint {
        id: "load-remote-unlisted",
        scope: Scope::Call,
        pattern: "it needs a credential its registry entry lists no header for",
        fix: "the MCP registry describes no header for its key: add it to agent.toml as an [[mcp]] entry with the `headers` its documentation names, the key read from an environment variable",
    },
    Hint {
        id: "load-remote-key-refused",
        scope: Scope::Call,
        pattern: "refused the credential it was sent (HTTP 401)",
        fix: "check that the variable you named holds the server's current key, then let the agent load it again",
    },
    Hint {
        id: "load-remote-forbidden",
        scope: Scope::Call,
        pattern: "refused yobuild's request (HTTP 403)",
        fix: "the server does not let this in: check the key's or the account's access with its provider",
    },
    // A remote server's sign-in (run/oauth.rs `Refusal::for_agent`, said
    // by run/load/remote.rs).
    Hint {
        id: "signin-no-pkce",
        scope: Scope::Call,
        pattern: "its sign-in offers no PKCE, which yobuild requires",
        fix: "yobuild signs in only with PKCE (S256), which this server's sign-in does not offer: it cannot be signed in; find another server",
    },
    Hint {
        id: "signin-no-registration",
        scope: Scope::Call,
        pattern: "its sign-in offers no way for yobuild to register",
        fix: "its sign-in takes no new clients (dynamic registration), which yobuild needs: it cannot be signed in yet",
    },
    Hint {
        id: "signin-other-site",
        scope: Scope::Call,
        pattern: "its sign-in is not on its own site, which a server the agent found must keep to",
        fix: "a server the agent finds must sign in on its own site; if you trust both, write it in agent.toml yourself as an [[mcp]] with `auth = \"oauth\"`, which may sign in anywhere",
    },
    Hint {
        id: "signin-cancelled",
        scope: Scope::Call,
        pattern: "the owner cancelled the sign-in",
        fix: "nothing, if meant: it is not proposed again this session",
    },
    Hint {
        id: "signin-timed-out",
        scope: Scope::Call,
        pattern: "nobody signed in in time",
        fix: "when it is loaded again, open the sign-in's link (on the page, or in the terminal) and finish within 10 minutes",
    },
    Hint {
        id: "signin-ended",
        scope: Scope::Call,
        pattern: "its sign-in ended: it is not signed in again this session",
        fix: "its token could not be renewed, or the server asked for another sign-in: start yobuild again and let the agent load it again to sign in anew",
    },
    // Refused at start (check, run, and plugins stopping later).
    Hint {
        id: "shadowed-builtin",
        scope: Scope::Start,
        pattern: "is named like yoagent's built-in",
        fix: "this pi extension's tool cannot run beside yoagent's own of that name: choose another plugin",
    },
    Hint {
        id: "dsh-services",
        scope: Scope::Start,
        pattern: "DSH plugins wait for services nobody provides",
        fix: "set [dsh] host_services = true for DSH's own services, or add the DSH plugin the hint names as a [[plugin]]",
    },
    Hint {
        id: "dsh-host",
        scope: Scope::Start,
        pattern: "the DSH host did not start: ",
        fix: "the DSH host (loaded for DSH plugins' grants) waits for what it names, or provides no host (its log says why): reinstall the DSH runtime the error names: delete the folder holding its `.yobuild-installed` (the one named, or the one above it, for yobuild's own `adapters` runtime), and yobuild installs it again; else drop the DSH plugins' grants",
    },
    Hint {
        id: "nothing-provides",
        scope: Scope::Start,
        pattern: "row provides it",
        fix: "the plugin injects a service no plugin provides: add the plugin that provides it, or remove the inject",
    },
    Hint {
        id: "no-judge",
        scope: Scope::Start,
        pattern: "from the policy plugin's row",
        fix: "the policy plugin never registered a handler judging calls: it must inject `yoagent` and register one with `before_tool`; or take `policy = true` off",
    },
    Hint {
        id: "not-together",
        scope: Scope::Start,
        pattern: "registered its handlers alone, but none with the other plugins",
        fix: "it conflicts with another plugin: check them in pairs to find which",
    },
    Hint {
        id: "stops-at-first",
        scope: Scope::Start,
        pattern: "a run would stop at its first request",
        fix: "a plugin stops every run before the model is asked: its reason says why",
    },
    Hint {
        id: "load-failed",
        scope: Scope::Start,
        pattern: "plugins failed to load",
        fix: "the plugin threw while it loaded: its error says why",
    },
    Hint {
        id: "row-failed",
        scope: Scope::Start,
        pattern: " (failed): plugin failed: ",
        fix: "the plugin threw while it loaded: its error says why",
    },
    Hint {
        id: "terminal-ui",
        scope: Scope::Start,
        pattern: "the terminal UI stopped",
        fix: "the terminal UI's process ended: what it printed as it ended is on the screen, above this line; start the agent again",
    },
    Hint {
        id: "plugin-failed",
        scope: Scope::Start,
        pattern: "stopped: plugin `",
        fix: "the plugin failed, stopped or could not load: its error says why; the log has more",
    },
    Hint {
        id: "runtime-down",
        scope: Scope::Start,
        pattern: "runtime is not running (its plugins wait",
        fix: "the plugin runtime died: the log says why; restart",
    },
    Hint {
        id: "cannot-start",
        scope: Scope::Start,
        // `frontend::host::startable`'s words only, which name yobuild: rutis
        // says its own spawn failures as "cannot start X: …", whose cause
        // may be anything (the terminal not there), and a plugin's or
        // server's own text may say a program "cannot be started".
        pattern: "yobuild cannot start ",
        fix: "the program a stdio MCP server or a plugin runtime (Node) runs is missing, not executable for you, or behind a folder you cannot search: fix the server's path or the permissions, install its package again, or install Node",
    },
    Hint {
        id: "no-node-version",
        scope: Scope::Start,
        // `runtime::node_and_npm`'s, before anything uses Node or npm.
        pattern: "yobuild needs Node 22.19+ and npm 11.19+: found ",
        fix: "Node 22 brings npm 10: update npm (`npm install -g npm@latest`); for an older Node, install Node 22.19 or later; then make them the `node` and `npm` on PATH",
    },
    Hint {
        id: "runtime-install",
        scope: Scope::Start,
        // `runtime::installed`'s, for yobuild's own runtime files.
        pattern: "installing yobuild's runtime `",
        fix: "the folder it names (under YOBUILD_HOME, else ~/.yobuild) must be writable: check its permissions or free space, delete it, and run again; npm's own message says the rest",
    },
    Hint {
        id: "no-node",
        scope: Scope::Start,
        // rutis's spawn failure for the one cause it can name: no `node`
        // (off unix, where nothing starts through `env`, so `startable`
        // did not look first).
        pattern: "cannot start node: No such file or directory",
        fix: "the plugin runtimes run on Node, which is not on PATH: install Node 22.19 or later",
    },
    Hint {
        id: "no-env",
        scope: Scope::Start,
        pattern: "is not there, and yobuild needs it to start a plugin runtime or stdio MCP server",
        fix: "install `env` at /usr/bin/env, which a minimal image may lack (and /bin/sh, needed for a program whose path holds `=`): yobuild starts every plugin runtime and stdio server through it, with the kept environment",
    },
    Hint {
        id: "no-bwrap",
        scope: Scope::Start,
        pattern: "[sandbox] needs bubblewrap (`bwrap`)",
        fix: "install bubblewrap (`apt install bubblewrap`, `dnf install bubblewrap`, `pacman -S bubblewrap`): `[sandbox]` confines plugins through it on Linux; or leave out [sandbox], and they run unconfined",
    },
    Hint {
        id: "sandbox-cannot-start",
        scope: Scope::Start,
        // `Sandbox::tried`'s on Linux: the tool's name after the prefix.
        pattern: "the sandbox cannot start here: bwrap",
        fix: "bubblewrap needs unprivileged user namespaces, which Ubuntu 23.10 and later restrict through AppArmor: give `bwrap` an AppArmor profile that allows them (a file in /etc/apparmor.d naming /usr/bin/bwrap with `userns,`; Ubuntu ships `bwrap-userns-restrict` as an example), or, for the whole system, `sysctl kernel.apparmor_restrict_unprivileged_userns=0`; in a container, the container must allow them too; or leave out [sandbox], and plugins run unconfined",
    },
    Hint {
        id: "sandbox-cannot-start-macos",
        scope: Scope::Start,
        // `Sandbox::tried`'s on macOS.
        pattern: "the sandbox cannot start here: sandbox-exec",
        fix: "sandbox-exec cannot start inside another sandbox (a coding agent's, an app's): run yobuild outside it; or leave out [sandbox], and plugins run unconfined",
    },
    Hint {
        id: "no-key",
        scope: Scope::Start,
        // `run::check`'s, for the model's key.
        pattern: " needs its key in ",
        fix: "set that variable to your key where you run yobuild (`export NAME=…`); or try the agent without a key on its reply file, `--scripted scripts/demo.json`",
    },
    Hint {
        id: "mcp-no-tools",
        scope: Scope::Start,
        pattern: "the server lists no tools",
        fix: "the MCP server offers nothing: its arguments or its version",
    },
    Hint {
        id: "mcp-allow",
        scope: Scope::Start,
        pattern: "which it does not offer (it offers:",
        fix: "use the server's own tool names in its allow (it lists them)",
    },
];

/// The hint of `scope` for `message`, if one fits.
pub(crate) fn hint(scope: Scope, message: &str) -> Option<&'static Hint> {
    HINTS
        .iter()
        .find(|h| h.scope == scope && message.contains(h.pattern))
}

/// The fix for a stop no hint names: a plugin or an extension stopped the
/// run (yoagent's own stops have hints).
const OTHER_STOP: &str =
    "a plugin stopped the run: its reason says why; send \"continue\" only once that cause is gone";

/// What to do about a run's end: `stopped` (else failed or rejected) with
/// `error`.
pub(crate) fn what_to_do(stopped: bool, error: &str) -> Option<&'static str> {
    match stopped {
        true => Some(hint(Scope::Stop, error).map_or(OTHER_STOP, |h| h.fix)),
        false => hint(Scope::Fail, error).map(|h| h.fix),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yoagent::agent_loop::{AGENT_STOPPED_PREFIX, LOOP_ABORT_PREFIX};
    use yoagent::extension::EXTENSION_FAILED_PREFIX;
    use yoagent::provider::ProviderError;

    /// Each hint's message as the code makes it: from the constant or the
    /// type that makes it where it is exported, else its format copied from
    /// the place named (whose text a test elsewhere checks too).
    fn real() -> Vec<(Scope, String, &'static str)> {
        let stopped = |reason: &str| format!("{AGENT_STOPPED_PREFIX} {reason}]");
        vec![
            // yoagent 0.25.7 context.rs: `Max … reached ({}/{})`.
            (Scope::Stop, stopped("Max turns reached (50/50)"), "max-turns"),
            (Scope::Stop, stopped("Max tokens reached (1000000/1000000)"), "max-tokens"),
            (Scope::Stop, stopped("Max duration reached (600s/600s)"), "max-duration"),
            // yoagent extension.rs: `{name} of ${:.2} spent (${:.4})`.
            (
                Scope::Stop,
                stopped(&format!("{} of $2.00 spent ($2.0100)", crate::run::SESSION_BUDGET)),
                "session-budget",
            ),
            (Scope::Stop, stopped("budget of $1.00 spent ($1.0012)"), "budget"),
            (
                Scope::Stop,
                format!("{LOOP_ABORT_PREFIX} bash was called repeatedly with identical arguments after being asked to change approach.]"),
                "loop",
            ),
            (
                Scope::Fail,
                format!("{EXTENSION_FAILED_PREFIX} report] the answer was still not accepted after 3 continues"),
                "report",
            ),
            (Scope::Fail, crate::frontend::session::TASK_FAILED.to_owned(), "task-failed"),
            // yoagent-rutis host.rs `NOT_RUNNING` (0.7.0 on), extension.rs
            // `input rejected: {NOT_RUNNING}`.
            (
                Scope::Fail,
                "input rejected: the plugin host is not running (shut down, disposed or restarted since the bridge was installed)".into(),
                "host-down",
            ),
            (
                Scope::Fail,
                ProviderError::Auth("HTTP 401 Unauthorized: invalid api key".into()).to_string(),
                "auth",
            ),
            (
                Scope::Fail,
                ProviderError::RateLimited { retry_after_ms: Some(1500) }.to_string(),
                "rate-limited",
            ),
            // yoagent-rutis extension.rs (0.7.0 on): `UNJUDGED`, the handler
            // gone (348), the wait (376), a failed handler (632).
            (Scope::Call, "no plugin policy is loaded to judge this call".into(), "no-policy"),
            (
                Scope::Call,
                "plugin handler `guard` is no longer available: its plugin unloaded".into(),
                "handler-gone",
            ),
            (
                Scope::Call,
                "plugin handler `p` did not answer `before_tool` within 330s".into(),
                "policy-timeout",
            ),
            (
                Scope::Call,
                "a required plugin handler failed this run: plugin handler `p` failed in `before_model`: boom".into(),
                "handler-failed",
            ),
            (
                Scope::Call,
                "the plugin host is not running (shut down, disposed or restarted since the bridge was installed)".into(),
                "host-down-call",
            ),
            // run/load.rs: `limits` and `name`, as `execute` returns them.
            (
                Scope::Call,
                "load_plugin refused it: young is not loadable: no version was published 7 or more days ago (the newest, 1.0.0, on 2026-10-24)".into(),
                "load-too-new",
            ),
            (
                Scope::Call,
                "load_plugin refused it: this session has loaded 2 plugins, as many as it may ([extend] max_loads 2)".into(),
                "load-max-loads",
            ),
            (
                Scope::Call,
                "load_plugin refused it: this session's load_plugin calls are spent ([extend] max_attempts 4)".into(),
                "load-max-attempts",
            ),
            (
                Scope::Call,
                "load_plugin refused it: the name \"eslint\" is in use by another plugin or server: pass another `name` (letters, digits, `-`, `_`)".into(),
                "load-name-in-use",
            ),
            // yobuild: run/load/remote.rs `connect_failed`.
            (
                Scope::Call,
                "load_plugin refused it: io.github.upstash/context7 refused yobuild's request (HTTP 401) and offers no sign-in: it needs a credential yobuild was not given (HTTP 401 Unauthorized from server on 'initialize')".into(),
                "load-remote-refused",
            ),
            (
                Scope::Call,
                "load_plugin refused it: io.x/docs refused yobuild's request (HTTP 401) and offers no sign-in: it needs a credential its registry entry lists no header for (HTTP 401)".into(),
                "load-remote-unlisted",
            ),
            (
                Scope::Call,
                "load_plugin refused it: io.x/docs refused the credential it was sent (HTTP 401) and offers no sign-in (HTTP 401)".into(),
                "load-remote-key-refused",
            ),
            (
                Scope::Call,
                "load_plugin refused it: io.x/docs refused yobuild's request (HTTP 403): it does not let yobuild in without a credential (HTTP 403)".into(),
                "load-remote-forbidden",
            ),
            // yobuild: run/oauth.rs `Refusal::for_agent`, run/load/remote.rs
            // `sign_in_refused` (`<package>: <fixed words>[: …]`).
            (
                Scope::Call,
                format!("load_plugin refused it: io.x/docs: {}", crate::run::oauth::Refusal::agent_words(crate::run::oauth::Why::NoPkce)),
                "signin-no-pkce",
            ),
            (
                Scope::Call,
                format!("load_plugin refused it: io.x/docs: {}", crate::run::oauth::Refusal::agent_words(crate::run::oauth::Why::NoRegistration)),
                "signin-no-registration",
            ),
            (
                Scope::Call,
                format!("load_plugin refused it: io.x/docs: {}", crate::run::oauth::Refusal::agent_words(crate::run::oauth::Why::OtherSite)),
                "signin-other-site",
            ),
            (
                Scope::Call,
                format!("load_plugin refused it: io.x/docs: {}: do not propose io.x/docs again this session", crate::run::oauth::Refusal::agent_words(crate::run::oauth::Why::Cancelled)),
                "signin-cancelled",
            ),
            (
                Scope::Call,
                format!("load_plugin refused it: io.x/docs: {}: it may be proposed again", crate::run::oauth::Refusal::agent_words(crate::run::oauth::Why::TimedOut)),
                "signin-timed-out",
            ),
            (
                Scope::Call,
                // As yoagent 0.26.6 says it (run/load/remote/tests.rs).
                format!("MCP call failed: Transport error: the authorization source failed after HTTP 401 on 'tools/call': Transport error: {}", crate::run::oauth::ENDED),
                "signin-ended",
            ),
            // yobuild: run/check.rs, run.rs, frontend/host.rs.
            (
                Scope::Start,
                "its tool `read_file` is named like yoagent's built-in: `run` refuses it".into(),
                "shadowed-builtin",
            ),
            (
                Scope::Start,
                "`run` would refuse it at start: DSH plugins wait for services nobody provides: fs".into(),
                "dsh-services",
            ),
            (
                Scope::Start,
                format!(
                    "`run` would refuse it at start: {}",
                    crate::run::dsh_host_refusal(
                        &["sessionPersistence".into(), "yoagent-dsh-host".into()],
                        std::path::Path::new("/h/plugins/dsh/0123"),
                    )
                    .unwrap()
                ),
                "dsh-host",
            ),
            (
                Scope::Start,
                "`run` would refuse it at start: plugin rows not running: plugin:needy (waiting): waiting for nosuchService (no row provides it)".into(),
                "nothing-provides",
            ),
            // rutis's other words for it: a name close to one provided (a
            // misspelt inject), and one only a disabled row may provide.
            (
                Scope::Start,
                "plugin rows not running: plugin:needy (waiting): waiting for yoagnt (no row provides it; did you mean yoagent?)".into(),
                "nothing-provides",
            ),
            (
                Scope::Start,
                "plugin rows not running: plugin:needy (waiting): waiting for x (no enabled row provides it; rutis-host check says whether a disabled row does)".into(),
                "nothing-provides",
            ),
            (
                Scope::Start,
                "a call judge (before_tool) from the policy plugin's row plugin:lib (does it inject `yoagent`?)".into(),
                "no-judge",
            ),
            (
                Scope::Start,
                "plugin:lib registered its handlers alone, but none with the other plugins".into(),
                "not-together",
            ),
            (Scope::Start, "a run would stop at its first request: no".into(), "stops-at-first"),
            (
                Scope::Start,
                "plugins failed to load: [Failure { id: \"plugin:late\", error: \"plugin failed: Error: boom\" }]".into(),
                "load-failed",
            ),
            // yoagent-rutis rows.rs `RowsNotRunning` (0.7.0 on): a row that
            // failed while `load` waited (`{id} ({state}): {error}`).
            (
                Scope::Start,
                "plugin rows not running: plugin:late (failed): plugin failed: Error: boom".into(),
                "row-failed",
            ),
            (
                Scope::Start,
                "it stopped: plugin `plugin:late` failed: Some(\"boom\")".into(),
                "plugin-failed",
            ),
            (
                Scope::Start,
                "the `dsh` runtime is not running (its plugins wait: plugin:x)".into(),
                "runtime-down",
            ),
            // `frontend::host::startable`'s words, through `run::mcp`.
            (
                Scope::Start,
                "mcp files: yobuild cannot start /p/s.sh: no such file".into(),
                "cannot-start",
            ),
            (
                Scope::Start,
                "yobuild cannot start node: it is not on PATH".into(),
                "cannot-start",
            ),
            // `runtime::node_and_npm`'s, as it makes it.
            (
                Scope::Start,
                crate::runtime::check_versions(&Ok("v20.11.0".into()), &Ok("10.2.4".into()))
                    .unwrap_err(),
                "no-node-version",
            ),
            // `runtime::installed`'s prefix.
            (
                Scope::Start,
                format!(
                    "{} `adapters` in /h/runtime/adapters/x: /h/runtime/adapters: Permission denied",
                    crate::runtime::INSTALLING
                ),
                "runtime-install",
            ),
            // rutis's own spawn failure for a missing `node`
            // (rutis-bridge's `runtime/spawn.rs`: "cannot start {program}:
            // {error}").
            (
                Scope::Start,
                "cannot start node: No such file or directory (os error 2)".into(),
                "no-node",
            ),
            // `frontend::host::env_without`'s.
            (
                Scope::Start,
                format!(
                    "runtime `pi`: {}",
                    crate::frontend::host::no_env(std::path::Path::new("node"), "/usr/bin/env")
                ),
                "no-env",
            ),
            // `sandbox::Tool::here`'s on Linux, and `Sandbox::new`'s trial
            // (bubblewrap's own words after it).
            (Scope::Start, crate::sandbox::NO_BWRAP.into(), "no-bwrap"),
            (
                Scope::Start,
                format!(
                    "{}bwrap exit status: 1: bwrap: setting up uid map: Permission denied",
                    crate::sandbox::CANNOT_START
                ),
                "sandbox-cannot-start",
            ),
            (
                Scope::Start,
                format!(
                    "{}sandbox-exec exit status: 71: sandbox-exec: sandbox_apply: Operation not permitted",
                    crate::sandbox::CANNOT_START
                ),
                "sandbox-cannot-start-macos",
            ),
            // `run::check`'s, as it makes it.
            (
                Scope::Start,
                "deepseek/deepseek-flash needs its key in DEEPSEEK_API_KEY".into(),
                "no-key",
            ),
            (Scope::Start, "mcp files: the server lists no tools".into(), "mcp-no-tools"),
            (
                Scope::Start,
                "mcp files: its `allow` names \"x\", which it does not offer (it offers: y)".into(),
                "mcp-allow",
            ),
            (
                Scope::Start,
                "the terminal UI stopped: plugin `terminal-ui` failed: … (the last run ended Completed)".into(),
                "terminal-ui",
            ),
        ]
    }

    #[test]
    fn each_real_message_gets_its_hint_and_each_hint_a_message() {
        let real = real();
        for (scope, message, id) in &real {
            assert_eq!(hint(*scope, message).map(|h| h.id), Some(*id), "{message}");
        }
        for h in HINTS {
            assert!(
                real.iter().any(|(_, _, id)| *id == h.id),
                "no real message for {}",
                h.id
            );
        }
    }

    #[test]
    fn a_fix_is_given_only_where_its_message_is_seen() {
        // Numbers that hold 401, a port, a stack position: no auth hint.
        for text in [
            "API error: HTTP 400: you requested 140100 tokens",
            "a plugin stopped: plugin `plugin:x` failed: at p.ts:401:3",
            "Network error: 127.0.0.1:40123 connection reset",
            "",
        ] {
            assert_ne!(
                hint(Scope::Fail, text).map(|h| h.id),
                Some("auth"),
                "{text}"
            );
        }
        // A provider's error text inside a check problem: not the model's key.
        assert!(hint(Scope::Start, "mcp api: Auth error: HTTP 401").is_none());
        // rutis's own spawn failure (here the terminal not there), and a
        // server's own words: not a program yobuild looked for.
        assert!(hint(
            Scope::Start,
            "cannot start node: Device not configured (os error 6)"
        )
        .is_none());
        assert!(hint(Scope::Start, "mcp db: cannot start database: locked").is_none());
        // A plugin's own words in a "plugin stopped" Notice: that Notice's
        // hint, not a program yobuild looked for.
        assert_eq!(
            hint(
                Scope::Start,
                "a plugin stopped: plugin `plugin:x` failed: headless browser cannot be started: no display"
            )
            .map(|h| h.id),
            Some("plugin-failed")
        );
        // The session budget before the run's.
        assert_eq!(
            hint(
                Scope::Stop,
                "[Agent stopped: session budget of $2.00 spent ($2.01)]"
            )
            .map(|h| h.id),
            Some("session-budget")
        );
        // A plugin's stop reason that only mentions a budget: no budget hint.
        assert!(hint(
            Scope::Stop,
            "[Agent stopped: the budget of this plugin is low]"
        )
        .is_none());
        // The wrapped timeout: the timeout's fix, not the generic failure.
        assert_eq!(
            hint(Scope::Call, "a required plugin handler failed this run: plugin handler `p` did not answer `before_tool` within 330s").map(|h| h.id),
            Some("policy-timeout")
        );
        // A plugin failing while waiting for a service: the service's fix.
        assert_eq!(
            hint(
                Scope::Start,
                "a plugin stopped: plugin `plugin:x` failed: waiting for y (no row provides it)"
            )
            .map(|h| h.id),
            Some("nothing-provides")
        );
        assert!(hint(Scope::Fail, "Network error: connection reset").is_none());
    }

    #[test]
    fn a_stop_says_what_to_do_and_a_plugins_stop_does_not_say_continue() {
        assert_eq!(
            what_to_do(true, "[Agent stopped: Max turns reached (1/1)]"),
            Some(HINTS[0].fix)
        );
        assert_eq!(
            what_to_do(true, "[Agent stopped: the policy said no]"),
            Some(OTHER_STOP)
        );
        assert_eq!(what_to_do(true, ""), Some(OTHER_STOP));
        assert_eq!(what_to_do(false, "something else"), None);
        let ids: std::collections::HashSet<&str> = HINTS.iter().map(|h| h.id).collect();
        assert_eq!(ids.len(), HINTS.len(), "ids are unique");
    }

    #[test]
    fn the_skills_failures_name_every_hint_and_only_these() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/skill/yobuild/reference/failures.md"
        );
        let text = std::fs::read_to_string(path).expect("the skill's failures.md");
        let marker = "<!-- hint: ";
        let named: Vec<&str> = text
            .match_indices(marker)
            .map(|(at, _)| {
                let rest = &text[at + marker.len()..];
                rest[..rest.find(" -->").expect("a closed marker")].trim()
            })
            .collect();
        for h in HINTS {
            assert!(
                named.contains(&h.id),
                "failures.md does not name hint {}",
                h.id
            );
        }
        for id in &named {
            assert!(
                HINTS.iter().any(|h| h.id == *id),
                "failures.md names {id}, which is no hint"
            );
        }
    }
}
