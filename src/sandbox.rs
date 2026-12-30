//! The sandbox (design §17): with `[sandbox]` in a manifest, every plugin
//! runtime but the terminal UI's, every stdio MCP server (a manifest's or
//! one `load_plugin` starts) and the helper scripts that import a package's
//! code start confined — they write only to the agent's folder (never its
//! repository's git folder), temp and what `[sandbox] write` adds, read
//! everything but the owner's secrets ([`HIDDEN`] and `[sandbox] hide`),
//! and cannot reach the terminal. The network stays open. On Linux through
//! bubblewrap (`bwrap`), on macOS through `sandbox-exec`; elsewhere
//! refused. Not confined: the terminal UI's runtime (yobuild's own code),
//! the agent's own tools (the gate judges them) and npm (it runs no
//! package's scripts); `check` probes no pi or DSH plugin alone with
//! `[sandbox]`, since yoagent-rutis starts those probes.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::manifest;

/// What the sandbox hides beside `[sandbox] hide`, under the home folder:
/// where keys, tokens and passwords are kept by the tools that keep them —
/// SSH, GnuPG, the clouds' and cluster tools' command lines, GitHub's, npm's
/// and git's logins, the password stores, Vault and Terraform, the
/// keychains, AI coding tools' logins — the shell profiles, where keys are
/// often exported, and the shells' and REPLs' histories, where they are
/// often typed. Each one that is there.
#[rustfmt::skip]
pub const HIDDEN: &[&str] = &[
    ".ssh", ".gnupg", ".aws", ".azure", ".config/gcloud", ".kube", ".docker",
    ".config/gh", ".config/hub", ".netrc", ".git-credentials", ".config/git/credentials",
    ".npmrc", ".yarnrc.yml", ".pypirc", ".cargo/credentials", ".cargo/credentials.toml",
    ".password-store", ".config/op", ".vault-token", ".terraform.d/credentials.tfrc.json",
    ".local/share/keyrings", "Library/Keychains",
    ".claude/.credentials.json", ".codex/auth.json", ".pi/agent/auth.json",
    ".bashrc", ".bash_profile", ".bash_login", ".profile", ".zshrc", ".zprofile",
    ".zshenv", ".zlogin", ".config/fish",
    ".bash_history", ".zsh_history", ".local/share/fish/fish_history", ".python_history",
    ".node_repl_history", ".psql_history", ".mysql_history",
];

/// How long [`Sandbox::new`]'s trial may take.
const TRIAL: Duration = Duration::from_secs(10);

/// What confines a process.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Tool {
    /// bubblewrap, at this path.
    Bwrap(PathBuf),
    /// macOS's `/usr/bin/sandbox-exec`.
    SandboxExec,
}

impl Tool {
    /// This system's, or why there is none.
    fn here() -> Result<Tool, String> {
        if cfg!(target_os = "macos") {
            let path = Path::new(SANDBOX_EXEC);
            return match path.is_file() {
                true => Ok(Tool::SandboxExec),
                false => Err(format!(
                    "[sandbox] needs {SANDBOX_EXEC} on macOS, and it is not there"
                )),
            };
        }
        if cfg!(target_os = "linux") {
            return on_path("bwrap")
                .map(Tool::Bwrap)
                .ok_or_else(|| NO_BWRAP.to_owned());
        }
        Err("[sandbox] confines plugins on Linux (bubblewrap) and macOS (sandbox-exec) only".into())
    }

    fn name(&self) -> &'static str {
        match self {
            Tool::Bwrap(_) => "bwrap",
            Tool::SandboxExec => "sandbox-exec",
        }
    }
}

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// Linux without bubblewrap.
pub(crate) const NO_BWRAP: &str = "[sandbox] needs bubblewrap (`bwrap`) on PATH, and it is not there: install it (`apt install bubblewrap`, `dnf install bubblewrap`), or leave out [sandbox]";

/// What [`Sandbox::new`]'s trial says when the tool is there but cannot
/// confine a process here, before why.
pub(crate) const CANNOT_START: &str = "the sandbox cannot start here: ";

/// `program` in a folder of `PATH`, executable.
fn on_path(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(program))
        .find(|candidate| executable(candidate))
}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable(path: &Path) -> bool {
    path.is_file()
}

/// A path the sandbox hides or keeps read-only, and whether it is a folder
/// (bubblewrap covers a hidden folder with an empty one, a hidden file
/// with `/dev/null`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Hidden {
    path: PathBuf,
    folder: bool,
}

/// Where confined processes may write, and what they may not read: every
/// path canonical and UTF-8 (a stdio server's command is text).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Rules {
    write: Vec<PathBuf>,
    /// The agent's folder's repository's git folders (and a worktree's
    /// `.git` file): read-only though in a writable folder, since the
    /// owner's git and the facts read their config, which can name programs
    /// to run.
    readonly: Vec<PathBuf>,
    /// `<agent's folder>/.git`, there or not: `sandbox-exec` denies writing
    /// it even when a plugin would make it (bubblewrap can only cover what
    /// is there).
    own_git: PathBuf,
    /// Linux's per-user runtime folder (`XDG_RUNTIME_DIR`: the session bus,
    /// agents' sockets), covered by an empty one.
    runtime: Option<PathBuf>,
    hide: Vec<Hidden>,
    /// What is said beside the sandbox: `[sandbox] hide` entries not there.
    notes: Vec<String>,
}

/// The places [`Rules::of`] is given beside the manifest's.
#[derive(Debug, Default)]
struct Around {
    /// The temp folders.
    temp: Vec<PathBuf>,
    /// `YOAGENT_DSH_HOME`, made already: writable, as `write` is.
    dsh_home: Option<PathBuf>,
    /// `XDG_RUNTIME_DIR`, on Linux.
    runtime: Option<PathBuf>,
    /// yobuild's home, there or not: no writable folder may hold it, or
    /// be in it.
    yobuild: Option<PathBuf>,
}

/// The folders in yobuild's home it starts files from or keeps its own
/// in (`install.rs`, `runtime.rs`, `sessions.rs`, `prices.rs`,
/// `run/serve.rs`, `run_log.rs`).
const OWN: [&str; 6] = ["plugins", "runtime", "sessions", "cache", "serve", "logs"];

/// Every place the way to `path` (absolute) goes through, as the system
/// walks it: each folder and each link on it, a link followed by hand to
/// where it leads (so a link in the middle of a chain is seen too), what
/// is not there kept as written, `..` taken off what came before. Whoever
/// can write one of these places can change where `path` leads.
fn way_to(path: &Path) -> Vec<PathBuf> {
    use std::path::Component;
    /// More links than any real path has: a loop ends here.
    const LINKS: usize = 64;
    let mut todo: Vec<std::ffi::OsString> = Vec::new();
    let push = |todo: &mut Vec<std::ffi::OsString>, path: &Path| {
        // In reverse: the next component is the last.
        for part in path.components().rev() {
            match part {
                Component::Normal(name) => todo.push(name.to_owned()),
                Component::ParentDir => todo.push("..".into()),
                Component::RootDir => todo.push("/".into()),
                Component::CurDir | Component::Prefix(_) => {}
            }
        }
    };
    push(&mut todo, path);
    let mut at = PathBuf::from("/");
    let mut way = Vec::new();
    let mut links = 0;
    while let Some(part) = todo.pop() {
        if part == "/" {
            at = PathBuf::from("/");
            continue;
        }
        if part == ".." {
            at.pop();
            continue;
        }
        let next = at.join(&part);
        way.push(next.clone());
        match std::fs::read_link(&next) {
            Ok(target) if links < LINKS => {
                links += 1;
                push(&mut todo, &target);
            }
            _ => at = next,
        }
    }
    way
}

/// What the folder or file at `path` is, whatever it is called: its
/// device and inode, a link followed. `None` when nothing is there (or
/// off unix, where the sandbox does not run).
fn identity(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(path).ok()?;
        Some((meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

impl Rules {
    /// The rules for an agent working in `cwd`, `home` the home folder:
    /// writable `cwd`, the temp folders, `YOAGENT_DSH_HOME` and
    /// `settings.write` (each there, a folder, not holding `home`) but the
    /// repository's git folders; hidden [`HIDDEN`] and `settings.hide`, each
    /// that is there, none holding a writable folder. All canonical.
    fn of(
        settings: &manifest::Sandbox,
        cwd: &Path,
        home: &Path,
        around: &Around,
    ) -> Result<Rules, String> {
        let home = canonical(home).map_err(|e| format!("the sandbox: the home folder {e}"))?;
        let cwd = canonical(cwd).map_err(|e| format!("the sandbox: the agent's folder {e}"))?;
        if home.starts_with(&cwd) {
            return Err(format!(
                "the sandbox: the agent's folder {} holds your home folder, which plugins could then write: run the agent in a folder of its own",
                cwd.display()
            ));
        }
        let mut write = vec![cwd.clone()];
        for folder in &around.temp {
            if let Ok(folder) = canonical(folder) {
                write.push(folder);
            }
        }
        let given = settings
            .write
            .iter()
            .map(|place| ("[sandbox] write", place.under(&home)));
        let dsh = around
            .dsh_home
            .iter()
            .map(|d| ("YOAGENT_DSH_HOME", d.clone()));
        for (what, given) in given.chain(dsh) {
            let path = canonical(&given).map_err(|e| format!("{what} {e}"))?;
            if !path.is_dir() {
                return Err(format!("{what} {}: not a folder", given.display()));
            }
            if home.starts_with(&path) {
                return Err(format!(
                    "{what} {}: it holds your home folder, which plugins could then write: name a folder of its own",
                    given.display()
                ));
            }
            write.push(path);
        }
        // Each once; one inside another is kept, so each is said.
        write.sort();
        write.dedup();
        // yobuild's home holds the files plugins start from (the SDK, the
        // adapters, installed packages), the saved sessions and the price
        // cache: nothing writable may hold it, nor any link on the way to
        // it (a link in a writable folder can be replaced).
        // Covering it read-only would not do: a folder above it that
        // plugins may write can be renamed, and another put in its place.
        if let Some(yobuild) = &around.yobuild {
            // From the working folder when it is not absolute, as the
            // system would read it.
            let absolute = std::path::absolute(yobuild).unwrap_or_else(|_| yobuild.clone());
            // The home, and the folders in it yobuild starts files from
            // or keeps its own in: one of them may be a link out of the
            // home (a cache moved to another disk), so each is looked at
            // as the home is.
            let mut own = vec![absolute.clone()];
            for name in OWN {
                let folder = absolute.join(name);
                if folder.symlink_metadata().is_err() {
                    continue;
                }
                // One level below: a set of packages, a runtime set.
                let below = std::fs::read_dir(&folder).into_iter().flatten();
                own.extend(below.flatten().map(|entry| entry.path()));
                own.push(folder);
            }
            // By name for what is not there, and by what the folder is for
            // what is: a name in another case, or another form of its
            // letters, or the system's second path to a volume, is the
            // same folder under a name `starts_with` does not know.
            let held_by = |way: &[PathBuf]| -> Result<(), String> {
                let held = |w: &&PathBuf| {
                    let folder = identity(w);
                    way.iter().any(|place| {
                        place.starts_with(w) || (folder.is_some() && identity(place) == folder)
                    })
                };
                let Some(holder) = write.iter().find(held) else {
                    return Ok(());
                };
                let what = match *holder == cwd {
                    true => "the agent's folder".to_owned(),
                    false => format!("{}, which plugins may write", holder.display()),
                };
                Err(format!(
                    "the sandbox: yobuild's own folder {} is in {what}, and it holds the files plugins start from: set YOBUILD_HOME to a folder plugins cannot write (the default is ~/.yobuild)",
                    yobuild.display()
                ))
            };
            held_by(&way_to(&absolute))?;
            // The other way round: a writable folder inside it. What is
            // there starts unconfined too (the terminal UI, another
            // agent's plugins), so a plugin writing it would leave the
            // sandbox at the next start. By what the folders are, as
            // above; a home not there yet holds nothing.
            let ids: Vec<(u64, u64)> = own.iter().filter_map(|place| identity(place)).collect();
            let inside = |w: &&PathBuf| {
                w.ancestors()
                    .any(|a| identity(a).is_some_and(|id| ids.contains(&id)))
            };
            if let Some(folder) = write.iter().find(inside) {
                let what = match *folder == cwd {
                    true => format!("the agent's folder {}", folder.display()),
                    false => format!("{}, which plugins may write,", folder.display()),
                };
                return Err(format!(
                    "the sandbox: {what} is in yobuild's own folder {}, which holds the files plugins start from: name a folder outside it, or set YOBUILD_HOME to a folder that does not hold it (the default is ~/.yobuild)",
                    yobuild.display()
                ));
            }
            // A folder of the home that leads out of it, into or through
            // what plugins may write.
            let ways: Vec<PathBuf> = own.iter().flat_map(|place| way_to(place)).collect();
            held_by(&ways)?;
        }
        let mut hide: Vec<Hidden> = Vec::new();
        let mut notes = Vec::new();
        let defaults = HIDDEN.iter().map(|rest| (home.join(rest), false));
        let named = settings.hide.iter().map(|place| (place.under(&home), true));
        for (path, named) in defaults.chain(named) {
            let Ok(real) = canonical(&path) else {
                if named {
                    notes.push(format!(
                        "[sandbox] hide {}: not there, so nothing is hidden for it",
                        path.display()
                    ));
                }
                continue;
            };
            if let Some(w) = write.iter().find(|w| w.starts_with(&real)) {
                let what = match *w == cwd {
                    true => "the agent's folder".to_owned(),
                    false => format!("{}, which plugins may write", w.display()),
                };
                return Err(format!(
                    "[sandbox] hide {}: it holds {what}: hide what is inside it instead",
                    path.display()
                ));
            }
            if !hide.iter().any(|h| h.path == real) {
                hide.push(Hidden {
                    folder: real.is_dir(),
                    path: real,
                });
            }
        }
        // The runtime folder, unless something writable is in it (then
        // covering it would cover that too).
        let runtime = around
            .runtime
            .as_deref()
            .and_then(|r| canonical(r).ok())
            .filter(|r| r.is_dir() && !write.iter().any(|w| w.starts_with(r)));
        Ok(Rules {
            readonly: git_dirs(&cwd),
            own_git: cwd.join(".git"),
            runtime,
            write,
            hide,
            notes,
        })
    }
}

/// The git folders of the repository holding `cwd` (the first `.git` in it
/// or above): a `.git` folder; or a `.git` file (a worktree, a submodule)
/// and the folder it names, and that folder's common one (`commondir`, the
/// main repository's, which holds the config). Canonical, those that are
/// there.
fn git_dirs(cwd: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let Some(at) = cwd.ancestors().find(|a| a.join(".git").exists()) else {
        return dirs;
    };
    let dot = at.join(".git");
    dirs.extend(canonical(&dot).ok());
    if dot.is_file() {
        let named = std::fs::read_to_string(&dot).ok().and_then(|text| {
            let line = text.lines().next()?;
            Some(at.join(line.strip_prefix("gitdir:")?.trim()))
        });
        if let Some(Ok(gitdir)) = named.map(|n| canonical(&n)) {
            if let Ok(common) = std::fs::read_to_string(gitdir.join("commondir")) {
                dirs.extend(canonical(&gitdir.join(common.trim())).ok());
            }
            dirs.push(gitdir);
        }
    }
    dirs.sort();
    dirs.dedup();
    dirs
}

/// `path` canonical and UTF-8, or why not ("<path>: not there", …).
fn canonical(path: &Path) -> Result<PathBuf, String> {
    let real = std::fs::canonicalize(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("{}: not there", path.display()),
        _ => format!("{}: {e}", path.display()),
    })?;
    match real.to_str() {
        Some(_) => Ok(real),
        None => Err(format!(
            "{}: its path is not UTF-8, which the sandbox cannot name",
            path.display()
        )),
    }
}

/// The temp folders a confined process may write: `TMPDIR` (Rust's
/// `temp_dir`; on macOS the per-user `/var/folders/…/T`, not its `C`
/// sibling, the user's cache), `/tmp` and `/var/tmp`.
fn temp_folders() -> Vec<PathBuf> {
    vec![std::env::temp_dir(), "/tmp".into(), "/var/tmp".into()]
}

/// The sandbox an agent's plugins and stdio servers start in: made once,
/// as the agent starts ([`Sandbox::new`]), then each command wrapped
/// ([`Sandbox::wrap`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sandbox {
    tool: Tool,
    rules: Rules,
}

impl Sandbox {
    /// The sandbox `[sandbox]` (`settings`) asks for, for an agent working
    /// in `cwd`: its folders found (`YOAGENT_DSH_HOME` made, as the DSH
    /// runtime would make it, so it is checked as `write` is), this
    /// system's tool found and tried (a shell that does nothing, started
    /// through it, waited for without blocking: a Ctrl+C meanwhile is
    /// heard), or why not — said before anything starts.
    ///
    /// `yobuild`: yobuild's home (absolute), which no writable folder may
    /// hold.
    pub async fn new(
        settings: &manifest::Sandbox,
        cwd: &Path,
        yobuild: Option<&Path>,
    ) -> Result<Sandbox, String> {
        let tool = Tool::here()?;
        let home = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
            .ok_or("the sandbox needs the home folder (HOME), and HOME is not set")?;
        let dsh_home = match crate::frontend::host::DshHome::chosen() {
            Some(dsh) => {
                let dsh = PathBuf::from(dsh);
                std::fs::create_dir_all(&dsh)
                    .map_err(|e| format!("YOAGENT_DSH_HOME {}: {e}", dsh.display()))?;
                Some(dsh)
            }
            None => None,
        };
        let around = Around {
            temp: temp_folders(),
            dsh_home,
            yobuild: yobuild.map(Path::to_path_buf),
            runtime: match tool {
                Tool::Bwrap(_) => std::env::var_os("XDG_RUNTIME_DIR")
                    .filter(|r| !r.is_empty())
                    .map(PathBuf::from),
                Tool::SandboxExec => None,
            },
        };
        let rules = Rules::of(settings, cwd, &home, &around)?;
        let sandbox = Sandbox { tool, rules };
        sandbox.tried().await?;
        Ok(sandbox)
    }

    /// `program args` confined: bubblewrap's or `sandbox-exec`'s command
    /// line, which execs it (`sandbox-exec` in the same process; bubblewrap
    /// as its child, in a session and a pid namespace of its own that ends
    /// with it, and itself ending with its parent).
    pub fn wrap(&self, program: OsString, args: Vec<OsString>) -> (OsString, Vec<OsString>) {
        let mut wrapped: Vec<OsString> = match &self.tool {
            Tool::Bwrap(_) => bwrap_args(&self.rules),
            Tool::SandboxExec => vec!["-p".into(), profile(&self.rules).into()],
        };
        if matches!(self.tool, Tool::Bwrap(_)) {
            wrapped.push("--".into());
        }
        wrapped.push(program);
        wrapped.extend(args);
        let tool = match &self.tool {
            Tool::Bwrap(path) => path.clone().into_os_string(),
            Tool::SandboxExec => SANDBOX_EXEC.into(),
        };
        (tool, wrapped)
    }

    /// [`wrap`](Self::wrap) for a command given as text (a stdio server's:
    /// every path here is UTF-8).
    pub fn wrap_text(&self, program: String, args: Vec<String>) -> (String, Vec<String>) {
        let text = |word: OsString| word.to_string_lossy().into_owned();
        let (program, args) = self.wrap(program.into(), args.into_iter().map(Into::into).collect());
        (text(program), args.into_iter().map(text).collect())
    }

    /// `bwrap` or `sandbox-exec`.
    pub fn tool(&self) -> &'static str {
        self.tool.name()
    }

    /// The folders a confined process may write.
    pub fn writable(&self) -> &[PathBuf] {
        &self.rules.write
    }

    /// The git folders it may not write, though they are in a writable
    /// folder.
    pub fn read_only(&self) -> &[PathBuf] {
        &self.rules.readonly
    }

    /// The folders and files it may not read.
    pub fn hidden(&self) -> Vec<&Path> {
        self.rules.hide.iter().map(|h| h.path.as_path()).collect()
    }

    /// What the agent is told as it starts (`run`'s Info notice, `check`'s
    /// agent note); `[sandbox] hide` entries not there are [`notes`].
    ///
    /// [`notes`]: Self::notes
    pub fn said(&self) -> String {
        let home = std::env::var_os("HOME").and_then(|h| std::fs::canonicalize(h).ok());
        let shown = |path: &Path| match home.as_deref().and_then(|h| path.strip_prefix(h).ok()) {
            Some(rest) => format!("~/{}", rest.display()),
            None => path.display().to_string(),
        };
        let write: Vec<String> = self.writable().iter().map(|p| shown(p)).collect();
        let hide: Vec<String> = self.hidden().into_iter().map(shown).collect();
        let reads = match hide.is_empty() {
            true => "they read everything (none of the hidden folders is here)".to_owned(),
            false => format!("they read everything but {}", hide.join(", ")),
        };
        format!(
            "the sandbox ({}) confines every plugin runtime and stdio MCP server: they write only to {} (not the repository's git folder); {reads}; the terminal is out of their reach and the network open to them; what they write in the agent's folder runs unconfined when your tools or the builds the gate allows use it",
            self.tool(),
            write.join(", ")
        )
    }

    /// `[sandbox] hide` entries not there.
    pub fn notes(&self) -> &[String] {
        &self.rules.notes
    }

    /// A shell that does nothing, started confined within [`TRIAL`]: the
    /// sandbox works here (an unprivileged user namespace may be refused, a
    /// sandbox may not nest), or why not.
    async fn tried(&self) -> Result<(), String> {
        let (program, args) = self.wrap("/bin/sh".into(), vec!["-c".into(), ":".into()]);
        let cannot = |why: String| format!("{CANNOT_START}{why}");
        let child = tokio::process::Command::new(&program)
            .args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| cannot(format!("{}: {e}", self.tool())))?;
        let out = match tokio::time::timeout(TRIAL, child.wait_with_output()).await {
            Ok(out) => out.map_err(|e| cannot(format!("{}: {e}", self.tool())))?,
            Err(_) => {
                return Err(cannot(format!(
                    "{} did not start a shell within {} s",
                    self.tool(),
                    TRIAL.as_secs()
                )))
            }
        };
        if out.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&out.stderr);
        let first = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        Err(cannot(format!(
            "{} {}: {}",
            self.tool(),
            out.status,
            match first.is_empty() {
                true => "it said nothing",
                false => first.trim(),
            }
        )))
    }
}

/// bubblewrap's options for `rules`: a session of its own (no terminal to
/// push input into), the whole file system read-only, a device and a
/// process folder of its own, each writable folder bound writable over it,
/// the repository's git folders bound read-only over that, the runtime
/// folder covered by an empty one, then each hidden folder covered by an
/// empty read-only one and each hidden file by `/dev/null` (after the
/// writable folders, so a hidden one inside them stays hidden). It ends
/// with its parent, and in a pid namespace of its own: what the confined
/// process started ends with it.
fn bwrap_args(rules: &Rules) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "--new-session", "--die-with-parent", "--unshare-pid", "--ro-bind", "/", "/", "--dev",
        "/dev", "--proc", "/proc",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    for folder in &rules.write {
        args.extend(["--bind".into(), folder.into(), folder.into()]);
    }
    for git in &rules.readonly {
        args.extend(["--ro-bind".into(), git.into(), git.into()]);
    }
    if let Some(runtime) = &rules.runtime {
        args.extend(["--tmpfs".into(), runtime.into()]);
    }
    for hidden in &rules.hide {
        let path: OsString = hidden.path.clone().into();
        match hidden.folder {
            true => args.extend(["--tmpfs".into(), path.clone(), "--remount-ro".into(), path]),
            false => args.extend(["--ro-bind".into(), "/dev/null".into(), path]),
        }
    }
    args
}

/// `sandbox-exec`'s profile for `rules`: everything allowed but writing,
/// which only the writable folders and the null and descriptor devices
/// take; then writing the repository's git folders (and the agent folder's
/// `.git`, there or not) denied, the terminal devices denied whole —
/// opened, or pushed input into through one inherited (`TIOCSTI`) — the
/// hidden paths denied, and the per-user launchd sockets (the SSH agent's)
/// not connected to (the last rule that matches decides).
fn profile(rules: &Rules) -> String {
    let quoted = |path: &Path| {
        let text = path.to_string_lossy();
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    };
    let mut profile =
        String::from("(version 1)\n(allow default)\n(deny file-write*)\n(allow file-write*");
    for folder in &rules.write {
        profile.push_str(&format!("\n  (subpath {})", quoted(folder)));
    }
    for device in [
        "/dev/null", "/dev/zero", "/dev/random", "/dev/urandom", "/dev/dtracehelper",
    ] {
        profile.push_str(&format!("\n  (literal \"{device}\")"));
    }
    profile.push_str("\n  (regex #\"^/dev/fd/[0-9]+$\"))\n(deny file-write*");
    let own = Some(&rules.own_git).filter(|g| !rules.readonly.contains(g));
    for git in rules.readonly.iter().chain(own) {
        profile.push_str(&format!("\n  (subpath {})", quoted(git)));
    }
    profile.push_str(")\n");
    profile.push_str(
        "(deny file-read* file-write* file-ioctl\n  (literal \"/dev/tty\")\n  (regex #\"^/dev/ttys[0-9]+$\"))\n",
    );
    if !rules.hide.is_empty() {
        profile.push_str("(deny file-read* file-write*");
        for hidden in &rules.hide {
            profile.push_str(&format!("\n  (subpath {})", quoted(&hidden.path)));
        }
        profile.push_str(")\n");
    }
    profile.push_str(
        "(deny network-outbound\n  (remote unix-socket (path-regex #\"^/private/tmp/com\\.apple\\.launchd\\.[^/]+/Listeners$\")))\n",
    );
    profile
}

#[cfg(test)]
mod tests;
