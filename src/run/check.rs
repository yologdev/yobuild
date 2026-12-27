//! `yobuild check`: every plugin and MCP server of a manifest vetted
//! without a model (design §4, "Vet"). In three steps: read and install as
//! `run` does; each plugin alone — pi and DSH through yoagent-rutis's
//! `probe` (the compatibility matrix's verdict), a rutis plugin in its own
//! runtime, an MCP server asked for its tools; then, when none had a
//! problem, the agent together through `run`'s own start, and one run's
//! hooks called directly for the tools it would be offered. Loading runs
//! the plugins' code, as `run` would: not a sandbox.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rutis::host::CtxHost;
use rutis::Ctx;
use serde::Serialize;
use tokio_util::sync::CancellationToken;
use yoagent::extension::{RunContext, RunEnd, RunOutcome, TurnDecision};
use yoagent::{Extension, Message, TurnContext};
use yoagent_rutis::{RutisBridge, ToolOwner};

use super::{
    install, mcp, offerers, plugins, prepare, process, start, tools_for, Adapters, Layout,
    Prepared, Prompt, Started,
};
use crate::builtins::{AskOwner, FindPlugin, Sources, JUDGED_TOOLS, READ_ONLY_TOOLS};
use crate::frontend::host::{rows_from_file, PluginHost};
use crate::frontend::{services, Session};
use crate::install::Set;
use crate::manifest::{Gate as GateMode, Manifest, PluginKind, Source, Transport};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// The packages yoagent-rutis's DSH probe loads as its base besides the
/// host services (`dsh_base_rows`): a plugin made of one of them is loaded
/// twice when probed alone, which DSH refuses, so it is checked together
/// only.
const DSH_PROBE_BASE: [&str; 4] = [
    "@deepseek-ai/dsh-web",
    "@deepseek-ai/dsh-system-prompt",
    "@deepseek-ai/dsh-tools",
    "@deepseek-ai/dsh-user-questions",
];

/// How long a rutis plugin's handlers may take to appear once its row runs
/// (a TypeScript row is active before its async `apply` ends), alone and
/// together; the list counts as settled once it is unchanged for
/// [`STILL`].
const SETTLE: Duration = Duration::from_secs(3);
const STILL: Duration = Duration::from_millis(500);

/// The report's shape, for whoever reads `--json`.
const REPORT_VERSION: u32 = 7;

/// A pi or DSH plugin's note with `[sandbox]`: not probed alone.
const UNCONFINED_PROBE: &str = "not probed alone: with [sandbox] nothing runs outside it, and its probe alone would (yoagent-rutis starts it); checked with the agent together, confined";

/// The run id `check` starts its one run with.
const RUN: &str = "yobuild-check";

/// What to check.
#[derive(Debug)]
#[non_exhaustive]
pub struct CheckOptions {
    pub manifest: Manifest,
    pub layout: Layout,
    /// Refuse a lock that is not current (as `run --locked`).
    pub locked: bool,
    /// yobuild's home (`None`: `YOBUILD_HOME`, else `~/.yobuild`).
    pub home: Option<PathBuf>,
}

impl CheckOptions {
    pub fn new(manifest: Manifest) -> Self {
        Self {
            manifest,
            layout: Layout::default(),
            locked: false,
            home: None,
        }
    }
}

/// How the gate treats a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ToolKind {
    /// Read-only: never asks.
    Free,
    /// Judged call by call (`bash`, the writers and editors), by name,
    /// whoever offers it.
    Judged,
    /// Allowed by an entry's `allow` (or the built-in's).
    Allowed,
    /// Asks the owner.
    Asks,
    /// `gate = "off"`: runs as the agent asks.
    Runs,
}

impl ToolKind {
    fn word(self) -> &'static str {
        match self {
            ToolKind::Free => "free",
            ToolKind::Judged => "judged per call",
            ToolKind::Allowed => "allowed",
            ToolKind::Asks => "asks",
            ToolKind::Runs => "runs",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Tool {
    pub name: String,
    pub kind: ToolKind,
    /// What the tool says it does (`--json` only; when the tool was seen).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Its arguments' JSON Schema, as the model is given it (`--json` only;
    /// for a scripted reply's `arguments`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameters: Option<serde_json::Value>,
}

impl Tool {
    fn new(name: impl Into<String>, kind: ToolKind) -> Tool {
        Tool {
            name: name.into(),
            kind,
            description: None,
            parameters: None,
        }
    }
}

/// Each tool's description and schema, by name, from the tool objects seen.
type Schemas = HashMap<String, (String, serde_json::Value)>;

fn schema_of(tool: &dyn yoagent::AgentTool) -> (String, (String, serde_json::Value)) {
    (
        tool.name().to_owned(),
        (tool.description().to_owned(), tool.parameters_schema()),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum EntryKind {
    Plugin,
    Mcp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Ecosystem {
    Pi,
    Dsh,
    Rutis,
    /// A yoagent plugin: a process of its own (`plugin = "./file"`).
    Plugin,
    /// Other agents' hook scripts, run by yobuild's hooks adapter
    /// (`hooks = "./hooks.json"`).
    Hooks,
    /// One of yobuild's own UI plugins: a module the page loads.
    Ui,
    /// An MCP server over stdio.
    Stdio,
    /// An MCP server over HTTP.
    Http,
}

impl Ecosystem {
    fn word(self) -> &'static str {
        match self {
            Ecosystem::Pi => "pi",
            Ecosystem::Dsh => "dsh",
            Ecosystem::Rutis => "rutis",
            Ecosystem::Plugin => "plugin",
            Ecosystem::Hooks => "hooks",
            Ecosystem::Ui => "ui",
            Ecosystem::Stdio => "stdio",
            Ecosystem::Http => "http",
        }
    }
}

/// A problem, and what to do about it (from yobuild's table of fixes,
/// design §11), when known.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Problem {
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

impl Problem {
    fn new(message: impl Into<String>) -> Problem {
        let message = message.into();
        let fix =
            crate::hints::hint(crate::hints::Scope::Start, &message).map(|h| h.fix.to_owned());
        Problem { message, fix }
    }
}

/// One plugin or MCP server, alone.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Entry {
    pub kind: EntryKind,
    pub name: String,
    pub ecosystem: Ecosystem,
    /// Its package spec, path or URL.
    pub source: String,
    /// Whether it was checked alone (a DSH plugin the probe's own base
    /// loads, or a rutis plugin waiting for a service another may provide,
    /// is checked together only).
    pub checked_alone: bool,
    /// What keeps it from giving the agent what it offers (`run` would
    /// refuse it, or it would not work), each with its fix when yobuild
    /// knows one.
    pub problems: Vec<Problem>,
    /// What is worth knowing and changes nothing (skills not loaded, …).
    pub notes: Vec<String>,
    /// Its tools as its entry names them: allowed when its `allow` lists
    /// them (whether the gate accepts who offered each is the agent's).
    pub tools: Vec<Tool>,
    /// A rutis plugin's handlers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handlers: Option<Vec<String>>,
    /// The prompt guidance a DSH plugin adds, in characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guidance_chars: Option<usize>,
    /// Its installed packages with install scripts, which were not run.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub install_scripts: Vec<String>,
    /// What its host gives it beyond every plugin (the manifest's `grants`;
    /// design §12), as the manifest names them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub grants: Vec<String>,
    /// What its process gets beyond the kept environment (design §12 "Step
    /// 5"): its `env` grant's names and prefixes, or a stdio server's `env`
    /// names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub environment: Vec<String>,
    /// A pi package's compatibility report: what it uses that yoagent has
    /// no place for, and so goes unused (commands, shortcuts, events
    /// yoagent never fires), as the pi adapter lists it when the package
    /// loads. Not a problem, not a note: the rest of it works.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ignored: Vec<String>,
    /// The skills its package ships, by name, which the agent is given
    /// (design §19, step E): listed in its system prompt, read when a task
    /// fits.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    /// Whether its process runs in the sandbox (`[sandbox]`, design §17):
    /// a plugin's runtime or a stdio server, with the table; never an HTTP
    /// server (nothing of it runs here).
    pub confined: bool,
    /// Where it can run, in yobuild's opinion (design §18).
    pub tier: Tier,
}

/// Where an entry can run (design §18): yobuild's opinion, beside the
/// stable [`Ecosystem`], for a host that runs agents elsewhere (yo).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Tier {
    /// An MCP server over HTTP: nothing of it runs here.
    Remote,
    /// A DSH or rutis plugin granted nothing beyond `wake`/`model`, or a
    /// stdio server handed no variable: it needs Node or a process, and
    /// nothing granted of the owner's machine.
    Container,
    /// A pi plugin (every pi extension has the folder, `ctx.cwd`, and they
    /// share one runtime), a plugin granted `workspace`, `trust`, `exec` or
    /// `env`, or a stdio server whose `env` hands it variables: it reaches
    /// the owner's folder, shell or environment.
    Local,
}

impl Tier {
    fn of_plugin(plugin: &crate::manifest::Plugin) -> Tier {
        let g = &plugin.grants;
        // (A pi plugin has the folder; hook scripts are shell commands in it.)
        let reaches = matches!(plugin.kind, PluginKind::Pi(_) | PluginKind::Hooks { .. })
            || g.workspace
            || g.trust
            || g.exec != crate::manifest::ExecGrant::Off
            || !g.env.is_empty();
        match reaches {
            true => Tier::Local,
            false => Tier::Container,
        }
    }

    fn of_server(server: &crate::manifest::Mcp) -> Tier {
        match server.transport {
            Transport::Http { .. } => Tier::Remote,
            Transport::Stdio { ref env, .. } if !env.is_empty() => Tier::Local,
            _ => Tier::Container,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Tier::Remote => "remote",
            Tier::Container => "container",
            Tier::Local => "local",
        }
    }
}

/// Whether the agent was started together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Together {
    /// Not tried: an entry has a problem (a plugin that fails alone fails
    /// together too).
    #[default]
    Skipped,
    /// Tried, and `run` would refuse it at start (its problems say why).
    Refused,
    Started,
    /// `check --static`: nothing is started.
    Static,
}

/// The agent, together.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Agent {
    pub name: String,
    pub together: Together,
    pub problems: Vec<Problem>,
    pub notes: Vec<String>,
    /// The tools a run gets and how the gate treats each: yoagent's,
    /// `ask_owner`, the servers', then the plugins' (one named like the
    /// agent's own is a note instead: yoagent keeps its own; one name from
    /// two plugins is a note too, and a run gets one of them).
    pub tools: Vec<Tool>,
    /// The DSH base's packages with install scripts, which were not run.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub install_scripts: Vec<String>,
    /// The variables set here that one or more of the plugins and stdio
    /// servers do not get (`run::left_out`; design §12 "Step 5"; off unix
    /// the credentials yoagent reads, set empty), sorted. Always in the
    /// JSON, empty too, as the environment note points to it; the text
    /// report says only the note's count.
    pub left_out: Vec<String>,
    /// `[extend]` as the manifest sets it; `null` without it.
    pub extend: Option<Extend>,
    /// The sandbox, with `[sandbox]`; `null` without it.
    pub sandbox: Option<SandboxSaid>,
    /// `[builtins]` as set.
    pub builtins: Builtins,
    /// `[app]` as written (design §18); `null` without it.
    pub app: Option<App>,
}

/// `[builtins]`, as `check --json` says it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Builtins {
    /// `coding` or `read-only`.
    pub tools: String,
    pub ask_owner: bool,
    /// The report's sections; `null` without one.
    pub report: Option<Vec<String>>,
    pub facts: bool,
    pub scratch: bool,
    /// `allow-list` or `off`.
    pub gate: String,
}

impl From<&crate::manifest::Builtins> for Builtins {
    fn from(b: &crate::manifest::Builtins) -> Self {
        use crate::manifest::Tools;
        Self {
            tools: match b.tools {
                Tools::ReadOnly => "read-only",
                _ => "coding",
            }
            .to_owned(),
            ask_owner: b.ask_owner,
            report: b.report.as_ref().map(|r| r.sections().to_vec()),
            facts: b.facts,
            scratch: b.scratch,
            gate: match b.gate {
                GateMode::Off => "off",
                _ => "allow-list",
            }
            .to_owned(),
        }
    }
}

/// `[app]`, as `check --json` says it (design §18).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct App {
    pub id: String,
    pub version: String,
    pub title: String,
    pub summary: Option<String>,
    pub author: Option<String>,
    pub icon: Option<String>,
    pub needs: Vec<String>,
}

impl From<&crate::manifest::App> for App {
    fn from(a: &crate::manifest::App) -> Self {
        Self {
            id: a.id.clone(),
            version: a.version.clone(),
            title: a.title.clone(),
            summary: a.summary.clone(),
            author: a.author.clone(),
            icon: a.icon.clone(),
            needs: a.needs.clone(),
        }
    }
}

/// The agent's own: `[builtins]` and `[app]` said, and an `[app] icon`
/// that is not there a problem.
fn agent_of(manifest: &Manifest) -> Agent {
    let mut agent = Agent {
        name: manifest.agent.name.clone(),
        extend: manifest.extend.as_ref().map(Extend::from),
        builtins: Builtins::from(&manifest.builtins),
        app: manifest.app.as_ref().map(App::from),
        ..Agent::default()
    };
    if let Some(icon) = manifest.app.as_ref().and_then(|a| a.icon.as_deref()) {
        let path = manifest.dir.join(icon);
        if !path.is_file() {
            agent.problems.push(Problem::new(format!(
                "[app] icon {icon:?}: no such file in {}",
                manifest.dir.display()
            )));
        }
    }
    agent
}

/// The sandbox, as `check --json` says it (design §17).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SandboxSaid {
    /// `bwrap` or `sandbox-exec`.
    pub tool: String,
    /// The folders a confined process may write.
    pub write: Vec<String>,
    /// The git folders it may not write, in a writable folder.
    pub read_only: Vec<String>,
    /// What it may not read.
    pub hide: Vec<String>,
}

impl From<&crate::sandbox::Sandbox> for SandboxSaid {
    fn from(sandbox: &crate::sandbox::Sandbox) -> Self {
        Self {
            tool: sandbox.tool().to_owned(),
            write: sandbox
                .writable()
                .iter()
                .map(|p| p.display().to_string())
                .collect(),
            read_only: sandbox
                .read_only()
                .iter()
                .map(|p| p.display().to_string())
                .collect(),
            hide: sandbox
                .hidden()
                .iter()
                .map(|p| p.display().to_string())
                .collect(),
        }
    }
}

/// What `[extend]` lets the agent do, as `check`'s agent note says it.
fn extend_note(extend: &crate::manifest::Extend) -> String {
    use crate::manifest::ExtendKind;
    let kinds: Vec<String> = extend
        .kinds
        .iter()
        .map(|k| format!("{}s", k.label()))
        .collect();
    let kinds = match kinds.as_slice() {
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    };
    let sources = extend.sources();
    // Remote servers have no versions to choose between: the age is the
    // packages'.
    let age = match extend.asks_npm() {
        true => format!(
            ", versions published {} or more days ago",
            extend.min_age_days
        ),
        false => String::new(),
    };
    let mut note = format!(
        "[extend]: the agent may search {sources} for {kinds} (`find_plugin`{age}) and load up to {} a session (`load_plugin`, in {} calls): each with the owner's approval before it starts and again with its tools, which all ask, call by call; nothing is written to the manifest",
        extend.max_loads, extend.max_attempts
    );
    let packages = extend
        .kinds
        .iter()
        .any(|k| matches!(k, ExtendKind::Pi | ExtendKind::Dsh));
    if packages {
        note.push_str("; a pi or DSH package loaded runs in a runtime of its own with its tools only: no hooks, grants, config or host services");
    }
    if extend.kinds.contains(&ExtendKind::Remote) {
        note.push_str("; a remote MCP server is connected over https, nothing of it running here: each call sends its arguments to its host, and the owner names the environment variable of any credential it takes");
    }
    note
}

/// `[extend]`'s settings, as `check --json` says them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Extend {
    pub kinds: Vec<String>,
    pub max_loads: u32,
    pub max_attempts: u32,
    pub min_age_days: u32,
}

impl From<&crate::manifest::Extend> for Extend {
    fn from(extend: &crate::manifest::Extend) -> Self {
        Self {
            kinds: extend.kinds.iter().map(|k| k.name().to_owned()).collect(),
            max_loads: extend.max_loads,
            max_attempts: extend.max_attempts,
            min_age_days: extend.min_age_days,
        }
    }
}

/// What `check` found.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Report {
    /// The report's shape.
    pub version: u32,
    /// No entry and not the agent has a problem, and the agent started
    /// (with `static`: no problem found, nothing started).
    pub ok: bool,
    /// `check --static`: read from the manifest and its files alone.
    #[serde(rename = "static")]
    pub is_static: bool,
    pub entries: Vec<Entry>,
    pub agent: Agent,
}

impl Report {
    fn new(entries: Vec<Entry>, agent: Agent) -> Report {
        let is_static = agent.together == Together::Static;
        let ok = agent.problems.is_empty()
            && (agent.together == Together::Started || is_static)
            && entries.iter().all(|e| e.problems.is_empty());
        Report {
            version: REPORT_VERSION,
            ok,
            is_static,
            entries,
            agent,
        }
    }

    /// The report as text: a block per entry, then the agent.
    pub fn text(&self) -> String {
        let mut out = String::new();
        let said = |out: &mut String, problem: &Problem| {
            out.push_str(&format!("  problem: {}\n", problem.message));
            if let Some(fix) = &problem.fix {
                out.push_str(&format!("  fix: {fix}\n"));
            }
        };
        let count = |problems: &[Problem]| match problems.len() {
            0 => "ok".to_owned(),
            1 => "1 problem".to_owned(),
            n => format!("{n} problems"),
        };
        let tools = |tools: &[Tool]| {
            tools
                .iter()
                .map(|t| format!("{} ({})", t.name, t.kind.word()))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let started = self.agent.together == Together::Started;
        for entry in &self.entries {
            let verdict = match (entry.checked_alone, started) {
                _ if self.is_static => match entry.problems.is_empty() {
                    true => "read".to_owned(),
                    false => count(&entry.problems),
                },
                // Checked together only, and the agent was not started.
                (false, false) if entry.problems.is_empty() => "not checked".to_owned(),
                _ => count(&entry.problems),
            };
            let kind = match entry.kind {
                EntryKind::Plugin => "plugin",
                EntryKind::Mcp => "mcp",
            };
            out.push_str(&format!(
                "{kind} {}  {} {}  {verdict}\n",
                entry.name,
                entry.ecosystem.word(),
                entry.source,
            ));
            for problem in &entry.problems {
                said(&mut out, problem);
            }
            if entry.ecosystem == Ecosystem::Ui {
                out.push_str("  draws on the page (built in: nothing is started for it)\n");
            } else if !entry.tools.is_empty() {
                out.push_str(&format!("  tools: {}\n", tools(&entry.tools)));
            } else if entry.handlers.is_none() && entry.problems.is_empty() && entry.checked_alone {
                out.push_str("  tools: none\n");
            }
            if let Some(handlers) = &entry.handlers {
                match handlers.is_empty() {
                    true => out.push_str("  handlers: none (it offers no tool)\n"),
                    false => out.push_str(&format!("  handlers: {}\n", handlers.join(", "))),
                }
            }
            if let Some(chars) = entry.guidance_chars.filter(|c| *c > 0) {
                out.push_str(&format!("  prompt guidance: {chars} characters\n"));
            }
            for note in &entry.notes {
                out.push_str(&format!("  note: {note}\n"));
            }
            if !entry.grants.is_empty() {
                out.push_str(&format!("  grants: {}\n", entry.grants.join(", ")));
            }
            if entry.confined {
                out.push_str("  confined by the sandbox\n");
            }
            // Where it can run: what a static check is read for.
            if self.is_static {
                out.push_str(&format!("  tier: {}\n", entry.tier.word()));
            }
            if !entry.environment.is_empty() {
                out.push_str(&format!(
                    "  environment beyond the kept set: {}\n",
                    entry.environment.join(", ")
                ));
            }
            if !entry.skills.is_empty() {
                out.push_str(&format!("  skills: {}\n", entry.skills.join(", ")));
            }
            if !entry.ignored.is_empty() {
                out.push_str(&format!(
                    "  not available in yoagent (ignored): {}\n",
                    entry.ignored.join("; ")
                ));
            }
            if !entry.install_scripts.is_empty() {
                out.push_str(&format!(
                    "  install scripts not run: {}\n",
                    entry.install_scripts.join(", ")
                ));
            }
        }
        let agent = &self.agent;
        let verdict = match agent.together {
            Together::Skipped => "not started together: an entry has a problem".to_owned(),
            Together::Static if agent.problems.is_empty() => {
                "read (static: nothing was started)".to_owned()
            }
            _ => count(&agent.problems),
        };
        out.push_str(&format!("agent {}: {verdict}\n", agent.name));
        for problem in &agent.problems {
            said(&mut out, problem);
        }
        if !agent.tools.is_empty() {
            out.push_str(&format!("  tools: {}\n", tools(&agent.tools)));
        }
        for note in &agent.notes {
            out.push_str(&format!("  note: {note}\n"));
        }
        if !agent.install_scripts.is_empty() {
            out.push_str(&format!(
                "  install scripts not run (the DSH base): {}\n",
                agent.install_scripts.join(", ")
            ));
        }
        out
    }
}

/// How the gate treats a tool by its name alone: one it judges whoever
/// offers it, else `otherwise`; everything runs with the gate off.
fn kind_of(gate_off: bool, name: &str, otherwise: ToolKind) -> ToolKind {
    match (gate_off, JUDGED_TOOLS.contains(&name)) {
        (true, _) => ToolKind::Runs,
        (false, true) => ToolKind::Judged,
        (false, false) => otherwise,
    }
}

/// Checks the manifest's plugins and servers (no model, no key). An error
/// is what stops `run` before anything starts too (the prompt, the
/// manifest's install, a plugin that cannot be planned, a server that
/// cannot be launched).
pub async fn check(options: CheckOptions) -> Result<Report, BoxError> {
    let cwd = std::env::current_dir().map_err(|e| format!("the current folder: {e}"))?;
    let CheckOptions {
        manifest,
        layout,
        locked,
        home,
    } = options;
    // Node and npm, before anything uses them (design §13).
    if super::needs_node(&manifest, false) {
        crate::runtime::node_and_npm()?;
    }
    // yobuild's own plugins (`yobuild:<name>`), given their files first.
    let manifest = manifest.with_builtins(&layout.frontend)?;
    // What `run` reads before anything starts, the key and budgets aside.
    Prompt::read(&manifest)?;
    let sandbox = super::sandbox_of(&manifest, &cwd).await?;
    let Prepared {
        installed,
        plan,
        servers,
        sources,
        notes,
    } = prepare(&manifest, &layout, home.as_deref(), locked, &cwd, sandbox)?;
    let gate_off = manifest.builtins.gate == GateMode::Off;
    let allowed_or_asks = |allowed: bool| match allowed {
        true => ToolKind::Allowed,
        false => ToolKind::Asks,
    };
    // Notes naming a plugin go to its entry; the rest to the agent.
    let mut agent_notes: Vec<String> = Vec::new();
    let mut entry_notes: Vec<(String, String)> = Vec::new();
    for note in notes.iter().chain(installed.said()) {
        match manifest
            .plugins
            .iter()
            .find(|p| note.starts_with(&format!("plugin {}: ", p.name)))
        {
            Some(p) => entry_notes.push((p.name.clone(), note.clone())),
            None => agent_notes.push(note.clone()),
        }
    }
    // Each name of an `env` grant that is unset (or empty) here hands
    // nothing over: said, so the plugin is not taken to have it.
    let set = super::key_is_set;
    for unset in super::env_unset(&manifest, set) {
        let note = super::unset_grant_note(&unset);
        entry_notes.push((unset.plugin, note));
    }
    // A credential handed over on purpose reaches the entry (design §12,
    // "Step 4"): what it spends with it is outside the budget.
    for (name, keys) in super::keys_given(&manifest, set) {
        let keys: Vec<String> = keys.iter().map(|k| format!("`{k}`")).collect();
        entry_notes.push((
            name,
            format!(
                "it is given {}, a credential yoagent reads: what it spends with it is not metered",
                keys.join(", ")
            ),
        ));
    }
    // What each plugin's and stdio server's own code reads (design §12
    // "Step 5"), by its name: the scan, or why there is none.
    let scans: Vec<(super::Starts<'_>, Result<crate::environment::Scan, String>)> =
        super::starts(&manifest)
            .into_iter()
            .map(|entry| {
                let scan =
                    entry_code(entry, &installed).map(|p| crate::environment::names_read(&p));
                (entry, scan)
            })
            .collect();
    let reads = |name: &str, key: &str| {
        scans.iter().any(|(entry, scan)| {
            entry.name() == name && scan.as_ref().is_ok_and(|s| s.names.contains(key))
        })
    };
    // Plugins and stdio servers have the credentials set here taken out
    // (design §12, "Step 4"): one that needs a key fails at its first call,
    // which this says before then.
    let withheld = super::withheld(&manifest);
    // Not with `[sandbox]`: nothing is probed alone then.
    let probed = plan.sandbox.is_none()
        && manifest
            .plugins
            .iter()
            .any(|p| matches!(p.kind, PluginKind::Dsh(_)));
    // Each entry's, when they differ: a plugin whose `config` refers to one
    // still gets it there (beside "it is given"), and a DSH plugin's probe
    // alone gets them empty (a pi plugin is checked as `run` starts it).
    let withheld_notes = super::withheld_from(&manifest, &withheld);
    for (name, lost) in withheld_notes.clone() {
        let plugin = manifest.plugins.iter().find(|p| p.name == name);
        let filled: Vec<String> = lost
            .iter()
            .filter(|k| plugin.is_some_and(|p| p.config_references().contains(k)))
            .map(|k| format!("`{k}`"))
            .collect();
        let lost: Vec<String> = lost.iter().map(|k| format!("`{k}`")).collect();
        let mut note = format!("it has {} {}", lost.join(", "), super::TAKEN_ONE);
        if !filled.is_empty() {
            note.push_str(&format!(
                " (its `config` still gets {}, filled in at start)",
                filled.join(", ")
            ));
        }
        if probed && plugin.is_some_and(|p| matches!(p.kind, PluginKind::Dsh(_))) {
            note.push_str("; its probe alone gets them empty");
        }
        // Its code reading one is said here, not in a note of its own.
        let read: Vec<String> = lost
            .iter()
            .filter(|k| reads(&name, k.trim_matches('`')))
            .cloned()
            .collect();
        if !read.is_empty() {
            note.push_str(&format!("; its code reads {}", read.join(", ")));
        }
        entry_notes.push((name, note));
    }
    agent_notes.extend(super::dyld_note(
        &manifest,
        std::env::vars_os().map(|(k, _)| k),
        cfg!(target_os = "macos"),
    ));
    // What plugins and stdio servers do not get (design §12 "Step 5"): the
    // count, its names in `leftOut`; a proxy setting holding a password.
    let vars = || std::env::vars_os().map(|(k, _)| k);
    let left_out = super::left_out(&manifest, vars(), cfg!(unix));
    agent_notes.extend(
        super::environment_note(&manifest, vars(), cfg!(unix)).map(|note| match probed {
            true => format!(
                "{note} (`check`'s DSH plugins probed alone get what is left out set empty instead)"
            ),
            false => note,
        }),
    );
    agent_notes.extend(super::proxy_note(&manifest, std::env::vars_os()));
    if let Some(extend) = &manifest.extend {
        agent_notes.push(extend_note(extend));
    }
    if let Some(sandbox) = &plan.sandbox {
        agent_notes.push(sandbox.said());
    }
    // An entry's own code reads a variable it does not get, or its grant
    // hands over one that looks like a secret or loads code: on the entry.
    // A scan that missed some, or found nothing to read, is said: no note
    // then is not "it reads nothing".
    let credentials = manifest.key_variables();
    for (entry, scan) in &scans {
        let entry = *entry;
        let name = entry.name().to_owned();
        match scan {
            Ok(scan) => {
                // A credential its note above names already.
                let said: &[String] = withheld_notes
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map_or(&[], |(_, lost)| lost.as_slice());
                let mut read = scan.names.clone();
                read.retain(|n| !said.contains(n));
                for note in super::reads_notes(entry, &read, set, &credentials, cfg!(unix)) {
                    entry_notes.push((name.clone(), note));
                }
                if let Some(missed) = scan.missed() {
                    entry_notes.push((
                        name.clone(),
                        format!("its code was scanned in part ({missed}): what it reads from the environment may be more than is said"),
                    ));
                } else if scan.files == 0 {
                    entry_notes.push((
                        name.clone(),
                        "no JavaScript or TypeScript code of its own was found to scan: what it reads from the environment is not known".to_owned(),
                    ));
                }
            }
            Err(why) => entry_notes.push((
                name.clone(),
                format!("its code could not be scanned ({why}): what it reads from the environment is not known"),
            )),
        }
        if let super::Starts::Plugin(plugin, _) = entry {
            for note in super::given_notes(
                plugin,
                std::env::vars_os().map(|(k, _)| k),
                set,
                &credentials,
            ) {
                entry_notes.push((plugin.name.clone(), note));
            }
        }
    }
    // The pi and DSH probes alone run as `run` runs plugins, but for the
    // launch, which yoagent-rutis builds and can only add to: what `run`
    // takes out of the plugin's runtime — the credentials, and on unix every
    // name the kept set and its `env` grant leave out — set empty instead
    // (the probe's own `DSH_HOME` and the like are set after these and win).
    let probe_options = |plugin: &crate::manifest::Plugin| {
        let passes =
            |name: &std::ffi::OsStr| name.to_str().is_some_and(|n| plugin.grants.passes(n));
        #[cfg(unix)]
        let left_out = crate::frontend::host::not_inherited(
            std::env::vars_os().map(|(k, _)| k),
            |name| crate::environment::kept(name) || passes(name),
            // rutis sets its own token after these when it hands over by
            // loopback, so one here is this process's: set empty.
            false,
        );
        #[cfg(not(unix))]
        let left_out: Vec<std::ffi::OsString> = Vec::new();
        withheld
            .iter()
            .map(std::ffi::OsString::from)
            .filter(|name| !passes(name))
            .chain(left_out)
            .fold(yoagent_rutis::probe::ProbeOptions::default(), |o, name| {
                o.env(name, "")
            })
    };
    // The DSH host's session log goes to the DSH home: the user's own when
    // they set one.
    agent_notes.extend(super::dsh_home_note(
        &plan,
        std::env::var_os("YOAGENT_DSH_HOME"),
    ));
    // Install scripts: what the lock says (only said; a lock that cannot
    // be read for it is a note, never a refusal).
    let scripts = match install::install_scripts(&manifest, &layout.adapters) {
        Ok(scripts) => scripts,
        Err(e) => {
            agent_notes.push(format!("install scripts unknown: {e}"));
            install::InstallScripts::default()
        }
    };
    // The packages the DSH probe loads as its base, read as it reads them.
    let dsh_probe_base = match plan.dsh_modules.is_empty() {
        true => Vec::new(),
        false => {
            let mut base: Vec<String> = DSH_PROBE_BASE.iter().map(|s| s.to_string()).collect();
            let rows = rows_from_file(&plan.dsh_dir.join("host-services.json"), "dsh")?;
            base.extend(rows.iter().map(|row| row.name().to_owned()));
            base
        }
    };

    // What the pi adapter and the DSH host only log, as `run` says it
    // (design §12 "Fixed answers in `check`"): watched through the probes
    // and the agent together, until both have shut down; read with each pi
    // plugin's grants, since the probe alone runs with none. Seen only
    // through `plugin_log::layer`, which the binary installs.
    let seen: std::sync::Arc<std::sync::Mutex<Vec<super::plugin_log::Note>>> =
        std::sync::Arc::default();
    let said = super::plugin_log::Said::checking(
        &plan.pi_names(),
        manifest.pi_model(),
        manifest
            .plugins
            .iter()
            .filter(|p| matches!(p.kind, PluginKind::Pi(_)))
            .map(|p| super::plugin_log::PiGrants {
                plugin: p.name.clone(),
                trust: p.grants.trust,
                exec: p.grants.exec != crate::manifest::ExecGrant::Off,
            })
            .collect(),
    );
    let watching = super::plugin_log::watch({
        let seen = seen.clone();
        move |line: &super::plugin_log::Line| {
            if let Some(note) = said.note(line) {
                seen.lock().unwrap_or_else(|e| e.into_inner()).push(note);
            }
        }
    });
    // The session `run` would have, with no frontend: open (its driver
    // kept), so a plugin that greets or asks as it loads gets what it would
    // with nobody there.
    let (session, _driver) = Session::new(false);
    let mut entries = Vec::new();
    // The plugin processes' tools, as they describe them.
    let mut process_schemas: Schemas = HashMap::new();
    for plugin in &manifest.plugins {
        let (ecosystem, source) = match &plugin.kind {
            PluginKind::Pi(source) => (Ecosystem::Pi, source_text(source)),
            PluginKind::Dsh(source) => (Ecosystem::Dsh, source_text(source)),
            PluginKind::Rutis { path, .. } => (Ecosystem::Rutis, path.display().to_string()),
            PluginKind::Process { path } => (Ecosystem::Plugin, path.display().to_string()),
            PluginKind::Hooks { path } => (Ecosystem::Hooks, path.display().to_string()),
            PluginKind::Ui(name) => (Ecosystem::Ui, format!("yobuild:{name}")),
        };
        // A built-in by its name, not where its file is.
        let source = match &plugin.builtin {
            Some(name) => format!("yobuild:{name}"),
            None => source,
        };
        let mut entry = Entry {
            kind: EntryKind::Plugin,
            name: plugin.name.clone(),
            ecosystem,
            source,
            checked_alone: true,
            problems: Vec::new(),
            notes: entry_notes
                .iter()
                .filter(|(name, _)| *name == plugin.name)
                .map(|(_, note)| note.clone())
                .collect(),
            tools: Vec::new(),
            handlers: None,
            guidance_chars: None,
            install_scripts: Vec::new(),
            grants: plugin.grants.said(),
            environment: super::starts(&manifest)
                .into_iter()
                .find(|e| e.name() == plugin.name)
                .map(|e| e.environment())
                .unwrap_or_default(),
            // (A UI plugin runs only in the page: nothing to confine.)
            ignored: Vec::new(),
            skills: plan.skills.of(&plugin.name),
            confined: plan.sandbox.is_some() && ecosystem != Ecosystem::Ui,
            tier: Tier::of_plugin(plugin),
        };
        // With `[sandbox]` nothing runs outside it: the DSH probe alone,
        // which yoagent-rutis starts, cannot be confined.
        let unconfined_probe = plan.sandbox.is_some() && matches!(plugin.kind, PluginKind::Dsh(_));
        if unconfined_probe {
            entry.checked_alone = false;
            entry.notes.push(UNCONFINED_PROBE.into());
        }
        let names = match &plugin.kind {
            PluginKind::Pi(source) => {
                if let Source::Package(p) = source {
                    entry.install_scripts = scripts.of(Set::Pi, p.name());
                }
                // A process of its own, as `run` starts it (the pi host):
                // its tools are a run's, so one run's are asked for.
                let home = home.as_deref();
                match process_alone(&manifest, plugin, &session, &cwd, &plan, home).await {
                    Ok(alone) => {
                        process_schemas.extend(alone.schemas);
                        alone.tools
                    }
                    Err(e) => {
                        entry.problems.push(Problem::new(e.to_string()));
                        Vec::new()
                    }
                }
            }
            PluginKind::Dsh(source) => {
                if let Source::Package(p) = source {
                    entry.install_scripts = scripts.of(Set::Dsh, p.name());
                }
                let ids = plugins::dsh_plugin_rows(&plan, &plugin.name);
                // As `run` loads them: the row's config, `{}` by default.
                let rows: Vec<serde_json::Value> = plan
                    .rows
                    .iter()
                    .filter(|row| ids.iter().any(|id| id == row.id()))
                    .map(|row| {
                        serde_json::json!({ "id": row.id(), "name": row.name(), "config": row.config_json() })
                    })
                    .collect();
                // A row the probe's base loads too: checked together only.
                let in_base: Vec<&str> = rows
                    .iter()
                    .filter_map(|row| row["name"].as_str())
                    .filter(|name| dsh_probe_base.iter().any(|b| b == name))
                    .collect();
                if unconfined_probe {
                    Vec::new()
                } else if in_base.is_empty() {
                    let report = yoagent_rutis::probe::dsh_with(
                        &layout.adapters,
                        &plan.dsh_dir,
                        &serde_json::Value::Array(rows),
                        &[],
                        None,
                        &probe_options(plugin),
                    )
                    .await;
                    entry.problems.extend(report.problem().map(Problem::new));
                    entry.guidance_chars = Some(report.guidance_chars);
                    // The probe's base has no DSH host: together has it.
                    if !plugin.grants.hosts_nothing() {
                        entry.notes.push(
                            "probed without the DSH host: its grants are not exercised alone"
                                .into(),
                        );
                    }
                    report.tools
                } else {
                    entry.checked_alone = false;
                    entry.notes.push(format!(
                        "not probed alone: the probe's DSH base loads {} itself; checked with the agent together",
                        in_base.join(", ")
                    ));
                    Vec::new()
                }
            }
            PluginKind::Rutis { .. } => {
                match rutis_alone(&manifest, &plan, &session, &plugin.name, &cwd).await {
                    Ok(alone) => {
                        entry.handlers = Some(alone.handlers);
                        entry.notes.extend(alone.notes);
                        entry
                            .problems
                            .extend(alone.problems.into_iter().map(Problem::new));
                        alone.tools
                    }
                    // Waiting for a service another plugin may provide:
                    // `run` would load it with the others.
                    Err(e)
                        if e.downcast_ref::<yoagent_rutis::rows::RowsNotRunning>()
                            .and_then(crate::run::unprovided)
                            .is_some() =>
                    {
                        entry.checked_alone = false;
                        entry.notes.push(format!(
                            "not checked alone: it waits for a service another plugin may provide ({e}); checked with the agent together"
                        ));
                        Vec::new()
                    }
                    Err(e) => {
                        entry.problems.push(Problem::new(e.to_string()));
                        Vec::new()
                    }
                }
            }
            // Built in, and nothing of it starts: nothing to probe.
            PluginKind::Ui(_) => Vec::new(),
            PluginKind::Process { .. } | PluginKind::Hooks { .. } => {
                let home = home.as_deref();
                match process_alone(&manifest, plugin, &session, &cwd, &plan, home).await {
                    Ok(alone) => {
                        entry.handlers = Some(alone.hooks);
                        process_schemas.extend(alone.schemas);
                        alone.tools
                    }
                    Err(e) => {
                        entry.problems.push(Problem::new(e.to_string()));
                        Vec::new()
                    }
                }
            }
        };
        entry.tools = names
            .into_iter()
            .map(|name| {
                let kind = kind_of(
                    gate_off,
                    &name,
                    allowed_or_asks(plugin.allow.contains(&name)),
                );
                Tool::new(name, kind)
            })
            .collect();
        entries.push(entry);
    }
    // Each MCP server: its tools, none called.
    let mut server_tools: Vec<Tool> = Vec::new();
    let mut schemas: Schemas = process_schemas;
    for server in &manifest.mcp {
        let (ecosystem, source) = match &server.transport {
            Transport::Stdio { source, .. } => (Ecosystem::Stdio, source_text(source)),
            Transport::Http { url, .. } => (Ecosystem::Http, url.as_str().to_owned()),
        };
        let mut entry = Entry {
            kind: EntryKind::Mcp,
            name: server.name.clone(),
            ecosystem,
            source,
            checked_alone: true,
            problems: Vec::new(),
            notes: entry_notes
                .iter()
                .filter(|(name, _)| *name == server.name)
                .map(|(_, note)| note.clone())
                .collect(),
            tools: Vec::new(),
            handlers: None,
            guidance_chars: None,
            install_scripts: Vec::new(),
            grants: Vec::new(),
            environment: super::Starts::Server(server).environment(),
            ignored: Vec::new(),
            skills: Vec::new(),
            confined: plan.sandbox.is_some() && ecosystem == Ecosystem::Stdio,
            tier: Tier::of_server(server),
        };
        if let Transport::Stdio {
            source: Source::Package(p),
            ..
        } = &server.transport
        {
            entry.install_scripts = scripts.of(Set::Mcp, p.name());
        }
        match mcp(server, &servers[&server.name]).await {
            Ok(tools) => {
                let prefix = format!("{}__", server.name);
                for tool in tools {
                    schemas.extend([schema_of(tool.as_ref())]);
                    let name = tool.name().to_owned();
                    let own = name.strip_prefix(&prefix).unwrap_or(&name);
                    // A server's names are its own: never judged by name.
                    let kind = match gate_off {
                        true => ToolKind::Runs,
                        false => allowed_or_asks(server.allow.iter().any(|a| a == own)),
                    };
                    entry.tools.push(Tool::new(name, kind));
                }
                server_tools.extend(entry.tools.iter().cloned());
            }
            Err(e) if e.downcast_ref::<super::SignInNeeded>().is_some() => entry.notes.push(
                "it needs a sign-in (`auth = \"oauth\"`): `run` signs it in once the page or the terminal UI is open; `check` does not, so its tools are not listed here, and its `allow` is checked at sign-in".into(),
            ),
            Err(e) => entry.problems.push(Problem::new(e.to_string())),
        }
        if server.oauth() && !entry.tools.is_empty() {
            entry.notes.push(
                "it answered without a sign-in, though agent.toml says it signs in (`auth = \"oauth\"`)".into(),
            );
            // `run` warns of these at sign-in, and runs nothing of the name.
            let prefix = format!("{}__", server.name);
            let offered: Vec<&str> = entry
                .tools
                .iter()
                .filter_map(|t| t.name.strip_prefix(&prefix))
                .collect();
            for allowed in server
                .allow
                .iter()
                .filter(|a| !offered.contains(&a.as_str()))
            {
                entry.notes.push(format!(
                    "it allows `{allowed}`, which it does not offer (it offers: {}): `run` warns of it, and nothing of that name runs",
                    offered.join(", ")
                ));
            }
        }
        entries.push(entry);
    }

    // One name from two plugins: a run is offered one of them (the
    // bridge keeps one per name), so each entry's own list tells.
    let mut by_name: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for entry in entries.iter().filter(|e| e.kind == EntryKind::Plugin) {
        for tool in &entry.tools {
            by_name.entry(&tool.name).or_default().push(&entry.name);
        }
    }
    for (name, plugins) in by_name.iter().filter(|(_, p)| p.len() > 1) {
        agent_notes.push(format!(
            "plugins {} all offer a tool named `{name}`: a run gets one of them",
            plugins.join(", ")
        ));
    }
    let mut agent = Agent {
        notes: agent_notes,
        install_scripts: scripts.base.clone(),
        left_out,
        sandbox: plan.sandbox.as_deref().map(SandboxSaid::from),
        ..agent_of(&manifest)
    };
    if entries.iter().all(|e| e.problems.is_empty()) {
        let expected: Vec<String> = entries
            .iter()
            // A rutis plugin's handlers (a plugin process registers none
            // with the bridge: its hooks are its own extension's).
            .filter(|e| e.ecosystem == Ecosystem::Rutis)
            .filter(|e| e.handlers.as_ref().is_some_and(|h| !h.is_empty()))
            .map(|e| plugins::row_id(&e.name))
            .collect();
        let context = Together_ {
            manifest: &manifest,
            plan: &plan,
            layout: &layout,
            session: &session,
            cwd: &cwd,
            server_tools: &server_tools,
            expected: &expected,
            schemas: &std::sync::Mutex::new(Schemas::new()),
            sources: sources.as_ref(),
            home: home.as_deref(),
        };
        together(&context, &mut agent).await;
        schemas.extend(context.schemas.lock().unwrap().drain());
    }
    // Everything has shut down: what was seen goes to its plugin's entry,
    // else the agent's, after the notes made here.
    drop(watching);
    let seen = std::mem::take(&mut *seen.lock().unwrap_or_else(|e| e.into_inner()));
    for (plugin, note) in seen {
        let entry = plugin.and_then(|name| entries.iter_mut().find(|e| e.name == name));
        // A pi package's compatibility report: its own list, not a note.
        match (entry, note.strip_prefix(super::plugin_log::IGNORED)) {
            (Some(entry), Some(ignored)) => {
                for part in ignored.split("; ") {
                    if !entry.ignored.iter().any(|i| i == part) {
                        entry.ignored.push(part.to_owned());
                    }
                }
            }
            (Some(entry), None) => entry.notes.push(note),
            (None, Some(_)) => {}
            (None, None) => agent.notes.push(note),
        }
    }
    // Each tool seen with its description and arguments' schema.
    let fill = |tools: &mut Vec<Tool>| {
        for tool in tools.iter_mut() {
            if let Some((description, parameters)) = schemas.get(&tool.name) {
                tool.description = Some(description.clone());
                tool.parameters = Some(parameters.clone());
            }
        }
    };
    for entry in &mut entries {
        fill(&mut entry.tools);
    }
    fill(&mut agent.tools);
    Ok(Report::new(entries, agent))
}

/// `check --static` (design §18): what can be known without starting
/// anything — no Node, npm, runtime, server or network. The manifest (read
/// already), the prompt, `[app]`'s icon and each local plugin file; each
/// entry as the manifest gives it, its `allow`ed names its tools; the
/// agent's own tools. An error is what stops `run` before anything starts.
pub fn check_static(manifest: &Manifest) -> Result<Report, BoxError> {
    let cwd = std::env::current_dir().map_err(|e| format!("the current folder: {e}"))?;
    Prompt::read(manifest)?;
    let gate_off = manifest.builtins.gate == GateMode::Off;
    let allowed = |names: &[String], prefix: &str| -> Vec<Tool> {
        names
            .iter()
            .map(|n| {
                let kind = match gate_off {
                    true => ToolKind::Runs,
                    false => ToolKind::Allowed,
                };
                Tool::new(format!("{prefix}{n}"), kind)
            })
            .collect()
    };
    let starts = super::starts(manifest);
    let environment = |name: &str| {
        starts
            .iter()
            .find(|e| e.name() == name)
            .map(|e| e.environment())
            .unwrap_or_default()
    };
    let mut entries = Vec::new();
    for plugin in &manifest.plugins {
        let (ecosystem, source, path) = match &plugin.kind {
            PluginKind::Pi(source) => (Ecosystem::Pi, source_text(source), path_of(source)),
            PluginKind::Dsh(source) => (Ecosystem::Dsh, source_text(source), path_of(source)),
            PluginKind::Rutis { path, .. } => (
                Ecosystem::Rutis,
                path.display().to_string(),
                plugin.builtin.is_none().then(|| path.clone()),
            ),
            PluginKind::Process { path } => (
                Ecosystem::Plugin,
                path.display().to_string(),
                Some(path.clone()),
            ),
            PluginKind::Hooks { path } => (
                Ecosystem::Hooks,
                path.display().to_string(),
                Some(path.clone()),
            ),
            PluginKind::Ui(name) => (Ecosystem::Ui, format!("yobuild:{name}"), None),
        };
        let source = match &plugin.builtin {
            Some(name) => format!("yobuild:{name}"),
            None => source,
        };
        let mut problems = Vec::new();
        if let Some(path) = path.map(|p| manifest.dir.join(p)) {
            match there(&path) {
                Err(why) => problems.push(Problem::new(format!("plugin {}: {why}", plugin.name))),
                Ok(()) if ecosystem == Ecosystem::Rutis => {
                    if let Err(e) = plugins::rutis_ready(&path) {
                        problems.push(Problem::new(format!("plugin {}: {e}", plugin.name)));
                    }
                }
                Ok(()) if ecosystem == Ecosystem::Plugin => {
                    if let Some(why) = process::not_startable(&path) {
                        problems.push(Problem::new(format!("plugin {}: {why}", plugin.name)));
                    }
                }
                Ok(()) => {}
            }
        }
        entries.push(Entry {
            kind: EntryKind::Plugin,
            name: plugin.name.clone(),
            ecosystem,
            source,
            checked_alone: false,
            problems,
            notes: Vec::new(),
            tools: allowed(&plugin.allow, ""),
            handlers: None,
            guidance_chars: None,
            install_scripts: Vec::new(),
            grants: plugin.grants.said(),
            environment: environment(&plugin.name),
            ignored: Vec::new(),
            skills: Vec::new(),
            confined: manifest.sandbox.is_some() && ecosystem != Ecosystem::Ui,
            tier: Tier::of_plugin(plugin),
        });
    }
    for server in &manifest.mcp {
        let (ecosystem, source) = match &server.transport {
            Transport::Stdio { source, .. } => (Ecosystem::Stdio, source_text(source)),
            Transport::Http { url, .. } => (Ecosystem::Http, url.as_str().to_owned()),
        };
        let mut problems = Vec::new();
        if let Transport::Stdio { source, .. } = &server.transport {
            if let Some(path) = path_of(source).map(|p| manifest.dir.join(p)) {
                if let Err(why) = there(&path) {
                    problems.push(Problem::new(format!("mcp {}: {why}", server.name)));
                }
            }
        }
        entries.push(Entry {
            kind: EntryKind::Mcp,
            name: server.name.clone(),
            ecosystem,
            source,
            checked_alone: false,
            problems,
            notes: Vec::new(),
            tools: allowed(&server.allow, &format!("{}__", server.name)),
            handlers: None,
            guidance_chars: None,
            install_scripts: Vec::new(),
            grants: Vec::new(),
            environment: super::Starts::Server(server).environment(),
            ignored: Vec::new(),
            skills: Vec::new(),
            confined: manifest.sandbox.is_some() && ecosystem == Ecosystem::Stdio,
            tier: Tier::of_server(server),
        });
    }
    let sources = match &manifest.extend {
        Some(extend) if extend.asks_registry() => Some(Sources::from_env()?),
        Some(_) => Some(Sources::npm_only()),
        None => None,
    };
    let (session, _driver) = Session::new(false);
    let (mut tools, schemas) = own_tools(manifest, &session, &cwd, sources.as_ref());
    for tool in &mut tools {
        if let Some((description, parameters)) = schemas.get(&tool.name) {
            tool.description = Some(description.clone());
            tool.parameters = Some(parameters.clone());
        }
    }
    let vars = || std::env::vars_os().map(|(k, _)| k);
    let mut agent = Agent {
        together: Together::Static,
        tools,
        left_out: super::left_out(manifest, vars(), cfg!(unix)),
        ..agent_of(manifest)
    };
    let pins = manifest.plugins.iter().any(|p| match &p.kind {
        PluginKind::Pi(s) | PluginKind::Dsh(s) => matches!(s, Source::Package(_)),
        PluginKind::Rutis { .. }
        | PluginKind::Process { .. }
        | PluginKind::Hooks { .. }
        | PluginKind::Ui(_) => false,
    }) || manifest.mcp.iter().any(|m| {
        matches!(
            &m.transport,
            Transport::Stdio {
                source: Source::Package(_),
                ..
            }
        )
    });
    let lock = crate::install::lock_path(manifest);
    if pins && !lock.is_file() {
        agent.notes.push(format!(
            "it pins packages and {} is not there: `run` resolves it with npm first, and `run --locked` refuses",
            lock.display()
        ));
    }
    agent.notes.push(
        "static: nothing was installed or started, so each plugin's and server's tools are only the names its `allow` lists; `check` without --static starts them".into(),
    );
    Ok(Report::new(entries, agent))
}

/// Whether a local file or folder is there, telling a missing one from one
/// that cannot be looked at.
fn there(path: &Path) -> Result<(), String> {
    match std::fs::metadata(path) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("no such file or folder: {}", path.display()))
        }
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// A local source's path, as the manifest gives it.
fn path_of(source: &Source) -> Option<PathBuf> {
    match source {
        Source::Path(path) => Some(path.clone()),
        _ => None,
    }
}

/// The code `entry` runs, for the scan of what it reads
/// (`environment::names_read`): a pi or DSH package's folder in its set (not
/// its dependencies), a local file or folder (a rutis plugin's own file),
/// a stdio server's package or program; why not, when it cannot be found.
fn entry_code(entry: super::Starts<'_>, installed: &install::Installed) -> Result<PathBuf, String> {
    let package = |set: Set, source: &Source| match source {
        Source::Package(p) => plugins::in_set(installed, set, p).map_err(|e| e.to_string()),
        Source::Path(path) => Ok(path.clone()),
        Source::Builtin(name) => Err(format!("`yobuild:{name}` was not resolved to its file")),
    };
    match entry {
        super::Starts::Plugin(plugin, _) => match &plugin.kind {
            PluginKind::Pi(source) => package(Set::Pi, source),
            PluginKind::Dsh(source) => package(Set::Dsh, source),
            PluginKind::Rutis { path, .. } | PluginKind::Process { path } => Ok(path.clone()),
            PluginKind::Ui(_) => Err("a UI plugin starts nothing here".into()),
            PluginKind::Hooks { .. } => {
                Err("its code is the commands its hooks file names: read them there".into())
            }
        },
        super::Starts::Server(server) => match &server.transport {
            Transport::Stdio { source, .. } => package(Set::Mcp, source),
            Transport::Http { .. } => Err("an HTTP server starts nothing here".into()),
        },
    }
}

fn source_text(source: &Source) -> String {
    match source {
        Source::Package(p) => p.spec(),
        Source::Path(path) => path.display().to_string(),
        Source::Builtin(name) => format!("yobuild:{name}"),
    }
}

/// The tools one run is offered, each with who offered it (read before
/// the run finishes: the registry forgets a run's offers then): the
/// bridge's hooks called directly (`start_run`, `tools`, one
/// `before_model`, `finish`), as the probe does — no model asked. A run
/// stopped or failed at its first request is an error: every run would be.
/// A tool one run is offered, and who offered it.
struct Offer {
    name: String,
    owner: Option<ToolOwner>,
    description: String,
    parameters: serde_json::Value,
}

async fn offered(bridge: &RutisBridge) -> Result<Vec<Offer>, BoxError> {
    let cancel = CancellationToken::new();
    let prompt = [Message::user("check")];
    let run = RunContext::new(RUN, &prompt, &cancel);
    let mut hooks = bridge
        .extension()
        .start_run(&run)
        .await
        .map_err(|e| format!("starting a run: {e}"))?;
    let tools: Vec<(String, String, serde_json::Value)> = hooks
        .tools(&run)
        .await
        .iter()
        .map(|t| {
            (
                t.name().to_owned(),
                t.description().to_owned(),
                t.parameters_schema(),
            )
        })
        .collect();
    let turn = TurnContext::new("", &prompt, &[], RUN).with_run_prompts(&prompt);
    let stopped = match hooks.before_model(&turn).await {
        TurnDecision::Stop(why) | TurnDecision::Fail(why) => Some(why),
        _ => None,
    };
    let owned = tools
        .into_iter()
        .map(|(name, description, parameters)| Offer {
            owner: bridge.registry().offered_by(RUN, &name),
            name,
            description,
            parameters,
        })
        .collect();
    hooks
        .finish(&RunOutcome::new(RunEnd::Completed, None))
        .await;
    match stopped {
        Some(why) => Err(format!("a run would stop at its first request: {why}").into()),
        None => Ok(owned),
    }
}

/// One plugin process checked alone.
struct ProcessAlone {
    hooks: Vec<String>,
    tools: Vec<String>,
    schemas: Schemas,
}

/// A `plugin = …` entry alone: started as `run` starts it (its command,
/// environment, sandbox and host functions), asked what it is, and closed.
async fn process_alone(
    manifest: &Manifest,
    plugin: &crate::manifest::Plugin,
    session: &Session,
    cwd: &Path,
    plan: &plugins::Plan,
    home: Option<&Path>,
) -> Result<ProcessAlone, BoxError> {
    let mut alone = manifest.clone();
    alone.plugins.retain(|p| p.name == plugin.name);
    let host = std::sync::Arc::new(super::host::Host::new(
        session.clone(),
        &alone,
        cwd,
        super::gate(&alone, session, cwd, None),
        false,
        &plan.pi_names(),
    ));
    let ask_owner = alone
        .builtins
        .ask_owner
        .then(|| AskOwner::new(session.clone()));
    let processes = process::Processes::start(process::Starting {
        manifest: &alone,
        sandbox: plan.sandbox.as_deref(),
        host,
        ask_owner,
        home,
        pi: &plan
            .pi_plugins
            .iter()
            .filter(|(name, _)| *name == plugin.name)
            .cloned()
            .collect::<Vec<_>>(),
        pi_adapter: &plan.pi_adapter,
        session,
    })
    .await?;
    let started = processes
        .get(&plugin.name)
        .ok_or_else(|| format!("plugin {}: it was not started", plugin.name))?;
    let info = started.info();
    let mut found = ProcessAlone {
        hooks: process::hooks_of(started)
            .into_iter()
            .map(str::to_owned)
            .collect(),
        tools: info.tools().iter().map(|t| t.name.clone()).collect(),
        schemas: info
            .tools()
            .iter()
            .map(|t| {
                (
                    t.name.clone(),
                    (t.description.clone(), t.parameters.clone()),
                )
            })
            .collect(),
    };
    // A pi plugin's tools are each run's (the pi adapter lists them as a
    // run starts): one run's. The hooks adapter says with its first run
    // what of its file it does not run.
    let offered = match plugin.kind {
        PluginKind::Pi(_) | PluginKind::Hooks { .. } => process_offered(&processes).await,
        _ => Ok(Vec::new()),
    };
    processes.close().await;
    for tool in offered? {
        found.tools.push(tool.name.clone());
        found
            .schemas
            .insert(tool.name, (tool.description, tool.parameters));
    }
    Ok(found)
}

/// A tool a plugin process offered a run.
struct ProcessOffer {
    plugin: String,
    name: String,
    description: String,
    parameters: serde_json::Value,
}

/// The tools one run is offered by the plugin processes, in the manifest's
/// order: each one's hooks called directly, as [`offered`] calls the
/// bridge's (a run of its own, so `Offered` keeps them apart).
async fn process_offered(processes: &process::Processes) -> Result<Vec<ProcessOffer>, BoxError> {
    let cancel = CancellationToken::new();
    let prompt = [Message::user("check")];
    let run = RunContext::new(RUN, &prompt, &cancel);
    let mut all = Vec::new();
    for extension in processes.extensions() {
        let said = extension.name().to_owned();
        let plugin = said.strip_prefix("plugin:").unwrap_or(&said).to_owned();
        let mut hooks = extension
            .start_run(&run)
            .await
            .map_err(|e| format!("{said}: starting a run: {e}"))?;
        for tool in hooks.tools(&run).await {
            all.push(ProcessOffer {
                plugin: plugin.clone(),
                name: tool.name().to_owned(),
                description: tool.description().to_owned(),
                parameters: tool.parameters_schema(),
            });
        }
        let turn = TurnContext::new("", &prompt, &[], RUN).with_run_prompts(&prompt);
        let stopped = match hooks.before_model(&turn).await {
            TurnDecision::Stop(why) | TurnDecision::Fail(why) => Some(why),
            _ => None,
        };
        hooks
            .finish(&RunOutcome::new(RunEnd::Completed, None))
            .await;
        if let Some(why) = stopped {
            return Err(format!("a run would stop at its first request ({said}): {why}").into());
        }
    }
    Ok(all)
}

/// Waits until the handlers `of` returns stop changing (unchanged for
/// [`STILL`] once there are some), at most [`SETTLE`]; their names.
async fn settled(of: impl Fn() -> Vec<String>) -> Vec<String> {
    let deadline = Instant::now() + SETTLE;
    let mut last = of();
    let mut since = Instant::now();
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let now = of();
        if now != last {
            last = now;
            since = Instant::now();
        } else if !last.is_empty() && since.elapsed() >= STILL {
            break;
        }
    }
    last
}

/// Shuts a root of `check`'s down; one whose runtimes do not stop is said.
async fn shut(root: &Ctx) -> Option<String> {
    match tokio::time::timeout(Duration::from_secs(10), root.shutdown()).await {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(format!("shutting its runtimes down: {e}")),
        Err(_) => Some("its runtimes were still running after 10 s".into()),
    }
}

/// A root of its own with yobuild's services on it (`run`'s, with no
/// scratch — `check` makes none — and not `--once`), for a host started
/// apart.
fn services_on(
    root: &Ctx,
    session: &Session,
    manifest: &Manifest,
    cwd: &Path,
) -> Result<(), BoxError> {
    services::provide(root, session)?;
    super::host::provide(
        root,
        std::sync::Arc::new(super::host::Host::new(
            session.clone(),
            manifest,
            cwd,
            super::gate(manifest, session, cwd, None),
            false,
            &[],
        )),
    )?;
    let ask_owner = manifest
        .builtins
        .ask_owner
        .then(|| AskOwner::new(session.clone()));
    services::provide_ask_owner(root, ask_owner)?;
    Ok(())
}

/// What a rutis plugin did alone.
struct Alone {
    handlers: Vec<String>,
    tools: Vec<String>,
    problems: Vec<String>,
    notes: Vec<String>,
}

/// A rutis plugin alone, in its own runtime as `run` loads it: the handlers
/// its row registers (given [`SETTLE`]), the tools a run is offered from
/// its row; a row that stopped meanwhile, or a run that would stop, a
/// problem; tools offered from no row (a Cordis child of a plugin that does
/// not inject `yoagent`) a note.
async fn rutis_alone(
    manifest: &Manifest,
    plan: &plugins::Plan,
    session: &Session,
    name: &str,
    cwd: &Path,
) -> Result<Alone, BoxError> {
    let id = plugins::row_id(name);
    let row = plan
        .rows
        .iter()
        .find(|row| row.id() == id)
        .ok_or_else(|| format!("no row {id}"))?
        .clone();
    let (runtime, dir) = plan
        .rutis
        .iter()
        .enumerate()
        .map(|(at, dir)| (plugins::rutis_runtime_name(at), dir))
        .find(|(runtime, _)| row.runtime_is(runtime))
        .ok_or_else(|| format!("no runtime for {id}"))?;
    let root = crate::frontend::host::root()?;
    let result = async {
        let bridge = RutisBridge::install(&root)?;
        services_on(&root, session, manifest, cwd)?;
        let mut builder = PluginHost::builder().node(&runtime, dir);
        for service in super::SHARED {
            builder = builder.share(service);
        }
        let runtimes = [(runtime.clone(), dir.clone())];
        builder = super::kept_environment(builder, manifest, plan, &runtimes);
        let mut host = builder.start(&root).await?;
        host.load([row]).await?;
        let handlers = settled(|| {
            let mut names: Vec<String> = bridge
                .registry()
                .handlers()
                .into_iter()
                .filter(|h| h.owner() == id)
                .map(|h| h.name().to_owned())
                .collect();
            names.sort();
            names
        })
        .await;
        let mut alone = Alone {
            handlers,
            tools: Vec::new(),
            problems: host
                .stopped(&[])
                .into_iter()
                .map(|stopped| format!("it stopped: {stopped}"))
                .collect(),
            notes: Vec::new(),
        };
        match offered(&bridge).await {
            Ok(offered) => {
                for Offer {
                    name: tool, owner, ..
                } in offered
                {
                    match owner {
                        Some(owner) if owner.owner() == id => alone.tools.push(tool),
                        None => alone.notes.push(format!(
                            "it offers `{tool}` from no plugin row (a child plugin's, its parent not injecting `yoagent`): the tool asks"
                        )),
                        Some(_) => {}
                    }
                }
            }
            Err(e) => alone.problems.push(e.to_string()),
        }
        drop(host);
        Ok::<_, BoxError>(alone)
    }
    .await;
    let shut = shut(&root).await;
    let mut alone = result?;
    alone.notes.extend(shut);
    Ok(alone)
}

/// What `together` needs (one argument).
#[allow(non_camel_case_types)]
struct Together_<'a> {
    manifest: &'a Manifest,
    plan: &'a plugins::Plan,
    layout: &'a Layout,
    session: &'a Session,
    cwd: &'a Path,
    /// The servers' tools, as their entries judged them.
    server_tools: &'a [Tool],
    /// The rows that registered handlers alone.
    expected: &'a [String],
    /// Where the tools' descriptions and schemas go.
    schemas: &'a std::sync::Mutex<Schemas>,
    /// `find_plugin`'s, with `[extend]`.
    sources: Option<&'a Sources>,
    /// yobuild's home, when the caller named one.
    home: Option<&'a Path>,
}

/// The agent's own tools, as the gate treats them — yoagent's,
/// `ask_owner`, `find_plugin` and `load_plugin` — with their schemas.
fn own_tools(
    manifest: &Manifest,
    session: &Session,
    cwd: &Path,
    sources: Option<&Sources>,
) -> (Vec<Tool>, Schemas) {
    let gate_off = manifest.builtins.gate == GateMode::Off;
    let yoagents = tools_for(manifest.builtins.tools, cwd, &[]);
    let mut seen: Schemas = yoagents.iter().map(|t| schema_of(t.as_ref())).collect();
    let mut tools = Vec::new();
    for tool in &yoagents {
        let name = tool.name();
        let otherwise = match READ_ONLY_TOOLS.contains(&name) {
            true => ToolKind::Free,
            false => ToolKind::Judged,
        };
        tools.push(Tool::new(name, kind_of(gate_off, name, otherwise)));
    }
    if manifest.builtins.ask_owner {
        seen.extend([schema_of(&AskOwner::new(session.clone()))]);
        tools.push(Tool::new(
            AskOwner::TOOL,
            kind_of(gate_off, AskOwner::TOOL, ToolKind::Allowed),
        ));
    }
    if let Some(extend) = &manifest.extend {
        if let Some(sources) = sources {
            let find = FindPlugin::new(session.clone(), extend.clone(), sources.clone());
            let files = super::load::Files {
                manifest: String::new(),
                lock: String::new(),
                shared: Vec::new(),
            };
            let load = super::load::LoadPlugin::new(
                session.clone(),
                files,
                manifest,
                extend.clone(),
                find.clone(),
                super::load::Loaded::default(),
                false,
                None,
                cwd,
                None,
            );
            seen.extend([schema_of(&find), schema_of(&load)]);
        }
        tools.push(Tool::new(FindPlugin::TOOL, ToolKind::Allowed));
        tools.push(Tool::new(super::load::LoadPlugin::TOOL, ToolKind::Allowed));
    }
    (tools, seen)
}

/// The agent together, through `run`'s own start: a refusal there is a
/// problem; then the tools one run is offered, how the gate treats each,
/// and what `run` would only warn about (notes).
async fn together(context: &Together_<'_>, agent: &mut Agent) {
    let Together_ {
        manifest,
        plan,
        layout,
        session,
        cwd,
        server_tools,
        expected,
        schemas,
        sources,
        ..
    } = *context;
    let root = match crate::frontend::host::root() {
        Ok(root) => root,
        Err(e) => {
            agent.problems.push(Problem::new(e.to_string()));
            return;
        }
    };
    let result = async {
        // `_dsh_home` keeps DSH's private home while the runtime uses it
        // (`_` alone would drop it at once).
        let Started {
            bridge,
            host,
            dsh_home: _dsh_home,
            processes,
            ..
        } = match start(
            &root, manifest, plan, layout, session, cwd, None, false, context.home,
        )
        .await
        {
            Ok(started) => started,
            Err(e) => {
                agent.together = Together::Refused;
                agent
                    .problems
                    .push(Problem::new(format!("`run` would refuse it at start: {e}")));
                return Ok(());
            }
        };
        agent.together = Together::Started;
        // A rutis plugin that registered handlers alone registers them here
        // too, in its own time; one that does not is a problem.
        let owners = settled(|| {
            let mut owners: Vec<String> = bridge
                .registry()
                .handlers()
                .iter()
                .map(|h| h.owner().to_owned())
                .filter(|owner| expected.contains(owner))
                .collect();
            owners.sort();
            owners.dedup();
            owners
        })
        .await;
        for row in expected.iter().filter(|row| !owners.contains(row)) {
            agent.problems.push(Problem::new(format!(
                "{row} registered its handlers alone, but none with the other plugins"
            )));
        }
        for stopped in host.stopped(&[]) {
            agent.problems.push(Problem::new(format!("a plugin stopped: {stopped}")));
        }
        for (plugin, why) in processes.gone() {
            agent.problems.push(Problem::new(format!(
                "a plugin stopped: plugin {plugin} stopped: {why}"
            )));
        }
        let offered = offered(&bridge).await?;
        let by_process = process_offered(&processes).await?;
        // The agent's own tools: yoagent's, ask_owner, the servers'.
        let (mut tools, mut seen) = own_tools(manifest, session, cwd, sources);
        seen.extend(by_process.iter().map(|o| (o.name.clone(), (o.description.clone(), o.parameters.clone()))));
        seen.extend(offered.iter().map(|o| (o.name.clone(), (o.description.clone(), o.parameters.clone()))));
        schemas.lock().unwrap().extend(seen);
        let mut own: HashSet<String> = tools.iter().map(|t| t.name.clone()).collect();
        own.extend(server_tools.iter().map(|t| t.name.clone()));
        let adapters = Adapters {
            pi: plan.pi_handler.clone(),
            dsh: plan.dsh_handler.clone(),
        };
        // The gate's rule (`offered_check`), on the owners kept from the
        // run: not one of the agent's own, and offered by an owner an entry
        // allowing the name accepts.
        let offerers = offerers(manifest, plan);
        let accepted = |name: &str, owner: Option<&ToolOwner>| {
            owner.is_some_and(|owner| {
                offerers
                    .get(name)
                    .is_some_and(|all| all.iter().any(|o| o.offers(owner, &adapters)))
            })
        };
        let gate_off = manifest.builtins.gate == GateMode::Off;
        tools.extend(server_tools.iter().cloned());
        for Offer { name, owner, .. } in &offered {
            let by = owner.as_ref().map_or("no plugin row", |o| o.owner());
            if own.contains(name) {
                agent.notes.push(format!(
                    "`{name}`, offered by {by}, is named like the agent's own tool: yoagent keeps its own"
                ));
                continue;
            }
            let otherwise = match accepted(name, owner.as_ref()) {
                true => ToolKind::Allowed,
                false => ToolKind::Asks,
            };
            tools.push(Tool::new(name.clone(), kind_of(gate_off, name, otherwise)));
        }
        // The plugin processes' tools, after the bridge's: yoagent keeps
        // the first of a name, and the gate frees one only for the plugin
        // that offered it.
        let mut process_tools: Vec<&ProcessOffer> = Vec::new();
        for offer in &by_process {
            let name = &offer.name;
            let by = process::label(&offer.plugin);
            if own.contains(name) {
                agent.notes.push(format!(
                    "`{name}`, offered by {by}, is named like the agent's own tool: yoagent keeps its own"
                ));
                continue;
            }
            if offered.iter().any(|o| o.name == *name)
                || process_tools.iter().any(|o| o.name == *name)
            {
                agent.notes.push(format!(
                    "`{name}`, offered by {by}, is offered by another plugin first: yoagent keeps the first"
                ));
                continue;
            }
            let allows = manifest
                .plugins
                .iter()
                .any(|p| p.name == offer.plugin && p.allow.contains(name));
            let otherwise = match allows {
                true => ToolKind::Allowed,
                false => ToolKind::Asks,
            };
            tools.push(Tool::new(name.clone(), kind_of(gate_off, name, otherwise)));
            process_tools.push(offer);
        }
        agent.tools = tools;
        // Each plugin's allowed names, as `run`'s `AllowedCheck` says them
        // after a run: one nobody offered, and one offered only by an owner
        // no entry allowing it accepts.
        for plugin in &manifest.plugins {
            for name in &plugin.allow {
                let Some(Offer { owner, .. }) = offered.iter().find(|o| o.name == *name) else {
                    // A plugin process's: the one yoagent keeps it from.
                    if let Some(offer) = process_tools.iter().find(|o| o.name == *name) {
                        let allows = |p: &crate::manifest::Plugin| {
                            p.name == offer.plugin && p.allow.contains(name)
                        };
                        if !manifest.plugins.iter().any(allows) {
                            agent.notes.push(format!(
                                "plugin {} allows `{name}`, but it was offered by `{}`, not by it: the tool asks",
                                plugin.name,
                                process::label(&offer.plugin)
                            ));
                        }
                        continue;
                    }
                    agent.notes.push(format!(
                        "plugin {} allows `{name}`, which no plugin offered (a typo, or offered only in some runs)",
                        plugin.name
                    ));
                    continue;
                };
                if accepted(name, owner.as_ref()) {
                    continue;
                }
                agent.notes.push(match owner {
                    Some(owner) => format!(
                        "plugin {} allows `{name}`, but it was offered by `{}`, not by it: the tool asks",
                        plugin.name,
                        owner.owner()
                    ),
                    None => format!(
                        "plugin {} allows `{name}`, but it was offered from no plugin row (it must inject `yoagent`: a child plugin registers through its parent's row only if the parent does)",
                        plugin.name
                    ),
                });
            }
        }
        processes.close().await;
        drop(host);
        Ok::<_, BoxError>(())
    }
    .await;
    if let Err(e) = result {
        agent.problems.push(Problem::new(e.to_string()));
    }
    if let Some(shut) = shut(&root).await {
        agent.notes.push(shut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_extend_note_says_each_kind_its_sources_and_what_a_package_gets() {
        use crate::manifest::{Extend, ExtendKind};
        let with = |kinds: Vec<ExtendKind>| {
            extend_note(&Extend {
                kinds,
                ..Extend::default()
            })
        };
        let mcp = with(vec![ExtendKind::Mcp]);
        assert_eq!(
            mcp,
            "[extend]: the agent may search the MCP registry and npm for MCP servers (`find_plugin`, versions published 7 or more days ago) and load up to 2 a session (`load_plugin`, in 4 calls): each with the owner's approval before it starts and again with its tools, which all ask, call by call; nothing is written to the manifest"
        );
        let tail = "; a pi or DSH package loaded runs in a runtime of its own with its tools only: no hooks, grants, config or host services";
        assert_eq!(
            with(vec![ExtendKind::Mcp, ExtendKind::Pi]),
            format!(
                "{}{tail}",
                mcp.replace("MCP servers (", "MCP servers and pi packages (")
            )
        );
        assert_eq!(
            with(vec![ExtendKind::Dsh, ExtendKind::Pi, ExtendKind::Mcp]),
            format!(
                "{}{tail}",
                mcp.replace(
                    "MCP servers (",
                    "DSH packages, pi packages and MCP servers ("
                )
            )
        );
        assert_eq!(
            with(vec![ExtendKind::Pi]),
            format!(
                "{}{tail}",
                mcp.replace(
                    "the MCP registry and npm for MCP servers",
                    "npm for pi packages"
                )
            )
        );
        let remote = "; a remote MCP server is connected over https, nothing of it running here: each call sends its arguments to its host, and the owner names the environment variable of any credential it takes";
        assert_eq!(
            with(vec![ExtendKind::Remote]),
            format!(
                "{}{remote}",
                mcp.replace(
                    "the MCP registry and npm for MCP servers (`find_plugin`, versions published 7 or more days ago)",
                    "the MCP registry for remote MCP servers (`find_plugin`)"
                )
            )
        );
        // Beside a package kind, the age stays: it is the packages'.
        assert!(with(vec![ExtendKind::Remote, ExtendKind::Pi])
            .contains("(`find_plugin`, versions published 7 or more days ago)"));
    }

    fn entry(name: &str, ecosystem: Ecosystem) -> Entry {
        Entry {
            kind: EntryKind::Plugin,
            name: name.into(),
            ecosystem,
            source: format!("./{name}.ts"),
            checked_alone: true,
            problems: Vec::new(),
            notes: Vec::new(),
            tools: Vec::new(),
            handlers: None,
            guidance_chars: None,
            install_scripts: Vec::new(),
            grants: Vec::new(),
            environment: Vec::new(),
            ignored: Vec::new(),
            skills: Vec::new(),
            confined: false,
            tier: Tier::Container,
        }
    }

    fn tool(name: &str, kind: ToolKind) -> Tool {
        Tool::new(name, kind)
    }

    #[test]
    fn the_text_says_each_entry_then_the_agent() {
        let mut pi = entry("p", Ecosystem::Pi);
        pi.tools = vec![
            tool("todo", ToolKind::Allowed),
            tool("edit", ToolKind::Judged),
        ];
        pi.install_scripts = vec!["esbuild".into()];
        let mut dsh = entry("d", Ecosystem::Dsh);
        dsh.guidance_chars = Some(12);
        dsh.notes = vec!["a note".into()];
        let mut rutis = entry("r", Ecosystem::Rutis);
        rutis.handlers = Some(vec!["a".into(), "b".into()]);
        rutis.grants = vec!["workspace".into(), "wake".into()];
        rutis.confined = true;
        let mut empty = entry("e", Ecosystem::Rutis);
        empty.handlers = Some(Vec::new());
        let agent = Agent {
            name: "x".into(),
            together: Together::Started,
            tools: vec![tool("read_file", ToolKind::Free)],
            install_scripts: vec!["koffi".into()],
            ..Agent::default()
        };
        let report = Report::new(vec![pi, dsh, rutis, empty], agent);
        assert!(report.ok);
        assert_eq!(
            report.text(),
            "plugin p  pi ./p.ts  ok\n\
             \x20 tools: todo (allowed), edit (judged per call)\n\
             \x20 install scripts not run: esbuild\n\
             plugin d  dsh ./d.ts  ok\n\
             \x20 tools: none\n\
             \x20 prompt guidance: 12 characters\n\
             \x20 note: a note\n\
             plugin r  rutis ./r.ts  ok\n\
             \x20 handlers: a, b\n\
             \x20 grants: workspace, wake\n\
             \x20 confined by the sandbox\n\
             plugin e  rutis ./e.ts  ok\n\
             \x20 handlers: none (it offers no tool)\n\
             agent x: ok\n\
             \x20 tools: read_file (free)\n\
             \x20 install scripts not run (the DSH base): koffi\n"
        );
        // In the JSON too; an entry with none has no `grants`.
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(
            json["entries"][2]["grants"],
            serde_json::json!(["workspace", "wake"])
        );
        assert!(json["entries"][0].get("grants").is_none());
    }

    #[test]
    fn problems_and_entries_not_checked_are_said() {
        let mut bad = entry("b", Ecosystem::Pi);
        bad.problems = vec![Problem::new("one"), Problem::new("two")];
        let mut skipped = entry("s", Ecosystem::Dsh);
        skipped.checked_alone = false;
        skipped.notes = vec!["not probed alone".into()];
        let report = Report::new(
            vec![bad, skipped.clone()],
            Agent {
                name: "x".into(),
                ..Agent::default()
            },
        );
        assert!(!report.ok);
        assert_eq!(
            report.text(),
            "plugin b  pi ./b.ts  2 problems\n\
             \x20 problem: one\n\
             \x20 problem: two\n\
             plugin s  dsh ./s.ts  not checked\n\
             \x20 note: not probed alone\n\
             agent x: not started together: an entry has a problem\n"
        );
        // Refused together: one problem, and the skipped entry is not "ok".
        let refused = Report::new(
            vec![skipped],
            Agent {
                name: "x".into(),
                together: Together::Refused,
                problems: vec![Problem::new("`run` would refuse it")],
                ..Agent::default()
            },
        );
        assert!(!refused.ok);
        assert!(refused
            .text()
            .ends_with("not checked\n  note: not probed alone\nagent x: 1 problem\n  problem: `run` would refuse it\n"));
    }

    #[test]
    fn json_is_camel_case_with_a_verdict_and_a_version() {
        let mut e = entry("d", Ecosystem::Dsh);
        e.guidance_chars = Some(3);
        let report = Report::new(
            vec![e],
            Agent {
                name: "x".into(),
                together: Together::Started,
                ..Agent::default()
            },
        );
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["version"], 7);
        assert_eq!(json["agent"]["extend"], serde_json::Value::Null);
        assert_eq!(json["agent"]["sandbox"], serde_json::Value::Null);
        assert_eq!(json["entries"][0]["confined"], false);
        assert_eq!(json["ok"], true);
        assert_eq!(json["agent"]["together"], "started");
        assert_eq!(json["entries"][0]["kind"], "plugin");
        assert_eq!(json["entries"][0]["ecosystem"], "dsh");
        assert_eq!(json["entries"][0]["checkedAlone"], true);
        assert_eq!(json["entries"][0]["guidanceChars"], 3);
        let mut bad = entry("b", Ecosystem::Pi);
        bad.problems = vec![Problem::new("one")];
        let json = serde_json::to_value(Report::new(vec![bad], Agent::default())).unwrap();
        assert_eq!(
            json["entries"][0]["problems"][0],
            serde_json::json!({ "message": "one" })
        );
    }

    #[test]
    fn a_tool_the_gate_judges_by_name_is_judged_whoever_offers_it() {
        for name in JUDGED_TOOLS {
            assert_eq!(kind_of(false, name, ToolKind::Asks), ToolKind::Judged);
            assert_eq!(kind_of(true, name, ToolKind::Asks), ToolKind::Runs);
        }
        assert_eq!(kind_of(false, "todo", ToolKind::Allowed), ToolKind::Allowed);
    }

    #[test]
    fn a_tier_is_local_for_what_reaches_the_owners_machine() {
        let manifest = Manifest::parse(
            r#"[agent]
name = "a"
model = "deepseek/deepseek-flash"

[[plugin]]
name = "plain"
rutis = "./p.ts"
runtime = "node"

[[plugin]]
name = "folder"
rutis = "./f.ts"
runtime = "node"
grants = { workspace = true }

[[plugin]]
name = "wakes"
rutis = "./w.ts"
runtime = "node"
grants = { wake = true, model = "info" }

[[plugin]]
name = "env"
rutis = "./e.ts"
runtime = "node"
grants = { env = ["LANG"] }

[[plugin]]
name = "exec"
pi = "./x.ts"
grants = { exec = "gate" }

[[plugin]]
name = "pi"
pi = "./y.ts"

[[mcp]]
name = "web"
url = "https://example.com/mcp"

[[mcp]]
name = "proc"
npm = "./server"

[[mcp]]
name = "handed"
npm = "./server"
env = { LANG = "${LANG}" }
"#,
            Path::new("agent.toml"),
            Path::new("/agents"),
        )
        .unwrap();
        let plugins: Vec<(&str, Tier)> = manifest
            .plugins
            .iter()
            .map(|p| (p.name.as_str(), Tier::of_plugin(p)))
            .collect();
        assert_eq!(
            plugins,
            [
                ("plain", Tier::Container),
                ("folder", Tier::Local),
                ("wakes", Tier::Container),
                ("env", Tier::Local),
                ("exec", Tier::Local),
                ("pi", Tier::Local),
            ]
        );
        let servers: Vec<Tier> = manifest.mcp.iter().map(Tier::of_server).collect();
        assert_eq!(servers, [Tier::Remote, Tier::Container, Tier::Local]);
    }
}
