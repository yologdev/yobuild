//! What yobuild's plugin processes are started with, kept from the days
//! of the rutis bridge: a DSH row ([`Row`]), DSH's private home
//! ([`DshHome`]), and the kept environment's wrapper (`env_without`,
//! `startable`, `not_inherited`).

#[cfg(unix)]
use std::ffi::OsString;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::sync::Mutex;

use serde_json::{json, Value as Json};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// A plugin row: an id, the module it names and its config (a DSH row, as
/// the DSH plugins' process loads it).
#[derive(Debug, Clone)]
pub struct Row {
    id: String,
    name: String,
    runtime: Option<String>,
    config: Json,
}

impl Row {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// Whether it names `runtime` as the one that loads it.
    pub(crate) fn runtime_is(&self, runtime: &str) -> bool {
        self.runtime.as_deref() == Some(runtime)
    }

    pub(crate) fn config_json(&self) -> &Json {
        &self.config
    }

    pub fn new(id: impl Into<String>, name: impl ToString) -> Self {
        Row {
            id: id.into(),
            name: name.to_string(),
            runtime: None,
            config: json!({}),
        }
    }

    /// The runtime it is for (`dsh`).
    pub fn runtime(mut self, runtime: impl Into<String>) -> Self {
        self.runtime = Some(runtime.into());
        self
    }

    pub fn config(mut self, config: Json) -> Self {
        self.config = config;
        self
    }
}

/// Where DSH's own services (`adapters/dsh/host-services.json`)
/// keep their data: the credentials file, attachments, skills. They resolve
/// it from `DSH_HOME`, else `~/.dsh` — the user's real DSH home, with its
/// stored keys — and skills also from `DSH_AGENTS_HOME`, else `~/.agents`.
///
/// [`DshHome::new`] picks a home that is not the user's: `YOAGENT_DSH_HOME`
/// when set (non-empty), else a private directory created for this process
/// (owner-only, removed when the `DshHome` drops). [`DshHome::env`] is what
/// to give the DSH plugins' process.
///
/// What this does not keep from DSH plugins: the runtime inherits the host's
/// environment (an API key there is readable, and DSH's credentials service
/// ranks it first), the project's `.env` and skill folders (DSH reads them
/// from the working directory), and the filesystem (`dsh-fs-local` has no
/// sandbox). A guard against reusing `~/.dsh` by accident, not a sandbox.
pub struct DshHome {
    path: PathBuf,
    /// Set when the directory is ours to remove.
    _private: Option<tempfile::TempDir>,
}

impl DshHome {
    /// `YOAGENT_DSH_HOME` (created if missing), else a new private directory.
    /// An empty `YOAGENT_DSH_HOME` counts as unset: DSH reads an empty
    /// `DSH_HOME` as `~/.dsh`.
    pub fn new() -> std::io::Result<Self> {
        match Self::chosen() {
            Some(path) => {
                let path = PathBuf::from(path);
                std::fs::create_dir_all(&path)?;
                Ok(DshHome {
                    path,
                    _private: None,
                })
            }
            None => {
                let mut builder = tempfile::Builder::new();
                builder.prefix("yoagent-dsh-home-");
                // Owner-only: what DSH stores here (credentials) is ours alone.
                #[cfg(unix)]
                builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
                let dir = builder.tempdir()?;
                Ok(DshHome {
                    path: dir.path().to_path_buf(),
                    _private: Some(dir),
                })
            }
        }
    }

    /// The home the user chose: `YOAGENT_DSH_HOME`, when not empty.
    pub fn chosen() -> Option<std::ffi::OsString> {
        std::env::var_os("YOAGENT_DSH_HOME").filter(|v| !v.to_string_lossy().trim().is_empty())
    }

    /// The names [`DshHome::env`] sets, for a home the user chose (`chosen`)
    /// or a private one.
    pub fn names(chosen: bool) -> &'static [&'static str] {
        match chosen {
            true => &["DSH_HOME"],
            false => &["DSH_HOME", "DSH_AGENTS_HOME"],
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `DSH_HOME`, and — for a private home — `DSH_AGENTS_HOME` under it, so
    /// `~/.agents` skills are not read either. A `YOAGENT_DSH_HOME` the user
    /// chose (`~/.dsh`, to share their keys on purpose) leaves skills alone.
    pub fn env(&self) -> Vec<(&'static str, PathBuf)> {
        Self::names(self._private.is_none())
            .iter()
            .map(|&name| match name {
                "DSH_HOME" => (name, self.path.clone()),
                _ => (name, self.path.join("agents")),
            })
            .collect()
    }
}

/// The rows listed in the JSON file `path` (`[{ "id", "name", "config"? }]`,
/// such as `adapters/dsh/host-services.json`), each routed to
/// the runtime `runtime`. Other keys are ignored.
pub fn rows_from_file(path: &Path, runtime: &str) -> Result<Vec<Row>, BoxError> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let listed: Json =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    rows_from_json(listed, runtime).map_err(|e| format!("{}: {e}", path.display()).into())
}

/// The rows of a JSON list (`[{ "id", "name", "config"? }]`, as
/// [`rows_from_file`] reads one), each routed to the runtime `runtime`.
pub fn rows_from_json(listed: Json, runtime: &str) -> Result<Vec<Row>, BoxError> {
    #[derive(serde::Deserialize)]
    struct Listed {
        id: String,
        name: String,
        #[serde(default)]
        config: Option<Json>,
    }
    let listed: Vec<Listed> = serde_json::from_value(listed)?;
    Ok(listed
        .into_iter()
        .map(|row| {
            let next = Row::new(row.id, row.name).runtime(runtime);
            match row.config {
                Some(config) => next.config(config),
                None => next,
            }
        })
        .collect())
}

/// Where [`env_without`] finds `env`, and the shell it runs a program
/// through when `env` would misread its path.
#[cfg(unix)]
const ENV: &str = "/usr/bin/env";
#[cfg(unix)]
const SH: &str = "/bin/sh";

/// `program args` started with the variables `names` taken out of its
/// environment (design §12 "Step 4", "Step 5"): `/usr/bin/env -u NAME …
/// program args`, each name once — `env` execs it, the same process (pid,
/// process group, inherited descriptors). A launcher can only add
/// variables. `env` reads a word holding `=` before the program as an
/// assignment, `--` or not, so such a program goes through `/bin/sh -c
/// 'exec "$0" "$@"'`. Through `env` even with nothing to take out, so what
/// reaches the program does not depend on what is set here; no
/// `/usr/bin/env` (or `/bin/sh` when needed): an error, not the variables
/// left in. (On macOS with System Integrity Protection on, the default,
/// `env` is protected, so `DYLD_*` variables do not reach the program
/// either: `run::dyld_note`.)
///
/// Spawning `env` succeeds whatever `program` is, so a program that is not
/// there or cannot run would only show as `env` exiting 126 or 127: it is
/// looked for first ([`startable`]), as the child will — a path from `cwd`
/// (the child's folder; `None`: this process's), a bare name on `path`
/// (the child's `PATH` when the launch sets one; `None`: this process's).
/// `/bin/sh` is needed only for a program whose path holds `=`.
#[cfg(unix)]
pub(crate) fn env_without(
    names: &[impl AsRef<std::ffi::OsStr>],
    program: OsString,
    args: Vec<OsString>,
    cwd: Option<&Path>,
    path: Option<&std::ffi::OsStr>,
) -> Result<(OsString, Vec<OsString>), BoxError> {
    startable(&program, cwd, path)?;
    let shell = program.to_string_lossy().contains('=');
    let needed = [Some(ENV), shell.then_some(SH)];
    if let Some(missing) = needed
        .into_iter()
        .flatten()
        .find(|p| !Path::new(p).is_file())
    {
        // Not the names: with the kept environment there are about 100.
        return Err(no_env(Path::new(&program), missing).into());
    }
    let mut wrapped: Vec<OsString> = Vec::new();
    for (at, name) in names.iter().enumerate() {
        let name = name.as_ref();
        if !names[..at].iter().any(|n| n.as_ref() == name) {
            wrapped.push("-u".into());
            wrapped.push(name.to_owned());
        }
    }
    if shell {
        wrapped.extend([SH.into(), "-c".into(), r#"exec "$0" "$@""#.into()]);
    }
    wrapped.push(program);
    wrapped.extend(args);
    Ok((ENV.into(), wrapped))
}

/// `program` names a file this user may execute (`access(X_OK)`, the
/// kernel's answer for the real user, so an ACL counts and another
/// user's 0744 file does not; a `noexec` mount is not seen), found as
/// `execvp` finds it: a name holding `/` from `cwd`, else each folder of
/// `path`, else of this process's `PATH`, else of `/bin:/usr/bin`
/// (glibc's default; macOS's searches the same two the other way round)
/// (an empty entry is the child's folder). The error says which program and
/// why: "yobuild cannot start X: no such file", "it is not a file", "it is
/// not executable", "it is not on PATH", "it is on PATH but not
/// executable", "it is not on PATH where it could be looked at (…)", or
/// the system's own error (a folder it may not search, a symlink loop) —
/// never "no such file" for a file that is there.
#[cfg(unix)]
pub(crate) fn startable(
    program: &std::ffi::OsStr,
    cwd: Option<&Path>,
    path: Option<&std::ffi::OsStr>,
) -> Result<(), BoxError> {
    let from = |p: &Path| match cwd {
        Some(cwd) if p.is_relative() => cwd.join(p),
        _ => p.to_path_buf(),
    };
    let shown = Path::new(program).display();
    let failed = |why: &dyn std::fmt::Display| -> BoxError {
        format!("yobuild cannot start {shown}: {why}").into()
    };
    if program.as_encoded_bytes().contains(&b'/') {
        return match runnable(&from(Path::new(program))) {
            Ok(()) => Ok(()),
            Err(Unrunnable::Missing) => Err(failed(&"no such file")),
            Err(Unrunnable::NotFile) => Err(failed(&"it is not a file")),
            Err(Unrunnable::NotExecutable) => Err(failed(&"it is not executable")),
            Err(Unrunnable::Failed(e)) => Err(failed(&e)),
        };
    }
    let search = path
        .map(OsString::from)
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_else(|| "/bin:/usr/bin".into());
    // As `execvp`: the first that runs; else what kept the others from it.
    // Two differences, both rare and both for a bare name (a runtime's
    // `node`; a server's command is always a path): glibc's `execvp` stops
    // at an error other than ENOENT, ENOTDIR or EACCES (ELOOP, …), where
    // this goes on looking — so it may let pass what `env` then fails on,
    // never refuse what would run; and a folder named like the program is
    // passed over here, where `execvp` notes EACCES — so "it is not on
    // PATH" is said where a folder of that name is.
    let mut not_executable = false;
    let mut error: Option<(PathBuf, std::io::Error)> = None;
    for dir in std::env::split_paths(&search) {
        let candidate = from(&dir.join(program));
        match runnable(&candidate) {
            Ok(()) => return Ok(()),
            Err(Unrunnable::NotExecutable) => not_executable = true,
            Err(Unrunnable::Failed(e)) => {
                error.get_or_insert((candidate, e));
            }
            Err(Unrunnable::Missing | Unrunnable::NotFile) => {}
        }
    }
    Err(match (not_executable, error) {
        (true, _) => failed(&"it is on PATH but not executable"),
        (false, Some((at, e))) => failed(&format!(
            "it is not on PATH where it could be looked at ({}: {e})",
            at.display()
        )),
        (false, None) => failed(&"it is not on PATH"),
    })
}

/// Why [`runnable`] refused a path.
#[cfg(unix)]
enum Unrunnable {
    /// Nothing there (`ENOENT`, `ENOTDIR`).
    Missing,
    /// A folder, a socket, …
    NotFile,
    /// A file this user may not execute.
    NotExecutable,
    /// The system's error (`EACCES` on a folder in the way, `ELOOP`, …).
    Failed(std::io::Error),
}

/// `path` is a file this user may execute.
#[cfg(unix)]
fn runnable(path: &Path) -> Result<(), Unrunnable> {
    use std::os::unix::ffi::OsStrExt;
    match std::fs::metadata(path) {
        Ok(meta) if !meta.is_file() => return Err(Unrunnable::NotFile),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Unrunnable::Missing),
        Err(e) if e.raw_os_error() == Some(libc::ENOTDIR) => return Err(Unrunnable::Missing),
        Err(e) => return Err(Unrunnable::Failed(e)),
    }
    // A NUL in the path: `metadata` refused it already (InvalidInput);
    // said as the system's error should one ever get here.
    let Ok(text) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return Err(Unrunnable::Failed(std::io::ErrorKind::InvalidInput.into()));
    };
    // SAFETY: `text` is a valid NUL-terminated string that outlives the call.
    match unsafe { libc::access(text.as_ptr(), libc::X_OK) } {
        0 => Ok(()),
        _ => match std::io::Error::last_os_error() {
            e if e.raw_os_error() == Some(libc::EACCES) => Err(Unrunnable::NotExecutable),
            e => Err(Unrunnable::Failed(e)),
        },
    }
}

/// `name` matches `entry`, a name or a prefix ending in `*` (`PI_TUI_*`):
/// [`PluginHostBuilder::keep`]'s entries, an `env` grant's.
pub(crate) fn matches(entry: &std::ffi::OsStr, name: &std::ffi::OsStr) -> bool {
    match entry.as_encoded_bytes().strip_suffix(b"*") {
        Some(prefix) => name.as_encoded_bytes().starts_with(prefix),
        None => entry == name,
    }
}

/// [`env_without`]'s error when `missing` (`/usr/bin/env`, or `/bin/sh`
/// for a path holding `=`) is not there: the `no-env` hint's words, which
/// must not begin as `startable`'s ("yobuild cannot start …", the
/// `cannot-start` hint's, earlier in the table).
// Used on unix, where runtimes start through `env` (and by the hints'
// tests).
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn no_env(program: &Path, missing: &str) -> String {
    format!(
        "cannot start {} with the kept environment: {missing} is not there, and yobuild needs it to start a plugin runtime or stdio MCP server",
        program.display()
    )
}

/// The names in `vars` (this process's environment, as `vars_os` reads it)
/// not `kept`: what `env -u` takes out of a plugin's or stdio server's
/// environment (design §12 "Step 5"). A name holding `=` (an entry `=x=1`
/// reads as the name `=x`), which `env -u` refuses, failing the start,
/// passes as it is, warned once a process. (An entry with no `=` after its
/// first byte `vars_os` does not return: it passes too.)
#[cfg(unix)]
pub(crate) fn not_inherited(
    vars: impl IntoIterator<Item = OsString>,
    kept: impl Fn(&std::ffi::OsStr) -> bool,
) -> Vec<OsString> {
    vars.into_iter()
        .filter(|name| !kept(name))
        .filter(|name| {
            let odd = name.is_empty() || name.as_encoded_bytes().contains(&b'=');
            if odd {
                warn_once(name);
            }
            !odd
        })
        .collect()
}

/// Says once a process that the variable `name` passes to every plugin
/// runtime and stdio MCP server.
#[cfg(unix)]
fn warn_once(name: &std::ffi::OsStr) {
    static SAID: Mutex<Vec<OsString>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if !said.iter().any(|n| n == name) {
        said.push(name.to_owned());
        tracing::warn!(
            "the environment variable {:?} cannot be taken out (`env -u` refuses its name): every plugin runtime and stdio MCP server gets it",
            name
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `env -u` is given: every name not kept, and no name `env -u`
    /// would refuse.
    #[test]
    fn what_is_not_inherited_skips_the_names_env_refuses() {
        let vars = || ["PATH", "LC_ALL", "SECRET", "=x", "", "PI_TUI_X"].map(OsString::from);
        let granted = |name: &std::ffi::OsStr| matches("PI_TUI_*".as_ref(), name);
        let kept = |name: &std::ffi::OsStr| {
            name == "PATH" || name.as_encoded_bytes().starts_with(b"LC_") || granted(name)
        };
        assert_eq!(not_inherited(vars(), kept), ["SECRET"]);
        assert!(matches("A_B".as_ref(), "A_B".as_ref()));
        assert!(!matches("A_B".as_ref(), "A_BC".as_ref()));
        assert!(matches("A_*".as_ref(), "A_BC".as_ref()));
        assert!(!matches("A_*".as_ref(), "B_A".as_ref()));
    }

    /// With nothing to take out, a missing program is still said as
    /// `startable` says it (no early return).
    #[cfg(unix)]
    #[test]
    fn a_missing_program_with_nothing_to_take_out_is_said() {
        let error = env_without(
            &[] as &[&str],
            "/nonexistent/x".into(),
            Vec::new(),
            None,
            None,
        )
        .unwrap_err()
        .to_string();
        assert_eq!(error, "yobuild cannot start /nonexistent/x: no such file");
    }

    /// A program goes through `env` even with nothing to take out, so what
    /// reaches it does not depend on what is set here.
    #[cfg(unix)]
    #[test]
    fn a_program_starts_through_env_with_nothing_to_take_out() {
        let (program, args) = env_without(
            &[] as &[&str],
            "/bin/sh".into(),
            vec!["-c".into()],
            None,
            None,
        )
        .unwrap();
        assert_eq!(program, ENV);
        assert_eq!(args, ["/bin/sh", "-c"].map(OsString::from));
    }

    /// `startable` looks for a program as `execvp` will, from the child's
    /// folder, and says why one cannot start without calling a file that is
    /// there missing.
    #[cfg(unix)]
    #[test]
    fn a_program_is_looked_for_as_the_child_will_and_its_errors_kept_apart() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let bin = cwd.join("bin");
        std::fs::create_dir(&bin).unwrap();
        let tool = bin.join("tool");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = |program: &str, cwd: Option<&Path>, path: Option<&str>| {
            startable(
                std::ffi::OsStr::new(program),
                cwd,
                path.map(std::ffi::OsStr::new),
            )
            .map_err(|e| e.to_string())
        };
        // A relative path and a relative `PATH` entry: from the child's
        // folder, not this process's.
        assert_eq!(start("bin/tool", Some(cwd), None), Ok(()));
        assert_eq!(start("tool", Some(cwd), Some("bin")), Ok(()));
        // An empty entry is the child's folder.
        assert_eq!(start("tool", Some(&bin), Some(":/nowhere")), Ok(()));
        // A later entry that runs wins over an earlier one that does not.
        let early = cwd.join("early");
        std::fs::create_dir(&early).unwrap();
        std::fs::write(early.join("tool"), "").unwrap();
        let both = format!("{}:{}", early.display(), bin.display());
        assert_eq!(start("tool", None, Some(&both)), Ok(()));
        // A symlink loop is the system's error, not "no such file".
        let looped = cwd.join("loop");
        std::os::unix::fs::symlink(&looped, &looped).unwrap();
        let e = start(looped.to_str().unwrap(), None, None).unwrap_err();
        assert!(
            e.starts_with(&format!("yobuild cannot start {}: ", looped.display()))
                && e.contains("symbolic links"),
            "{e}"
        );
        // A folder this user may not search: said, the file not called
        // missing. (Root searches it anyway.)
        // SAFETY: `geteuid` has no preconditions.
        if unsafe { libc::geteuid() } != 0 {
            let shut = cwd.join("shut");
            std::fs::create_dir(&shut).unwrap();
            std::fs::write(shut.join("tool"), "").unwrap();
            std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
            let e = start(shut.join("tool").to_str().unwrap(), None, None).unwrap_err();
            let e2 = start("tool", None, Some(shut.to_str().unwrap())).unwrap_err();
            std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(
                !e.ends_with("no such file") && e.contains("ermission denied"),
                "{e}"
            );
            assert!(
                e2.starts_with(
                    "yobuild cannot start tool: it is not on PATH where it could be looked at ("
                ) && e2.contains("ermission denied"),
                "{e2}"
            );
        }
    }

    #[test]
    fn rows_from_file_reads_ids_names_and_configs_and_names_the_file_on_errors() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("rows.json");
        std::fs::write(
            &file,
            r#"[{"id": "a", "name": "pkg-a", "config": {"x": 1}}, {"id": "b", "name": "pkg-b", "note": "ignored"}]"#,
        )
        .unwrap();
        let rows = rows_from_file(&file, "dsh").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (
                rows[0].id.as_str(),
                rows[0].name.as_str(),
                rows[0].runtime.as_deref()
            ),
            ("a", "pkg-a", Some("dsh"))
        );
        assert_eq!(rows[0].config, json!({"x": 1}));
        assert_eq!(rows[1].config, json!({}));

        std::fs::write(&file, "[{").unwrap();
        let bad = rows_from_file(&file, "dsh").unwrap_err().to_string();
        assert!(bad.contains("rows.json"), "{bad}");
        let missing = rows_from_file(&dir.path().join("none.json"), "dsh")
            .unwrap_err()
            .to_string();
        assert!(missing.contains("none.json"), "{missing}");
    }

    #[test]
    fn the_shared_dsh_host_services_list_parses() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters/dsh/host-services.json");
        let rows = rows_from_file(&file, "dsh").unwrap();
        assert_eq!(rows.len(), 7);
        assert!(rows
            .iter()
            .all(|row| row.name.starts_with("@deepseek-ai/dsh-")));
    }

    #[test]
    fn a_private_dsh_home_is_removed_and_points_skills_inside_it() {
        // Not YOAGENT_DSH_HOME: that is the user's choice, tested by hand.
        if std::env::var_os("YOAGENT_DSH_HOME").is_some() {
            return;
        }
        let home = DshHome::new().unwrap();
        let path = home.path().to_path_buf();
        assert!(path.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "owner-only");
        }
        let env = home.env();
        assert_eq!(env[0], ("DSH_HOME", path.clone()));
        assert_eq!(env[1], ("DSH_AGENTS_HOME", path.join("agents")));
        drop(home);
        assert!(!path.exists());
    }
}
