use super::*;

#[test]
fn the_built_in_sdk_is_the_repositorys() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("sdk");
    let builder = Path::new(env!("CARGO_MANIFEST_DIR")).join("builder");
    for (path, bytes) in SDK_FILES {
        // The pi builder's host is `builder/pi/`'s.
        let from = match ["pi/", "hooks/", "dsh/"]
            .iter()
            .any(|own| path.starts_with(own))
        {
            true => builder.join(path),
            false => repo.join(path),
        };
        assert_eq!(std::fs::read(from).unwrap(), *bytes, "{path}");
    }
    for folder in ["pi", "hooks", "dsh"] {
        for entry in std::fs::read_dir(builder.join(folder)).unwrap() {
            let path = format!("{folder}/{}", entry.unwrap().file_name().to_str().unwrap());
            assert!(SDK_FILES.iter().any(|(p, _)| *p == path), "{path}");
        }
    }
    // Every file there is built in (the README and LICENSE aside).
    for folder in ["node", "python"] {
        for entry in std::fs::read_dir(repo.join(folder)).unwrap() {
            let name = entry.unwrap().file_name();
            let path = format!("{folder}/{}", name.to_str().unwrap());
            assert!(SDK_FILES.iter().any(|(p, _)| *p == path), "{path}");
        }
    }
}

#[test]
fn the_sdk_is_written_once_and_again_when_changed_by_hand() {
    let home = tempfile::tempdir().unwrap();
    let sdk = Sdk::installed(Some(home.path())).unwrap();
    let file = sdk.dir.join("node/yoagent-plugin.mjs");
    assert!(sdk.dir.starts_with(home.path().join("runtime/sdk")));
    let made = std::fs::metadata(&file).unwrap().modified().unwrap();
    // Used as it is.
    let again = Sdk::installed(Some(home.path())).unwrap();
    assert_eq!(again.dir, sdk.dir);
    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), made);
    // Changed by hand: written again.
    std::fs::write(&file, "broken").unwrap();
    Sdk::installed(Some(home.path())).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), SDK_FILES[0].1);
    // No partial folder left.
    let left: Vec<_> = std::fs::read_dir(home.path().join("runtime/sdk"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left.len(), 1, "{left:?}");
    // No home: a folder of its own, gone with it.
    let temp = Sdk::installed(None).unwrap();
    let dir = temp.dir.clone();
    assert!(dir.join("python/yoagent_plugin.py").is_file());
    drop(temp);
    assert!(!dir.exists());
}

#[test]
fn a_file_is_started_by_its_name() {
    let sdk = Path::new("/sdk");
    let none = |_: &str| None;
    let (program, args, env) = command(Path::new("/a/p.mjs"), sdk, none).unwrap();
    assert_eq!(program, Path::new("node"));
    assert_eq!(
        args,
        ["--import", "file:///sdk/node/register.mjs", "/a/p.mjs"]
    );
    assert!(env.is_empty());
    for name in ["p.ts", "p.js", "p.cjs", "p.mts", "p.cts"] {
        assert_eq!(Program::of(Path::new(name)), Program::Node, "{name}");
    }
    // Python: the SDK's folder first, then a `PYTHONPATH` its grant passes.
    let (program, args, env) = command(Path::new("/a/p.py"), sdk, none).unwrap();
    assert_eq!(
        (program.to_str(), args.as_slice()),
        (Some("python3"), &["/a/p.py".to_owned()][..])
    );
    assert_eq!(env["PYTHONPATH"], "/sdk/python");
    let passed = |name: &str| (name == "PYTHONPATH").then(|| "/mine".to_owned());
    let (_, _, env) = command(Path::new("/a/p.py"), sdk, passed).unwrap();
    assert_eq!(env["PYTHONPATH"], "/sdk/python:/mine");
    // Anything else is the program.
    let (program, args, env) = command(Path::new("/a/plugin"), sdk, none).unwrap();
    assert_eq!(program, Path::new("/a/plugin"));
    assert!(args.is_empty() && env.is_empty());
}

fn plugin(grants: &str) -> crate::manifest::Plugin {
    let text = format!(
        "[agent]\nname = \"a\"\nmodel = \"deepseek/deepseek-flash\"\n[[plugin]]\nplugin = \"./p.mjs\"\n{grants}"
    );
    let dir = Path::new("/project");
    let manifest = Manifest::parse(&text, &dir.join("agent.toml"), dir).unwrap();
    manifest.plugins[0].clone()
}

#[test]
fn a_plugin_is_granted_the_functions_its_entry_names() {
    let always = [
        "config", "workspace.trusted", "session.info", "approval.judge", "approval.ask",
    ];
    assert_eq!(functions(&plugin(""), false), always);
    let all = plugin("grants = { workspace = true, model = \"info\", wake = true }");
    assert_eq!(functions(&all, true), FUNCTIONS);
    assert_eq!(
        functions(&plugin("grants = { wake = true }"), false),
        [
            "config", "workspace.trusted", "session.info", "session.wake", "approval.judge",
            "approval.ask"
        ]
    );
}

#[test]
fn arguments_are_an_object_of_the_functions_own_keys() {
    let call = |arguments: &'static str| -> Result<Map<String, Json>, String> {
        let arguments: Json = serde_json::from_str(arguments).unwrap();
        super::arguments("session.wake", &arguments, &["text"]).map_err(|e| e.to_string())
    };
    assert_eq!(call("null").unwrap().len(), 0);
    assert_eq!(call(r#"{"text":"x"}"#).unwrap()["text"], "x");
    assert_eq!(
        call(r#"{"words":"x"}"#).unwrap_err(),
        "session.wake: it takes `text` (`words` given)"
    );
    assert_eq!(
        call(r#"["x"]"#).unwrap_err(),
        "session.wake: its arguments are an object"
    );
}

#[test]
fn who_offered_a_tool_is_the_first_plugin_of_its_run() {
    let offered = Offered::default();
    let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect();
    offered.record("run-1", "a", names(&["x", "y"]));
    offered.record("run-1", "b", names(&["y", "z"]));
    offered.record("run-2", "b", names(&["x"]));
    assert_eq!(offered.by("run-1", "y").as_deref(), Some("a"));
    assert_eq!(offered.by("run-1", "z").as_deref(), Some("b"));
    assert_eq!(offered.by("run-2", "x").as_deref(), Some("b"));
    assert_eq!(offered.by("run-2", "y"), None);
    assert_eq!(offered.by("run-3", "x"), None);
    // Old runs are forgotten, each whole: by runs, not by records.
    for n in 0..RUNS_KEPT - 2 {
        offered.record(&format!("later-{n}"), "a", names(&[]));
        offered.record(&format!("later-{n}"), "b", names(&[]));
    }
    assert_eq!(offered.by("run-1", "z").as_deref(), Some("b"));
    offered.record("one-more", "a", names(&[]));
    assert_eq!(offered.by("run-1", "y"), None);
    assert_eq!(offered.by("run-1", "z"), None);
    assert_eq!(offered.by("run-2", "x").as_deref(), Some("b"));
}

#[test]
fn a_tools_name_is_one_a_model_takes_and_no_servers() {
    assert_eq!(tool_problem("word_count"), None);
    assert!(tool_problem("docs__read").unwrap().contains("`__`"));
    assert!(tool_problem("a.b").unwrap().contains("cannot take"));
    assert!(tool_problem("").is_some() && tool_problem(&"x".repeat(65)).is_some());
}
