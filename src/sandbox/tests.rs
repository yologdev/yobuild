//! The sandbox's rules and command lines, and on a system that has the
//! tool, a shell confined by them.

use super::*;

/// A home folder, an agent's folder (a repository) and folders around
/// them, all real.
struct Places {
    _root: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    cwd: PathBuf,
}

fn places() -> Places {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let home = root.join("home");
    let cwd = root.join("work");
    for folder in [
        &home,
        &cwd,
        &home.join(".ssh"),
        &root.join("out"),
        &cwd.join(".git"),
    ] {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::write(home.join(".netrc"), "machine x password p\n").unwrap();
    std::fs::write(cwd.join(".git/config"), "[core]\n").unwrap();
    Places {
        _root: dir,
        root,
        home,
        cwd,
    }
}

fn settings(write: &[&str], hide: &[&str]) -> manifest::Sandbox {
    let mut text =
        String::from("[agent]\nname = \"a\"\nmodel = \"deepseek/deepseek-flash\"\n[sandbox]\n");
    let list = |items: &[&str]| {
        items
            .iter()
            .map(|i| format!("{i:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    text.push_str(&format!(
        "write = [{}]\nhide = [{}]\n",
        list(write),
        list(hide)
    ));
    manifest::Manifest::parse(&text, Path::new("agent.toml"), Path::new("/agents/a"))
        .unwrap()
        .sandbox
        .unwrap()
}

/// Nothing around but these temp folders.
fn temp(folders: &[PathBuf]) -> Around {
    Around {
        temp: folders.to_vec(),
        ..Around::default()
    }
}

#[test]
fn the_agents_folder_and_temp_are_written_and_the_secrets_there_are_hidden() {
    let p = places();
    let temp_dir = p.root.join("tmp");
    std::fs::create_dir(&temp_dir).unwrap();
    let inside = p.cwd.join("sub");
    std::fs::create_dir(&inside).unwrap();
    let out = p.root.join("out");
    let rules = Rules::of(
        &settings(
            &[&out.display().to_string(), "~/.cache"],
            &["~/.config/none"],
        ),
        &p.cwd,
        &p.home,
        // One not there is left out.
        &temp(&[temp_dir.clone(), inside, p.root.join("gone")]),
    );
    // `~/.cache` is not there.
    assert_eq!(
        rules.unwrap_err(),
        format!(
            "[sandbox] write {}: not there",
            p.home.join(".cache").display()
        )
    );
    std::fs::create_dir(p.home.join(".cache")).unwrap();
    std::fs::write(p.home.join(".zsh_history"), "export KEY=x\n").unwrap();
    let rules = Rules::of(
        &settings(
            &[&out.display().to_string(), "~/.cache"],
            &["~/.config/none"],
        ),
        &p.cwd,
        &p.home,
        &temp(&[temp_dir.clone(), p.cwd.join("sub"), temp_dir.clone()]),
    )
    .unwrap();
    // Each once, sorted; one inside another kept, so the note names it.
    let mut write = vec![
        p.cwd.clone(),
        p.cwd.join("sub"),
        temp_dir,
        out,
        p.home.join(".cache"),
    ];
    write.sort();
    assert_eq!(rules.write, write);
    // The repository's git folder, read-only though in the agent's folder.
    assert_eq!(rules.readonly, [p.cwd.join(".git")]);
    assert_eq!(rules.own_git, p.cwd.join(".git"));
    // The defaults that are there: a folder, a login file, a history.
    assert_eq!(
        rules.hide,
        [
            Hidden {
                path: p.home.join(".ssh"),
                folder: true
            },
            Hidden {
                path: p.home.join(".netrc"),
                folder: false
            },
            Hidden {
                path: p.home.join(".zsh_history"),
                folder: false
            },
        ]
    );
    assert_eq!(
        rules.notes,
        [format!(
            "[sandbox] hide {}: not there, so nothing is hidden for it",
            p.home.join(".config/none").display()
        )]
    );
}

#[test]
fn a_worktrees_git_file_its_folder_and_the_main_repository_are_read_only() {
    let p = places();
    // The agent works in a folder of a worktree whose git folder is in the
    // main repository's (`commondir`).
    let main = p.root.join("main/.git");
    let gitdir = main.join("worktrees/w");
    std::fs::create_dir_all(&gitdir).unwrap();
    std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
    let tree = p.root.join("w");
    std::fs::create_dir_all(tree.join("src")).unwrap();
    std::fs::write(tree.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
    assert_eq!(
        git_dirs(&tree.join("src")),
        [main.clone(), gitdir, tree.join(".git")]
    );
    // No repository: nothing.
    assert!(git_dirs(&p.root.join("out")).is_empty());
}

#[test]
fn what_would_undo_the_sandbox_is_refused() {
    let p = places();
    let none = settings(&[], &[]);
    let nothing = Around::default();
    // The agent working in the home folder, or above it.
    for cwd in [&p.home, &p.root] {
        assert_eq!(
            Rules::of(&none, cwd, &p.home, &nothing).unwrap_err(),
            format!(
                "the sandbox: the agent's folder {} holds your home folder, which plugins could then write: run the agent in a folder of its own",
                cwd.display()
            )
        );
    }
    // A writable folder holding the home folder; one that is a file.
    let root = p.root.display().to_string();
    assert_eq!(
        Rules::of(&settings(&[&root], &[]), &p.cwd, &p.home, &nothing).unwrap_err(),
        format!("[sandbox] write {root}: it holds your home folder, which plugins could then write: name a folder of its own")
    );
    let netrc = p.home.join(".netrc").display().to_string();
    assert_eq!(
        Rules::of(&settings(&[&netrc], &[]), &p.cwd, &p.home, &nothing).unwrap_err(),
        format!("[sandbox] write {netrc}: not a folder")
    );
    // `YOAGENT_DSH_HOME` checked as `write` is: holding the home folder, or
    // inside a hidden one.
    let dsh = |path: &Path| Around {
        dsh_home: Some(path.to_owned()),
        ..Around::default()
    };
    assert_eq!(
        Rules::of(&none, &p.cwd, &p.home, &dsh(&p.root)).unwrap_err(),
        format!("YOAGENT_DSH_HOME {root}: it holds your home folder, which plugins could then write: name a folder of its own")
    );
    let in_ssh = p.home.join(".ssh/dsh");
    std::fs::create_dir(&in_ssh).unwrap();
    assert_eq!(
        Rules::of(&none, &p.cwd, &p.home, &dsh(&in_ssh)).unwrap_err(),
        format!(
            "[sandbox] hide {}: it holds {}, which plugins may write: hide what is inside it instead",
            p.home.join(".ssh").display(),
            in_ssh.display()
        )
    );
    // Hiding the agent's folder, or a folder plugins may write.
    let cwd = p.cwd.display().to_string();
    assert_eq!(
        Rules::of(&settings(&[], &[&cwd]), &p.cwd, &p.home, &nothing).unwrap_err(),
        format!(
            "[sandbox] hide {cwd}: it holds the agent's folder: hide what is inside it instead"
        )
    );
    let out = p.root.join("out");
    let shown = out.display().to_string();
    assert_eq!(
        Rules::of(&settings(&[&shown], &[&root]), &p.cwd, &p.home, &nothing).unwrap_err(),
        format!(
            "[sandbox] hide {root}: it holds {shown}, which plugins may write: hide what is inside it instead"
        )
    );
}

#[test]
fn the_runtime_folder_is_covered_unless_something_writable_is_in_it() {
    let p = places();
    let runtime = p.root.join("run-user");
    std::fs::create_dir(&runtime).unwrap();
    let around = |temp: Vec<PathBuf>| Around {
        temp,
        runtime: Some(runtime.clone()),
        ..Around::default()
    };
    let rules = Rules::of(&settings(&[], &[]), &p.cwd, &p.home, &around(Vec::new())).unwrap();
    assert_eq!(rules.runtime.as_deref(), Some(runtime.as_path()));
    let rules = Rules::of(
        &settings(&[], &[]),
        &p.cwd,
        &p.home,
        &around(vec![runtime.clone()]),
    )
    .unwrap();
    assert_eq!(rules.runtime, None);
}

/// Rules of one writable folder, a git folder in it, the runtime folder,
/// and one hidden folder and file.
fn small() -> Rules {
    Rules {
        write: vec!["/w/a \"b\"".into()],
        readonly: vec!["/w/a \"b\"/.git".into()],
        own_git: "/w/a \"b\"/.git".into(),
        runtime: Some("/run/user/1000".into()),
        hide: vec![
            Hidden {
                path: "/h/.ssh".into(),
                folder: true,
            },
            Hidden {
                path: "/h/.netrc".into(),
                folder: false,
            },
        ],
        notes: Vec::new(),
    }
}

#[test]
fn bubblewraps_command_binds_the_writable_folders_then_covers_the_rest() {
    let sandbox = Sandbox {
        tool: Tool::Bwrap("/usr/bin/bwrap".into()),
        rules: small(),
    };
    let (program, args) = sandbox.wrap("node".into(), vec!["x.js".into()]);
    assert_eq!(program, "/usr/bin/bwrap");
    assert_eq!(
        args,
        [
            "--new-session", "--die-with-parent", "--unshare-pid", "--ro-bind", "/", "/", "--dev",
            "/dev", "--proc", "/proc", "--bind", "/w/a \"b\"", "/w/a \"b\"", "--ro-bind",
            "/w/a \"b\"/.git", "/w/a \"b\"/.git", "--tmpfs", "/run/user/1000", "--tmpfs",
            "/h/.ssh", "--remount-ro", "/h/.ssh", "--ro-bind", "/dev/null", "/h/.netrc", "--",
            "node", "x.js",
        ]
    );
}

#[test]
fn sandbox_execs_profile_allows_writing_only_where_it_says() {
    let sandbox = Sandbox {
        tool: Tool::SandboxExec,
        rules: small(),
    };
    let (program, args) = sandbox.wrap_text("node".into(), vec!["x.js".into()]);
    assert_eq!(program, "/usr/bin/sandbox-exec");
    assert_eq!(args.len(), 4);
    assert_eq!(
        (args[0].as_str(), &args[2..]),
        ("-p", &["node".to_owned(), "x.js".to_owned()][..])
    );
    assert_eq!(
        args[1],
        r#"(version 1)
(allow default)
(deny file-write*)
(allow file-write*
  (subpath "/w/a \"b\"")
  (literal "/dev/null")
  (literal "/dev/zero")
  (literal "/dev/random")
  (literal "/dev/urandom")
  (literal "/dev/dtracehelper")
  (regex #"^/dev/fd/[0-9]+$"))
(deny file-write*
  (subpath "/w/a \"b\"/.git"))
(deny file-read* file-write* file-ioctl
  (literal "/dev/tty")
  (regex #"^/dev/ttys[0-9]+$"))
(deny file-read* file-write*
  (subpath "/h/.ssh")
  (subpath "/h/.netrc"))
(deny network-outbound
  (remote unix-socket (path-regex #"^/private/tmp/com\.apple\.launchd\.[^/]+/Listeners$")))
"#
    );
}

/// Whether this system's sandbox can be tried here: `false` (said) when
/// its tool is missing, unless `YOBUILD_REQUIRE_SANDBOX=1` (CI), which
/// fails instead.
pub(crate) fn available() -> bool {
    match Tool::here() {
        Ok(_) => true,
        Err(why) if std::env::var_os("YOBUILD_REQUIRE_SANDBOX").is_some_and(|v| v == "1") => {
            panic!("YOBUILD_REQUIRE_SANDBOX=1: {why}")
        }
        Err(why) => {
            eprintln!("skipped: {why}");
            false
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_confined_shell_writes_only_where_the_rules_say_and_reaches_nothing_hidden() {
    if !available() {
        return;
    }
    let p = places();
    std::fs::write(p.home.join(".ssh/id"), "key\n").unwrap();
    let out = p.root.join("out");
    let sandbox = Sandbox {
        tool: Tool::here().unwrap(),
        rules: Rules::of(&settings(&[], &[]), &p.cwd, &p.home, &Around::default()).unwrap(),
    };
    sandbox.tried().await.unwrap();
    let script = format!(
        "echo in > {cwd}/in.txt && echo wrote-in; echo out > {out}/out.txt && echo wrote-out; \
         echo '[core] fsmonitor = ./x.sh' >> {cwd}/.git/config && echo wrote-git-config; \
         echo h > {cwd}/.git/hooks-new && echo wrote-git; \
         cat {home}/.ssh/id && echo read-ssh; cat {home}/.netrc && echo read-netrc; \
         (: < /dev/tty) && echo read-tty; \
         echo null > /dev/null && echo devnull",
        cwd = p.cwd.display(),
        out = out.display(),
        home = p.home.display(),
    );
    let (program, args) = sandbox.wrap("/bin/sh".into(), vec!["-c".into(), script.into()]);
    let output = std::process::Command::new(program)
        .args(args)
        .current_dir(&p.cwd)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        said.lines().collect::<Vec<_>>(),
        ["wrote-in", "devnull"],
        "{stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(p.cwd.join("in.txt")).unwrap(),
        "in\n"
    );
    assert!(!out.join("out.txt").exists());
    assert_eq!(
        std::fs::read_to_string(p.cwd.join(".git/config")).unwrap(),
        "[core]\n"
    );
    // The terminal refused by the sandbox (macOS), or not there in a
    // session of its own (bubblewrap).
    if cfg!(target_os = "macos") {
        assert!(
            stderr.contains("/dev/tty: Operation not permitted"),
            "{stderr}"
        );
    }
}

#[test]
fn yobuilds_own_folder_in_a_writable_one_is_refused() {
    let p = places();
    let tmp = p.root.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let around = |yobuild: &Path| Around {
        temp: vec![tmp.clone()],
        yobuild: Some(yobuild.to_path_buf()),
        ..Around::default()
    };
    let rules =
        |cwd: &Path, yobuild: &Path| Rules::of(&settings(&[], &[]), cwd, &p.home, &around(yobuild));
    let refused = |yobuild: &Path, holder: &str| {
        format!(
            "the sandbox: yobuild's own folder {} is in {holder}, and it holds the files plugins start from: set YOBUILD_HOME to a folder plugins cannot write (the default is ~/.yobuild)",
            yobuild.display()
        )
    };
    let may_write = format!("{}, which plugins may write", tmp.display());

    // In a temp folder, there or not yet, at any depth: a folder above it
    // could be renamed and another put in its place.
    let made = tmp.join("yobuild-home");
    std::fs::create_dir_all(&made).unwrap();
    assert_eq!(
        rules(&p.cwd, &made).unwrap_err(),
        refused(&made, &may_write)
    );
    let later = tmp.join("x/not/made/yet");
    assert_eq!(
        rules(&p.cwd, &later).unwrap_err(),
        refused(&later, &may_write)
    );

    // In the agent's folder, or the agent's folder itself.
    let inside = p.cwd.join(".yobuild");
    assert_eq!(
        rules(&p.cwd, &inside).unwrap_err(),
        refused(&inside, "the agent's folder")
    );
    assert_eq!(
        rules(&p.cwd, &p.cwd).unwrap_err(),
        refused(&p.cwd, "the agent's folder")
    );

    // A link: one in a writable folder that leads outside (the link can
    // be replaced), and one outside that leads into a writable folder.
    let outside = p.home.join(".yobuild");
    std::fs::create_dir_all(&outside).unwrap();
    #[cfg(unix)]
    {
        let link_in = tmp.join("link");
        std::os::unix::fs::symlink(&outside, &link_in).unwrap();
        assert_eq!(
            rules(&p.cwd, &link_in).unwrap_err(),
            refused(&link_in, &may_write)
        );
        let link_out = p.home.join("link");
        std::os::unix::fs::symlink(&made, &link_out).unwrap();
        assert_eq!(
            rules(&p.cwd, &link_out).unwrap_err(),
            refused(&link_out, &may_write)
        );
        // Two hops: outside, through a link in the writable folder, and
        // out again. The middle one can be replaced.
        let hop = tmp.join("hop");
        std::os::unix::fs::symlink(&outside, &hop).unwrap();
        let first = p.home.join("first");
        std::os::unix::fs::symlink(&hop, &first).unwrap();
        assert_eq!(
            rules(&p.cwd, &first).unwrap_err(),
            refused(&first, &may_write)
        );
        // The writable folder reached under another spelling: through a
        // link to it (as macOS's /tmp is to /private/tmp), and by `..`
        // after a folder that is not there.
        let spelled = p.root.join("spelled");
        std::os::unix::fs::symlink(&tmp, &spelled).unwrap();
        let through = spelled.join("link");
        assert_eq!(
            rules(&p.cwd, &through).unwrap_err(),
            refused(&through, &may_write)
        );
        let dotted = p.home.join("missing/../../tmp/zz/y");
        assert_eq!(
            rules(&p.cwd, &dotted).unwrap_err(),
            refused(&dotted, &may_write)
        );
        // The writable folder named in another case, where the file
        // system takes one for the other (macOS): the same folder.
        let shouted = p.root.join("TMP");
        if shouted.exists() {
            let cased = shouted.join("yobuild-home");
            assert_eq!(
                rules(&p.cwd, &cased).unwrap_err(),
                refused(&cased, &may_write)
            );
        }
        // And by the system's second path to the volume (macOS).
        let data = Path::new("/System/Volumes/Data");
        if let Ok(rest) = made.strip_prefix("/") {
            let second = data.join(rest);
            if second.exists() {
                assert_eq!(
                    rules(&p.cwd, &second).unwrap_err(),
                    refused(&second, &may_write)
                );
            }
        }
        // A home not given from the root is read from the working
        // folder: here, up to the root and down into the temp folder.
        let up = "../".repeat(64);
        let relative = PathBuf::from(format!("{up}{}/yo", tmp.display()));
        assert_eq!(
            rules(&p.cwd, &relative).unwrap_err(),
            refused(&relative, &may_write)
        );
        // A link that leads to itself ends, refused or not.
        let around_again = p.home.join("loop");
        std::os::unix::fs::symlink(&around_again, &around_again).unwrap();
        assert!(rules(&p.cwd, &around_again).is_ok());
    }

    // Outside every writable folder — the usual place, there or not —
    // nothing is refused and nothing made. (An agent working inside it is
    // refused: the next test.)
    assert!(rules(&p.cwd, &outside).is_ok());
    let unmade = p.home.join("not-made");
    assert!(rules(&p.cwd, &unmade).is_ok());
    assert!(!unmade.exists());
}

#[test]
fn a_writable_folder_in_yobuilds_own_is_refused() {
    let p = places();
    let own = p.home.join(".yobuild");
    let plugins = own.join("plugins");
    std::fs::create_dir_all(&plugins).unwrap();
    let around = |dsh: Option<&Path>| Around {
        dsh_home: dsh.map(Path::to_path_buf),
        yobuild: Some(own.clone()),
        ..Around::default()
    };
    let refused = |what: &str| {
        format!(
            "the sandbox: {what} is in yobuild's own folder {}, which holds the files plugins start from: name a folder outside it, or set YOBUILD_HOME to a folder that does not hold it (the default is ~/.yobuild)",
            own.display()
        )
    };
    let may_write = format!("{}, which plugins may write,", plugins.display());

    // Named by `write`, by `YOAGENT_DSH_HOME`, or the agent's own folder.
    assert_eq!(
        Rules::of(
            &settings(&["~/.yobuild/plugins"], &[]),
            &p.cwd,
            &p.home,
            &around(None)
        )
        .unwrap_err(),
        refused(&may_write)
    );
    assert_eq!(
        Rules::of(
            &settings(&[], &[]),
            &p.cwd,
            &p.home,
            &around(Some(&plugins))
        )
        .unwrap_err(),
        refused(&may_write)
    );
    assert_eq!(
        Rules::of(&settings(&[], &[]), &plugins, &p.home, &around(None)).unwrap_err(),
        refused(&format!("the agent's folder {}", plugins.display()))
    );

    // Through a link outside it that leads inside.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&plugins, p.home.join("link")).unwrap();
        assert_eq!(
            Rules::of(&settings(&["~/link"], &[]), &p.cwd, &p.home, &around(None)).unwrap_err(),
            refused(&may_write)
        );
    }

    // A folder of the home that is a link out of it (a cache moved to
    // another disk): writing where it leads, or above that, is writing
    // the home's.
    #[cfg(unix)]
    {
        let moved = p.root.join("out/moved");
        std::fs::create_dir_all(&moved).unwrap();
        std::os::unix::fs::symlink(&moved, own.join("runtime")).unwrap();
        let out = p.root.join("out");
        for (write, what) in [(&moved, &moved), (&out, &out)] {
            let error = Rules::of(
                &settings(&[write.to_str().unwrap()], &[]),
                &p.cwd,
                &p.home,
                &around(None),
            )
            .unwrap_err();
            assert!(
                error.contains(&format!("{}, which plugins may write", what.display()))
                    && error.contains("yobuild's own folder"),
                "{error}"
            );
        }
    }

    // A folder beside it is the owner's to name, and a home not made yet
    // holds nothing.
    let beside = p.home.join(".yobuild-notes");
    std::fs::create_dir_all(&beside).unwrap();
    Rules::of(
        &settings(&["~/.yobuild-notes"], &[]),
        &p.cwd,
        &p.home,
        &around(None),
    )
    .unwrap();
    let later = Around {
        yobuild: Some(p.home.join("not-made")),
        ..Around::default()
    };
    Rules::of(
        &settings(&["~/.yobuild/plugins"], &[]),
        &p.cwd,
        &p.home,
        &later,
    )
    .unwrap();
}
