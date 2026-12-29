# Parts: what each gives an agent

Pick the fewest parts that do the job: the built-ins first, then a
plugin, then an MCP server. Whatever you pick, `yobuild check` decides —
a plugin listed here can still need a setting this list does not know.

## The built-ins (`[builtins]`)

| Need | Part | What it does |
|---|---|---|
| ask the owner without stopping | `ask_owner = true` | the tool `ask_owner` (`question`, optional `why` and `options`): it returns at once with a number; the answer arrives later as a message `[Owner's answer to #N] …` — steering a run going on, or starting the next |
| a required ending | `report = "handoff"` or `["Done", "Next"]` | the run is not done until the last answer names every section (else it is sent back, 3 times, then fails) |
| what changed | `facts = true` | after each run: the git diff since the start, new commits and files, tokens, tool calls, open questions |
| approval before risky calls | `gate = "allow-list"` (the default) | reading is free; `bash` commands and writes are judged; every other tool asks the owner unless an entry's `allow` names it |
| a place to work freely | `scratch = true` | a fresh temp folder (`{scratch}` in the prompt) the gate leaves alone |
| reading only | `tools = "read-only"` | yoagent's read, list and search, confined to the agent's folder |
| a spending cap | `[limits] budget_usd`, `session_budget_usd` | stops a run (or the session) at that many dollars |
| tools found while it runs | `[extend]` | `find_plugin` and `load_plugin`: the agent searches for an MCP server (or a pi or DSH package, or a remote server) it lacks and loads it for the session, the owner asked twice (below) |

## Plugins that load

**CI** rows are the pins yobuild's own examples run, checked by its CI on
every change: use these versions. The rest are from yoagent's
compatibility matrix (`docs/evals/plugin-compatibility.md`, run
2026-10-16: each package loaded unchanged, its tools listed, none
called), at the version it tested — re-checked through `yobuild check`
on 2026-10-22, where each loads with the tools listed (the matrix's
`dsh-free-search` 0.9.1 is refused: use the **CI** row's 0.8.1, the DSH
base's pin). As of that date, so `yobuild check` decides. Tool names and
arguments: `yobuild check --json` lists them (`agent.tools[].parameters`).

### pi (`[[plugin]] pi = "…"`)

| Capability | Package | What yoagent gets |
|---|---|---|
| a plan / to-do list | `@juicesharp/rpiv-todo@2.12.0` **CI** | the tool `todo` |
| web search and pages | `pi-web-access@0.41.0` | 4 tools (untested by yobuild's CI: `check` first). Its paid engines read their own keys (`TAVILY_API_KEY`, `BRAVE_API_KEY`, `EXA_API_KEY`, …): plugins start without the person's variables, so each needs `grants = { env = ["TAVILY_API_KEY"] }` (`check` notes what its code reads but does not get; every pi plugin of the agent takes the same `env` grant) |
| delegate to sub-agents | `pi-subagents@0.78.0` | 4 tools, 2 skills |
| a wiki of notes | `openwiki@0.7.2` | 6 tools |
| a plan-review policy | `@plannotator/pi-extension@0.28.22` | tool-call hooks (no tools) |
| ask the user (pi's way) | `@juicesharp/rpiv-ask-user-question@2.13.8` | 1 tool — prefer `ask_owner` |
| an MCP bridge | `pi-mcp-adapter@5.3.1` | 1 tool — prefer `[[mcp]]` |
| code health: type errors, lint, an outline of the project | `pi-lens@4.4.3` **CI** | **needs `grants = { trust = true }`** — without it pi-lens starts no language server, and its diagnostics say "unavailable" (never a finding). 8 tools: `lens_diagnostics` (`{source: "lsp", scope: "paths", paths: [...]}` probes files; the session cache alone is not proof of clean), `project_report`, `symbol_search`, `module_report`, `read_symbol`, `read_enclosing`, `effective_config`, `pi_lens_activate_tools` — all read; leave `pi_lens_activate_tools` asking: it changes which tools the run is offered. Grant `model = "info"` too: it reads `ctx.model`. In the gallery (`code-health`): a TypeScript type error found (`typescript:2345`), checked by a reply file's `expect`. It writes nothing in the project: its state goes to `~/.pi-lens` (about 157 MB after a first run, its servers included; the pi runtime about 800 MB of memory), but it runs `git status` and the like there, which may refresh `.git/index` — tell the person. What `trust` lets it do — tell the person: it downloads and runs language servers and scanners (from GitHub and npm) into `~/.pi-lens`, and runs them on the project, the project's own code among what they load. Its first `lens_diagnostics` in a fresh `~/.pi-lens` downloads about 87 MB — `typescript` and `typescript-language-server` from npm at unpinned `^` ranges, `opengrep` and `typos-lsp` from GitHub — and takes about 25 s; later ones about 17 s, the server starting. **In every project folder new to it, its first `lens_diagnostics` may find nothing** — a second call on the same paths finds: in a reply file, call it twice everywhere you call it, the `expect` on the second; in the prompt, tell the agent the same. Each probe waits 15 s a file for the server by default (`waitMs`), and a server still starting — its first download, a slow machine (CI) — outlasts that: give `waitMs: 60000` on every probe, in reply files and in the prompt. **With a TypeScript on `PATH`** (`npm i -g typescript`, some CI images), pi-lens 4.4.3 takes it instead of installing its own and its TypeScript server is unavailable: every probe comes back unconfirmed (its log, `~/.pi-lens/sessionstart.log`, says "ensure typescript: already available at tsc" then "lsp spawn typescript: unavailable"); it has no setting for it — tell the person, and run it where no global `tsc` is on `PATH`. Read its `Outcomes:` line: `clean=N` or `findings=N` is an answer; `inconclusive`, `unavailable` or "Checks not confirmed" is not — never "clean", say it under what was not checked. `symbol_search` on a fresh project may answer "Word index is building … retry this query shortly", and `project_report` "No review graph cached for this workspace yet — a build was kicked off in the background; retry this call shortly" (its graph starts building at that first call, in every new folder): in a reply file, call both early (their `✗` is expected) and `project_report` again near the end, with the `expect`. `read_enclosing` finds nothing for a top-level statement ("No enclosing symbol/callback found": read the line with `read_file` instead), and `module_report`'s `summary` lists functions and classes, not exported constants (add a `search` for `export` to an outline). Two identical calls in a row are fine; a third trips yoagent's loop check. Its `PI_LENS_DISABLE_LSP_INSTALL` / `PI_LENS_DISABLE_TOOL_INSTALL` reach it only granted (below). Where toolchains live (`GOPATH`, `CARGO_HOME`, `JAVA_HOME`, `VIRTUAL_ENV`, …) is kept for it; its own settings (`PI_LENS_*`, `PILENS_*`) need `grants = { env = ["PI_LENS_*", "PILENS_*"] }` (on every pi plugin of the agent alike). Its 4 skills are not loaded |

For linting with no language servers to install, ESLint's MCP server
(below).

Refused by yobuild's pi adapter (they hook what yoagent cannot enforce, or
need pi's app): `billion-context`, `pi-goal-x`, `@companion-ai/feynman`,
`pi-background-tasks`, `@narumitw/pi-usage`. Load but give nothing as
installed: `pi-mcp-extension`, `@langfuse/pi-observability-plugin`
(its `LANGFUSE_PUBLIC_KEY` / `LANGFUSE_SECRET_KEY` / `LANGFUSE_HOST` need
an `env` grant, the same on every pi plugin), `@langchain/langsmith-pi-extension`.

### DSH (`[[plugin]] dsh = "…"`)

| Capability | Package | What yoagent gets |
|---|---|---|
| web search | `dsh-free-search@0.8.1` **CI** | with the tested config, `config = { provider = "bing", disabledEngines = [], bingMarket = "en-US" }` (keep it): `multi_search`, `research`, `advanced_search`, `domain_search`, `platform_search`, `video_search`, `cache_search` — allow these seven — and `free_search_test` (leave it asking). `research` searches and reads the top pages; `multi_search` compares many; `advanced_search` filters by time; `domain_search` looks up public sources (package registries, end-of-life dates, arXiv, …), not one site — `platform_search` is one site (Wikipedia, GitHub, …). It keeps a cache of the pages it read, outside the agent's folder: `~/.cache/dsh-free-search/research.db` (`RESEARCH_CACHE_DIR` moves it, granted: `grants = { env = ["RESEARCH_CACHE_DIR"] }`, the same on every DSH plugin of the agent), which `cache_search` reads back across runs — tell the person. The cache uses `node:sqlite`, so Node prints an `ExperimentalWarning` about SQLite on stderr: harmless, not a failure. It adds prompt guidance (text in the system prompt on using its tools: no need to repeat it). The searches return extracted page text; `check --json` describes each. No `[dsh] host_services` needed. 0.8.1 is the DSH base's own pin: another version is refused |
| ask the user (DSH's way) | `@deepseek-ai/dsh-tool-ask-user@0.2.0-rc.2` with `@deepseek-ai/dsh-user-questions@0.2.0-rc.2` **CI** | the tool `ask_user_question` — prefer `ask_owner` |
| spreadsheets, documents, slides | `dsh-univer-office@0.3.7` **CI** | **needs `grants = { workspace = true }`** (its tools read the calling agent: without it every call fails `SESSION_SCOPE_UNAVAILABLE`). 14 tools on a `.univer` file in the agent's folder, edited in drafts ("worktrees"): `univer_new` (a new `.univer`, never overwriting), `univer_import` (a CSV, xlsx, docx, pptx as a new unit in a draft), `univer_unit`, `univer_status`, `univer_inspect`, `univer_api`, `univer_lint` — these change no existing file of the person's: allow them. Leave asking: **`univer_execute`** (runs JavaScript with Node's whole power — it can read or write any file and reach the network: never allow it), **`univer_export`** (writes the user-facing file, `.xlsx` and the like, and **overwrites one that exists** without a word: keep it asking, and have the prompt ask with `ask_owner` before exporting over an existing file), `univer_worktree` (its `merge` and `discard` change the `.univer`'s main version — and `allow` is per tool, so its `create`, step 2 of every flow, asks too), `univer_print_pdf`, `univer_compile_svg`, `univer_screenshot`, `univer_resources` (they write files). Its workflow lives in 8 DSH skills, which yobuild does not load (`check --json` shows `guidanceChars: 0`): write it into the prompt — new (or reuse) the `.univer`, `univer_worktree` create, `univer_import`, `univer_status` / `univer_inspect`, `univer_execute`, `univer_export`. Its tools take ids from earlier results (`wt-…`, `u-…`): a reply file can call them only up to the first one that needs such an id (`scripted.md`). So a run puts about three Allow/Block questions to the person — the draft (`univer_worktree`), each `univer_execute`, the export — and the totals or any computed sheet exist only through `univer_execute`: tell the person, before the live run, that approving it runs the code shown, with their machine's full power. The `.univer` working file stays next to the person's files (name it after the input, and say so in the report). It starts a local helper process (127.0.0.1) on the first call that needs it, writes a state file in the DSH home, and its runtime takes up to about 1 GB of memory |

Not usable in yobuild, checked by hand on 2026-10-19 — do not offer it:
`@dfy-plugins/dsh-visualize@0.1.5` (charts) does not install: its peers
conflict with yobuild's DSH base (npm `ERESOLVE`). A clean `check` shows that a plugin loads, not that its
tools work: the scripted run calls them.

Most popular DSH plugins need DSH's own app (its web server, model layer,
agents): `yobuild check` refuses them with "DSH plugins wait for services
nobody provides". Some need only DSH's own host services (files,
attachments, credentials, storage, sessions, skills): set
`[dsh] host_services = true`, as `check`'s fix says.

yobuild's own plugins are named, not given a path:
- `rutis = "yobuild:todo-plan"` (the key these two are named by) draws a pi to-do plan (`rpiv-todo`'s
  `todo`) on the web page;
- `rutis = "yobuild:search-links"` turns search results into links on the
  page;
- `pi = "yobuild:confirm-dangerous"` (with `policy = true`) is a deny-list
  that asks before `rm -rf` and the like.

The first two are UI plugins: they offer no tools.

### A plugin of its own (`[[plugin]] plugin = "…"`)

One file, no package, nothing to install. It runs as a process of its
own; yobuild starts it with the agent and talks to it on its standard
input and output — so **never print to standard output** in it (log with
the SDK's `log`, or to standard error).

```js
// plugins/guard.mjs — [[plugin]] plugin = "./plugins/guard.mjs"
import { definePlugin } from "yoagent-plugin";

definePlugin({
  name: "guard",
  tools: [
    {
      name: "word_count",
      description: "Counts the words of a text",
      parameters: { type: "object", properties: { text: { type: "string" } }, required: ["text"] },
      execute: ({ text }) => String(text.trim().split(/\s+/).length),
    },
  ],
  hooks: {
    // Every call the agent makes, before it runs. A decision must be said.
    beforeTool({ call }) {
      return call.name === "bash" && /\brm\b/.test(call.arguments.command ?? "")
        ? { decision: "deny", reason: "this agent removes nothing" }
        : { decision: "allow" };
    },
  },
});
```

- **Tools** are offered under their own names; list those that may run
  unasked in the entry's `allow`. A tool returns a text, or `{ content:
  [{ type: "text", text }], is_error }`.
- **Tool names**: 1 to 64 letters, digits, `_`, `-`, and no `__` (an MCP
  server's tools are named so); else the plugin is refused as it starts.
- **Hooks**: `input`, `beforeModel`, `beforeTool` and `stop` answer a
  decision (`{ decision: "allow" }`, `"deny"`, `"modify"`, … — the SDK's
  types list them) and answering nothing is refused; `afterTool` may
  answer nothing; `event` only hears. When a hook fails or does not
  answer in time (30 s), what it guards does not go on: `beforeTool`
  denies the call, `input` rejects the prompt, `beforeModel` fails the
  run (a failing `stop` lets the run end). A plugin whose process ended
  is not started again: its hooks keep refusing until the agent is
  restarted, so keep `input` and `beforeModel` hooks for plugins that
  must not be skipped. Mark the plugin `policy = true` when its
  `beforeTool` is the agent's approval policy (usually with `gate =
  "off"`): it then has the owner's time (5 minutes) to answer, which a
  hook calling `approval.ask` needs — another plugin's hook has 30 s,
  so ask the owner from a tool, or be the policy.
- **A tool's time**: a call to a plugin's tool has 300 s; past that the
  call fails and the run goes on. Give each program the tool runs a
  limit of its own, well under it (`execFile`'s `timeout`), count them
  together when it runs several, and say which one ran out: yobuild's
  limit says only that the tool did not answer.
- **What it asks of yobuild**: `(await ctx.host.call("workspace.cwd")).value`
  inside a hook or a tool — the host functions `manifest.md` lists under
  `grants`. `ctx.host.functions` names those it was granted.
- **A tool's call**: `execute(args, ctx)` gets the arguments as they
  reach the plugin (the model's, perhaps rewritten by a hook) and
  `ctx.signal`, which aborts when the run is stopped: pass it on
  (`execFile` and `fetch` take a `signal`); a tool that ignores it runs
  to the end, side effects included. A throw is a failed call.
- **Python**: `plugin = "./plugins/calc.py"`, `from yoagent_plugin import
  Plugin`, `@plugin.tool(name, description, schema)`, `@plugin.hook("before_tool")`,
  `plugin.run()`.
- It gets the kept environment only (name what it needs in `grants = {
  env = [...] }`), runs in the agent's folder, and inside `[sandbox]`
  when the manifest has one. `check` starts it alone and with the agent
  and lists its tools and hooks.

**Writing a tool well.** For the one thing no listed part does (reading
git history in a read-only agent, an exact calculation, a private API).
Keep it small: one plugin, a few tools.

```js
// plugins/git-history.mjs
import { definePlugin } from "yoagent-plugin";
import { execFile } from "node:child_process";
import { promisify } from "node:util";

const run = promisify(execFile);
// Read-only by construction: no pager, no lock file, and the repository's
// (and the person's) config kept from running programs or changing output.
const GIT = ["--no-pager", "--no-optional-locks", "-c", "log.showSignature=false", "-c", "column.ui=never"];
const refused = (text) => ({ content: [{ type: "text", text }], is_error: true });

definePlugin({
  name: "git-history",
  tools: [{
    name: "git_log",
    description: "Commits since a tag, newest first",
    parameters: { type: "object", properties: { since: { type: "string" } }, additionalProperties: false },
    async execute(args, ctx) {
      const unknown = Object.keys(args ?? {}).filter((key) => key !== "since");
      if (unknown.length) return refused(`unknown argument: ${unknown.join(", ")}`);
      const since = (args ?? {}).since;
      if (since !== undefined && (typeof since !== "string" || !/^v\d+\.\d+\.\d+$/.test(since))) {
        return refused(`not a version tag (vX.Y.Z): ${JSON.stringify(since)}`);
      }
      const cwd = (await ctx.host.call("workspace.cwd")).value;   // the agent's folder; needs `workspace`
      const range = since ? [`refs/tags/${since}..HEAD`] : ["HEAD"];
      const { stdout } = await run("git", [...GIT, "log", "--format=%h %s", ...range, "--"],
        { cwd, signal: ctx.signal, maxBuffer: 1 << 20 });   // a stopped run aborts it; a throw is a failed call
      return stdout || "no commits";
    },
  }],
});
```

```toml
[[plugin]]
plugin = "./plugins/git-history.mjs"
grants = { workspace = true }      # workspace.cwd; see manifest.md's grants
allow  = ["git_log"]               # it only reads: let it run without asking
```

- **Its arguments come from the model.** Check each one's type and shape
  before you use it: nothing checks a call against `parameters` before
  `execute` (`additionalProperties: false` tells the model, it refuses
  nothing), so refuse a key you do not know yourself. Never pass one to a shell. Give a program fixed
  arguments, with a value never in an option's place: a `since` of
  `--output=/tmp/x` must be refused, not handed to `git`.
- **It is the person's code.** The gate does not judge what the plugin
  runs. Its `process.env` is the kept environment (`PATH` and `HOME`
  among it), plus what its `env` grant passes. Read-only, as in the
  example, is a property of the code you write.
- **A failure must not look like an answer.** Say what was cut or left
  out, never "none":
  - **Errors:** report the error's own line. For git, that is its
    `fatal:` or `error:` line, not its first, which is often a
    `warning:`.
  - **Warnings:** exit 0 is not "nothing went wrong". git warns on
    stderr and goes on: `for-each-ref` says `warning: ignoring broken
    ref refs/tags/v1.2.0` and leaves that tag out of its list. Keep
    stderr on success too, and when it is not empty put its lines in
    the result ("git warned: …"), or refuse. Refuse when the warning
    is about the very thing the call asked for (the tag named, HEAD);
    else answer, with the warning and what in the answer it may make
    wrong ("the last version may not be the highest"). A state you
    checked and found as it is ("no commit yet") is an answer, not an
    error: an error is for what could not be told. Not every broken ref
    warns: a tag naming an object that is missing is listed without a
    word (see "Refs outside HEAD").
  - **The cause you name:** say only what you checked. Name git only
    for an error from running git; a host call that failed or a
    mistake in your own code is "the tool failed: …", not "git could
    not be run". A failed `workspace.cwd` is a missing grant only when
    `ctx.host.functions` does not list it. Node reports a
    working folder that is not there as `spawn git ENOENT`, the words
    for no `git` on `PATH`: look whether the folder is there before
    you say which. `spawn git EACCES` is as double: a folder the
    plugin may not enter gets it too, and `stat` succeeds on such a
    folder: `fs.access(folder, R_OK | X_OK)` tells them apart.
  - **Exit codes:** read an exit code with the output it comes with.
    `git rev-parse --verify -q HEAD` exiting 1 with nothing on stderr
    means "no commit yet" or a branch whose ref is broken (an empty or
    garbled file under `refs/heads`): git is as silent for both. Say
    "no commit yet" only once `git symbolic-ref -q HEAD` names the
    branch and `git for-each-ref --format='%(refname)' <that ref>`
    does not print that very name, and nothing on stderr (a broken one
    gets `warning: ignoring broken ref`); else refuse: the branch is
    there and cannot be read. `for-each-ref` matches by prefix: asked
    for `refs/heads/main` it lists `refs/heads/main/x`, another branch,
    so compare the names whole. `symbolic-ref`
    failing is that refusal too (for a garbled ref git says `fatal: No
    such ref: HEAD`); to name the branch then, read the file `git
    rev-parse --git-path HEAD` names (`ref: refs/heads/main`). Ask for `HEAD`
    as written, not `HEAD^{commit}`: that one is as silent when HEAD
    names an object that is missing. A broken repository must not be
    told as an empty one.
    `promisify(execFile)`, as in the example, rejects on any exit but
    0, which is right there (a throw is a failed call): where an exit
    code is an answer, call `execFile` with a callback and take
    `error.code` (a number: the exit code), `stdout` and `stderr` from
    it. Anything else is one of three, and say which: it did not start
    (`error.code` a text such as `ENOENT`), it was killed
    (`error.signal`), or it wrote more than `maxBuffer`.
  - **Size:** cap what a call returns (say 50 KB, and so many files per
    item), and say when it was cut, in one line that stays true when
    two caps apply ("23 of 320 commits are listed"). In a list of
    names you cap ("…, and 8 more"), put first the ones you have
    something to say about: a note on a name is lost with the name.
  - **Cutting text:** cut on whole characters
    (`Array.from(text).slice(0, n).join("")`), never `text.slice(0,
    n)`: that can cut an emoji in two, and a result holding half of one
    is not valid JSON to yobuild — the line is dropped and the call
    waits until its time is up.
  - **Parsing:** check each record has the fields you expect. A commit
    message can hold any byte but NUL, so a separator you chose may
    appear in it. Count the records you could not read, and say so,
    with each one's id (a record you cannot read gives none: take the
    ids from `git rev-list` of the same range and compare), and say of them only what
    the result shows (not "the commits concerned say …" when no listed
    commit says it).
    A file's name can hold a newline, and with `-z --name-status` the
    names share one NUL stream with your own fields: read it by
    position, not by what a field looks like (a file may be named like
    a hash). Show a name or message holding control characters so that
    it cannot break a line of the result, and names so that one
    holding your separator (`a, D b` in a list joined by `, `) is not
    read as two: one name a line, an odd one as JSON text.
- **A tool that reads git**, in particular:
  - **Flags:** `--no-pager` and `--no-optional-locks` (git then writes
    no lock file, and no refreshed index). Use no subcommand that writes.
  - **Config:** the repository's config and the person's (`HOME` is
    kept) apply, and can run programs or change the output. Turn off
    what the command reads:
    - `-c log.showSignature=false` (gpg);
    - `-c column.ui=never` (several names on a line);
    - `-c core.fsmonitor=false`;
    - `--no-replace-objects` (a replace ref shows one commit's message
      and files under another's id), and `GIT_GRAFT_FILE=/dev/null`
      in git's environment: a `.git/info/grafts` file gives a commit
      other parents, so a range comes out shorter or longer with
      nothing said, and `--no-replace-objects` does not cover it. With
      it git prints a hint about grafts on every call: add
      `-c advice.graftFileDeprecated=false`;
    - `--no-ext-diff --no-textconv` on `log -p` and `diff`;
    - `GIT_NO_LAZY_FETCH=1` in the environment the plugin gives git
      (`execFile`'s `env`: `{ ...process.env, GIT_NO_LAZY_FETCH: '1' }`),
      since a partial clone would fetch;
    - no `GIT_*` variable of the plugin's own environment (an `env`
      grant may pass some): `GIT_DIR`, `GIT_WORK_TREE`,
      `GIT_INDEX_FILE`, `GIT_OBJECT_DIRECTORY` and `GIT_CONFIG_COUNT`
      with its keys change what is read, `GIT_TRACE` fills stderr.
      Leave every name beginning `GIT_` out of the `env` you give git,
      then add your own. The person's global config is then read
      whatever `GIT_CONFIG_GLOBAL` said: the `-c` list above has to
      cover it;
    - and whatever else the commands you run read: these are the usual
      ones, not all.
  - **Shallow clones:** a shallow clone has part of the history and
    tags. Check `git rev-parse --is-shallow-repository`, and say so,
    in every refusal about a tag or a range too: a tag "not in HEAD's
    history" there is most likely cut off, not on another branch. The
    oldest commit it has shows every file as changed (git reads a
    commit whose parents are cut off as a first commit): say its files
    are not known, and do not call it the first commit. `git rev-parse
    --git-path shallow` names the file listing the commits at the cut.
  - **Refs outside HEAD:** a ref the model names may not be in HEAD's
    history. Check it with `git merge-base --is-ancestor <ref> HEAD`
    before reading `<ref>..HEAD`. A tag is "on another line of work"
    only when it names a commit that is there (`git rev-parse --verify
    -q <tag>^{commit}`); else say the tag cannot be read. Look the
    name up in the list of tags you read, whole and in its own case,
    before you ask git about it: where file names ignore case (macOS)
    git finds the tag `V1.0.0` for `v1.0.0`, and the result would
    name a tag that is not there.
  - **Names you filter out:** a tag that does not match your pattern
    (`1.2.3`, `v2.0.0-rc.1`) is not "no tag". List those left out.
  - **Listing tags:** `git for-each-ref --format='%(refname:strip=2)%00'
    refs/tags` (with `--merged HEAD`: only those in HEAD's history).
    Each record ends with the NUL and then a newline: take the newline
    off before you drop empty names. Say which you mean by "the last
    version": the highest by number among those in HEAD's history, or
    the nearest. A pattern that takes leading zeros (`v\d+`) makes
    `v0.3.0` and `v00.3.0` one version: take `v(0|[1-9]\d*)` for each
    number, and say of a tag left out for its zeros which version
    tag it equals and that the tool cannot start from it: it may be
    the newer one, which the person then has to know.
- **Trying it:**
  - `check --json` lists its tools and their kinds.
  - A scripted reply file `expect`s its results (`scripted.md`).
  - For a state the sample project is not in (no tag yet, an empty
    file), make a copy of the sample (`cp -R`), change the copy into that
    state, and write a reply file of its own for it. A reply file's
    `expect`s hold for its own sample only.
  - For output of a program your tool could not read (a garbled
    record, a field missing), a sample will not do: the real program
    does not write it. In your stand-in, put a wrapper of that name
    first on `PATH` that changes the real one's output, and check the
    tool says what it could not read.
  - **A reply file for refusals:** calls meant to fail, such as a bad
    argument (`--output=/tmp/x` where a name goes) or a name that does
    not exist — for a tool that reads git, a tag that is there but
    outside HEAD's history too, in the reply file whose sample has
    one. It shows the tool, not the prompt: it may call the tool
    more often than the prompt would have the agent do. It `expect`s
    each error, to show the refusals hold: an
    `expect` is checked against an error's text too, and the call still
    prints `✗ <the tool's error>`.
  - `--once` shows `✓` or a missed `expect`'s first line, never a whole
    result. To read one while you write the tool, call its `execute`
    from a small script of your own that stands in for `yoagent-plugin`
    (a `definePlugin` that keeps what it is given), outside the agent's
    folder, and delete it after. Give the plugin's import to the
    stand-in from that script (`module.registerHooks` with a `resolve`
    for `yoagent-plugin`). Never make a `node_modules/yoagent-plugin`
    in or above the plugin's folder: it is taken in place of yobuild's
    own, and every run then fails with "the plugin did not initialize:
    the plugin is gone (it exited with exit status: 0)".


## MCP servers (`[[mcp]]`)

Any MCP server works: stdio (`npm = "<package>@<version>"`, run from
yobuild's cache) or HTTP (`url`, and a `name`). `check` lists its tools;
`allow` the ones that only read.

| Capability | Package | What yoagent gets |
|---|---|---|
| lint with the project's ESLint config | `@eslint/mcp@0.3.15` **CI** | with `name = "eslint"`: `lint-files` (`filePaths`, absolute: build them from `{cwd}`) — it only reports, allow it. It runs the project's `eslint.config.*` (that file's code runs) with its own ESLint 10; the plugins a config imports (typescript-eslint) come from the project's `node_modules`, so a project that has not run `npm install` gets an import error; without a config, `✗ Could not find config file.`; a file type the config does not cover, `File ignored because no matching configuration was supplied` (`.ts` needs typescript-eslint). Its results say to ask the user before fixing: a read-only agent cannot fix anyway |
| files in a folder | `@modelcontextprotocol/server-filesystem@1.0.0` **CI** | with `name = "files"`, `args = ["."]`: `read_file`, `read_text_file`, `read_media_file`, `read_multiple_files`, `list_directory`, `list_directory_with_sizes`, `directory_tree`, `search_files`, `get_file_info`, `list_allowed_directories` (reading: allow these) and `write_file`, `edit_file`, `create_directory`, `move_file` (writing: leave them asking; no delete), seen as `files__<tool>`. `search_files` matches file names (a glob), not contents: to search inside files, yoagent's `search`. `read_multiple_files` succeeds when some reads inside it fail (`✓` proves nothing about one file: `read_text_file` does). `edit_file` with `dryRun: true` writes nothing, yet asks all the same. 2.0.0 came out on 2026-10-19, unchecked: `check` it before moving |

A stdio server's `args` reach it as written: a relative path (`"."`) is
the folder `yobuild run` starts in — the server runs there, as the agent
does — not the manifest's folder. `yobuild check` starts the server too,
in the folder `check` runs in: run it from a folder the server may touch.

## Servers the agent finds itself (`[extend]`)

When the person cannot say in advance which tool a task will need, give
the agent `[extend]` instead of guessing a server (manifest.md has the
keys). It gets two tools, both allowed:

- `find_plugin(need)` searches the MCP registry and npm, live, for MCP
  servers over stdio, and returns up to 10 candidates with what their
  packages claim (unverified) and the version it would take. It runs
  nothing. Search with the tool's own name as packages spell it: the need
  `"eslint"` finds ESLint's server (`@eslint/mcp`), `"lint TypeScript"`
  does not — its name and description hold neither word as written.
  The candidates can include unrelated packages: the agent judges them
  (in the prompt: take the tool's own server, `@eslint/mcp` for ESLint).
  When the person cannot name the tool in advance, the prompt has the
  agent learn it from the project: the config it finds
  (`eslint.config.js` → `"eslint"`, `biome.json` → `"biome"`).
- `load_plugin(package, name?, args?)` loads one candidate for the
  session: give no `version` (it takes the one `find_plugin` offered).
  The person is asked twice — before anything of it runs, then with its
  tools in front of them — and its tools are the agent's from its next
  step as `<name>__<tool>`, each call asked. The default `name` is the
  package's without its scope and `mcp`/`server` words, or the scope when
  nothing else is left: `@eslint/mcp` loads as `eslint`, its tool
  `eslint__lint-files`. A package `find_plugin` did not return is refused
  before anything installs. The version taken is the one offered that
  day, which can be newer than a pin listed above.

When `kinds` lists `"pi"` or `"dsh"` (alone or beside `"mcp"`),
`find_plugin(need, kind)` searches npm for pi packages (the `pi` field or
the keyword `pi-package`) or DSH packages (the `dsh` field or
`dsh-plugin`), and `load_plugin` loads one as it loads a server, with no
`args`. A loaded package runs in a process of its own with its tools
only: its hooks are not called (a pi extension's own `tool_call` policy
still judges its own tools' calls), and it gets no grants, no `config`
and no host services. So a package that needs one — pi-lens's `trust`,
a DSH package's `workspace` or DSH's host services (most DSH packages) —
goes in the manifest, where it runs with its hooks and grants; so does a
plugin of your own, which `[extend]` does not find. Of the pi packages checked
on 2026-10-28, `pi-web-access`, `pi-memory`, `@juicesharp/rpiv-todo` and
`@hypabolic/pi-hypa` load this way; one that asks through pi's dialogs
(`rpiv-ask-user-question`) gets no one to ask. Its tools are
`<name>__<tool>` as a server's, the default `name` made as a server's
(without the scope: `@juicesharp/rpiv-todo` loads as `rpiv-todo`;
`pi-memory` as `pi-memory`, its tools `pi-memory__memory_write` …), and the questions name it: "Start the pi package …", "Keep the pi
package …".

- `pi-memory` (checked 2026-10-28, 0.4.2): `memory_write`,
  `memory_read`, `memory_forget`, `memory_restore`, `memory_status`,
  `scratchpad` and `memory_search`. It keeps plain Markdown in
  `~/.pi/agent/memory/` — the person's home, outside the agent's folder,
  shared with pi itself if they use it — so what one session writes the
  next can read. Loaded, its recall at the start of each turn (a hook)
  does not happen: the prompt has the agent call `memory_read` (or
  `memory_status`) before it relies on what it remembered.
  `memory_search` needs `qmd` installed (else it says so); `memory_read`
  works without it. Its arguments, from its published code:
  `memory_write {"target": "long_term" | "daily", "content": "<Markdown>",
  "mode": "append" | "overwrite"}` (`mode` for `long_term`, `append` by
  default; the result begins `Appended to MEMORY.md`, or `Appended to
  daily log: …`), `memory_read {"target": "long_term" | "scratchpad" |
  "daily" | "list", "date": "YYYY-MM-DD"}` (the file's text). One memory
  serves every project the person uses it in (one `MEMORY.md`; its folder
  is `PI_MEMORY_DIR` when that is set — a loaded package does not get it
  — else `.pi/agent/memory` under `HOME`): a
  notebook for several projects tags each note with the project (`#tags`
  in `content`, which pi-memory suggests) and reads back only its own. Its writes ask, as every loaded tool's call does.
  Put in the manifest instead (the `[[plugin]]` block yobuild prints at
  the end), it runs with its hooks: what it remembers is added to each
  turn (with today's and yesterday's daily log), and at the session's
  end it tries to write a summary to the daily log with the session's
  model (on by default in pi-memory). Under yobuild that summary is not
  written: a pi extension is told which model runs only with `model =
  "info"`, and never given a key to call it with (pi-memory logs that it
  could not resolve one). `PI_MEMORY_EXIT_SUMMARY=0`, passed by an `env`
  grant, turns the attempt off. Its writes then run without asking only if
  `allow` names them.

When `kinds` lists `"remote"`, `find_plugin(need, kind "remote")`
searches the MCP registry only, for servers that run elsewhere and are
reached over https (streamable HTTP; SSE-only ones are left out, and so
are addresses that take values or name this machine or its network).
Nothing of a remote runs here: each call sends its arguments to the
server's host, which answers as it likes that day. `load_plugin` takes
the registry's name (`io.github.upstash/context7`), no `version` and no
`args`; the default `name` is the name's own part without its
`mcp`/`server` words (`context7`) — the namespace's last label when
nothing else is left (`com.notion/mcp` → `notion`), a `.` made `-` —
its tools `context7__<tool>`. The
person is asked "Connect to the remote MCP server … at <host> as …?",
then, for each header the server takes a credential in (required, or
optional and secret), which environment variable holds it — never the
value: the variable is set where yobuild runs, and its value is sent to
that host only, said nowhere. A variable yoagent reads for a model's key
(`DEEPSEEK_API_KEY` …) is refused there, as is one not set; each header
is asked up to 3 times. An empty answer leaves an optional header off
and refuses a server whose header is required; an optional header still
without a usable variable after 3 answers is not sent (a Warning). Then "Keep the remote MCP server …? It
offers: …". A server whose entry lists no required header is connected
with no credential first: one that answers 401 asking for a sign-in
(OAuth) is signed in through the person's browser — "Sign in to … at
<host>? (asked by the agent)", then a sign-in question with a link (on
the page, or printed in the terminal yobuild runs in under `phone`) that
the person opens and finishes; Cancel there is remembered as a Block.
Its whole sign-in must be on the server's own site, it must offer PKCE
and dynamic registration, and the token is kept for the session only:
the agent never sees it, and a sign-in that cannot be renewed marks the
server stopped. The agent is told a failed sign-in in fixed words; the
person's notice says why. The block printed at the end is an `[[mcp]]`
with `url` and, for a credential, `headers` naming its variable, or
`auth = "oauth"` for a server signed in: put in `agent.toml`, it is
signed in each session once the page or the terminal UI is open.

- Context7 (`io.github.upstash/context7` at
  `https://mcp.context7.com/mcp`, checked 2026-12-28): up-to-date
  documentation for libraries, without a key
  (its `Authorization` header is optional: answer the variable question
  with nothing; with a key, more requests a day). Search it as
  `find_plugin("context7", kind "remote")`: the registry also returns
  others' servers with "context7" in their names (forks, paid ones that
  need a key) — the prompt names `io.github.upstash/context7` as the one
  to take. Its tools: `resolve-library-id {"libraryName": "<name, as the
  library spells it: Next.js>", "query": "<what the person asks>"}`
  (both required; its result lists libraries, each with a line
  `Context7-compatible library ID: /org/project` — Express's own
  repository is `/expressjs/express`, listed beside sites about it such
  as `/websites/expressjs`, in an order that changes; it lists no
  versions), then
  `query-docs {"libraryId": "/org/project", "query": "<one concept>",
  "version": "<optional: the version the project uses, as written
  there: 5.1.0, ^5.1.0 or 5>", "language": "<optional: TypeScript,
  Python, …>"}` (the docs' text and code snippets, of that version or
  the closest it has; for Express 5's async errors it holds
  `Promise` and `next(err)`; each snippet's `Source:` line names where
  it is from, the version in its path —
  `…/expressjs/express/blob/v5.1.0/…` — which is how to tell the
  version served). The version goes in `version`, not on
  the id. Its tools' own descriptions ask for at most 3 calls of each
  per question: say so in the prompt. Call
  `resolve-library-id` first: the id comes from its result, unless the
  person gives one. A library's id is the same from run to run, so a
  reply file may write it. Context7 changes what its results look like
  — it listed versions in October 2026 and no longer does, and its
  first heading for one query differs from day to day — so a reply
  file's `expect` for it names only what the answer cannot do without
  (the library's id; a word of the subject, `Promise`), never a
  version, a heading or the first line. Each call sends the query to
  Context7: the prompt keeps the person's private code and secrets out
  of it.
- Which kinds to list in `[extend] kinds`: the one this list documents
  for the need (a memory: `"pi"`, pi-memory; a library's docs:
  `"remote"`, Context7). A kind with no documented package for it
  widens the search to packages you cannot script against before the
  page run; add it only when the person wants that choice.

Someone must be there to answer: the web page or the terminal. Under
`--once` `load_plugin` is refused (scripted.md). In the prompt, tell the
agent when to look for a tool (what it lacks, in the owner's words), to
search by the tool's name, to load at most what the task needs, and to
say in its report what it loaded and what it could not do when the person
said Block. Name the package the agent should prefer when this list
documents one for the need (`pi-memory` for a memory: its tools' names
and arguments are known, so the prompt and reply files can use them);
let it judge the candidates on what they claim only where none is
documented — and then the prompt cannot name their tools, so it says to
read them from `load_plugin`'s result. When the session ends yobuild prints the `[[mcp]]` or
`[[plugin]]` block that would keep each one loaded: the person decides
whether to add it to `agent.toml`.
