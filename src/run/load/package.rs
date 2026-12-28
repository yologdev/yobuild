//! A pi or DSH package `load_plugin` loads (design §14 "Stage 2"): installed
//! as its set says, in a process of its own — yobuild's pi or DSH host in
//! its tools-only mode (`process::start_loaded`): the package's tools,
//! listed once as it starts, and no hook; no grant, no config, no host
//! function, no host service. Its tools are read from what it listed for
//! the second question, and offered from the next turn once kept
//! (yoagent-plugins' `PluginTools`, as `<name>__<tool>`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value as Json};
use yoagent::ToolContext;
use yoagent_plugins::Plugin;

use super::{
    clip, failed, first_details, reads, refused, second_details, tools_problem, Kept, LoadPlugin,
    Reads, Refused, Running,
};
use crate::builtins::Candidate;
use crate::frontend::host::Row;
use crate::frontend::NoticeLevel;
use crate::install::Set;
use crate::manifest::ExtendKind;
use crate::run::plugins;
use crate::run::process::{LoadedPackage, LoadedStart};

/// What a loaded package runs on.
#[derive(Clone)]
pub(crate) struct Plugins {
    /// yobuild's adapters runtime set: `pi/`, `dsh/`.
    pub adapters: PathBuf,
    /// The cache's home (the SDK and the start file go there), if given.
    pub home: Option<PathBuf>,
}

/// What reading the installed package found.
pub(super) enum Found {
    /// The pi extensions, and what it ships besides that is not loaded.
    Pi {
        extensions: Vec<Json>,
        notes: Vec<String>,
    },
    /// The DSH package's rows (`loaded:<name>:<row>`).
    Dsh { rows: Vec<Row> },
}

/// Step 4 for a package: its set's folder, what it holds, the install
/// scripts not run, what its code reads.
struct Installed {
    dir: PathBuf,
    found: Found,
    scripts: Vec<String>,
    reads: Reads,
}

/// Ends a package's process when dropped armed (a refusal, a run stopped,
/// the call dropped), in a task of its own.
pub(super) struct CloseOnDrop(Option<Plugin>);

impl CloseOnDrop {
    /// Ended now, waited for (the owner's Block).
    pub(super) async fn now(mut self) {
        if let Some(plugin) = self.0.take() {
            plugin.close(CLOSE).await;
        }
    }

    /// Kept: nothing ended.
    fn disarm(mut self) {
        self.0 = None;
    }
}

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        if let Some(plugin) = self.0.take() {
            tokio::spawn(async move { plugin.close(CLOSE).await });
        }
    }
}

/// How long a package's process is given to leave (its extensions' own
/// shutdown runs first), then killed.
const CLOSE: std::time::Duration = std::time::Duration::from_secs(8);

impl LoadPlugin {
    /// Steps 4 to 7 for a pi or DSH package (`candidate`), named `name`.
    pub(super) async fn load_package(
        &self,
        candidate: &Candidate,
        package: &str,
        version: &str,
        name: &str,
        ctx: &ToolContext,
    ) -> Result<String, Refused> {
        let kind = candidate.kind;
        let Some(on) = self.plugins.clone() else {
            return Err(refused("this session starts no plugins to load it beside"));
        };
        // 4. Installed, running nothing; what it holds read from its files.
        let set = match kind {
            ExtendKind::Pi => Set::Pi,
            ExtendKind::Dsh => Set::Dsh,
            ExtendKind::Mcp | ExtendKind::Remote => {
                return Err(refused("an MCP server is not loaded as a package"))
            }
        };
        let (adapters, keys, withheld) = (
            on.adapters.clone(),
            self.keys.clone(),
            self.withheld.clone(),
        );
        let (package_, id) = (package.to_owned(), format!("loaded:{name}"));
        let Installed {
            dir,
            found,
            scripts,
            reads,
        } = self
            .install(set, package, version, ctx, move |dir, scripts| {
                let code = dir.join("node_modules").join(&package_);
                let found = match set {
                    Set::Pi => {
                        let found = plugins::pi_package(&adapters, &code, &package_, &keys);
                        let found = found.map_err(|e| format!("{package_}: {e}"))?;
                        Found::Pi {
                            extensions: found.extensions,
                            notes: {
                                // (A loaded package gets its tools only.)
                                let mut notes = found.notes;
                                if !found.skills.is_empty() {
                                    notes.push(format!(
                                        "{package_}: its {} skills are not loaded (a loaded package runs with its tools only)",
                                        found.skills.len()
                                    ));
                                }
                                notes
                            },
                        }
                    }
                    Set::Mcp => return Err("an MCP server is not loaded as a package".into()),
                    Set::Dsh => {
                        let rows = plugins::dsh_package(
                            &adapters, &dir, &package_, &code, &id, None, &keys,
                        );
                        let (rows, _) = rows.map_err(|e| format!("{package_}: {e}"))?;
                        Found::Dsh { rows }
                    }
                };
                Ok(Installed {
                    reads: reads(&code, &withheld),
                    dir,
                    found,
                    scripts,
                })
            })
            .await?;
        // 5. Ask: start it?
        let mut extra = match &found {
            Found::Pi { notes, .. } => notes.clone(),
            Found::Dsh { .. } => Vec::new(),
        };
        extra.push(
            "It runs in a process of its own with its tools only: its hooks are not called, and it gets no grants, config or host services.".into(),
        );
        let details = first_details(
            candidate,
            version,
            name,
            &[],
            &self.cwd,
            &scripts,
            &reads,
            &extra,
        );
        let label = kind.label();
        let title =
            format!("Start the {label} {package}@{version} as {name}? (asked by the agent)");
        self.ask(title, details, package, "start it", ctx).await?;
        // 6. Started in a process of its own; its tools read and judged.
        // (The name is never given again this session: `LoadPlugin::name`.)
        super::locked(&self.state).tried.insert(name.to_owned());
        let started = self.start_package(&on, name, &dir, found, package);
        let started = tokio::select! {
            _ = ctx.cancel.cancelled() => return Err(refused("the run was stopped while it started")),
            started = started => started?,
        };
        let plugin = started.plugin.clone();
        let close = CloseOnDrop(Some(plugin.clone()));
        let listed = plugin.info().tools();
        if listed.is_empty() {
            return Err(failed(format!(
                "{package}: it offered no tools as a loaded package gets them (in a process of its own, no grants, no config)"
            )));
        }
        let own: Vec<String> = listed.iter().map(|t| t.name.clone()).collect();
        let own = tools_problem(name, &own).map_err(|e| {
            failed(format!(
                "{package}: {e} (as a loaded {label} gets them: in a process of its own, no grants, no config)"
            ))
        })?;
        // 7. Ask: keep it?
        let title = format!(
            "Keep the {label} {name}? It offers: {}",
            clip(&own.join(", "), 200)
        );
        let details = second_details(
            &format!("the {label}"),
            listed.iter().map(|t| {
                (
                    format!("{name}__{}", t.name),
                    t.description.clone(),
                    t.parameters.clone(),
                )
            }),
        );
        if let Err(no) = self.ask(title, details, package, "keep it", ctx).await {
            close.now().await;
            return Err(no);
        }
        // Gone while the owner was asked: not announced as loaded.
        if let Some(gone) = plugin.exited() {
            return Err(failed(format!(
                "{package} stopped while you were asked to keep it: {gone}"
            )));
        }
        let names: Vec<String> = own.iter().map(|t| format!("{name}__{t}")).collect();
        let kept = Kept {
            kind,
            name: name.to_owned(),
            package: package.to_owned(),
            version: version.to_owned(),
            args: Vec::new(),
            tools: own.clone(),
            stopped: None,
            remote: None,
        };
        self.session.notice(
            NoticeLevel::Info,
            format!(
                "The agent loaded {package}@{version} as {name}, for this session. {}",
                super::kept_text(std::slice::from_ref(&kept), &self.files)
            ),
        );
        self.loaded
            .add_package(
                kept,
                Running {
                    name: name.to_owned(),
                    package: Arc::new(started),
                },
            )
            .map_err(|e| failed(format!("{package}: {e}")))?;
        close.disarm();
        Ok(format!(
            "Loaded {package}@{version} as {name}, for this session. Its tools are yours from your next step: {}. Each call asks the owner.",
            names.join(", ")
        ))
    }

    /// The package's process started as `name`: the pi adapter with its
    /// extensions and no grant (pi's print mode), or the DSH base's rows,
    /// the package's and the DSH adapter — no host services, no DSH host,
    /// no dialogs. A DSH package waiting for a service is said as such.
    pub(super) async fn start_package(
        &self,
        on: &Plugins,
        name: &str,
        dir: &Path,
        found: Found,
        package: &str,
    ) -> Result<LoadedPackage, Refused> {
        let did_not = |why: String| failed(format!("{package} did not start: {why}"));
        let id = format!("loaded:{name}");
        let handler = format!("loaded-{name}-{}", uuid::Uuid::new_v4().simple());
        let start = match found {
            Found::Pi { extensions, .. } => LoadedStart::Pi {
                adapter: on.adapters.join("pi").join("pi-extensions-adapter.ts"),
                config: json!({
                    "extensions": extensions,
                    "cwd": self.cwd,
                    "name": handler,
                    "nestedCalls": "own-extension",
                }),
            },
            Found::Dsh { rows } => {
                let row = |id: String, module: String, config: Json| json!({ "id": id, "name": module, "config": config });
                let base = |part: &str, module: &str| {
                    row(format!("{id}/{part}"), module.to_owned(), json!({}))
                };
                let mut all = vec![
                    base("dsh-web", "@deepseek-ai/dsh-web"),
                    base("dsh-system-prompt", "@deepseek-ai/dsh-system-prompt"),
                    base("dsh-tools", "@deepseek-ai/dsh-tools"),
                ];
                all.extend(rows.iter().map(|r| {
                    row(
                        r.id().to_owned(),
                        r.name().to_owned(),
                        r.config_json().clone(),
                    )
                }));
                all.push(row(
                    id.clone(),
                    dir.join("dsh-tools-adapter.ts").display().to_string(),
                    json!({ "name": handler }),
                ));
                LoadedStart::Dsh {
                    dir: dir.to_path_buf(),
                    rows: all,
                }
            }
        };
        let started = crate::run::process::start_loaded(
            name,
            start,
            self.sandbox.as_deref(),
            &self.withheld,
            on.home.as_deref(),
        )
        .await;
        started.map_err(|e| {
            // Rows that wait for services nobody provides, as the DSH host
            // names them.
            let missing: Vec<String> = crate::run::process::dsh_waiting(&e)
                .into_iter()
                .flatten()
                .flat_map(|(_, missing)| missing)
                .collect();
            match missing.is_empty() {
                true => did_not(e),
                false => did_not(lacking(&missing)),
            }
        })
    }
}

/// A DSH package's rows waiting for services: which, and why none is there.
fn lacking(missing: &[String]) -> String {
    let mut missing = missing.to_vec();
    missing.sort();
    missing.dedup();
    format!(
        "it waits for services nobody provides here ({}): a loaded DSH package gets none of DSH's host services",
        missing.join(", ")
    )
}
