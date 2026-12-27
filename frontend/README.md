# yoagent-frontend (experimental)

One frontend protocol for yoagent agents: a terminal UI and any number of
browsers can drive the same agent session, plugins can ask the user things,
and plugins can add their own UI to the browser.

> Part of [yobuild](../README.md); moved from yoagent's `integrations/yoagent-frontend`. Not published (`publish = false`), no API promise.
> Nothing in yoagent depends on it.

```
 terminal UI (pi-tui) ─┐                    ┌─ plugin processes' host functions
 browser               ├─ WebSocket ───────┐ │    (`ui.request`: pi's and DSH's dialogs)
                       ┘                   ├─ Session ── yoagent loop
 UI plugins (ES modules, built in) ────────┘
```

## The protocol

JSON, tagged by `type`, camelCase — the same for the page and the terminal UI, over a WebSocket.

| From a frontend | |
|---|---|
| `prompt {text}` | start a run (queued while one runs) |
| `steer {text}` / `followUp {text}` | guidance for the run in progress; when idle, start a run |
| `abort` | stop the run in progress |
| `reset` | stop any run, drop queued prompts, forget the conversation |
| `quit` | end the session (a host may ignore it; the example's browser mode does) |
| `uiResponse {id, value}` | the answer to a `uiRequest` — the first one that fits wins (`confirm`: a boolean; `select`: one of the options or `null`, with `multiple` a list of distinct options; `input`: a string or `null`) |

| To every frontend, in order, none dropped | |
|---|---|
| `hello {running, uiPlugins, uiRequests}` | first message on a connection; open questions included, so a reloaded page can still answer them |
| `runStart {run, prompt}` / `runEnd {run, outcome, error, stats, totalCostUsd}` | always paired, whatever happened between — an agent task or the session's driver failing included; `outcome` is `completed`, `aborted`, `rejected` or `error` |
| `event {run, event}` | yoagent's `AgentEvent`; text and thinking deltas merged, held at most 30 ms |
| `uiRequest {id, request}` / `uiResolved {id, reason}` | a plugin's question (`confirm`, `select` — `multiple` for several choices; options sent once each —, `input` — with an editor's prefill in `value` — or `notify`; each may carry a `message` shown with its title); resolved = close the dialog, `reason` `answered`, `timedOut` or `withdrawn` |
| `notice {level, message}` | something outside a run (an agent task that failed, a message the session did not understand) |
| `uiPlugins {uiPlugins}`, `closed` | browser components changed; the session ended (nothing sent after it is heard) |

The enums grow: a frontend skips a `type` (or a question `kind`) it does
not know.

With no frontend attached, or no answer in time (5 minutes, or the plugin's
own timeout), a question gets the safe answer: `false`, no choice, no text.
Frontends show questions one at a time, oldest first. A question whose asker
gives up (the run stopped) is withdrawn and its dialog closes: dropped
in-process, or `ui.withdraw(key)` from a plugin. Keys must be unique (a UUID); a withdrawal that
overtakes its own question still counts.

## Pieces

- **`Session` / `Driver`** — one agent, any number of frontends. Each
  frontend gets its own unbounded channel, so `runEnd` is never lost behind
  streamed text. `Session::send` returns `false` once the session ended.
- **`services::ui`** — the questions a plugin may put to the owner, reached
  through a plugin's host functions: `request(request, timeoutMs?)` (a `key`
  field makes it withdrawable), `withdraw(key)` and `frontends()` (how many
  are attached, for an asker with a fallback of its own).
- **`web::serve`** — the browser frontend: the page, `/ws`, and
  `/ui-plugins/<name>.js`; serving stops when the returned `Served` is
  stopped or dropped. **`/ws` needs the random token** in the URL it
  prints (`/?t=…`): browsers do not apply cross-origin rules to WebSockets,
  so without it any page you have open could drive an agent that has `bash`.
  Share the URL only with whoever may drive the agent.
- **Plugins** are not this module's: each one of a manifest is a process
  of its own (`yobuild::run`, on yoagent's `yoagent-plugins`). `host` keeps
  what starting them shares: the kept environment's wrapper and DSH's home.

## UI plugins

yobuild's own UI plugins (`rutis = "yobuild:todo-plan"`, `"yobuild:search-links"` in a manifest) are ES modules built into the binary (`ui/*.js`), which the page loads:

```js
// MODULE — loaded by the page from /ui-plugins/search-links.js
export function renderTool({ toolName, args, result, isError }, element) { /* draw under the tool line */ }
export function mountPanel(element, { send }) { /* a side panel; send protocol messages */ }
```

See [`plugins/ui/search-links.js`](plugins/ui/search-links.js). **UI plugins are
trusted code:** a module runs in the page with its privileges — it can send
any protocol message, answers to questions included. Load only plugins you
would let drive the agent.

## Tool cards

A successful tool result whose `details` carries `view = {call?, result?}`
is drawn as a card in the browser, unless a UI plugin draws that tool: the
vocabulary is DSH's (`generic`, `terminal`, `diff`, `search`, `read`, `web`;
see `@deepseek-ai/dsh-tools/presentation`), so DSH tools that present
themselves show up right, and any other tool can use it. The tool line takes
the view's title — in the browser only when no UI plugin draws the tool,
always in the terminal UI. Links in a card are http(s) only; each block shows
at most 200 lines, a web card at most 20 sources. Error results carry no
card (the bridge reports them by their text).

## pi dialogs

pi extensions' `ctx.ui.select`, `confirm`, `input`, `editor` and `notify` reach
the user: yobuild's pi host (`builder/pi/pi-host.mjs`) gives the pi adapter a
`ui` that asks through the session, so the adapter is in pi's RPC mode
(`hasUI` true). A question asked from a tool policy waits as long as the
policy may take: mark the plugin `policy = true`.

## DSH dialogs

An approval a DSH tool policy asks for, and DSH's `ask_user_question`, reach
the user through `adapters/dsh/host-dialogs.ts`, loaded in the DSH plugins'
process (`@deepseek-ai/dsh-user-questions` and
`@deepseek-ai/dsh-tool-ask-user` for the tool). An approval is a `confirm`
showing the reason and the arguments: no, or no answer in time, denies the
call. A question is a `select` (plus "Other" for typed text), a `select` with
`multiple`, or an `input`; one left unanswered fails the tool with that
reason. Without a frontend attached, DSH answers as on its own (an `ask` is
denied, the tool finds no answerer).

## Examples

The smallest start: one agent and the browser page, no plugins and no Node
([`examples/minimal.toml`](../examples/minimal.toml); read-only file tools
confined to the directory it runs in, since whoever has the page's URL
drives the agent).

```bash
cargo run -- run examples/minimal.toml --scripted examples/scripts/minimal.json   # scripted model
DEEPSEEK_API_KEY=… cargo run -- run examples/minimal.toml
```

The full one, the coding agent ([`examples/coding.toml`](../examples/coding.toml)):
yoagent's tools, a pi extension asking before dangerous commands
([`plugins/pi-extensions/confirm-dangerous.ts`](plugins/pi-extensions/confirm-dangerous.ts)),
DSH's web search and `ask_user_question`, and the `search-links` UI plugin,
in the terminal UI. One command from the repository root (needs Node 22.19+,
npm and cargo) installs what the plugins run on and starts it:

```bash
scripts/try-coding-agent.sh            # scripted model; --live for DeepSeek
```

Under the terminal UI the log (`RUST_LOG`) goes to a file, named as the
agent ends, since the UI owns the screen.

## Tests

From the repository root:

```bash
cargo test                                            # protocol, session, web, services (tests needing the adapters' packages skip without them)
YOAGENT_RUTIS_REQUIRE_RUNTIMES=1 cargo test           # those too: pi's and DSH's plugins need `npm ci` in adapters/pi and adapters/dsh (CI)
node --test frontend/web/lib.test.js frontend/plugins/pi-extensions/confirm-dangerous.test.mjs   # the page's logic; the approval gate
```

## Limits

- The terminal frontend reads the keyboard from the terminal it is started in, else `/dev/tty`: macOS / Linux.
  with stdin closed): macOS / Linux.
- pi's dialogs that cross: `select`, `confirm`, `input`, `editor` (an input
  with a prefill) and `notify`. pi's TUI-only UI (custom components, widgets) does not cross. DSH's
  React web client (its `dsh-client-ui-*` plugins) runs only on DSH's own
  Host; what crosses from DSH is its approvals, `ask_user_question` and tool
  cards.
