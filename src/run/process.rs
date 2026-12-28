//! A manifest's `plugin = "./file"` entries: yoagent plugins
//! (`yoagent-plugins`), each a process of its own that speaks the plugin
//! protocol on its standard input and output, and each one yoagent
//! `Extension` in the agent.
//!
//! - **Started** by the file's name ([`Program`]): `node <file>` with
//!   yobuild's copy of the Node SDK importable as `yoagent-plugin`,
//!   `python3 <file>` with the Python SDK on `PYTHONPATH`, else the file
//!   itself. With the kept environment and what its `env` grant passes
//!   (design §12 "Step 5"), inside the sandbox when the manifest has one
//!   (design §17), in a process group of its own, in the agent's folder.
//! - **What it may ask of yobuild** are host functions, granted one by one
//!   from its manifest entry ([`functions`]): the plugin is told their
//!   names as it starts and can call no other. Each answers `{ "value": … }`.
//! - **Whose tool is whose**: [`Offered`] records the tools each plugin
//!   offered each run, so a plugin's `allow` frees a tool only when that
//!   plugin offered it (design §2).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Map, Value as Json};
use yoagent::extension::{
    Extension, ExtensionError, ExtensionMode, InputContext, InputDecision, RunContext, RunHooks,
    RunOutcome, StopContext, StopDecision, ToolOutput, TurnDecision,
};
use yoagent::types::{ToolCallRequest, ToolDecision, TurnContext};
use yoagent::{AgentEvent, AgentTool};
use yoagent_plugins::{Hook, HostCall, HostError, HostFunction, Plugin, PluginOptions};

use super::{host, BoxError};
use crate::builtins::{AskOwner, Question};
use crate::frontend::session::{Session, UI_TIMEOUT};
use crate::manifest::{Manifest, PluginKind, Program};

/// The SDK files, as `sdk/` in the repository holds them.
pub(crate) const SDK_FILES: &[(&str, &[u8])] = &[
    (
        "node/yoagent-plugin.mjs",
        include_bytes!("../../sdk/node/yoagent-plugin.mjs"),
    ),
    (
        "node/yoagent-plugin.d.mts",
        include_bytes!("../../sdk/node/yoagent-plugin.d.mts"),
    ),
    (
        "node/register.mjs",
        include_bytes!("../../sdk/node/register.mjs"),
    ),
    (
        "node/resolve.mjs",
        include_bytes!("../../sdk/node/resolve.mjs"),
    ),
    (
        "python/yoagent_plugin.py",
        include_bytes!("../../sdk/python/yoagent_plugin.py"),
    ),
    // The hooks adapter (`builder/hooks/`): what runs other agents' hook
    // scripts as a plugin of this protocol.
    (
        "hooks/hooks-host.mjs",
        include_bytes!("../../builder/hooks/hooks-host.mjs"),
    ),
    // The DSH host (`builder/dsh/`): a Cordis context for DSH plugins.
    (
        "dsh/dsh-host.mjs",
        include_bytes!("../../builder/dsh/dsh-host.mjs"),
    ),
    // The pi builder's host (`builder/pi/`): what runs the pi adapter as a
    // plugin of this protocol.
    (
        "pi/pi-host.mjs",
        include_bytes!("../../builder/pi/pi-host.mjs"),
    ),
    (
        "pi/rutis-compat.mjs",
        include_bytes!("../../builder/pi/rutis-compat.mjs"),
    ),
];

/// How long a plugin has to answer `initialize`.
const START_TIME: Duration = Duration::from_secs(30);
/// How long a plugin has to exit on its own at the session's end.
const CLOSE_TIME: Duration = Duration::from_secs(3);
/// The runs whose offered tools are remembered.
const RUNS_KEPT: usize = 64;

/// Where the SDK files are for this session: in the cache when there is a
/// home, else in a temporary folder removed when this is dropped.
pub(crate) struct Sdk {
    dir: PathBuf,
    _temp: Option<tempfile::TempDir>,
}

impl Sdk {
    /// The files written under `<home>/runtime/sdk/<hash>/` (once per
    /// yobuild version: a folder there whose files are these is used as it
    /// is), or with no home in a temporary folder.
    pub(crate) fn installed(home: Option<&Path>) -> Result<Sdk, BoxError> {
        let Some(home) = home else {
            let temp = tempfile::Builder::new().prefix("yobuild-sdk-").tempdir()?;
            write_sdk(temp.path())?;
            return Ok(Sdk {
                dir: temp.path().to_owned(),
                _temp: Some(temp),
            });
        };
        let parent = home.join("runtime").join("sdk");
        let dir = parent.join(sdk_hash());
        let whole = SDK_FILES
            .iter()
            .all(|(path, bytes)| std::fs::read(dir.join(path)).is_ok_and(|have| have == *bytes));
        if !whole {
            std::fs::create_dir_all(&parent)
                .map_err(|e| format!("yobuild's plugin SDK: {}: {e}", parent.display()))?;
            // Made aside and renamed, so a plugin never imports half a file.
            let partial = tempfile::Builder::new()
                .prefix(".partial-")
                .tempdir_in(&parent)
                .map_err(|e| format!("yobuild's plugin SDK: {}: {e}", parent.display()))?;
            write_sdk(partial.path())?;
            if dir.exists() {
                std::fs::remove_dir_all(&dir)
                    .map_err(|e| format!("yobuild's plugin SDK: {}: {e}", dir.display()))?;
            }
            let made = partial.keep();
            if let Err(e) = std::fs::rename(&made, &dir) {
                // Another yobuild made it meanwhile: its files are the same.
                let _ = std::fs::remove_dir_all(&made);
                if !dir.exists() {
                    return Err(format!("yobuild's plugin SDK: {}: {e}", dir.display()).into());
                }
            }
        }
        Ok(Sdk { dir, _temp: None })
    }
}

fn write_sdk(dir: &Path) -> Result<(), BoxError> {
    for (path, bytes) in SDK_FILES {
        let file = dir.join(path);
        let wrote = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&file, bytes));
        wrote.map_err(|e| format!("yobuild's plugin SDK: {}: {e}", file.display()))?;
    }
    Ok(())
}

fn sdk_hash() -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for (path, bytes) in SDK_FILES {
        hash.update(path.as_bytes());
        hash.update([0]);
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    hex[..16].to_owned()
}

/// A command: its program, arguments and the variables it sets.
type Started = (PathBuf, Vec<String>, HashMap<String, String>);

/// A plugin file's command: its program, arguments and the variables it
/// sets (`passed`: the value of a variable the plugin's `env` grant hands
/// over, for a path list the SDK's folder is put before).
fn command(
    path: &Path,
    sdk: &Path,
    passed: impl Fn(&str) -> Option<String>,
) -> Result<Started, BoxError> {
    let text = |p: &Path| {
        p.to_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("{}: a path that is not UTF-8", p.display()))
    };
    let file = text(path)?;
    Ok(match Program::of(path) {
        Program::Node => {
            let register = url::Url::from_file_path(sdk.join("node").join("register.mjs"))
                .map_err(|()| format!("{}: not an absolute path", sdk.display()))?;
            (
                PathBuf::from("node"),
                vec!["--import".into(), register.into(), file],
                HashMap::new(),
            )
        }
        Program::Python => {
            let mut paths = vec![text(&sdk.join("python"))?];
            paths.extend(passed("PYTHONPATH").filter(|p| !p.is_empty()));
            let env = HashMap::from([("PYTHONPATH".to_owned(), paths.join(":"))]);
            (PathBuf::from("python3"), vec![file], env)
        }
        Program::Itself => (path.to_owned(), Vec::new(), HashMap::new()),
    })
}

/// The host functions a plugin may be granted, by name.
/// The host functions a pi plugin's host is given (`pi-host.mjs`): pi's
/// dialogs always; the gate's judgement and question with `exec = "gate"`;
/// a wake with `wake`.
pub(crate) fn pi_functions(plugin: &crate::manifest::Plugin) -> Vec<&'static str> {
    let grants = &plugin.grants;
    let mut names = vec!["ui.request", "ui.withdraw"];
    if grants.exec == crate::manifest::ExecGrant::Gate {
        names.extend(["approval.judge", "approval.ask"]);
    }
    if grants.wake {
        names.push("session.wake");
    }
    names
}

pub(crate) const FUNCTIONS: [&str; 9] = [
    "config", "workspace.cwd", "workspace.trusted", "session.info", "session.model",
    "session.wake", "approval.judge", "approval.ask", "ask_owner.ask",
];

/// The host functions `plugin`'s manifest entry grants it: `config`,
/// `workspace.trusted` (false without `trust`), `session.info` and the
/// gate's `approval.judge` / `approval.ask` to any plugin;
/// `workspace.cwd` with `workspace`, `session.model` with `model`,
/// `session.wake` with `wake`, `ask_owner.ask` when the agent asks its
/// owner (`[builtins] ask_owner`).
pub(crate) fn functions(plugin: &crate::manifest::Plugin, ask_owner: bool) -> Vec<&'static str> {
    let grants = &plugin.grants;
    FUNCTIONS
        .into_iter()
        .filter(|name| match *name {
            "workspace.cwd" => grants.workspace,
            "session.model" => grants.model.is_some(),
            "session.wake" => grants.wake,
            "ask_owner.ask" => ask_owner,
            _ => true,
        })
        .collect()
}

/// One host function of one plugin: who calls is the plugin it was granted
/// to (the protocol's own name for the caller is the plugin's word).
struct Function {
    name: &'static str,
    plugin: String,
    host: Arc<host::Host>,
    ask_owner: Option<AskOwner>,
    config: Arc<Map<String, Json>>,
    /// A pi plugin's: its first extension file (how the host services
    /// find a pi plugin) and the session its dialogs are asked in.
    pi: Option<(String, Session)>,
    /// The DSH plugins' process: the session its dialogs are asked in.
    dsh: Option<Session>,
}

/// A call's arguments, an object (or none) holding only `keys`.
fn arguments(name: &str, given: &Json, keys: &[&str]) -> Result<Map<String, Json>, HostError> {
    let given = match given {
        Json::Null => Map::new(),
        Json::Object(map) => map.clone(),
        _ => {
            return Err(HostError::new(format!(
                "{name}: its arguments are an object"
            )))
        }
    };
    match given.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(other) if keys.is_empty() => Err(HostError::new(format!(
            "{name}: it takes no arguments (`{other}` given)"
        ))),
        Some(other) => Err(HostError::new(format!(
            "{name}: it takes {} (`{other}` given)",
            keys.iter()
                .map(|k| format!("`{k}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ))),
        None => Ok(given),
    }
}

#[async_trait::async_trait]
impl HostFunction for Function {
    async fn call(&self, call: HostCall<'_>) -> Result<Json, HostError> {
        if let Some((file, session)) = &self.pi {
            return self.pi(&call, file, session).await;
        }
        if let Some(session) = &self.dsh {
            return self.dsh(&call, session).await;
        }
        let value = match self.name {
            "config" => {
                arguments(call.name, call.arguments, &[])?;
                Json::Object((*self.config).clone())
            }
            "ask_owner.ask" => self.ask_owner(&call)?,
            name => {
                let (service, method, keys): (&str, &str, &[&str]) = match name {
                    "workspace.cwd" => (host::WORKSPACE, "cwd", &[]),
                    "workspace.trusted" => (host::WORKSPACE, "trusted", &[]),
                    "session.info" => (host::SESSION, "info", &[]),
                    "session.model" => (host::SESSION, "model", &[]),
                    "session.wake" => (host::SESSION, "wake", &["text"]),
                    "approval.judge" => (host::APPROVAL, "judge", &["argv", "cwd"]),
                    "approval.ask" => (host::APPROVAL, "ask", &["question", "details"]),
                    other => return Err(HostError::new(format!("no host function `{other}`"))),
                };
                let mut given = arguments(call.name, call.arguments, keys)?;
                // In the service's order; one left out (and all after it)
                // is not passed.
                let mut list: Vec<Json> = keys
                    .iter()
                    .map(|key| given.remove(*key).unwrap_or(Json::Null))
                    .collect();
                while list.last().is_some_and(Json::is_null) {
                    list.pop();
                }
                host::call(&self.host, &self.plugin, service, method, list)
                    .await
                    .map_err(HostError::new)?
            }
        };
        Ok(json!({ "value": value }))
    }
}

impl Function {
    /// A pi plugin's call (`pi-host.mjs`, yobuild's own code): pi's dialogs
    /// through the session, the rest through the host services as the pi
    /// adapter's rows reached them — the extension named by its file.
    async fn pi(
        &self,
        call: &HostCall<'_>,
        file: &str,
        session: &Session,
    ) -> Result<Json, HostError> {
        use super::plugins::{PI_HOST_APPROVAL, PI_HOST_SESSION};
        let take = |keys: &[&str]| -> Result<Vec<Json>, HostError> {
            let mut given = arguments(call.name, call.arguments, keys)?;
            Ok(keys
                .iter()
                .map(|key| given.remove(*key).unwrap_or(Json::Null))
                .collect())
        };
        let file = || Json::String(file.to_owned());
        let value = match self.name {
            "ui.request" => {
                crate::frontend::services::ui(session, "request", take(&["request", "timeoutMs"])?)
                    .await
            }
            "ui.withdraw" => {
                crate::frontend::services::ui(session, "withdraw", take(&["key"])?).await
            }
            "approval.judge" => {
                let mut list = take(&["argv", "cwd"])?;
                if list.last().is_some_and(Json::is_null) {
                    list.pop();
                }
                host::call_from(&self.host, PI_HOST_APPROVAL, host::APPROVAL, "judge", list).await
            }
            "approval.ask" => {
                let mut list = take(&["question", "details"])?;
                list.push(file());
                host::call_from(&self.host, PI_HOST_APPROVAL, host::APPROVAL, "ask", list).await
            }
            "session.wake" => {
                let mut list = take(&["text"])?;
                list.push(file());
                host::call_from(&self.host, PI_HOST_SESSION, host::SESSION, "wake", list).await
            }
            other => Err(format!("no host function `{other}`")),
        }
        .map_err(HostError::new)?;
        Ok(json!({ "value": value }))
    }

    /// A call of the DSH plugins' process (`dsh-host.mjs`, yobuild's own
    /// code): the frontend's dialogs through the session, the host
    /// services as the DSH host's row reached them.
    async fn dsh(&self, call: &HostCall<'_>, session: &Session) -> Result<Json, HostError> {
        let take = |keys: &[&str]| -> Result<Vec<Json>, HostError> {
            let mut given = arguments(call.name, call.arguments, keys)?;
            Ok(keys
                .iter()
                .map(|key| given.remove(*key).unwrap_or(Json::Null))
                .collect())
        };
        let ui = crate::frontend::services::ui;
        let row = host::DSH_HOST_ROW;
        let value = match self.name {
            "ui.request" => ui(session, "request", take(&["request", "timeoutMs"])?).await,
            "ui.withdraw" => ui(session, "withdraw", take(&["key"])?).await,
            "ui.frontends" => ui(session, "frontends", take(&[])?).await,
            "session.info" => {
                host::call_from(&self.host, row, host::SESSION, "info", take(&[])?).await
            }
            "session.wake" => {
                host::call_from(&self.host, row, host::SESSION, "wake", take(&["text"])?).await
            }
            "workspace.cwd" => {
                host::call_from(&self.host, row, host::WORKSPACE, "cwd", take(&[])?).await
            }
            other => Err(format!("no host function `{other}`")),
        }
        .map_err(HostError::new)?;
        Ok(json!({ "value": value }))
    }

    /// `ask_owner.ask { question, why?, options? }`: `#N` at once; the
    /// answer reaches the agent as steering, named as this plugin's.
    fn ask_owner(&self, call: &HostCall<'_>) -> Result<Json, HostError> {
        let refused = |why: String| HostError::new(format!("ask_owner.ask: {why}"));
        let Some(ask) = &self.ask_owner else {
            return Err(refused(
                "this agent does not ask its owner ([builtins] ask_owner is off)".into(),
            ));
        };
        let given = match call.arguments {
            Json::Object(_) => call.arguments.clone(),
            _ => return Err(refused("its arguments are an object".into())),
        };
        let question = Question::from_json(&given).map_err(refused)?;
        // The agent is told the answer as `[Owner's answer to #N]
        // <question>\n<answer>`: more lines could read as the owner's.
        // (Any control character, and Unicode's line and paragraph breaks.)
        let lines = |text: &str| {
            text.contains(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        };
        if lines(question.question()) || question.options().iter().any(|o| lines(o)) {
            return Err(refused(
                "a plugin's question and options are one line each (`why` may have more)".into(),
            ));
        }
        let question = question.asked_by("plugin", &self.plugin).map_err(refused)?;
        if ask.session().is_closed() {
            return Err(refused("the session has ended".into()));
        }
        let n = ask.ask(question);
        tracing::info!("plugin {} asked the owner #{n}", self.plugin);
        Ok(json!(n))
    }
}

/// The tools each plugin offered each run, as its hooks' `tools` gave
/// them: the first plugin (in the manifest's order) to offer a name is the
/// one yoagent keeps it from.
#[derive(Default)]
pub(crate) struct Offered(Mutex<VecDeque<(String, String, HashSet<String>)>>);

impl Offered {
    pub(super) fn record(&self, run: &str, plugin: &str, tools: HashSet<String>) {
        let mut runs = self.0.lock().unwrap_or_else(|e| e.into_inner());
        runs.push_back((run.to_owned(), plugin.to_owned(), tools));
        // The oldest run's records go, whole, past `RUNS_KEPT` runs.
        let distinct = |runs: &VecDeque<(String, String, HashSet<String>)>| {
            runs.iter()
                .map(|(r, ..)| r.as_str())
                .collect::<HashSet<_>>()
                .len()
        };
        while distinct(&runs) > RUNS_KEPT {
            let Some((oldest, ..)) = runs.pop_front() else {
                break;
            };
            runs.retain(|(r, ..)| *r != oldest);
        }
    }

    /// The plugin (its manifest name) that offered `tool` in `run`.
    pub(crate) fn by(&self, run: &str, tool: &str) -> Option<String> {
        let runs = self.0.lock().unwrap_or_else(|e| e.into_inner());
        runs.iter()
            .find(|(r, _, tools)| r == run && tools.contains(tool))
            .map(|(_, plugin, _)| plugin.clone())
    }
}

/// One plugin as the agent's extension: the library's, named as the
/// manifest names it, recording the tools it offers each run.
pub(crate) struct Owned {
    /// As the extension is named: the manifest row's label.
    name: String,
    /// The plugin's manifest name.
    plugin_name: String,
    plugin: Plugin,
    offered: Arc<Offered>,
}

#[async_trait::async_trait]
impl Extension for Owned {
    fn name(&self) -> &str {
        &self.name
    }

    fn mode(&self) -> ExtensionMode {
        self.plugin.mode()
    }

    fn filters_tool_output(&self) -> bool {
        self.plugin.filters_tool_output()
    }

    fn rechecks_modified_calls(&self) -> bool {
        self.plugin.rechecks_modified_calls()
    }

    async fn start_run(&self, run: &RunContext<'_>) -> Result<Box<dyn RunHooks>, ExtensionError> {
        Ok(Box::new(Recorded {
            inner: self.plugin.start_run(run).await?,
            name: self.plugin_name.clone(),
            offered: self.offered.clone(),
        }))
    }
}

struct Recorded {
    inner: Box<dyn RunHooks>,
    name: String,
    offered: Arc<Offered>,
}

#[async_trait::async_trait]
impl RunHooks for Recorded {
    async fn tools(&mut self, run: &RunContext<'_>) -> Vec<Arc<dyn AgentTool>> {
        let mut tools = self.inner.tools(run).await;
        // One it names for this run only is checked as those it started
        // with were: left out, said in the log.
        tools.retain(|tool| match tool_problem(tool.name()) {
            Some(problem) => {
                tracing::warn!("plugin {}: {problem}: it is not offered", self.name);
                false
            }
            None => true,
        });
        let names = tools.iter().map(|t| t.name().to_owned()).collect();
        self.offered.record(run.run_id, &self.name, names);
        tools
    }

    async fn on_input(&mut self, input: &InputContext<'_>) -> InputDecision {
        self.inner.on_input(input).await
    }

    async fn before_model(&mut self, turn: &TurnContext<'_>) -> TurnDecision {
        self.inner.before_model(turn).await
    }

    async fn before_tool(&self, call: &ToolCallRequest<'_>) -> ToolDecision {
        self.inner.before_tool(call).await
    }

    async fn after_tool(
        &self,
        call: &ToolCallRequest<'_>,
        output: &mut ToolOutput,
    ) -> Result<(), ExtensionError> {
        self.inner.after_tool(call, output).await
    }

    async fn on_stop(&mut self, stop: &StopContext<'_>) -> StopDecision {
        self.inner.on_stop(stop).await
    }

    fn on_event(&self, event: &AgentEvent) {
        self.inner.on_event(event)
    }

    fn take_failure(&self) -> Option<String> {
        self.inner.take_failure()
    }

    async fn finish(&mut self, outcome: &RunOutcome) {
        self.inner.finish(outcome).await
    }
}

/// Why a plugin may not offer a tool of this name, if so: a name a model
/// cannot take, or one shaped as an MCP server's (`<server>__<tool>`:
/// those are their servers' — a server's `allow` frees them by name).
pub(crate) fn tool_problem(name: &str) -> Option<String> {
    let shown: String = name.chars().take(80).collect();
    if !super::tool_name(name) {
        return Some(format!(
            "its tool `{shown}` has a name a model cannot take (1 to 64 letters, digits, `_`, `-`)"
        ));
    }
    name.contains("__").then(|| {
        format!("its tool `{shown}` is named as an MCP server's tool is (`__`): only a server offers such a name")
    })
}

/// A plugin's label where yobuild names it: its manifest row's, as a
/// rutis plugin's is (`plugin:<name>`).
pub(crate) fn label(name: &str) -> String {
    match name == DSH {
        true => "dsh".to_owned(),
        false => super::plugins::row_id(name),
    }
}

/// The one process every DSH plugin of a manifest runs in (design §19,
/// step F): no manifest plugin can have this name.
pub(crate) const DSH: &str = "(dsh)";

/// The process a manifest plugin's tools come from, as [`Offered`] names
/// it: its own, or the DSH plugins' one.
pub(crate) fn runs_as(plugin: &crate::manifest::Plugin) -> &str {
    match plugin.kind {
        PluginKind::Dsh(_) => DSH,
        _ => &plugin.name,
    }
}

/// A folder for start files: under the cache's home, which no confined
/// plugin can write (the sandbox leaves the temp folders writable: there,
/// one plugin could put its own adapter in the file of the next); 0700,
/// removed when dropped. Without a home, a temporary folder.
fn start_folder(home: Option<&Path>) -> Result<tempfile::TempDir, BoxError> {
    let Some(home) = home else {
        return Ok(tempfile::tempdir()?);
    };
    let parent = home.join("runtime").join("starts");
    std::fs::create_dir_all(&parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    // (What a killed yobuild left: named so that the cache's own cleaning
    // takes it, an hour old. A start file is read once, as its plugin
    // starts.)
    crate::install::remove_old_partials(&parent);
    let folder = tempfile::Builder::new()
        .prefix("start.partial-")
        .tempdir_in(&parent)
        .map_err(|e| format!("{}: {e}", parent.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let private = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(folder.path(), private)
            .map_err(|e| format!("{}: {e}", folder.path().display()))?;
    }
    Ok(folder)
}

/// A package the agent loaded itself (`load_plugin`), as its process is
/// told to start it: with its tools only.
pub(crate) enum LoadedStart {
    /// A pi package: the pi adapter's file and its config (no grants).
    Pi { adapter: PathBuf, config: Json },
    /// A DSH package: the DSH folder and the rows, in order.
    Dsh { dir: PathBuf, rows: Vec<Json> },
}

/// A loaded package's process: its plugin, and what it started from (kept
/// while it runs).
pub(crate) struct LoadedPackage {
    pub plugin: Plugin,
    _sdk: Sdk,
    _folder: tempfile::TempDir,
}

/// Starts a loaded package as `name`: yobuild's pi or DSH host in its
/// tools-only mode (`tools: true` in its start file — the package's tools
/// listed once, no hook asked, no host function granted), with the kept
/// environment and nothing passed, confined by `sandbox`, in a process
/// group of its own. Its tools are in `plugin.info()`.
pub(crate) async fn start_loaded(
    name: &str,
    start: LoadedStart,
    sandbox: Option<&crate::sandbox::Sandbox>,
    withheld: &[String],
    home: Option<&Path>,
) -> Result<LoadedPackage, String> {
    let home = home
        .map(Path::to_owned)
        .or_else(|| crate::install::home().ok());
    let sdk = Sdk::installed(home.as_deref()).map_err(|e| e.to_string())?;
    let folder = start_folder(home.as_deref()).map_err(|e| e.to_string())?;
    let (host, told, limit) = match start {
        LoadedStart::Pi { adapter, config } => (
            sdk.dir.join("pi").join("pi-host.mjs"),
            json!({ "name": name, "adapter": adapter, "config": config, "tools": true }),
            START_TIME,
        ),
        LoadedStart::Dsh { dir, rows } => (
            sdk.dir.join("dsh").join("dsh-host.mjs"),
            json!({
                "name": name, "dir": dir, "rows": rows, "wait": DSH_WAIT,
                "loading": DSH_LOADING, "tools": true,
            }),
            DSH_START_TIME,
        ),
    };
    let file = folder.path().join("package.json");
    std::fs::write(&file, told.to_string()).map_err(|e| format!("{}: {e}", file.display()))?;
    let (program, mut args, env) = command(&host, &sdk.dir, |_| None).map_err(|e| e.to_string())?;
    args.push(
        file.to_str()
            .ok_or_else(|| format!("{}: a path that is not UTF-8", file.display()))?
            .to_owned(),
    );
    let (program, args, env) = super::confined(
        sandbox,
        super::without_passing(&program, &args, &env, withheld, &|_: &str| false),
    )
    .map_err(|e| e.to_string())?;
    let mut command = tokio::process::Command::new(program);
    command.args(args).envs(env);
    let options = PluginOptions::new()
        .tools_only()
        .own_process_group(true)
        .with_initialize_timeout(limit);
    let plugin = Plugin::spawn_with(command, options)
        .await
        .map_err(|e| e.to_string())?
        // (A tool may take its time, as a manifest's pi or DSH tool may.)
        .with_tool_timeout(None);
    Ok(LoadedPackage {
        plugin,
        _sdk: sdk,
        _folder: folder,
    })
}

/// A started plugin as a notice names it: `plugin <name>`, or the DSH
/// plugins together.
pub(crate) fn said_name(name: &str) -> String {
    match name == DSH {
        true => "the DSH plugins' process".to_owned(),
        false => format!("plugin {name}"),
    }
}

/// Says why a DSH start was refused, from each waiting row's id and the
/// services it injects that nobody provides (`None`: as the process said).
pub(crate) type DshRefused<'a> = dyn Fn(&[(String, Vec<String>)]) -> Option<String> + Sync + 'a;

/// The DSH plugins of a manifest, as their one process starts them.
pub(crate) struct DshStart {
    /// The DSH folder: where the rows' packages and Cordis resolve.
    pub dir: PathBuf,
    /// The rows, in the order they load: `{ id, name, config }`.
    pub rows: Vec<Json>,
    /// What the launch sets (DSH's home).
    pub env: Vec<(String, String)>,
    /// Services that must exist once the rows started, each with the row
    /// that provides it: the DSH host's, without which every call would
    /// run agentless, the grants unsaid.
    pub needs: Vec<(String, String)>,
}

/// The host functions of the DSH plugins' process (`dsh-host.mjs`): the
/// frontend's dialogs, and the host services the DSH host's rows inject —
/// which refuse what the DSH plugins were not granted.
const DSH_FUNCTIONS: [&str; 6] = [
    "ui.request", "ui.withdraw", "ui.frontends", "session.info", "session.wake", "workspace.cwd",
];

/// How long the DSH rows may wait for the services they inject before the
/// start is refused, in milliseconds (the two looks the bridge's probe
/// took: 1 s, then 3 s).
const DSH_WAIT: u64 = 4000;

/// How long the DSH rows are given while one's `apply` still runs, in
/// milliseconds (the bridge's `LOAD_TIMEOUT`).
const DSH_LOADING: u64 = 60_000;

/// How long the DSH plugins' process has to answer `initialize`: it loads
/// the DSH base and every row first.
const DSH_START_TIME: Duration = Duration::from_secs(90);

/// Why the DSH plugins' process refused to start, when it said which rows
/// wait for which services (`DSH_WAITING <json>` in `error`): each row's id
/// and the services it injects that nobody provides.
pub(crate) fn dsh_waiting(error: &str) -> Option<Vec<(String, Vec<String>)>> {
    #[derive(serde::Deserialize)]
    struct Waiting {
        id: String,
        missing: Vec<String>,
    }
    let (_, rest) = error.split_once("DSH_WAITING ")?;
    let mut values = serde_json::Deserializer::from_str(rest).into_iter::<Vec<Waiting>>();
    let waiting = values.next()?.ok()?;
    Some(waiting.into_iter().map(|w| (w.id, w.missing)).collect())
}

/// One started plugin.
pub(crate) struct Running {
    /// Its manifest name.
    pub name: String,
    pub plugin: Plugin,
    /// Whether its end was said.
    said: bool,
}

/// What starting the manifest's plugins needs.
pub(crate) struct Starting<'a> {
    pub manifest: &'a Manifest,
    pub sandbox: Option<&'a crate::sandbox::Sandbox>,
    pub host: Arc<host::Host>,
    pub ask_owner: Option<AskOwner>,
    /// The cache's home, for the SDK files (none: a temporary folder).
    pub home: Option<&'a Path>,
    /// The pi plugins, each with the pi adapter's config for it
    /// (`Plan::pi_plugins`), and the adapter's folder.
    pub pi: &'a [(String, Json)],
    pub pi_adapter: &'a Path,
    pub session: &'a Session,
    /// The DSH plugins' rows, when the manifest has any.
    pub dsh: Option<DshStart>,
    /// Says a DSH start refused for rows that wait, in the plan's words.
    pub dsh_refused: &'a DshRefused<'a>,
}

/// The manifest's `plugin = …` entries, started.
#[derive(Default)]
pub(crate) struct Processes {
    running: Vec<Running>,
    offered: Arc<Offered>,
    _sdk: Option<Sdk>,
    /// The pi plugins' config files, kept while they run.
    _built: Option<tempfile::TempDir>,
    /// Each pi plugin's label and the folder its process is found by.
    folders: Vec<(String, PathBuf)>,
}

/// The hooks adapter's limit for one hook: past the longest a hook script
/// may have (600 s, its default), which the adapter itself enforces.
const HOOKS_TIME: Duration = Duration::from_secs(630);

/// A hook's limit, as the library's own.
const HOOK_TIME: Duration = Duration::from_secs(30);

/// How long a pi plugin has to exit as the session ends: the pi adapter
/// drains its observers (5 s) before the extensions' `session_shutdown`.
const PI_CLOSE_TIME: Duration = Duration::from_secs(8);

/// How long a pi plugin's extensions have to load ([`load_pi`]).
const PI_LOAD_TIME: Duration = Duration::from_secs(120);

/// Has the pi host of `plugin` load its extensions (`pi-host.mjs`,
/// "Loading"): a run of its own whose input is `word`; why they did not
/// load.
async fn load_pi(plugin: &Plugin, word: &str) -> Result<(), String> {
    use yoagent::extension::RunEnd;
    let cancel = tokio_util::sync::CancellationToken::new();
    let prompt = [yoagent::Message::user(word)];
    let run = RunContext::new("yobuild-load", &prompt, &cancel);
    let mut hooks = plugin
        .start_run(&run)
        .await
        .map_err(|e| format!("its loading run did not start: {e}"))?;
    let prompts = [yoagent::AgentMessage::Llm(prompt[0].clone())];
    let verdict = hooks.on_input(&InputContext::new(word, &prompts)).await;
    hooks
        .finish(&RunOutcome::new(RunEnd::Completed, None))
        .await;
    match verdict {
        InputDecision::Reject(why) => Err(why),
        _ => Ok(()),
    }
}

/// The manifest's `plugin = …` entries, each with its file.
pub(crate) fn files(
    manifest: &Manifest,
) -> impl Iterator<Item = (&crate::manifest::Plugin, &Path)> {
    manifest.plugins.iter().filter_map(|p| match &p.kind {
        PluginKind::Process { path } => Some((p, path.as_path())),
        _ => None,
    })
}

/// Why `path` cannot be started as a plugin, if it surely cannot: not
/// there, a folder, or (run as itself) not executable.
pub(crate) fn not_startable(path: &Path) -> Option<String> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Some(format!("{} is not there", path.display()))
        }
        Err(e) => return Some(format!("{}: {e}", path.display())),
    };
    if !meta.is_file() {
        return Some(format!("{} is not a file", path.display()));
    }
    #[cfg(unix)]
    if Program::of(path) == Program::Itself {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return Some(format!(
                "{} is not executable (chmod +x it, or name it .mjs, .ts or .py to run it with node or python3)",
                path.display()
            ));
        }
    }
    None
}

impl Processes {
    /// Start each `plugin = …` entry, in the manifest's order, and take it
    /// into use (`initialize`). The first that fails ends it, naming the
    /// plugin; those started before are stopped as this is dropped.
    pub(crate) async fn start(starting: Starting<'_>) -> Result<Processes, BoxError> {
        let Starting {
            manifest,
            sandbox,
            host,
            ask_owner,
            home,
            pi,
            pi_adapter,
            session,
            dsh,
            dsh_refused,
        } = starting;
        let hooks = manifest
            .plugins
            .iter()
            .any(|p| matches!(p.kind, PluginKind::Hooks { .. }));
        if files(manifest).next().is_none() && pi.is_empty() && !hooks && dsh.is_none() {
            return Ok(Processes::default());
        }
        // The cache's home when there is one (the binary's), else a
        // temporary folder.
        let home = home
            .map(Path::to_owned)
            .or_else(|| crate::install::home().ok());
        let sdk = Sdk::installed(home.as_deref())?;
        let withheld = super::withheld(manifest);
        let mut processes = Processes {
            running: Vec::new(),
            offered: Arc::default(),
            _sdk: None,
            _built: None,
            folders: Vec::new(),
        };
        let built = match pi.is_empty() && dsh.is_none() {
            true => None,
            // Each pi plugin's start file: under the cache's home, which
            // no confined plugin can write (the sandbox leaves the temp
            // folders writable: there, one plugin could put its own
            // adapter in the file of the next); 0700, removed at the end.
            false => Some(start_folder(home.as_deref())?),
        };
        // In the manifest's order, whatever their kind: a plugin's hooks
        // run in the order the plugins are listed.
        let entries = manifest.plugins.iter().filter_map(|p| match &p.kind {
            PluginKind::Process { path } => Some((p, path.clone(), None)),
            // Other agents' hook scripts: yobuild's hooks adapter, told
            // the hooks file (below).
            PluginKind::Hooks { .. } => {
                Some((p, sdk.dir.join("hooks").join("hooks-host.mjs"), None))
            }
            PluginKind::Pi(_) => pi
                .iter()
                .find(|(name, _)| *name == p.name)
                .map(|(_, config)| (p, sdk.dir.join("pi").join("pi-host.mjs"), Some(config))),
            // Every DSH plugin runs in one process (below).
            PluginKind::Dsh(_) => Some((p, sdk.dir.join("dsh").join("dsh-host.mjs"), None)),
            _ => None,
        });
        let mut dsh = dsh;
        for (plugin, path, pi_config) in entries {
            let path = path.as_path();
            // The DSH plugins' one process, where the first of them stands.
            let dsh_now = match &plugin.kind {
                PluginKind::Dsh(_) => match dsh.take() {
                    Some(start) => Some(start),
                    None => continue,
                },
                _ => None,
            };
            let name = match &dsh_now {
                Some(_) => DSH.to_owned(),
                None => plugin.name.clone(),
            };
            let failed = |e: String| -> BoxError {
                match &dsh_now {
                    Some(_) => {
                        let waiting = dsh_waiting(&e).and_then(|rows| dsh_refused(&rows));
                        waiting
                            .unwrap_or_else(|| format!("the DSH plugins: {e}"))
                            .into()
                    }
                    None => format!("plugin {}: {e}", plugin.name).into(),
                }
            };
            let hooks = match &plugin.kind {
                PluginKind::Hooks { path } => Some(path),
                _ => None,
            };
            if let Some(file) = hooks {
                if !file.is_file() {
                    return Err(failed(format!(
                        "its hooks file is not there, or is no file ({})",
                        file.display()
                    )));
                }
            } else if pi_config.is_none() {
                if let Some(why) = not_startable(path) {
                    return Err(failed(why));
                }
            }
            let lookup = |name: &str| std::env::var(name).ok();
            let config = match pi_config {
                Some(_) => Map::new(),
                None if dsh_now.is_some() => Map::new(),
                None => plugin
                    .config_with(lookup)
                    .map_err(|e| failed(e.to_string()))?
                    .unwrap_or_default(),
            };
            let passes = |name: &str| plugin.grants.passes(name);
            let passed = |name: &str| passes(name).then(|| lookup(name)).flatten();
            let (program, mut args, env) =
                command(path, &sdk.dir, passed).map_err(|e| failed(e.to_string()))?;
            // The hooks adapter: told the hooks file and the plugin's name.
            if let Some(file) = hooks {
                let file = file.to_str().ok_or_else(|| {
                    failed(format!("{}: a path that is not UTF-8", file.display()))
                })?;
                args.extend([file.to_owned(), plugin.name.clone()]);
            }
            // The DSH plugins: the DSH host, told its rows in a file of its
            // own (found by `measure` as a pi plugin's is).
            let mut env = env;
            if let (Some(start), Some(built)) = (&dsh_now, &built) {
                let folder = built.path().join(processes.running.len().to_string());
                std::fs::create_dir(&folder)
                    .map_err(|e| failed(format!("{}: {e}", folder.display())))?;
                let file = folder.join("package.json");
                processes.folders.push((label(DSH), folder));
                let told = json!({
                    "name": DSH, "dir": start.dir, "rows": start.rows, "wait": DSH_WAIT, "loading": DSH_LOADING,
                    "needs": start.needs.iter().map(|(row, service)| json!({ "row": row, "service": service })).collect::<Vec<_>>(),
                });
                std::fs::write(&file, told.to_string())
                    .map_err(|e| failed(format!("{}: {e}", file.display())))?;
                args.push(
                    file.to_str()
                        .ok_or_else(|| {
                            failed(format!("{}: a path that is not UTF-8", file.display()))
                        })?
                        .to_owned(),
                );
                env.extend(start.env.iter().cloned());
            }
            // A pi plugin: the pi host, told its adapter and its config in a
            // file of its own.
            let mut pi_file = None;
            let mut pi_load = None;
            if let (Some(pi_config), Some(built)) = (pi_config, &built) {
                let adapter = pi_adapter.join("pi-extensions-adapter.ts");
                // (Named `package.json` in a folder of its own: how
                // `measure` finds a runtime's process, by its last argument.)
                let folder = built.path().join(processes.running.len().to_string());
                std::fs::create_dir(&folder)
                    .map_err(|e| failed(format!("{}: {e}", folder.display())))?;
                let file = folder.join("package.json");
                processes.folders.push((label(&plugin.name), folder));
                let mut start =
                    json!({ "name": plugin.name, "adapter": adapter, "config": pi_config });
                // Granted the gate: `pi.exec` is judged from pi's
                // `session_start` on, so the extensions load in a request
                // (`load_pi`), where the pi host reaches its host.
                if plugin.grants.exec == crate::manifest::ExecGrant::Gate {
                    let word = uuid::Uuid::new_v4().simple().to_string();
                    start["load"] = json!(word);
                    pi_load = Some(word);
                }
                std::fs::write(&file, start.to_string())
                    .map_err(|e| failed(format!("{}: {e}", file.display())))?;
                args.push(
                    file.to_str()
                        .ok_or_else(|| {
                            failed(format!("{}: a path that is not UTF-8", file.display()))
                        })?
                        .to_owned(),
                );
                pi_file = pi_config["extensions"][0].as_str().map(str::to_owned);
            }
            // A credential its grant names is handed over, not taken out.
            let withheld: Vec<String> = withheld.iter().filter(|n| !passes(n)).cloned().collect();
            let (program, args, env) = super::confined(
                sandbox,
                super::without_passing(&program, &args, &env, &withheld, &passes),
            )
            .map_err(|e| failed(e.to_string()))?;
            let mut command = tokio::process::Command::new(program);
            command.args(args).envs(env);
            let config = Arc::new(config);
            let mut options = PluginOptions::new()
                .own_process_group(true)
                .with_initialize_timeout(match dsh_now.is_some() {
                    true => DSH_START_TIME,
                    false => START_TIME,
                });
            let names = match pi_config {
                Some(_) => pi_functions(plugin),
                None if dsh_now.is_some() => DSH_FUNCTIONS.to_vec(),
                None => functions(plugin, ask_owner.is_some()),
            };
            // A pi tool may ask its user, who answers in their own time.
            let mut tools_unbounded = false;
            // (So may a DSH tool: `ask_user_question`.)
            if pi_config.is_some() || dsh_now.is_some() {
                tools_unbounded = true;
            }
            for name in names {
                let function = Function {
                    name,
                    dsh: dsh_now.as_ref().map(|_| session.clone()),
                    plugin: plugin.name.clone(),
                    host: host.clone(),
                    ask_owner: ask_owner.clone(),
                    config: config.clone(),
                    pi: pi_file.clone().map(|file| (file, session.clone())),
                };
                options = options.host_function(name, function);
            }
            let started =
                Plugin::spawn_with(command, options)
                    .await
                    .map_err(|e| match pi_config {
                        // (The pi host is yobuild's own file: not the plugin's.)
                        Some(_) => failed(format!("it did not start: {e}")),
                        None if hooks.is_some() => failed(format!("it did not start: {e}")),
                        None if dsh_now.is_some() => failed(format!("they did not start: {e}")),
                        None => failed(format!("it did not start ({}): {e}", path.display())),
                    })?;
            // A hook script has its own limit in the hooks file (ten
            // minutes when it names none): the adapter keeps it.
            let started = match hooks {
                // (A `PreToolUse` hook may ask the owner besides.)
                Some(_) => started
                    .with_hook_timeout(HOOKS_TIME)
                    .with_timeout_for(Hook::BeforeTool, Some(HOOKS_TIME + UI_TIMEOUT)),
                None => started,
            };
            if plugin.policy && !started.info().has(Hook::BeforeTool) {
                started.close(Duration::ZERO).await;
                return Err(failed(
                    "it is the approval policy (`policy = true`) but declares no `beforeTool` hook: nothing of it would judge a call".into(),
                ));
            }
            if let Some(problem) = started
                .info()
                .tools()
                .iter()
                .find_map(|t| tool_problem(&t.name))
            {
                started.close(Duration::ZERO).await;
                return Err(failed(problem));
            }
            // The DSH plugins' process is told its name; no other plugin
            // may give itself that one (its log lines are read by it).
            if dsh_now.is_none() && started.info().name() == DSH {
                started.close(Duration::ZERO).await;
                return Err(failed(format!(
                    "it names itself `{DSH}`, the name of the DSH plugins' process: give it another"
                )));
            }
            // Nor another plugin's: a log line is read as its plugin's by
            // the name the process gives itself.
            let named = started.info().name().to_owned();
            if named != plugin.name && manifest.plugins.iter().any(|p| p.name == named) {
                started.close(Duration::ZERO).await;
                return Err(failed(format!(
                    "it names itself `{named}`, the name of another plugin of this agent: give it another"
                )));
            }
            // A policy may ask the owner, who has `UI_TIMEOUT` to answer.
            let started = match plugin.policy && hooks.is_none() {
                true => started
                    .with_timeout_for(Hook::BeforeTool, Some(UI_TIMEOUT + Duration::from_secs(30))),
                false => started,
            };
            let started = match tools_unbounded {
                true => started.with_tool_timeout(None),
                false => started,
            };
            let started = match &pi_load {
                Some(word) => {
                    let started = started.with_timeout_for(Hook::Input, Some(PI_LOAD_TIME));
                    if let Err(why) = load_pi(&started, word).await {
                        started.close(Duration::ZERO).await;
                        return Err(failed(format!("it did not start: {why}")));
                    }
                    // (The loading limit was the load's alone.)
                    started.with_timeout_for(Hook::Input, Some(HOOK_TIME))
                }
                None => started,
            };
            tracing::info!(
                "{}: started as `{}` (hooks: {}; tools: {})",
                said_name(&name),
                started.info().name(),
                hooks_of(&started).join(", "),
                started
                    .info()
                    .tools()
                    .iter()
                    .map(|t| t.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            processes.running.push(Running {
                name: name.clone(),
                plugin: started,
                said: false,
            });
        }
        processes._sdk = Some(sdk);
        processes._built = built;
        Ok(processes)
    }

    /// The processes whose memory can be read, as `measure` takes
    /// runtimes: each by the folder its last argument names.
    pub(crate) fn folders(&self) -> Vec<(String, PathBuf)> {
        self.folders.clone()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.running.is_empty()
    }

    /// Each plugin as an extension, in the manifest's order.
    pub(crate) fn extensions(&self) -> Vec<Owned> {
        self.running
            .iter()
            .map(|r| Owned {
                name: label(&r.name),
                plugin_name: r.name.clone(),
                plugin: r.plugin.clone(),
                offered: self.offered.clone(),
            })
            .collect()
    }

    /// Who offered what, each run.
    pub(crate) fn offered(&self) -> Arc<Offered> {
        self.offered.clone()
    }

    /// Each plugin with its label, for its timings.
    pub(crate) fn plugins(&self) -> Vec<(String, Plugin)> {
        self.running
            .iter()
            .map(|r| (label(&r.name), r.plugin.clone()))
            .collect()
    }

    /// The started plugin of that manifest name.
    pub(crate) fn get(&self, name: &str) -> Option<&Plugin> {
        self.running
            .iter()
            .find(|r| r.name == name)
            .map(|r| &r.plugin)
    }

    /// The plugins found gone since the last look, each once: its name and
    /// how it went.
    pub(crate) fn stopped(&mut self) -> Vec<(String, String)> {
        self.running
            .iter_mut()
            .filter(|r| !r.said)
            .filter_map(|r| {
                let why = r.plugin.exited()?;
                r.said = true;
                Some((r.name.clone(), why))
            })
            .collect()
    }

    /// Every plugin gone now, said or not.
    pub(crate) fn gone(&self) -> Vec<(String, String)> {
        self.running
            .iter()
            .filter_map(|r| Some((r.name.clone(), r.plugin.exited()?)))
            .collect()
    }

    /// End every plugin, each given a moment to exit on its own.
    pub(crate) async fn close(&self) {
        let closing = self.running.iter().map(|r| {
            let pi = self
                .folders
                .iter()
                .any(|(folder, _)| *folder == label(&r.name));
            r.plugin.close(if pi { PI_CLOSE_TIME } else { CLOSE_TIME })
        });
        futures::future::join_all(closing).await;
    }
}

/// The hooks a plugin declared, by the protocol's names.
pub(crate) fn hooks_of(plugin: &Plugin) -> Vec<&'static str> {
    plugin.info().hooks().iter().map(|h| h.name()).collect()
}

#[cfg(test)]
mod tests;
