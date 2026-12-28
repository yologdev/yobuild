// Runs pi extensions as one yoagent plugin (yoagent-plugins' protocol, on
// its Node SDK): yobuild's builder starts this file once per pi plugin of a
// manifest (design §19, step D).
//
//   node --import <sdk>/node/register.mjs pi-host.mjs <config.json>
//
// The pi adapter beside it (`pi-extensions-adapter.ts`, moved here from
// yoagent-rutis, unchanged) was written as a rutis plugin: it asks its
// context for the `yoagent` service and registers one handler there. This
// file is that context and that service, and nothing else of rutis: the
// handler's methods become the plugin's hooks and tools, and the host
// services the adapter looks up (`pi-host-ui`, `pi-host-approval`,
// `pi-host-session`) become calls of yobuild's host functions.
//
// The config file: `{ name, adapter, config, load? }` — the plugin's name,
// the adapter's file, the adapter's own config (`extensions`, `cwd`, …),
// and, for a plugin that may need its host while it loads, a word to load
// on (below, "Loading").
//
// Loading. The adapter loads the extensions and fires pi's `session_start`
// as it is applied, and only then knows which hooks it has. A plugin calls
// its host only while it answers a request, so:
// - without `load`, the adapter is applied before `initialize` is answered,
//   which then declares exactly its hooks; an extension reaches no host
//   service in `session_start` (nobody is there to ask yet anyway);
// - with `load` (a plugin granted the gate: `pi.exec` in `session_start`
//   is judged), `initialize` declares every hook, and the adapter is
//   applied in the `input` request whose text is that word — yobuild sends
//   it in a run of its own as it starts the plugin; a refusal's reason is
//   why it did not load.

import { AsyncLocalStorage } from "node:async_hooks";
import { readFileSync } from "node:fs";
import { registerHooks } from "node:module";
import { pathToFileURL } from "node:url";
import { definePlugin, log } from "yoagent-plugin";

// Standard output is the protocol's: what an extension prints goes to
// standard error.
console.log = console.info = console.debug = (...args) => console.error(...args);

const compat = new URL("./rutis-compat.mjs", import.meta.url).href;
registerHooks({
  resolve(specifier, context, next) {
    if (specifier === "@arcships/rutis") return { url: compat, shortCircuit: true };
    return next(specifier, context);
  },
});

// `tools: true` (a package the agent loaded itself): its tools only, listed
// once as it starts and offered for the session; no hook, no host service.
const { name, adapter, config, load, tools: toolsOnly } = JSON.parse(readFileSync(process.argv[2], "utf8"));

// The request being answered: its host calls are that request's (they end
// with it). Code that runs outside any request — a timer an extension set
// as it loaded — has none, and is told the service is not there.
//
// A host call ends with the request it was made in, and pi sends some
// without waiting (`pi.sendUserMessage`): a request's answer waits for the
// calls made while it was answered (`open`).
const answering = new AsyncLocalStorage();
// Outside a request (pi's observer events — `agent_end`, `turn_end` —, a
// run's end, an extension's own timer) a call goes through the last
// finished request's way to the host: the host takes a call whose request
// is over, and ends it with the plugin — while one still being answered
// would end the call with its answer. Only before any has finished is one
// in progress used; before the first request there is none.
let last; // the last finished request's context
let begun; // the last request begun
const outside = () => last?.host ?? begun?.host;
const host = () => answering.getStore()?.context.host ?? outside();
const granted = (fn) => host()?.functions.includes(fn) === true;
const call = async (fn, args, source) => {
  const store = answering.getStore();
  const through = store?.context.host ?? outside();
  if (!through) throw new Error(`${fn}: the host cannot be called before its first request (as the extensions load)`);
  const calling = through.call(fn, args, source ? { source } : undefined);
  store?.open.add(calling);
  try {
    return (await calling).value;
  } finally {
    store?.open.delete(calling);
  }
};

// The host services the adapter looks up, each there when its function was
// granted.
const SERVICES = {
  "pi-host-ui": () =>
    granted("ui.request") && {
      request: (request, timeoutMs) => call("ui.request", { request, timeoutMs: timeoutMs ?? null }),
      withdraw: (key) => call("ui.withdraw", { key }),
    },
  "pi-host-approval": () =>
    granted("approval.judge") && {
      judge: (argv, cwd) => call("approval.judge", cwd == null ? { argv } : { argv, cwd }),
      ask: (question, details, file) => call("approval.ask", { question, details: details ?? null }, file),
    },
  "pi-host-session": () =>
    granted("session.wake") && {
      wake: (text, file) => call("session.wake", { text }, file),
    },
};

let early = []; // log lines, until the host listens
let registered; // { name, handler, options }
const cleanups = [];
const yoagent = {
  register(handlerName, handler, options = {}) {
    if (registered) throw new Error("one handler per process");
    registered = { name: handlerName, handler, options };
    return () => {};
  },
  // What the adapter says as it loads comes before the host listens: kept
  // until it has taken the plugin into use.
  async log(level, message, context) {
    const line = [String(message), level, context?.run_id ? { runId: context.run_id } : undefined];
    if (early && !load) early.push(line);
    else log(...line);
  },
};
const ctx = {
  use(service) {
    if (service === "yoagent") return yoagent;
    throw new Error(`service ${service} is not provided`);
  },
  get(service) {
    if (service === "yoagent") return yoagent;
    return SERVICES[service]?.() || undefined;
  },
  effect(cleanup) {
    cleanups.push(cleanup);
    return () => {};
  },
};

// A load that fails (an extension that throws, a tool the adapter refuses)
// is the answer to `initialize`: said by the host as why it did not start.
let failure;
let handler; // the adapter's, once it is applied
let options = {};
const apply = async () => {
  const spec = (await import(pathToFileURL(adapter).href)).default;
  await spec.apply(ctx, config);
  if (!registered) throw new Error("the pi adapter registered no handler");
  ({ handler, options } = registered);
};
if (!load) {
  try {
    await apply();
  } catch (error) {
    failure = error instanceof Error ? error : new Error(String(error));
  }
}
const said = () => {
  for (const line of early ?? []) log(...line);
  early = undefined;
};
if (failure) {
  definePlugin({
    name,
    onInitialize() {
      said();
      throw failure;
    },
  });
  // (The host ends a plugin that refuses to start.)
  await new Promise(() => {});
}
// With `load`: the runs that began before the adapter was applied (the
// loading run) are not the adapter's.
const before = new Set();

const runs = new Map(); // run_id -> RunInfo
const info = (params) =>
  runs.get(params.run_id) ?? { run_id: params.run_id, label: null, depth: 0, delegated_by: null, parent_run_id: null };
const during = (context, work) => {
  begun = context;
  const store = { context, open: new Set() };
  return answering.run(store, async () => {
    try {
      return await work();
    } finally {
      while (store.open.size > 0) await Promise.allSettled([...store.open]);
      last = context;
    }
  });
};
const text = (content) =>
  (content ?? [])
    .filter((block) => block.type === "text")
    .map((block) => block.text)
    .join("");
// The conversation as `before_tool` needs it. The adapter's `message_end`
// handlers judge the message that makes a call before the call runs, from
// the messages the bridge gave with it; the plugin protocol gives
// `before_tool` none. So, for an adapter that asked for messages: the last
// model request's, plus the assistant message that makes the call, taken
// from its `messageEnd` event. Events and requests are not ordered, so the
// call waits for that event (`CALLING_WAIT`), and is denied without it: a
// policy that cannot see the message does not let its call run.
const CALLING_WAIT = 5000;
const LLM_ROLES = new Set(["user", "assistant", "toolResult"]);
// (The host's own custom messages never reach the model: left out, as the
// bridge left them out.)
const llm = (messages) => messages.filter((message) => LLM_ROLES.has(message?.role));
const talks = new Map(); // run_id -> { messages, calling: Map<call id, message>, waiting: Map<call id, fn> }
const talk = (runId) => {
  let entry = talks.get(runId);
  if (!entry) talks.set(runId, (entry = { messages: [], calling: new Map(), waiting: new Map() }));
  return entry;
};
const ended = (runId, message) => {
  if (message?.role !== "assistant" || !Array.isArray(message.content)) return;
  const entry = talk(runId);
  for (const block of message.content) {
    if (block?.type !== "toolCall" || typeof block.id !== "string") continue;
    entry.calling.set(block.id, message);
    entry.waiting.get(block.id)?.();
  }
};
const callingMessages = async (params, signal) => {
  const entry = talk(params.run_id);
  const id = params.call.id;
  if (!entry.calling.has(id)) {
    await new Promise((resolve) => {
      const done = () => {
        clearTimeout(timer);
        signal?.removeEventListener("abort", done);
        entry.waiting.delete(id);
        resolve();
      };
      const timer = setTimeout(done, CALLING_WAIT);
      signal?.addEventListener("abort", done, { once: true });
      entry.waiting.set(id, done);
    });
  }
  const message = entry.calling.get(id);
  return message ? [...entry.messages, message] : undefined;
};
const toolCall = (params, context) => ({
  ...info(params),
  tool: params.call.name,
  call_id: params.call.id,
  args: params.call.arguments ?? {},
  user_request: params.user_request?.text ?? null,
  latest_user_text: params.latest_user_text ?? null,
  signal: context.signal,
});
const toolResult = (out) => {
  if (out == null) return { content: [] };
  if (typeof out === "string") return out;
  const result = { content: out.content ?? [{ type: "text", text: out.text ?? "" }], is_error: out.is_error === true };
  if (out.details !== undefined) result.details = out.details;
  return result;
};
/** A run's tools as the SDK takes them: each executed by the handler. */
const tools = (specs, run) =>
  specs.map((tool) => ({
    name: tool.name,
    description: tool.description ?? "",
    parameters: tool.parameters ?? { type: "object", properties: {} },
    ...(tool.source ? { source: tool.source } : {}),
    execute: (args, context) =>
      during(context, async () =>
        toolResult(
          await handler.call_tool({
            ...run,
            tool: tool.name,
            call_id: context.callId ?? "",
            args: args ?? {},
            user_request: null,
            latest_user_text: null,
            signal: context.signal,
          }),
        ),
      ),
  }));

const hooks = {};
if (load || handler.on_input)
  hooks.input = (params, context) =>
    during(context, async () => {
      if (!handler) {
        // The loading run's input: the adapter applied now, its host there.
        if (params.text !== load) return { decision: "reject", reason: "the pi extensions are not loaded yet" };
        try {
          await apply();
        } catch (error) {
          return { decision: "reject", reason: String(error?.message ?? error) };
        }
        return { decision: "pass" };
      }
      if (!handler.on_input) return { decision: "pass" };
      const verdict = await handler.on_input({ ...info(params), text: params.text, signal: context.signal });
      return verdict?.reject !== undefined ? { decision: "reject", reason: verdict.reject } : { decision: "pass" };
    });
if (load || handler.before_model)
  hooks.beforeModel = (params, context) =>
    during(context, async () => {
      if (!handler?.before_model) return { decision: "continue" };
      if (params.messages) {
        const entry = talk(params.run_id);
        entry.messages = llm(params.messages);
        // A new turn: its calls wait for its own message, though an id is
        // one an earlier turn used (some providers number calls per turn).
        entry.calling.clear();
      }
      const verdict = await handler.before_model({
        ...info(params),
        model: params.model,
        user_request: params.user_request?.text ?? null,
        latest_user_text: params.user_request?.latest ?? null,
        tools: params.tools ?? [],
        ...(params.messages ? { messages: llm(params.messages) } : {}),
        signal: context.signal,
      });
      if (typeof verdict === "string") return { decision: "note", text: verdict };
      if (verdict?.note !== undefined) return { decision: "note", text: verdict.note };
      if (verdict?.stop !== undefined) return { decision: "stop", reason: verdict.stop };
      return { decision: "continue" };
    });
if (load || handler.before_tool)
  hooks.beforeTool = (params, context) =>
    during(context, async () => {
      // (Never without the adapter: a policy that cannot answer denies.)
      if (!handler) return { decision: "deny", reason: "the pi extensions are not loaded" };
      if (!handler.before_tool) return { decision: "allow" };
      const call = toolCall(params, context);
      if (options.messages) {
        const messages = await callingMessages(params, context.signal);
        if (!messages)
          return {
            decision: "deny",
            reason: "the message making this call did not reach the pi extensions that judge messages (message_end): not run unjudged",
          };
        call.messages = messages;
      }
      const verdict = await handler.before_tool(call);
      if (verdict?.deny !== undefined) return { decision: "deny", reason: verdict.deny };
      if (verdict?.args !== undefined) return { decision: "modify", arguments: verdict.args };
      return { decision: "allow" };
    });
if (load || handler.after_tool)
  hooks.afterTool = (params, context) =>
    during(context, async () => {
      if (!handler?.after_tool) return {};
      const output = {
        text: text(params.output.content),
        content: params.output.content ?? [],
        details: params.output.details ?? null,
        is_error: params.output.is_error === true,
      };
      const edit = await handler.after_tool(toolCall(params, context), output);
      if (!edit) return {};
      const changed = {};
      if (edit.content !== undefined) changed.content = edit.content;
      else if (edit.text !== undefined) changed.content = [{ type: "text", text: edit.text }];
      if (edit.details !== undefined) changed.details = edit.details;
      if (edit.is_error !== undefined) changed.is_error = edit.is_error;
      return changed;
    });
if (load || handler.on_stop)
  hooks.stop = (params, context) =>
    during(context, async () => {
      if (!handler?.on_stop) return { decision: "accept" };
      const verdict = await handler.on_stop({
        ...info(params),
        answer: params.answer,
        continues: params.continues,
        stop_reason: params.stop_reason,
        ...(params.messages ? { messages: llm(params.messages) } : {}),
        signal: context.signal,
      });
      if (verdict?.continue !== undefined) return { decision: "continue", text: verdict.continue };
      if (verdict?.fail !== undefined) return { decision: "fail", reason: verdict.fail };
      return { decision: "accept" };
    });
// Events: the adapter's own (the types it asked for), and `messageEnd` for
// `before_tool`'s messages (above).
const CALLING = "messageEnd";
if (load || handler.on_event || options.messages)
  hooks.event = async (params) => {
    const type = params.event?.type;
    if (type === CALLING) ended(params.run_id, params.event.message);
    if (!handler?.on_event) return;
    if (options.events && !options.events.includes(type)) return;
    await handler.on_event({ ...params.event, run: info(params) });
  };
const events = () => {
  if (load) return undefined; // all: what the adapter will ask for is not known yet
  const wanted = new Set(handler.on_event ? (options.events ?? []) : []);
  if (handler.on_event && !options.events) return undefined;
  if (options.messages) wanted.add(CALLING);
  return [...wanted];
};

// The SDK exits when the host closes its end: the extensions' own shutdown
// (pi's `session_shutdown`) runs first, within a bound.
const exit = process.exit.bind(process);
let leaving = false;
process.exit = (code) => {
  if (leaving) return;
  leaving = true;
  const bound = setTimeout(() => exit(code), 7000);
  (async () => {
    for (const cleanup of cleanups.reverse()) {
      try {
        await cleanup?.();
      } catch (error) {
        console.error(`pi-host: ${error?.message ?? error}`);
      }
    }
    clearTimeout(bound);
    exit(code);
  })();
};

const idle = new AbortController();
if (toolsOnly) {
  // One stand-in run for the session: the adapter runs the tools a run was
  // offered, and its own `tool_call` handlers judge its own calls.
  const run = { run_id: `loaded-${name}`, label: null, depth: 0, delegated_by: null, parent_run_id: null };
  let listed;
  try {
    listed = tools((await handler.tools?.({ ...run, signal: idle.signal })) ?? [], run);
  } catch (error) {
    failure = error instanceof Error ? error : new Error(String(error));
  }
  const refusal = (why) => ({ content: [{ type: "text", text: why }], is_error: true });
  definePlugin({
    name,
    tools: (listed ?? []).map((tool) => ({
      ...tool,
      // The package's own policies (`tool_call`) judge its own calls, as
      // they would in a run: nobody else asks them here.
      execute: (args, context) =>
        during(context, async () => {
          said();
          const call = {
            ...run,
            tool: tool.name,
            call_id: context.callId ?? "",
            args: args ?? {},
            user_request: null,
            latest_user_text: null,
            signal: context.signal,
          };
          if (handler.before_tool) {
            if (options.messages)
              return refusal(
                "not run: this package judges calls by the conversation (message_end), which a loaded package is not given",
              );
            const verdict = await handler.before_tool(call);
            if (verdict?.deny !== undefined) return refusal(`Tool call denied: ${verdict.deny}`);
            if (verdict?.args !== undefined) call.args = verdict.args;
          }
          return toolResult(await handler.call_tool(call));
        }),
    })),
    onInitialize() {
      // What the adapter said as it loaded: now, not at the first call.
      said();
      if (failure) throw failure;
    },
  });
  await new Promise(() => {});
}
definePlugin({
  name,
  hooks,
  // (With `load`, what the adapter will want is not known yet: all of it.)
  ...(load || options.messages ? { messages: true } : {}),
  ...(events() ? { events: events() } : {}),
  async onRunStart(params) {
    // What the adapter said as it loaded, before `initialize` was answered:
    // sent with the first request after it, since the host names a line's
    // plugin from that answer, and reads the two apart.
    said();
    const run = {
      run_id: params.run_id,
      label: params.label ?? null,
      depth: params.depth ?? 0,
      delegated_by: params.delegated_by ?? null,
      parent_run_id: params.parent_run_id ?? null,
    };
    if (!handler) {
      before.add(run.run_id);
      return { tools: [] };
    }
    runs.set(run.run_id, run);
    const specs = (await handler.tools?.({ ...run, signal: idle.signal })) ?? [];
    return { tools: tools(specs, run) };
  },
  async onRunEnd(params) {
    if (before.delete(params.run_id)) return;
    const run = info(params);
    try {
      await handler.finish?.({
        ...run,
        end: params.outcome,
        ...(params.reason ? { reason: params.reason } : {}),
        stop_reason: null,
        signal: idle.signal,
      });
    } finally {
      talks.delete(params.run_id);
      runs.delete(params.run_id);
    }
  },
});

