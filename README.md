# yobuild

**Build an AI agent of your own by choosing its parts, or have Claude Code
build it for you.** An agent does a task for you with tools: it searches,
reads, writes, and asks you what is yours to decide. yobuild makes one
from parts other people already publish: pi packages, DeepSeek Harness
(DSH) plugins and MCP servers, unchanged. It adds a few
small built-ins of its own, on top of the
[yoagent](https://github.com/yologdev/yoagent) loop. No code to write:
an agent is a short settings file and a prompt.

> Status: **0.3** (macOS and Linux; on crates.io, and binaries on the
> releases page); **0.4** is on the main branch as `0.4.0-dev.1`, a
> development version not released yet. Built: the manifest, `yobuild run` and `yobuild check`,
> installing pinned plugins, plugins of your own as one file (`plugin =
> …`) and other agents' hook scripts (`hooks = …`), the built-ins, the frontends (web page,
> phone, terminal), the host layer (grants, the kept environment), a
> gallery of agents built through the skill, `yobuild new` / `yobuild
> skill install`, agents that find and load a tool they lack (MCP
> servers, pi and DSH packages, remote servers), a sign-in for remote
> servers, sessions that survive a restart (`--resume`), a run log
> (`yobuild log`) and runs on a schedule (`--once --report`), and an
> opt-in sandbox (`[sandbox]`), and what yo reads — `yobuild serve` (an
> agent's runs offered to programs on this machine), `check --static` and
> the `[app]` table. Next: 1.0 (the
> [roadmap](docs/roadmap.md)'s M6).

## What you can build

Each of these is built in (`yobuild new my-agent --from <name>`), and
each was run live for a real task (costs with DeepSeek's `deepseek-flash`):

- **`web-research`**: ask a question; it searches, reads the pages and
  answers with its sources ($0.0027 a run).
- **`notes-keeper`**: answers from your folder of notes, and asks before
  it changes one ($0.0016).
- **`code-reviewer`**: lints and reads a project and says what to fix
  first, changing nothing ($0.0040).
- **`spreadsheet-clerk`**: turns a month's CSV into an `.xlsx` with
  totals ($0.0109).
- **`code-health`**: the type errors a real TypeScript server finds, and
  an outline of the project ($0.0034).
- **`self-extending-reviewer`**: finds the linter it lacks, asks you,
  loads it for the session and lints ($0.0047).
- **`project-notebook`**: answers about a project and remembers your
  decisions across sessions, in a memory it finds and loads ($0.0045).
- **`docs-helper`**: answers from a library's docs at your project's
  version, connecting to them when you allow it ($0.0043).
- **`release-notes`**: drafts release notes from the commits since your
  last version tag, with a small tool of its own ($0.0011).
- **`handoff`**: hand it any task and walk away; it asks only what is
  yours to decide, without waiting, and ends with a report.

More of them, how you get one, and how yobuild compares with other ways
of building an agent: [What you can build](docs/use-cases.md).

## Why yobuild

First, it is not a sandbox: plugins run with your rights (see
[when yobuild is not the right tool](docs/use-cases.md#when-yobuild-is-not-the-right-tool)).
Within that:

- **Parts that exist, used as they are**: pi packages, DSH plugins and
  MCP servers from npm, pinned in a lock. Not every one loads, and
  `check` says which.
- **Checked before you trust it**: `yobuild check` loads every part
  without a model, a key or any model cost, and says what would fail and
  how to fix it.
- **It asks before it harms**: with the default approval gate, deleting
  or replacing your files, or running a command it doesn't know, asks you
  first, and with nobody there it is refused. Reading, building, testing
  and editing files in the project run freely.
- **It doesn't wait on you**: with `ask_owner`, its questions don't stop
  the work. Answer later in the page, or on your phone on the same
  Wi-Fi.
- **It reports, and yobuild adds the facts**: a report with the sections
  you choose, and, with `facts`, numbers the model cannot make up (tokens,
  tool calls, time; files changed and commits in a git repository).
- **Capped and local**: spending limits you set, per run and per
  session. Plugins start without your environment's keys unless you pass
  one on. It runs on your computer with the model provider you choose,
  with no account and no hosted service; your task and what the agent
  reads go to that provider.

## Start

yobuild runs on macOS and Linux (not Windows yet). Download it for your
machine from the
[releases page](https://github.com/yologdev/yobuild/releases) (unpack
the `.tar.gz` and put `yobuild` on your PATH), or build it with Rust
1.88+ (below). Agents with pi, DSH or hooks plugins, or a plugin of
your own that Node starts, need Node 22.19+ and npm 11.19+:
yobuild installs its own runtime files into `~/.yobuild` the first time a
plugin needs them. What each release brings:
[CHANGELOG.md](CHANGELOG.md).

```sh
cargo binstall yobuild                                    # the release binary (or download it, above; or `cargo install yobuild`: a 10–15 minute build)
yobuild new --list                                        # the agents built in: the gallery and the examples
yobuild new research --from web-research                  # a copy, ready to run
cd research                                               # an agent works in the folder it starts in
yobuild check agent.toml                                  # vet every plugin, no model or key needed
yobuild run agent.toml --scripted scripts/demo.json --once "$(cat scripts/demo.task)"   # scripted: no key (its searches still search)
DEEPSEEK_API_KEY=… yobuild run agent.toml                 # live: open the URL it prints
yobuild log agent.toml                                    # its past runs: outcome, cost, report, questions waiting
```

Each gallery agent's copy has a README saying what it needs and does (the
examples: `handoff`, `coding`, `minimal`, explained in
[`examples/`](examples/README.md)). `yobuild new` prints the commands with
the copy's full paths. An agent that works on a project (a code reviewer)
runs from the project's folder: `yobuild run path/to/agent.toml`.

`yobuild new <folder>` alone writes a starter whose every other key is
shown commented. To have a coding agent build one for you instead:
`yobuild skill install`, then ask Claude Code for an agent (below).

## The idea in one example

The handoff agent ([`examples/handoff.toml`](examples/handoff.toml)) is a delegate you hand a task to
and walk away from. It plans, researches, asks you only what is yours to
decide — without waiting for the answer — and ends every run with a report
and facts the model cannot make up. Of what it does:

- the **plan** is a pi extension (`@juicesharp/rpiv-todo`), unchanged from npm;
- the **web search** is a DeepSeek Harness plugin (`dsh-free-search`), unchanged;
- the **loop** is yoagent;
- what makes it *a handoff agent* is three small built-ins — ask the owner
  without blocking, check the report, add the facts — and a frontend
  (browser, phone).

The agent is mostly a *selection*. As a Rust example it was about 600 lines,
mostly wiring (a third its scripted demo). yobuild turns the wiring into a
manifest — this is the whole agent, beside its prompt file:

```toml
[agent]
name   = "handoff"
model  = "deepseek/deepseek-flash"
prompt = "./prompts/handoff.md"

[limits]
max_turns          = 80
max_tokens         = 4_000_000
max_minutes        = 30
session_budget_usd = 2.0

[[plugin]]
pi    = "@juicesharp/rpiv-todo@2.12.0"
allow = ["todo"]                       # runs without asking the owner

[[plugin]]
rutis = "yobuild:todo-plan"            # yobuild's own UI plugin: draws the plan in the page

[[plugin]]
dsh    = "dsh-free-search@0.8.1"
config = { provider = "bing", disabledEngines = [], bingMarket = "en-US" }
allow  = ["multi_search", "research", "advanced_search", "domain_search",
          "platform_search", "video_search", "cache_search"]

[builtins]
ask_owner = true          # questions that do not block the run
report    = "handoff"     # Done / Waiting on you / Decisions / Next, then facts
facts     = true
gate      = "allow-list"  # ask before anything not known to be harmless
scratch   = true

[frontend]
web = true
```

```sh
yobuild new ~/agents/handoff --from handoff   # agent.toml, agent.lock, its prompt and demo
cd my-project
DEEPSEEK_API_KEY=… yobuild run ~/agents/handoff/agent.toml "the task"
```

`yobuild run` installs its own runtime files (the pi and DSH adapters, the
terminal UI) into `~/.yobuild/runtime/` the first time a manifest needs
them. It installs a manifest's pinned pi packages, DSH packages and stdio
MCP servers itself (never running a package script), into
`~/.yobuild/plugins/` (`YOBUILD_HOME`), as the lock beside the manifest
says (`agent.toml` → `agent.lock`, written on the first run; check it
in; `--locked` refuses a lock that is not current). A plugin of your
own is one file, with nothing to install. `yobuild check agent.toml`
vets every plugin and MCP server without a model or a key — each alone,
started as `run` starts it, then the agent together — and says
what each adds, how the gate treats each tool, and what `run` would
refuse (exit 1). The other agents built in: `yobuild new --list`.

## The skill: a coding agent builds the agent

[`skill/yobuild/`](skill/yobuild/SKILL.md) teaches a coding agent (Claude
Code first) to build an agent with yobuild: ask what it is for, pick the
parts, write the manifest, `yobuild check`, run it scripted, then live —
and what to do when a run fails. `yobuild skill install` writes it where
Claude Code reads it:

```sh
yobuild skill install                    # ~/.claude/skills/yobuild, for every project
yobuild skill install --project          # ./.claude/skills/yobuild, for this one
yobuild skill install --dir <folder>     # the skill's own folder, anywhere: plain Markdown, for another coding agent
```

Then ask Claude Code for an agent ("make me an agent that …"). The gallery's
agents ([`gallery/`](gallery/)) were each built this way.

Running it again after an upgrade updates the copy, if nobody edited it.
It never overwrites a file someone changed: it names them, and `--force`
writes the skill's files over them (files of your own beside them stay).
It never writes into a folder holding no yobuild skill, `--force` or not,
so a mistyped `--dir` (a project, a home) is refused.

## Upgrading

```sh
cargo install yobuild                                             # the new yobuild (or download the new release)
yobuild skill install                                             # the skill, updated if nobody edited it
```

- yobuild installs its own runtime files again by itself, in a new folder
  under `~/.yobuild/runtime/` (an older yobuild keeps its own).
- Copied agents (`yobuild new --from`) are yours and stay as they are.
- A lock with pi or DSH plugins records the part of yobuild it was made
  against (the pi builder, the DSH base): when a new yobuild's changed,
  `--locked` refuses it, and a run without `--locked` locks it again
  (commit the new lock).
- From 0.3 to 0.4: a rutis plugin of your own (`rutis = "./file"`) no
  longer loads, and yobuild says so when it reads the manifest. Write it
  as a plugin program (`plugin = "./file"`, the guide's
  [Plugins and servers](docs/guide.md#plugins-and-servers)). A copy of
  the `release-notes` agent made before 0.4 has such a plugin: make the
  copy again. With `[sandbox]`, a `YOBUILD_HOME` in a folder plugins may
  write is refused.
- `~/.yobuild` can be deleted whenever no yobuild is running: what it
  installed is installed again when needed. The saved sessions
  (`sessions/`) and the run logs (`logs/`) are not: keep those folders
  to keep them.

## Documents

- [What you can build](docs/use-cases.md) — the agents, why yobuild,
  how it compares, and when it is not the right tool.
- [Guide](docs/guide.md) — making, checking, running and trusting an agent:
  the manual.
- [Changelog](CHANGELOG.md) — what each release brings.
- [Vision](docs/vision.md) — why, for whom, what it is not.
- [Design](docs/design.md) — architecture, the manifest, the built-ins, what
  moves from yoagent, the safety model.
- [Roadmap](docs/roadmap.md) — milestones, and the open questions for review.
- [Devices](docs/devices.md) — what an agent may learn about the machine's
  hardware, how it is listed and reported, and how using a device is approved.

## Relationship to yoagent

yoagent stays a loop library: the loop, providers, tools, the `Extension`
contract, and `yoagent-plugins`, which runs a plugin as a process of its
own. yobuild is an *application* of it: every plugin of a manifest is
such a process, pi and DSH packages through adapters yobuild carries
(`adapters/`, `builder/`). The frontend that was yoagent-frontend
(sessions, browser/phone/terminal UIs, the plugin host) lives here as
`yobuild::frontend`.

## License

MIT (proposed, matching yoagent).
