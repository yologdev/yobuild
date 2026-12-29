---
name: yobuild
description: Build an agent for someone with yobuild — from plugins other ecosystems already publish (pi extensions, DeepSeek Harness plugins, MCP servers) and yobuild's own built-ins — as one TOML manifest that is vetted, run scripted, then live. Use when asked to build, make or set up an agent ("an agent that …", "make me an assistant for …"), or to run pi or DSH plugins or MCP servers as an agent.
---

# Build an agent with yobuild

yobuild runs an agent from a manifest (`agent.toml`): a model, a prompt,
plugins from other ecosystems, a few built-ins of its own (questions to
the owner, a required report, facts, an approval gate), and a frontend
(a web page, a phone, the terminal). You write the manifest; yobuild
installs the pinned plugins, vets them, and runs the agent.

## A working `yobuild`

`yobuild` on PATH: downloaded from
https://github.com/yologdev/yobuild/releases (macOS and Linux; unpack the
`.tar.gz` and put `yobuild` on PATH), or built with `cargo install
yobuild` (`yobuild --version` says it is there). It needs
Node 22.19+ and npm 11.19+ for plugins (`yobuild` says so if they are
missing or older), and installs its own runtime files into its cache
(`~/.yobuild`) the first time a plugin needs them.

Two commands help before writing anything:
- `yobuild new --list` names the agents built into yobuild: its gallery
  (each built this way, and checked) and its examples.
- `yobuild new <folder> --from <agent>` copies one, ready to `check` and
  run: start from the one nearest the request and change it. A gallery
  agent's copy brings its `README.md`, which describes that agent:
  rewrite it for the new one, or delete it.
  When the list names the very agent asked for, ask which is meant.
  To have it: the copy is the answer, say so and stop there. To have
  it built (anew, or again after yobuild or a part changed): start
  from the starter and do not read the built-in one, since a copy
  shows nothing about what the skill gets built.
  `yobuild new <folder>` alone writes a starter whose every other key is
  shown commented.

## Where things go

One folder per agent, anywhere; the agent works in the folder `yobuild
run` is started in (usually this one, or the project it works on). An agent that reads or outlines the whole
project should live beside it, not inside: in the project, its own
manifest, prompt and reply files are among what it reads.

```text
my-agent/
  agent.toml          the manifest
  agent.lock          written by the first `yobuild check` or `run` (when it pins packages); commit it
  prompts/agent.md    the prompt
  scripts/demo.json   the scripted replies
  scripts/demo.task   the task each reply file was written for
  plugins/            only with a tool of your own: its file (parts.md, "A plugin of its own")
  README.md           what it does and needs, any step the person takes first among it
```

## The method

1. **Ask** what the agent is for: its task; who answers its questions and
   where (the web page, a phone, the terminal); what it must never do; how
   much it may spend; where it works (a folder, a git repository). Ask
   only what you cannot reasonably assume.
2. **Pick parts by capability**, fewest first (when no part does what the
   person asked — a type check without writes, say — tell them before
   building, and what the agent will do instead): the built-ins (`ask_owner`
   for questions without waiting, `report` for a required ending, `facts`
   for what changed, the gate, a scratch folder, `tools = "read-only"`);
   then a plugin from [reference/parts.md](reference/parts.md) at the
   version it lists (**CI** rows first: yobuild's own CI runs them); then
   an MCP server. A part not listed: pin `npm view <package> version`.
   When the person cannot say which tool a task will need, `[extend]`
   lets the agent find an MCP server — or a pi or DSH package, or a
   remote MCP server it connects to over https — and load it for the
   session, the person asked twice (parts.md, "Servers the agent finds
   itself").
3. **Write** `agent.toml` and a first prompt — from `yobuild new <folder>
   --from <agent>` when a built-in agent is near the request, else from
   `yobuild new <folder>`'s starter (`check` reads it) — then
   revise the prompt once `check` has listed the tools: keys, patterns and
   how to write the prompt in [reference/manifest.md](reference/manifest.md). `allow`
   only tools that read or plan (never `bash` or the writers: the gate
   judges those call by call); never a secret in a file (`${NAME}` from
   the environment); set a budget.
4. **Check**: `yobuild check agent.toml --json` (read the JSON from
   stdout, piped; do not save it into the agent's folder) — it installs and loads
   every plugin and server (it runs their code, and needs the network the
   first time), without a model.
   - Nothing on stdout: an error stopped it before anything started.
     Read stderr: `yobuild: …` names the file, the entry or the setting,
     and `  what to do: …` follows when yobuild knows the fix. (Plugins'
     own warnings — Node's `ExperimentalWarning`, say — reach stderr
     too; they are not errors: when stdout has the JSON, ignore them.)
   - Else read `ok`. Problems are at `entries[].problems` and
     `agent.problems`, each `{ "message", "fix" }` (`fix` when yobuild
     knows one): do the fix. Read each note (`entries[].notes`,
     `agent.notes`) and decide. Repeat until `ok` is true.
   - `agent.tools` lists every tool a run gets, with its `kind` (`free`,
     `judged`, `allowed`, `asks`, `runs`), its `description` and its
     `parameters` (the arguments' JSON Schema): use these names and
     arguments in the prompt and the scripted replies.
   - `installScripts` (per entry, and `agent.installScripts` for the DSH
     base): packages with install scripts, which yobuild did **not** run
     (it installs with scripts off). Nothing to do when `check` is `ok`:
     the plugins loaded without them (loaded: whether their tools work,
     the scripted run shows). Mention them to the person only if
     a plugin later fails for want of a native part.
   - `check` does not look at the model's key. A budget for a model with
     no price is refused already (the manifest is), so a clean `check`
     means the budget is accepted (a scripted run says `budget_usd not
     kept: a scripted model has no price` — the script has no price, not
     the model).
5. **Run scripted** — [reference/scripted.md](reference/scripted.md): a
   reply file that calls the tools the task needs, then
   `yobuild run agent.toml --scripted scripts/demo.json --once "<task>"`.
   Only the model is scripted: plugins and servers run for real (a search
   really searches). Expect each call `✓`; `✗ Tool call denied: …` where
   the gate would ask (under `--once` nobody answers); a `✗` with the
   tool's own error only for a third party's day (scripted.md), or where
   `parts.md` says a part warms up (pi-lens's first `project_report`,
   say); and a last line `Completed`.
   `--once` shows that a tool ran, not what it returned: give the calls
   that matter an `expect` (scripted.md); to see whole results, run the
   same reply file without `--once` and open the page (each call is a card
   there). A tool whose arguments are ids from an
   earlier result cannot be scripted past that point (scripted.md): stop
   the reply file there.
   With `[extend]`, `load_plugin` is refused under `--once` (nobody is
   there to allow it): the `--once` run shows the search; the person tries
   the load on the page (scripted.md, "A reply file that loads a server or
   package"), and the commands you write down for the person (the
   manifest's header, the README) run those reply files without `--once`.
   - A DSH plugin with `grants` is checked with them (`check` starts it
     as `run` does): that proves it loads and offers its tools, not that
     its granted tools work — the scripted run does.
   - Allow only tools that read, plan, or make something new that changes
     none of the person's files; a tool that runs code (`univer_execute`)
     or can overwrite (`univer_export`) keeps asking, and the prompt asks
     with `ask_owner` before writing over an existing file.
6. **Run live**, after asking the person (it costs money): the provider's
   key in the environment, then `yobuild run agent.toml "<task>"` (or
   without a task: the person types it in the page). Each run's cost is
   said when it ends — `  Cost: $…` on stderr with `--once`, after each
   run on the page: tell the person, and set `budget_usd` a few times
   above what a typical run cost. Tell the person:
   - **the web page**: open the URL yobuild prints (the task starts when
     it is open); the agent's questions — `ask_owner`'s, and the gate's
     Allow/Block — appear docked above the message box, the page usable
     meanwhile;
   - **a phone**: with `phone = true`, yobuild prints a link on the local
     network: open it on a phone on the same Wi-Fi;
   - **the terminal UI**: questions are answered in its editor;
   - **after a restart**: `yobuild run agent.toml --resume`, from the same
     folder, continues the saved conversation (open questions asked
     again, the session budget's spend kept); without it a new one starts
     (`[session] save = false`: nothing is saved).
   - **past runs**: every run is logged as it ends (task, outcome, cost,
     tools, facts, the questions left waiting, the report):
     `yobuild log agent.toml` (`-n N`, `--json`), and the page's side
     panel;
   - **a run on a schedule** (cron, launchd): `yobuild run agent.toml
     --locked --once --report report.md "<task>"` — the last answer
     written to `report.md` (always: "No answer: …" when there was
     none), the exit code 0 only when the run completed, its
     `ask_owner` questions left open and shown by `yobuild log` as
     `waiting on you`. Nobody allows a gate question there: `allow` what
     it needs. The guide's "Running an agent on a schedule" has a
     crontab line and a launchd agent.

   Keep `agent.toml`, `agent.lock`, the prompt and the reply files
   together (commit them, in a repository).
   Once the lock is committed, `--locked` (on `check` and `run`, as in CI)
   refuses a lock that no longer matches the manifest instead of
   resolving it again.
7. **When a run fails**: read how it ended — under `--once` the last
   line; else `yobuild: the last run ended …` on stderr — and the fix
   yobuild gives: `What to do: …` (a notice; under `--once` printed as
   `  Info: What to do: …`), `  what to do: …` under the last-run line,
   or `fix` in `check`. They are the same fixes. When it gives none, find
   the message in [reference/failures.md](reference/failures.md). Change
   the manifest or the prompt, and run again, scripted first.

## The rules

- `gate = "off"` only where something else judges calls: the agent runs
  in a sandbox, or a plugin with `policy = true` is the approval policy.
  It lets every call run as the agent asks.
- Never write a secret into a file: `${NAME}`, set in the environment.
- Offer `[sandbox]` when the person does not fully trust a plugin or
  server: they then write only to the agent's folder and temp, and cannot
  read the usual secrets (reference/manifest.md). It does not stop them
  reading the rest and sending it, nor confine the agent's own tools, and
  what they write in the agent's folder runs unconfined when a build uses
  it: tell the person.
- Never install plugin packages by hand, and never edit a lock: yobuild
  installs pinned plugins into its cache from the lock it writes.
- Never skip `check`, and never run live before a scripted run passed.
- Ask the person before a live run.

## References

- [reference/manifest.md](reference/manifest.md) — every manifest key, patterns, writing the prompt.
- [reference/parts.md](reference/parts.md) — what each built-in, plugin and server gives.
- [reference/scripted.md](reference/scripted.md) — the scripted reply file and its traps.
- [reference/failures.md](reference/failures.md) — every failure, what it means, what to do.
