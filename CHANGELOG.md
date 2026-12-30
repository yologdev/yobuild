# Changelog

What each yobuild release brings. Each release says whether **the DSH
base changed**, because a lock with DSH plugins records it: when it
changed, `--locked` refuses such a lock, and one run without `--locked`
locks it again (commit the new lock).

## 0.4.0-dev.1 — 2026-12-30

A development version: it depends on development releases of yoagent
(0.28.5-dev.1) and yoagent-plugins (0.1.0-dev.1), pinned exactly. The
stable 0.4.0 follows theirs. It is the version of this repository's
main branch, not a release: nothing is tagged and nothing is on
crates.io, where `cargo install yobuild` still gives 0.3. To try it,
build it from the repository (`cargo install --git
https://github.com/yologdev/yobuild yobuild`).

yobuild moves to current yoagent and off the rutis bridge: every plugin is now a process of
its own on yoagent's `yoagent-plugins`. The DSH base is unchanged.

- **Breaking: a rutis plugin of your own no longer loads.** `rutis =
  "./file"` is refused when the manifest is read, saying what to do:
  write the same tool with yobuild's plugin SDK (`import { definePlugin }
  from "yoagent-plugin"`) and name it `plugin = "./file"`, without
  `runtime` — one file, no npm package of its own, nothing to install
  (the guide's "Plugins and servers"; the gallery's `release-notes`
  agent's tool is one, built again through the skill). `rutis = "yobuild:todo-plan"` and
  `"yobuild:search-links"` work as before.
- **Breaking, for the library:** `yobuild::run::run(options)` takes no
  rutis root; `yobuild::frontend::host` no longer has `PluginHost`, and
  `yobuild::frontend::services` only the `ui` questions.
- **A package the agent loads itself** (`[extend]`, `load_plugin`) runs
  in a process of its own, as a manifest's plugins do. Nothing changes
  in what the owner is asked or what is offered (`<name>__<tool>`, each
  call asking). A loaded pi package whose own policy judges calls by the
  conversation has its tools' calls refused, saying so: put such a
  package in the manifest.
- **The gallery's `code-reviewer`, `self-extending-reviewer`,
  `docs-helper` and `release-notes` were built again** through the
  skill on this yobuild, and run live again (their READMEs). An agent
  made with `yobuild new --from` one of them before 0.4 keeps working,
  but for `release-notes`, whose tool was a rutis plugin: make it
  again.
- **`examples/coding_agent.rs` is gone** (with its `--watch`): the same
  agent is `examples/coding.toml`, which `scripts/try-coding-agent.sh`
  now runs.

- **`plugin = "./file"`**, a new kind of `[[plugin]]`: a yoagent plugin
  (the new `yoagent-plugins` crate) — one local program that runs as a
  process of its own and speaks the plugin protocol on its standard
  input and output. Started by its name (`node` for `.js`/`.mjs`/`.ts`,
  `python3` for `.py`, else the file itself), with yobuild's copy of the
  Node and Python SDKs importable and nothing to install. It offers
  tools and hooks (`policy = true` for a `beforeTool` that is the
  approval policy), takes `allow`, `config` and the `workspace`,
  `trust`, `model`, `wake` and `env` grants, and calls yobuild through
  host functions it is granted by name (`workspace.cwd`, `session.wake`,
  `approval.ask`, `ask_owner.ask`, …). It gets the kept environment and
  the sandbox as every plugin does. `check` starts it alone and with
  the agent.
- **`check --json`'s report is version 7:** an entry's `ecosystem` may
  be `plugin`, or `ui` for `yobuild:todo-plan` and
  `yobuild:search-links`.
- **The terminal UI is a program of its own**, no longer a rutis plugin:
  yobuild starts it in its terminal and it joins the session over the
  WebSocket the page uses. Nothing changes on screen.
- **`yobuild:todo-plan` and `yobuild:search-links` are built in** as the
  browser modules they are: named as before (`rutis = "yobuild:…"`), but
  nothing is installed or started for them, so an agent whose only
  plugins they are needs no Node. `policy`, `allow`, `grants` and
  `config` on one are refused.
- **A pi plugin is a process of its own.** Each `pi = …` entry now runs
  as one yoagent plugin: yobuild's pi host starts the pi adapter,
  unchanged, for that entry's extensions alone, where every pi plugin
  shared one runtime before. Nothing changes in a blueprint. What
  follows from it:
  - one pi plugin cannot reach another's tools, state or grants (they
    met in one process before); a pi tool's own calls
    (`ctx.executeTool`) reach its own package's tools only, as before;
  - `check` starts a pi plugin alone exactly as `run` does — with its
    grants, its environment and, with `[sandbox]`, confined (it was a
    separate, unconfined probe before, skipped under `[sandbox]`);
  - `check` lists what a pi package uses that yoagent has no place for
    (commands, shortcuts, events yoagent never fires) under the entry:
    `not available in yoagent (ignored): …`, `ignored` in `--json`;
  - `--measure` names a pi plugin's time and memory by its entry
    (`plugin:<name>`), not `pi-extensions` and `pi`;
  - each pi plugin costs a Node process (about 240 MB with pi's own
    packages loaded);
  - a pi extension's wake, dialog or gated `pi.exec` while it loads
    (pi's `session_start`) reaches the host only for a plugin granted
    `exec = "gate"`;
  - an `after_tool` handler that clears a result's `details` leaves
    them as they were (the plugin protocol reads "none" as
    "unchanged").
- **A pi package's skills reach the agent.** The AgentSkills folders a
  pi package ships are listed in the agent's system prompt (name,
  description, where its `SKILL.md` is), and the agent reads one when a
  task fits — also with `tools = "read-only"`, which may read those
  folders beside its own. `check` lists them under the entry
  (`skills`). They were left out before, with a note. A package's
  prompts and themes are still not loaded.
- **`hooks = "./hooks.json"`**, a new kind of `[[plugin]]`: other
  agents' hook scripts, run unchanged by one adapter plugin. A script
  gets a JSON object on its standard input (the tool under the name and
  argument names such scripts match: `Bash`, `Read`, `Write`, `Edit`,
  `Glob`, `Grep`, `mcp__server__tool`) and answers by its exit code and
  optional JSON. `PreToolUse` judges a call (allow, deny, ask the
  owner, new arguments), `PostToolUse` adds to a result,
  `UserPromptSubmit` can block a task, `Stop` can send the agent on. A
  `PreToolUse` hook that fails denies the call. `check` lists what of
  the file is not run.
- **DSH plugins run in one process of yobuild's own**, no longer in a
  rutis runtime: a small Cordis host (`dsh-host.mjs`) loads the DSH base
  and each plugin's rows as they are — no package code is changed — and
  speaks the plugin protocol. Their dialogs reach the page and the
  terminal UI as before, and so do the `workspace` and `wake` grants.
  What changes: `check` starts a DSH plugin alone as `run` starts it —
  with the DSH host when it has grants, the kept environment and the
  sandbox — so the notes "probed without the DSH host", "not probed
  alone" and "its probe alone gets them empty" are gone, and a plugin
  that waits for a service is a problem on its own entry (a note when
  another DSH plugin may provide it); a tool a DSH plugin's child plugin
  registers is the DSH plugins' whether or not its parent injects
  `yoagent`; a DSH plugin whose own handler would judge calls or watch a
  run (`before_tool`, `on_event`, …) is refused at start — that is a
  `plugin = …` of its own; a DSH row that stops during a session is "A
  DSH plugin stopped: the row … is no longer running"; plugin time and memory name the process
  `dsh`; one that ends is said as "the DSH plugins' process (plugins a,
  b) stopped: …".
- **A lock's `pi` set records the pi builder** it was resolved with (its
  `base`, as the `dsh` set records the DSH base). A lock that records
  another builder is refused by `--locked` ("was built by another
  yobuild's pi builder"); without it the lock is rewritten with this
  builder, its packages as locked; a lock from
  before records none and is taken as it is.
- **Prices.** yoagent bundles no prices since 0.28. yobuild now carries
  its own table (every model yoagent has a preset for, and DeepSeek's and
  Meta's), which a manifest's `budget_usd` is checked against, offline.
  `yobuild run` with a real model also fetches the live table from
  models.dev (through a cache under `~/.yobuild/cache`, at most once a
  day). A model only that table lists is billed at its rate there; one
  both list at the higher of the two tables' rates, rate by rate and
  band by band. yobuild's rates are checked by hand and set high on
  purpose where one flat rate cannot say the bill (DeepSeek's peak
  rate, a price after an introductory one), and the live table knows
  when a vendor raised a price since: by either table, a budget stops a
  run early, never late. When the live table
  cannot be fetched, the run says so and is priced from yobuild's own
  table. Your own `YOAGENT_PRICES` file still wins over both.
- **Breaking, with `[sandbox]`: a yobuild home plugins could write is
  refused.** With
  `[sandbox]` and yobuild's home (`YOBUILD_HOME`, else `~/.yobuild`) in
  a folder plugins may write — a temp folder, the agent's folder, a
  `write` entry — a confined plugin could rewrite the files later
  plugins start from. Such a run is now refused before anything starts
  ("the sandbox: yobuild's own folder … is in …: set YOBUILD_HOME to a
  folder plugins cannot write"). The other way round is refused too: a
  folder plugins may write — a `write` entry, `YOAGENT_DSH_HOME`, the
  agent's own folder — inside yobuild's home ("the sandbox: … is in
  yobuild's own folder …: name a folder outside it"), since what is
  there also starts unconfined. The default home is not affected, unless
  the agent works inside it.
- **`check` and `log` take their options before the manifest too**
  (`yobuild check --static --json agent.toml`); a second manifest is
  refused, naming both. `run` and `serve` keep the manifest first, since
  every word after it may be the task's, and an option in its place is
  now said ("--once: the manifest comes first, then the options: yobuild
  run <agent.toml> --once …") where the whole usage was printed.
- **The terminal is put back when the terminal UI is killed.** A UI
  ended by a signal it cannot answer (`kill -9`, a crash) left the
  keyboard raw; yobuild now restores the keyboard's settings (stdin's,
  or `/dev/tty`'s when stdin is no terminal) and turns the UI's modes
  off.
- **Models:** Claude Fable 5.2 and Gemini 4 Carbon, Neon and Hydrogen
  have presets (their real limits) and a price. `anthropic/claude-opus-4-5`,
  `-4-6` and `-4-7` are priced too, and get their real limits from
  yoagent's own data. A model is noted as having guessed limits only when
  yoagent knows none for it; an online run may take them from the live
  table.
- **`search` reads its pattern as a regular expression on every
  machine** (yoagent 0.28.2): a literal `(` needs a backslash where
  `grep` took it as written before. Two gallery reply files were changed
  for it.

## 0.3.2 — 2026-11-04

What yo (a host that publishes yobuild agents as apps) reads; design §18.
The DSH base is unchanged.

- **`[app]`**, an optional table: the agent's identity as a yo app
  (`id` as `<author>/<name>`, `version`, `title`, `summary`, `author`,
  `icon`, `needs`). Read strictly, used by nothing at run time; `check`
  says a problem when its `icon` is not there.
- **`yobuild check --static`**: starts nothing — no Node, npm, runtime or
  server. It reads the manifest, its prompt, its local plugin and server
  files (a rutis plugin's package and runtime too) and `[app]`'s icon, and
  reports each entry as the manifest gives it.
- **`yobuild serve agent.toml`**: the agent's runs offered to programs on
  this machine. The page, and beside it `/api/runs` behind a token of its
  own (not the page's, so a program cannot answer the owner's questions):
  `POST` a task, `GET` its status (`?wait=`) and its run's events. Tasks
  run one at a time; `[serve] approval` (`"ask"`, `"run"` or `"never"`,
  required) says whether the owner allows each on the page first. Each
  ends with its run log entry: the answer, outcome, cost and tokens.
- **`check --json`'s report is version 6:** each entry's `tier`
  (`remote`, `container` or `local`: where yobuild thinks it can run —
  every pi plugin is `local`, as it has the folder), the
  agent's `builtins` and `app`, and the report's `static`.

## 0.3.1 — 2026-11-03

Fixes from a newcomer's first hour with yobuild. The DSH base is
unchanged.

- **A reader gone is no panic:** `yobuild new --list | head` and the
  like stop quietly instead of panicking on the closed pipe.
- **Clearer first mistakes:** a missing key says to export it, or to try
  the agent without one on its reply file (`--scripted scripts/demo.json`);
  a manifest path not found says which folder it was looked for in and to
  run from the folder the agent should work in; a sandbox that cannot
  start on macOS (inside another sandbox) gets its own hint.
- **Quieter logs:** the scripted model's no-key warning stays hidden
  under your own `RUST_LOG` too, unless it names that target.
- **The page names the agent** in its title and header.
- **Smaller fixes:** `--resume` in `run`'s usage, `new --list` aligned,
  the sandbox notice when none of the hidden folders is there.
- **Docs:** `cargo binstall yobuild` first in the install steps, every
  gallery agent in the README's table, how to approve writes with a
  read-only agent, the sandbox inside a container, and what 1.0 will
  promise (the command, `agent.toml` and `check --json`; not the
  library).

## 0.3.0 — 2026-11-03

Agents you can keep: a sign-in for remote servers, sessions that survive
a restart, a run log and runs on a schedule, and an opt-in sandbox.
**The DSH base changed** (below).

- **A sign-in for remote MCP servers** (OAuth in your browser; design
  §14 "Stage 4"):
  - **A server the agent loads** (`[extend] kinds = ["remote"]`) that
    answers 401 with a sign-in is signed in: you are asked whether to
    sign in, then shown a link to open in your browser (printed where
    yobuild runs in phone mode). Its sign-in must be on the server's own
    site. The token is kept for the session only, never shown to the
    agent, and revoked at the end. The block printed at the end carries
    `auth = "oauth"`.
  - **In `agent.toml`:** an `[[mcp]]` with `url` and `auth = "oauth"`
    is signed in each session once the page or the terminal UI is open,
    its sign-in on any site, and the task waits for it. Not under
    `--once`; `check` notes it. Its URL may hold no `${…}`, and no
    `Authorization` header goes beside it.
  - **Hints** for what you can act on: no PKCE, no registration, a
    sign-in on another site, cancelled, timed out, ended.
- **Sessions survive a restart** (design §15). Every session is saved
  under yobuild's home (`sessions/`, one per agent and folder, readable
  by you only; nothing in the project) after each run, and `yobuild run
  agent.toml --resume` continues it: the conversation, the open
  `ask_owner` questions (asked again, with their numbers) and what the
  session spent (`session_budget_usd` still holds). A run without
  `--resume` starts a new conversation, which replaces the saved one
  once its first run ends. `[session] save = false` keeps an agent's
  conversations off the disk. A scripted reply may say what the
  conversation must hold (`sees`). A new session keeps the one it
  replaces as `session.prev.json`.
- **An HTTP MCP server's results hide what was filled in**, as its errors
  did: a value from `${NAME}` in its URL or headers, and a sign-in's
  token, echoed back in a result's text is shown as `${NAME}` (or
  `${oauth}`), so neither the model nor a saved session sees it.
- **An opt-in sandbox** (design §17). With a `[sandbox]` table, every
  plugin runtime (not the terminal UI's), every stdio MCP server — one
  the agent loads too — and the helpers that read a package start
  confined: bubblewrap on Linux (`bwrap` must be on `PATH`; on Ubuntu
  23.10 and later unprivileged user namespaces must be allowed),
  `sandbox-exec` on macOS. They write only to the agent's folder (not its
  repository's `.git`), temp and the folders `write` names; they cannot
  read `~/.ssh`, `~/.gnupg`, the cloud, GitHub and AI tools' logins,
  `~/.npmrc`, `~/.netrc`, the keychains, the shell profiles and
  histories, nor what `hide` names; they cannot reach the terminal; the
  network stays open. The agent's own tools are not confined, what is not
  hidden can still be read and sent, and what a plugin writes in the
  agent's folder runs unconfined when your tools or a build use it. The
  facts' git now runs no fsmonitor, hook, external diff or textconv a
  repository's config names. `check` says which entries are confined, and with the
  sandbox checks pi and DSH plugins together only (`--json` report
  version 5: `confined` on each entry, `agent.sandbox`). Without the
  table nothing changes.
- **A run log, and unattended runs** (design §16). Every run is logged
  as it ends, under `~/.yobuild/logs/` (yours alone): when, its task,
  how it ended, its cost, the tools it called, the facts, the
  `ask_owner` questions left waiting on you, and its report. It never
  holds a tool's arguments or results, and a credential set in the
  environment is written as its `${NAME}`. `yobuild log agent.toml`
  prints the last runs (`-n`, `--json`); the page lists them beside the
  conversation. For cron and launchd, `--once --report FILE` writes the
  last answer to FILE (always: "No answer: …" when there was none); the
  exit code stays 0 only for a completed run. The guide's "Running an
  agent on a schedule" has a worked example. A blank last answer is now
  no answer under `--once`.
- **yoagent 0.26.6** (by way of 0.26.4 and 0.26.5). Three more models
  with their real limits and prices: `openai/gpt-6.1-terra`,
  `zai/glm-5.3-flashx` and `qwen/qwen3.8-omni-flash`; Meta's
  `muse-spark-1.3` and `muse-wonder-1.0` are now priced, so a manifest
  may name them. An MCP server over HTTP that echoes a credential
  header's value of 8 characters or more (`Authorization`, a cookie, a
  name holding `key`, `token`, `secret`, `auth` or `session`) back in an
  error body or a JSON-RPC error message has it shown as `[redacted]`.
- **rutis 0.20.0 (yoagent-rutis 0.12).** yobuild's
  plugin runtimes move from rutis 0.12 to 0.20.0 (by way of 0.19.3),
  which talks only to its neighbouring releases, so every runtime moves
  at once:
  - **A rutis plugin of your own** must pin `@arcships/rutis` and
    `@arcships/rutis-runtime` at exactly 0.20.0 in its package (`check`
    and `run` say so for the runtime, with the command). `definePlugin`
    is unchanged, but a plugin's `ctx.use` and `ctx.get` now see only the
    services it or its row declares: list what it uses in `inject`, and
    what it can do without in `optional` (read with `ctx.get`).
  - **A plugin's cleanups** run one at a time, in reverse order: one
    that waits for another's would wait for ever.
  - **An error a plugin leaves uncaught** no longer ends its runtime:
    rutis reports it (in the log) and the plugins there go on. A plugin
    calling `process.exit` still ends it.
  - **A plugin waiting for something that cannot come** (a service
    nobody provides while nothing could still provide it, a provider that
    failed, a cycle) is refused half a second after it is seen, said as
    rutis says it (`waiting for X (no row provides it)`, with `did you
    mean Y?` for a misspelt name).
  - **rutis's own errors** go to the log, not over the terminal UI; a
    plugin's event listener or filter that throws is also a Warning
    notice.
  - **A plugin the agent loads** is refused if it would use a service a
    plugin of the agent's own declares it provides.
  - **The DSH base changed** (the DSH adapter's rutis pins): `--locked`
    refuses a lock with DSH plugins made before; one run without it
    locks it again.

## 0.2.1 — 2026-11-01

- **yoagent 0.26.3.** Gemini and Vertex now stream non-ASCII text
  whole: a character split across two HTTP chunks (Chinese text, emoji;
  in answers, thinking and tool-call arguments) came back as U+FFFD.
  Other providers were never affected. yoagent-rutis is unchanged
  (0.10.0), and so is the DSH base.

## 0.2.0 — 2026-10-30

Agents that extend themselves: an agent can find a tool it lacks and
load it for the session, with the person's yes each time.

- **`[extend]` in the manifest** gives the agent two tools:
  - `find_plugin(need, kind?)` searches live, with no list built in:
    - MCP servers over stdio: the MCP registry and npm;
    - pi and DSH packages: npm, by their marks;
    - remote MCP servers: the MCP registry.

    It returns up to 10 candidates with what they claim of themselves,
    unverified, and runs nothing.
  - `load_plugin(package, name?)` loads one of them for the session:
    - It installs without running install scripts, taking only versions
      `min_age_days` old (7 by default).
    - The person is asked before anything of it runs, then again with its
      tools in front of them. Each call of its tools asks too.
    - At the session's end yobuild prints the `[[mcp]]` or `[[plugin]]`
      block that would keep it; nothing is written to the manifest.
  - **Limits:** `max_loads` and `max_attempts` per session, and `kinds`
    says what may be found (`"mcp"`, `"pi"`, `"dsh"`, `"remote"`).
  - Refused under `--once` (nobody to ask) and with `gate = "off"`.
- **What a loaded plugin gets:**
  - **A pi or DSH package:** it runs in a runtime of its own with its
    tools only. It gets no hooks, grants, `config` or host services.
  - **A remote MCP server:** it is reached over https only, never at an
    IP address or a local name.
    - The person names the environment variable that holds a
      credential; its value is never shown, logged or given to the
      agent.
    - A server that needs a sign-in (OAuth) is refused: yobuild cannot
      sign in yet.
  - **Stopping:** a loaded server or package that stops is said, and its
    tools go.
- **MCP servers:**
  - **Stdio:** each one runs in a process group of its own, so Ctrl+C is
    yobuild's, and closing a server stops what it started.
  - **Ctrl+C, SIGHUP and SIGTERM** are heard from the start of `run` and
    `check`, so a stop while starting stops what was started.
  - **An HTTP server's URL** is checked again once its `${…}` values are
    filled in. What its errors say shows each filled value as its
    `${NAME}`, in tool calls too.
- **Four new gallery agents** (`yobuild new --from <name>`):
  - `self-extending-reviewer` finds and loads ESLint's MCP server;
  - `project-notebook` loads the `pi-memory` pi package and remembers
    your decisions across sessions;
  - `docs-helper` connects to Context7, a remote MCP server, and answers
    from a library's docs at your project's version;
  - `release-notes` drafts release notes from git history. It is the
    first with a tool of its own, a small rutis plugin that the coding
    agent wrote. `yobuild new` says to run `npm ci --ignore-scripts` in its
    `plugins/`.
- **A tool of your own:** the skill now covers writing a rutis plugin:
  - its package, with both `@arcships/rutis` and its runtime;
  - the tool contract;
  - host services through grants;
  - arguments from the model, checked before use.

  A missing runtime is now told `npm ci --ignore-scripts` when the
  package's lock pins it, and otherwise what the lock pins.
- **The skill** covers `[extend]`: which kinds to allow, how to script
  the search, and why the load is tried on the page.
- **Tried on Claude:** web-research, code-reviewer and docs-helper ran
  live on `anthropic/claude-haiku-5-5`, unchanged but for `model` (their
  READMEs, "On Claude"). Until now only DeepSeek had been run live.
- **yoagent 0.26.2 and yoagent-rutis 0.10.0.** yoagent's compaction now
  keeps the task prompt and the newest turn when a context budget is
  small.
- **The DSH base:** unchanged since 0.1.0, so 0.1.0's locks still hold
  under `--locked`.

## 0.1.0 — 2026-10-25

The first release: build an agent from its parts and run it, without the
repository.

- **An agent is a manifest** (`agent.toml`), read strictly:
  - a model (any provider yoagent knows) and a prompt;
  - limits and budgets, per run and per session;
  - plugins, taken unchanged from other ecosystems: pi extensions,
    DeepSeek Harness (DSH) plugins and rutis plugins;
  - MCP servers, over stdio or HTTP;
  - yobuild's own built-ins and its own plugins (`yobuild:todo-plan`,
    `yobuild:search-links`, `yobuild:confirm-dangerous`);
  - a frontend: the web page, a phone, or the terminal.
- **`yobuild run`:**
  - the agent works in the folder it starts in;
  - `--once` runs one task, without a frontend, and says each tool call;
  - `--scripted` replaces the model with a reply file, so no key is
    needed, and a reply file's `expect` checks what a tool returned.
- **`yobuild check`:** vets every plugin and server without a model or a
  key, first each alone and then together. It says what each adds, how the
  gate treats each tool, and what `run` would refuse, with a fix for each
  problem (`--json` for programs).
- **Pinned plugins are installed** into `~/.yobuild` from the lock beside
  the manifest (`agent.lock`). Their packages' install scripts are never
  run, and `--locked` is for CI.
- **The built-ins:**
  - `ask_owner`: a question that doesn't block the run;
  - a required `report`;
  - `facts` the host measures;
  - an allow-list approval gate;
  - a scratch folder;
  - `tools = "read-only"`.
- **Grants** say what each plugin's host gives it: the folder, project
  trust, the model, waking the agent, running commands judged by the gate,
  and named environment variables. Everything is off unless granted.
- **The kept environment:** plugins and servers start without the
  person's credentials and other variables, unless an entry passes one
  on. This is not a sandbox: they still have the person's files.
- **`yobuild new <folder> [--from <agent>]`:**
  - a starter to fill in;
  - or a copy of one of the gallery's five agents (web research, a notes
    keeper, a code reviewer, a spreadsheet clerk, a code-health checker),
    each built through the skill and checked in CI;
  - or one of the three examples (handoff, coding, minimal).
- **`yobuild skill install`:** the skill a coding agent follows to build
  an agent for someone. It goes to Claude Code's skills folder by
  default, or `--dir` for another agent.
- **yobuild's own runtime files** (the pi and DSH adapters, the terminal
  UI) are built into the binary and installed into `~/.yobuild/runtime/`
  on first need. This needs Node 22.19+ and npm 11.19+.
- **Platforms:** macOS and Linux. Windows is not supported yet:
  `yobuild run` and `check` say so.
- **The DSH base:** the first one (yoagent-rutis 0.8.2's DSH adapter).
