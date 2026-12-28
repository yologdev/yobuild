# When yobuild fails: what it says and what to do

Find the message, then do what its row says.

<!-- For maintainers: a row with a hint comment is one yobuild knows
(src/hints.rs); a test keeps the two in step both ways. -->

**Where yobuild says the fix itself.** For a failure it knows, yobuild
gives the fix as `What to do: …` (or `what to do:`, or `fix`):

- after a run that ended `Stopped`, `Error` or `Rejected`: an Info Notice
  to every frontend (under `--once`, printed among the notices as
  `  Info: What to do: …`); and, except under `--once`, a line
  `  what to do: …` under `yobuild: the last run ended …` on stderr;
- after a tool call refused for a reason it knows: an Info Notice, once a
  run (the run itself may still complete);
- after an Error Notice `A plugin stopped: …` it knows: an Info Notice;
- under `yobuild: …` when `run` is refused at start: `  what to do: …`;
- under `yobuild: …` when `yobuild check` stops with an error: the same;
- in `yobuild check`'s report: a `  fix: …` line under the problem, `fix`
  in `--json`.

The rows below say which failures those are and what the fix means; for
the others yobuild says nothing, and the row is the fix.

**Three kinds of failure:**

- **Refused before anything starts**: `yobuild: …` on stderr, exit 1, no
  agent started. `yobuild check` gives the same error and prints no
  report — read stderr when stdout is empty. `check` does not look at the
  key: a clean `check` does not mean the key is set. (A budget for an
  unpriced model is refused by the manifest itself, so `check` refuses it
  too.)
- **Refused at start**: a plugin, a server or a built-in could not start
  (`check`: the agent is `refused`, with the problem).
- **During a run**: a run ended other than `Completed`, a tool call was
  refused, or a Notice said something stopped.

How a run ended is `Completed`, `Stopped: …`, `Error: …`, `Rejected: …`
or `Aborted: …` — under `--once` the last line on stdout, else
`yobuild: the last run ended …` on stderr. A stop by a limit, a budget or
the loop check reads `[Agent stopped: <reason>]`; a built-in that fails
the run reads `[Extension failed: <name>] <reason>`.

## During a run: how it ended

| What it says | Ends | What it means | What to do |
|---|---|---|---|
| `[Agent stopped: Max turns reached (50/50)]` <!-- hint: max-turns --> | `Stopped` | the turn limit — 50 when `[limits]` sets none | send "continue": a new run, with fresh limits (not under `--once`, which ends after one run); or raise `[limits] max_turns` |
| `[Agent stopped: Max tokens reached (…)]` <!-- hint: max-tokens --> | `Stopped` | the token limit (1M by default) | as turns; `max_tokens` |
| `[Agent stopped: Max duration reached (…)]` <!-- hint: max-duration --> | `Stopped` | the time limit (10 min by default) | as turns; `max_minutes` |
| `[Agent stopped: budget of $1.00 spent ($1.0012)]` <!-- hint: budget --> | `Stopped` | the run's `budget_usd` | send "continue" (each run has its own budget), or raise `budget_usd` |
| `[Agent stopped: session budget of $2.00 spent (…)]` <!-- hint: session-budget --> | `Stopped` | all the session's runs together | "continue" stops again at once: restart without `--resume` (a new conversation: a resumed one keeps its spend), or raise `session_budget_usd` |
| `[Agent stopped: repeated tool call — X was called repeatedly with identical arguments after being asked to change approach.]` <!-- hint: loop --> | `Stopped` | the agent called one tool the same way over and over | change the prompt, or what the tool returns; send "continue" |
| `[Agent stopped: <anything else>]` | `Stopped` | a plugin stopped the run | its reason says why; send "continue" only once that cause is gone (yobuild says so) |
| `[Extension failed: report] the answer was still not accepted after 3 continues` <!-- hint: report --> | `Error` | the last answer never named every `[builtins] report` section (checked anywhere in it, any case; the prompt already asks for them) | a model that follows the prompt better; fewer, plainer sections (`report = ["Done", "Next"]`); or remove `report`. A scripted run: its last reply must name them |
| `Auth error: HTTP 401 …` (or 403) <!-- hint: auth --> | `Error` | the model's provider refused the key | the key's variable (`yobuild run` names it when missing), and that the key is valid for this model |
| `Rate limited` (`, retry after …`) <!-- hint: rate-limited --> | `Error` | the provider is rate-limiting, or out of capacity | wait, then send again |
| `API error: …`, `Network error: …`, `Context overflow: …` | `Error` | the model could not be asked | the network; the model name; a shorter task |
| `the run ended unexpectedly: the agent task failed` <!-- hint: task-failed --> | `Error` | the agent loop failed (an Error Notice `The agent's run failed unexpectedly …` comes with it) | the log; restart |
| `input rejected: the plugin host is not running (…)` <!-- hint: host-down --> | `Rejected` | the plugin host shut down | restart |
| `stopped with Ctrl+C` | `Aborted` | the person stopped it | nothing |
| `the terminal UI stopped: …` <!-- hint: terminal-ui --> | exit 1 | the terminal UI's process ended | what it printed as it ended is on the screen, above that line; start the agent again |

A scripted run (`--scripted`) that uses up its replies does not fail: the
model answers `(no more mock responses)` and, without `report`, the run
ends `Completed` with that answer. With `report`, each continue gets the
same answer, and the run fails as the report row says: add replies, and
make the last one name every section.

## During a run: a tool call refused

These come back to the agent as the tool's result — the gate's as
`Tool call denied: …`, `load_plugin`'s as `load_plugin refused it: …` —
and show as `name ✗` under `--once`. The run goes on.

| What it says | What it means | What to do |
|---|---|---|
| `the owner blocked it` | the owner answered Block | nothing, if meant |
| `not allowed: the owner declined, or nobody answered` | no frontend, or the question timed out; under `--once` nobody is ever there | open the page (or the terminal) and answer. A plugin's or server's tool that only reads or plans: `allow` it on its entry. `bash`, `write_file`/`write`, `edit_file`/`edit` cannot be allowed (the gate judges each call); with `[builtins] scratch = true` (off by default), what the agent writes in the scratch folder is free |
| `no plugin policy is loaded to judge this call` <!-- hint: no-policy --> | `policy = true`, and the plugin that judges calls went away mid-session (at start, `run` waited for it): every call is denied | restart; the Error Notice `A plugin stopped: …` and the log say why |
| `plugin handler \`X\` is no longer available: its plugin unloaded` (or `… its plugin unloaded during …`) <!-- hint: handler-gone --> | its runtime died or it was unloaded | restart; the log says why |
| `plugin handler \`X\` did not answer \`before_tool\` within 330s` <!-- hint: policy-timeout --> | the policy took longer than its wait (the dialogs' 300 s plus 30 s) | answer its question sooner; the plugin may hang |
| `a required plugin handler failed this run: …` <!-- hint: handler-failed --> | a plugin's hook failed: its calls are denied this run | the log says which; `yobuild check` |
| `the plugin host is not running (…)` <!-- hint: host-down-call --> | the plugin host shut down | restart |
| `load_plugin refused it: X is not loadable: no version was published 7 or more days ago (…)` <!-- hint: load-too-new --> | `[extend]`: every version of the server the agent proposed is newer than `min_age_days` | wait, or lower `min_age_days` (0 turns the guard off) |
| `load_plugin refused it: this session has loaded N plugins, as many as it may ([extend] max_loads N)` <!-- hint: load-max-loads --> | the session's loads are spent (one that stopped still counts) | raise `max_loads` (up to 5) and restart, or add it to `agent.toml` (the block the session printed) |
| `load_plugin refused it: this session's load_plugin calls are spent ([extend] max_attempts N)` <!-- hint: load-max-attempts --> | a call counts once it passes the candidate checks (`find_plugin` returned that package — at that version, when one is given — not loaded or blocked this session), refused later ones too: a name in use, bad `args`, the person's Block, a failed install, `max_loads` itself | raise `max_attempts` (up to 10) and restart |
| `load_plugin refused it: the name "X" is in use by another plugin or server: pass another \`name\` …` <!-- hint: load-name-in-use --> | the name a loaded server would get is a manifest entry's, or another loaded server's | the agent passes another `name`; or rename the entry |
| `load_plugin refused it: X refused yobuild's request (HTTP 401) and offers no sign-in: it needs a credential yobuild was not given …` <!-- hint: load-remote-refused --> | a remote server answered 401 and publishes no sign-in: it wants a key the owner did not name | set the key in an environment variable and name it at the credential question when it is loaded again |
| `load_plugin refused it: X refused yobuild's request (HTTP 401) and offers no sign-in: it needs a credential its registry entry lists no header for …` <!-- hint: load-remote-unlisted --> | the server wants a key the MCP registry describes no header for | add it to `agent.toml` as an `[[mcp]]` entry with the `headers` its documentation names |
| `load_plugin refused it: X refused the credential it was sent (HTTP 401) …` <!-- hint: load-remote-key-refused --> | the variable named holds a key the server refuses | check the variable's value; load it again |
| `load_plugin refused it: X refused yobuild's request (HTTP 403): …` <!-- hint: load-remote-forbidden --> | the server does not let yobuild in, without a credential or with the one given | check the key's or the account's access with its provider |
| `load_plugin refused it: X: its sign-in offers no PKCE, which yobuild requires` <!-- hint: signin-no-pkce --> | the server asks for a sign-in whose authorization server offers no `S256` | none: it cannot be signed in; find another server |
| `load_plugin refused it: X: its sign-in offers no way for yobuild to register` <!-- hint: signin-no-registration --> | its authorization server takes no new clients (no dynamic registration) | none yet: it cannot be signed in by yobuild |
| `load_plugin refused it: X: its sign-in is not on its own site, which a server the agent found must keep to` <!-- hint: signin-other-site --> | a server the agent found names a sign-in (or one of its endpoints) on another site: refused, as an attacker's server could send the person to a real provider's sign-in | if the person trusts both, they write it in `agent.toml` as an `[[mcp]]` with `auth = "oauth"`, which may sign in anywhere |
| `load_plugin refused it: X: the owner cancelled the sign-in: do not propose X again this session` <!-- hint: signin-cancelled --> | the person pressed Cancel at the sign-in (remembered as a Block) | nothing, if meant |
| `load_plugin refused it: X: nobody signed in in time: it may be proposed again` <!-- hint: signin-timed-out --> | the sign-in question waited 10 minutes | open the link (page or terminal) and finish the sign-in when it is loaded again |
| `MCP call failed: … its sign-in ended: it is not signed in again this session` <!-- hint: signin-ended --> | a signed-in server's token could not be renewed (no refresh token, or the refresh refused), or the server asked for another kind of sign-in or other metadata; the server is marked stopped | start yobuild again and load it again to sign in anew |
| `load_plugin refused it: X: …(the owner was told why)` | a sign-in that failed for a reason only the person sees (the server's words are never the agent's): the Warning or Error notice says it | read the notice |
| `load_plugin refused it: the owner blocked it …`, `… nobody answered …`, `… is not among this session's candidates` | the owner said Block (the package is not proposed again this session); nobody was there (it may be proposed again); a package `find_plugin` did not return | nothing, if meant; open the page and answer; call `find_plugin` first |
| `load_plugin refused it: not under --once: nobody is there to allow it (nothing was counted)` | `[extend]` under `--once`: loading needs someone to answer | run without `--once` and answer on the page |
| a policy's own reason (`confirm-dangerous.ts`'s Block) | the policy refused the call | as the policy says |

## During a run: Notices

| What it says | What it means | What to do |
|---|---|---|
| Warning `plugin A allows \`x\`, but it was offered by \`plugin:B\`, not by it: the tool asks` | a plugin's allowed tool is freed only when its own row offers it | allow it on the entry that offers it (`yobuild check` says which before a run) |
| Warning `plugin A allows \`x\`, but it was offered from no plugin row (it must inject \`yoagent\`: …): the tool asks` | a child plugin registered it, its parent not injecting `yoagent` | inject `yoagent` in the parent |
| Warning `plugin A offered no tool \`x\`, which its \`allow\` names (a typo, or a tool it offers only in some runs)` | the name is wrong, or the tool comes only sometimes | fix the name (`yobuild check` lists what it offers) |
| Error `A plugin stopped: plugin \`…\` failed: …` (or `stopped itself`, `cannot load: …`) <!-- hint: plugin-failed --> | a plugin failed after it started | its error says why; the log has more |
| Error `A plugin stopped: the \`X\` runtime is not running (its plugins wait: …)` <!-- hint: runtime-down --> | a plugin runtime died | the log; restart |
| Info `The agent loaded X@V as N, for this session. …` | `[extend]`: the person allowed it twice; the block shown is what would keep it | add the block to `agent.toml` if the person wants it every session |
| Warning or Error `The agent's plugin \`X\` was refused: …` | `load_plugin` refused it (the result says the same to the agent); an Error when the server failed after the person's first Allow (it did not start, or its tools were refused) | as the reason says; an Error's: its stderr is quoted, try another candidate |
| Error `The loaded MCP server \`X\` stopped: …` | a server the agent loaded exited or closed its output; its tools are gone from the next step | its stderr is quoted; it is not loaded again this session |
| Warning `Stopped early: <reason>.` | facts: any `Stopped` run | `What to do: …` follows it |
| Warning `A DSH plugin's wake was refused: …` / `pi extension X's wake was refused: …` | a plugin's message to the agent was not delivered: its grant is missing, the owner's task has not started, or plugins already started their runs this session | grant `wake` if it should reach the agent; else nothing |
| Warning `pi extension X asked ctx.isProjectTrusted(): answered false (grant \`trust = true\` to change it)` (or `ctx.model`), or a `check` note on the plugin | the extension was told the fixed answer, and may do less for it (`check` sees only what it asks as it starts, in `session_start`, `before_agent_start` or `session_shutdown`: what a tool asks only `run` says) | grant what it names, if the person agrees (`trust` lets it run the project's code) |
| Warning `pi extension X ran pi.exec("cmd"): refused …`, or a `check` note on the plugin (only for want of `exec`) | the extension tried to run a command its grant does not allow, or the gate's question went unanswered | grant `exec = "gate"` (each command judged, the owner asked) if it should run commands |
| Warning `The DSH host: …` | the stand-in DSH agent's own trouble (its session log, a turn) | the message says which; the log has more |
| an open question (with `facts`: `; 1 question(s) waiting on you`) | the owner has not answered | answer in the page or the terminal: during a run it steers that run; when idle it starts the next |

A plugin that fails with an authentication error, or says a feature is
off or a key is missing, may want a variable the kept environment left out
(plugins start without the person's variables): `yobuild check` notes
``its code reads `X`, which is set here but left out of its environment:
grant it …`` — grant it (`grants = { env = ["X"] }`) if it should have it,
after telling the person. For a credential yoagent reads the note says
``… a credential yoagent reads, taken out of its environment: one handed
over is spent unmetered``: ask first. A name that loads code
(`NODE_OPTIONS`, `NODE_PATH`, `LD_PRELOAD`, `DYLD_*`) is ``left out of its
environment on purpose``: grant it only when the person asks. No such note
is not proof: ``its code was scanned in part (…)`` and ``no JavaScript or
TypeScript code of its own was found to scan`` say the scan saw little.

Not failures, though they read like one: `check`'s note `probed without
the DSH host: its grants are not exercised alone` on a DSH plugin with
`grants` (alone it is probed without them; the scripted run exercises
them); its agent note `plugins and stdio MCP servers start with the kept
environment (…)` (off unix `plugins and stdio MCP servers inherit the
whole environment here but the credentials …`), said whenever a plugin or
stdio server starts and a variable set here is left out; facts'
`not a git repository`, `changes unknown: no snapshot at the start (git: …)` and `changes since
the start unknown (git: …)` (Info: `git init` the folder for facts to tell
what changed); `[builtins] ask_owner is off` (the error a plugin's own
`ask_owner` call gets: the person sees it only if the plugin shows it;
`ask_owner = true` lets it ask).

## Refused at start (and by `yobuild check`)

| What it says | What to do |
|---|---|
| `DSH plugins wait for services nobody provides: …` <!-- hint: dsh-services --> | `[dsh] host_services = true` for DSH's own services, or add the DSH plugin the hint names as a `[[plugin]]` |
| `the DSH host did not start: …` <!-- hint: dsh-host --> | the DSH host (loaded for DSH plugins' `grants`) waits for what it names, or provides no host (its log says why): reinstall the DSH runtime the error names: delete the folder holding its `.yobuild-installed` (the one named, or the one above it, for yobuild's own `adapters` runtime), and yobuild installs it again; else drop the DSH plugins' `grants` |
| `… (waiting): waiting for X (no row provides it)`, or `(no row provides it; did you mean Y?)`, or `(no enabled row provides it…)` <!-- hint: nothing-provides --> | add the plugin that provides X, or remove the inject (a `did you mean` is a misspelt name) |
| `a call judge (before_tool) from the policy plugin's row plugin:X (does it inject \`yoagent\`?)` <!-- hint: no-judge --> | the policy plugin must inject `yoagent` and register a handler with `before_tool`; or take `policy = true` off |
| `yobuild cannot start /path/to/server: no such file` (or `it is not a file`, `it is not executable`, `it is not on PATH`, `it is on PATH but not executable`, `it is not on PATH where it could be looked at (…)`, or the system's error; a plugin runtime's prefixed with the runtime's name) <!-- hint: cannot-start --> | the program a stdio MCP server or a plugin runtime (Node) runs: fix the server's path or the permissions (a folder you cannot search), install its package again, or install Node |
| `yobuild needs Node 22.19+ and npm 11.19+: found …` <!-- hint: no-node-version --> | Node 22 brings npm 10: update npm (`npm install -g npm@latest`); for an older Node, install Node 22.19 or later; the `node` and `npm` on PATH |
| `installing yobuild's runtime `x` in …: …` <!-- hint: runtime-install --> | the folder it names (under `YOBUILD_HOME`, else `~/.yobuild`) must be writable: check its permissions or free space, delete it, and run again; npm's message says the rest |
| `cannot start node: No such file or directory (os error 2)` <!-- hint: no-node --> | install Node 22.19 or later: the plugin runtimes run on it |
| `cannot start X with the kept environment: /usr/bin/env is not there, …` <!-- hint: no-env --> | install `env` at `/usr/bin/env` (and `/bin/sh`, needed for a program whose path holds `=`): yobuild starts every plugin runtime and stdio server through it, with the kept environment |
| `[sandbox] needs bubblewrap (\`bwrap\`) on PATH, and it is not there: …` <!-- hint: no-bwrap --> | install bubblewrap (`apt install bubblewrap`, `dnf install bubblewrap`, `pacman -S bubblewrap`): `[sandbox]` confines plugins through it on Linux; or leave out `[sandbox]`, and they run unconfined |
| `the sandbox cannot start here: bwrap …` <!-- hint: sandbox-cannot-start --> | bubblewrap needs unprivileged user namespaces, which Ubuntu 23.10 and later restrict through AppArmor: give `bwrap` an AppArmor profile that allows them (Ubuntu ships `bwrap-userns-restrict` as an example), or, for the whole system, `sysctl kernel.apparmor_restrict_unprivileged_userns=0`; a container must allow them too; or leave out `[sandbox]` |
| `the sandbox cannot start here: sandbox-exec …` <!-- hint: sandbox-cannot-start-macos --> | `sandbox-exec` cannot start inside another sandbox (a coding agent's, an app's): run yobuild outside it; or leave out `[sandbox]` |
| `mcp X: the server lists no tools` <!-- hint: mcp-no-tools --> | the server's arguments, or its version |
| `mcp X: its \`allow\` names "x", which it does not offer (it offers: …)` <!-- hint: mcp-allow --> | use the server's own tool names in its `allow` |
| `cannot make the scratch folder …` | the temp folder is not writable: fix `TMPDIR`, or `scratch = false` |
| `plugins failed to load: [Failure { id: "plugin:X", error: "…" }]` <!-- hint: load-failed --> | the plugin threw while it loaded: its error says why |
| `plugin rows not running: plugin:X (failed): plugin failed: …` <!-- hint: row-failed --> | the plugin threw while it loaded: its error says why |
| `check`: `its tool \`read_file\` is named like yoagent's built-in: \`run\` refuses it` <!-- hint: shadowed-builtin --> | choose another plugin: this one's tool cannot run beside yoagent's own |
| `check`: `plugin:X registered its handlers alone, but none with the other plugins` <!-- hint: not-together --> | it conflicts with another plugin: check them in pairs |
| `check`: `a run would stop at its first request: …` <!-- hint: stops-at-first --> | a plugin stops every run before the model is asked: its reason says why |
| `check`: `it stopped: plugin \`…\` failed: …`, `a plugin stopped: plugin \`…\` …` | as the Notice of that name above |

## Refused before anything starts

| What it says | What to do |
|---|---|
| `agent.toml:3:9: …` | the manifest at that line and column: the message says what it takes |
| `deepseek/deepseek-flash needs its key in DEEPSEEK_API_KEY` <!-- hint: no-key --> | set the variable where yobuild runs (never in the manifest), or run the agent's reply file with `--scripted`, which needs no key; `check` does not look |
| `budget_usd set, but acme/m1 has no price` (the manifest), `budget_usd: … has no price here` (`run`) | another model, or no budget |
| `prompt prompts/x.md: …` | the prompt file (missing; `{scratch}` without `[builtins] scratch`) |
| `agent.lock: its \`pi\` set is missing` / `is not current: …` / `does not agree with itself: …` `(--locked: run without it to resolve the set again)` | run without `--locked`, then commit the new lock |
| `agent.lock: its \`pi\` set is no longer needed (--locked: run without it to update the lock)` | as above |
| `npm 11.5.1 wrote an incomplete lock …` | upgrade npm (11.19 or later), then run again |
| `x@9.9.9 is not on the registry (npm view found no such version)` | the version: `npm view x versions` |
| `plugin X: … is pinned by the DSH base at …` | pin the base's version |
| `DSH files and DSH packages cannot run together yet` | one or the other, for now |
| `plugin X: … does not exist` | the path, relative to the manifest |
