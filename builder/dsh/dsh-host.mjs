// Runs DSH plugins as one yoagent plugin (yoagent-plugins' protocol, on its
// Node SDK): yobuild's builder starts this file once for all the DSH
// plugins of a manifest (design §19, step F).
//
//   node --import <sdk>/node/register.mjs dsh-host.mjs <start file>
//
// A DSH plugin is a Cordis plugin: it asks its Cordis context for services
// other plugins provide (`tools`, `systemPrompt`, …). This file is that
// context's host and nothing more: it makes one Cordis context with the
// Cordis of the DSH folder, loads the rows it was given into it — DSH's own
// base packages, the plugins' rows, and the DSH adapter
// (`dsh-tools-adapter.ts`, unchanged), which turns DSH's tool registry into
// one handler — and serves that handler as the plugin's hooks and tools.
// The host services the rows inject (`yoagent`, `ui`, `host_session`,
// `host_workspace`) are provided here as calls of yobuild's host functions.
//
// The start file: `{ name, dir, rows: [{ id, name, config }], wait, needs }` — the
// plugin's name, the DSH folder (where the rows' packages and Cordis
// resolve), the rows in the order they load (a row's `name` a package's or
// a file's path; `host: true` on the DSH host's own row), how long rows may wait for the services they inject
// before the start is refused (milliseconds), and the services that must
// exist once they started (`[{ row, service }]`).
//
// A row that waits for a service nobody provides reads as loaded to
// Cordis, and its tools never come: so, before `initialize` is answered,
// every row must have started. One that has not is the start's refusal,
// naming the services it waits for: `DSH_WAITING <json>` (read by yobuild,
// which says it with what to do).

import { AsyncLocalStorage } from "node:async_hooks";
import { readFileSync } from "node:fs";
import { createRequire, registerHooks } from "node:module";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { definePlugin, log } from "yoagent-plugin";

// Standard output is the protocol's: what a plugin prints goes to standard
// error.
console.log = console.info = console.debug = (...args) => console.error(...args);

// The adapter and the host shims were written as rutis plugins:
// `definePlugin` only describes one; this file runs it.
const LEAF = Symbol.for("yobuild.dsh.leaf");
globalThis[Symbol.for("yobuild.dsh.definePlugin")] = (spec) => ({ ...spec, [LEAF]: true });
const compat = `data:text/javascript,export const definePlugin = globalThis[Symbol.for("yobuild.dsh.definePlugin")];`;
registerHooks({
  resolve(specifier, context, next) {
    if (specifier === "@arcships/rutis") return { url: compat, shortCircuit: true };
    return next(specifier, context);
  },
});

// `tools: true` (a package the agent loaded itself): its tools only, listed
// once as it starts; no dialogs and no host service is there for its rows.
const {
  name,
  dir,
  rows,
  wait,
  loading,
  needs = [],
  tools: toolsOnly,
} = JSON.parse(readFileSync(process.argv[2], "utf8"));

// One plugin's stray rejection must not end every DSH plugin: said, and
// the process goes on (an exception still ends it, as it must).
process.on("unhandledRejection", (reason) => {
  const text = `[dsh] a DSH plugin's promise was rejected and nobody handled it: ${reason?.stack ?? reason}`;
  if (early) early.push([text, "error", undefined]);
  else log(text, "error");
});

// ---- the host, as the rows reach it ---------------------------------------

// The request being answered: its host calls are that request's. Outside
// one (a timer, an event a row listens for) a call goes through the last
// request's way to the host, which serves a call whose request is over.
const answering = new AsyncLocalStorage();
let last;
const call = async (fn, args) => {
  const store = answering.getStore();
  const through = store?.context.host ?? last?.host;
  if (!through) throw new Error(`${fn}: the host cannot be called before its first request (as the plugins load)`);
  const calling = through.call(fn, args);
  store?.open.add(calling);
  try {
    return (await calling).value;
  } finally {
    store?.open.delete(calling);
  }
};
const during = (context, work) => {
  last = context;
  const store = { context, open: new Set() };
  return answering.run(store, async () => {
    try {
      return await work();
    } finally {
      while (store.open.size > 0) await Promise.allSettled([...store.open]);
    }
  });
};

let early = []; // log lines, until the host listens
// The handlers the rows registered: the DSH adapter's, and any a plugin
// registers itself (a Cordis plugin that injects `yoagent`). A handler
// here offers tools and may add to a request; one that judges calls,
// checks input or reads events is a plugin of its own (`plugin = …`), and
// is refused as it registers — never left out unsaid.
const SERVED = new Set(["tools", "call_tool", "before_model", "finish"]);
const handlers = []; // { name, handler }
/** Every method an object has, its prototypes' too (not `Object`'s). */
const methods = (value) => {
  const found = new Set();
  for (let at = value; at && at !== Object.prototype; at = Object.getPrototypeOf(at))
    for (const key of Object.getOwnPropertyNames(at))
      if (key !== "constructor" && typeof value[key] === "function") found.add(key);
  return [...found];
};
// A line beginning `[dsh-host] ` is the DSH host's own (yobuild reads its
// warnings): from any other row it is marked as a plugin's.
const HOSTS = ["[dsh-host]", "[dsh] the row "];
const logAs = (own) =>
  async function log_(level, message, context) {
    let text = String(message);
    if (!own && HOSTS.some((prefix) => text.startsWith(prefix))) text = `[dsh plugin] ${text}`;
    const line = [text, level, context?.run_id ? { runId: context.run_id } : undefined];
    if (early) early.push(line);
    else log(...line);
  };
const yoagent = {
  register(handlerName, handler, options) {
    if (handler === null || typeof handler !== "object") throw new Error(`handler \`${handlerName}\` is no object`);
    const other = methods(handler).filter((key) => !SERVED.has(key));
    if (options && typeof options === "object" && Object.keys(options).length > 0)
      throw new Error(
        `handler \`${handlerName}\` asks for ${Object.keys(options).join(", ")}: a DSH plugin's handler takes no options here`,
      );
    if (other.length > 0)
      throw new Error(
        `handler \`${handlerName}\` has ${other.join(", ")}: a DSH plugin's handler offers tools (tools, call_tool, before_model, finish); what judges or watches a run is a plugin of its own (\`plugin = "./file"\`)`,
      );
    const entry = { name: String(handlerName), handler };
    handlers.push(entry);
    return () => {
      const at = handlers.indexOf(entry);
      if (at >= 0) handlers.splice(at, 1);
    };
  },
  log: logAs(false),
};
/** `yoagent` as the DSH host's own row gets it: its lines are its own. */
const yoagentOfHost = { ...yoagent, log: logAs(true) };
/** A plugin whose `ctx.yoagent` is `service` (the context otherwise as it is). */
const withYoagent = (plugin, service) => ({
  name: plugin.name,
  inject: plugin.inject,
  apply(context, config) {
    const seen = new Proxy(context, {
      get: (target, key) => (key === "yoagent" ? service : Reflect.get(target, key, target)),
    });
    return (typeof plugin === "function" ? plugin : plugin.apply)(seen, config);
  },
});
// How many frontends are attached: asked of the host as each call starts
// (DSH's dialogs read it without waiting).
let frontends = 0;
const ui = {
  frontends: () => frontends,
  request: (request, timeoutMs) => call("ui.request", { request, timeoutMs: timeoutMs ?? null }),
  withdraw: (key) => call("ui.withdraw", { key }),
};
const hostSession = {
  info: () => call("session.info", {}),
  wake: (text) => call("session.wake", { text }),
};
const hostWorkspace = {
  cwd: () => call("workspace.cwd", {}),
};

// ---- Cordis ----------------------------------------------------------------

const require = createRequire(path.join(dir, "package.json"));
// TypeScript as the DSH runtime loaded it (enums, imports without an
// extension, a package's `.ts`): tsx, from the DSH folder. Without it,
// what Node itself strips.
try {
  const { register } = await import(pathToFileURL(require.resolve("tsx/esm/api")).href);
  register();
} catch (error) {
  early.push([`[dsh] tsx is not in ${dir}: TypeScript is loaded as Node reads it (${error?.message ?? error})`, "debug", undefined]);
}
const load = async (spec) => {
  const file = path.isAbsolute(spec) ? spec : require.resolve(spec);
  return await import(pathToFileURL(file).href);
};

/** The Cordis plugin a module declares: itself, or its default export. */
const pluginIn = (module, spec) => {
  if (typeof module.apply === "function") return module;
  const plugin = module.default;
  if (plugin?.[LEAF]) return leaf(plugin);
  if (typeof plugin === "function" || typeof plugin?.apply === "function") return plugin;
  throw new Error(`${spec} is no Cordis plugin (no \`apply\`, and no default export that is one)`);
};

/** A `definePlugin` description as a Cordis plugin: `use`, `get` and `effect` over its context. */
const leaf = (spec) => ({
  name: spec.name ?? "leaf",
  inject: spec.inject,
  apply(context, config) {
    const may = (service, list) => (list ?? []).includes(service);
    return spec.apply(
      {
        use(service) {
          if (!may(service, spec.inject)) throw new Error(`service ${service} is not declared (\`inject\`)`);
          const value = context.get(service);
          if (value === undefined) throw new Error(`service ${service} is not available`);
          return value;
        },
        get(service) {
          if (!may(service, spec.inject) && !may(service, spec.optional))
            throw new Error(`service ${service} is not declared (\`inject\` or \`optional\`)`);
          return context.get(service);
        },
        provide: (service, value) => context.provide(service, value),
        effect: (cleanup) => context.effect(() => cleanup),
        on: (...args) => context.on(...args),
      },
      config,
    );
  },
});

/** What a plugin injects, by name. */
const injects = (plugin) => {
  const inject = plugin?.inject;
  if (Array.isArray(inject)) return inject;
  return inject && typeof inject === "object" ? Object.keys(inject) : [];
};

let failure;
let ctx;
let leaving = false;
const loaded = []; // { id, plugin, fiber }
try {
  const { Context } = await load("@deepseek-ai/cordis");
  ctx = new Context();
  ctx.provide("yoagent", yoagent);
  if (!toolsOnly) {
    ctx.provide("ui", ui);
    ctx.provide("host_session", hostSession);
    ctx.provide("host_workspace", hostWorkspace);
  }
  // What Cordis catches and only logs (a listener or an effect that threw,
  // a row that failed later): to the host's log.
  ctx.logger?.exporter?.({
    colors: 0,
    levels: { default: 2 },
    export: (message) => {
      try {
        if (message.type !== "error" && message.type !== "warn") return;
        const level = message.type;
        const text = `[dsh] cordis ${message.name}: ${ctx.logger(message.name).constructor.format({ colors: 0 }, message)}`;
        if (early) early.push([text, level, undefined]);
        else log(text, level);
      } catch {}
    },
  });
  for (const row of rows) {
    let plugin;
    try {
      plugin = pluginIn(await load(row.name), row.name);
    } catch (error) {
      throw new Error(`\`${row.id}\` could not be loaded (${row.name}): ${error?.message ?? error}`);
    }
    const applied = row.host ? withYoagent(plugin, yoagentOfHost) : plugin;
    let fiber;
    try {
      fiber = ctx.plugin(applied, row.config ?? {});
    } catch (error) {
      throw new Error(`\`${row.id}\` failed as it started: ${error?.message ?? error}`);
    }
    loaded.push({ id: row.id, plugin, fiber });
  }
  // Every row started, or why not. Cordis: 0 pending (it waits for what it
  // injects), 1 loading (its `apply` runs), 2 active, 3 failed. A row
  // pending after `wait` with nothing else still loading waits for a
  // service nobody here provides; one loading is given `loading`.
  const state = (entry) => entry.fiber.state;
  const begun = Date.now();
  let quiet = Date.now(); // when a row last changed state
  let before = loaded.map(state).join();
  for (;;) {
    const now = loaded.map(state).join();
    if (now !== before) [before, quiet] = [now, Date.now()];
    if (loaded.some((entry) => state(entry) === 3)) break;
    if (loaded.every((entry) => state(entry) === 2)) break;
    const busy = loaded.some((entry) => state(entry) === 1);
    if (busy ? Date.now() - begun > (loading ?? 60000) : Date.now() - quiet > (wait ?? 4000)) break;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  const failed = loaded.find((entry) => state(entry) === 3);
  if (failed) {
    const error = await Promise.resolve(failed.fiber).then(
      () => failed.fiber._error,
      (error) => error,
    );
    // (A row's own words never read as this host's `DSH_WAITING` list.)
    const why = String(error?.message ?? error ?? "Cordis gives no reason").replaceAll("DSH_WAITING", "DSH-WAITING");
    throw new Error(`\`${failed.id}\` failed as it started: ${why}`);
  }
  const slow = loaded.find((entry) => state(entry) === 1);
  if (slow) throw new Error(`\`${slow.id}\` was still starting after ${Math.round((Date.now() - begun) / 1000)} s`);
  const waiting = loaded
    .filter((entry) => state(entry) !== 2)
    .map((entry) => ({
      id: entry.id,
      missing: injects(entry.plugin).filter((service) => ctx.get(service) === undefined),
    }));
  const unnamed = waiting.find((entry) => entry.missing.length === 0);
  if (unnamed) throw new Error(`\`${unnamed.id}\` did not start, and Cordis does not say what it waits for`);
  if (waiting.length > 0) throw new Error(`DSH_WAITING ${JSON.stringify(waiting)}`);
  // A row that leaves the running state later: said (nothing restarts it).
  ctx.on("internal/status", (fiber) => {
    const entry = loaded.find((entry) => entry.fiber === fiber);
    if (entry && fiber.state !== 2 && !leaving)
      log(`[dsh] the row ${entry.id} is no longer running (Cordis state ${fiber.state}): its tools and services are gone until yobuild starts again`, "error");
  });
  // A service yobuild counts on (the DSH host's) that its row, though
  // started, did not provide: said as that row waiting for nothing.
  const lacking = needs.filter(({ service }) => ctx.get(service) === undefined).map(({ row }) => ({ id: row, missing: [] }));
  if (lacking.length > 0) throw new Error(`DSH_WAITING ${JSON.stringify(lacking)}`);
  if (handlers.length === 0) throw new Error("the DSH adapter registered no handler");
} catch (error) {
  failure = error instanceof Error ? error : new Error(String(error));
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
// ---- the handler as hooks and tools ---------------------------------------

const runs = new Map(); // run_id -> RunInfo
const info = (params) =>
  runs.get(params.run_id) ?? { run_id: params.run_id, label: null, depth: 0, delegated_by: null, parent_run_id: null };
const toolResult = (out) => {
  if (out == null) return { content: [] };
  if (typeof out === "string") return out;
  const result = { content: out.content ?? [{ type: "text", text: out.text ?? "" }], is_error: out.is_error === true };
  if (out.details !== undefined) result.details = out.details;
  return result;
};
let unasked = false;
const attached = async () => {
  try {
    frontends = Number(await call("ui.frontends", {})) || 0;
  } catch (error) {
    frontends = 0;
    if (!unasked) log(`[dsh] whether anyone is there could not be asked (${error?.message ?? error}): DSH's dialogs take it that nobody is`, "warn");
    unasked = true;
  }
};
/** A handler's tools for a run as the SDK takes them: each executed by that handler. */
const tools = (handler, specs, run) =>
  specs.map((tool) => ({
    name: tool.name,
    description: tool.description ?? "",
    parameters: tool.parameters ?? { type: "object", properties: {} },
    execute: (args, context) =>
      during(context, async () => {
        if (!toolsOnly) await attached();
        return toolResult(
          await handler.call_tool({
            ...run,
            tool: tool.name,
            call_id: context.callId ?? "",
            args: args ?? {},
            user_request: null,
            latest_user_text: null,
            signal: context.signal,
          }),
        );
      }),
  }));

// (Declared whether or not a handler has it now: one may register later.)
const hooks = {
  beforeModel: (params, context) =>
    during(context, async () => {
      const notes = [];
      for (const { handler } of [...handlers]) {
        if (!handler.before_model) continue;
        const verdict = await handler.before_model({
          ...info(params),
          model: params.model,
          user_request: params.user_request?.text ?? null,
          latest_user_text: params.user_request?.latest ?? null,
          tools: params.tools ?? [],
          signal: context.signal,
        });
        if (typeof verdict === "string") notes.push(verdict);
        else if (verdict?.note !== undefined) notes.push(verdict.note);
        else if (verdict?.stop !== undefined) return { decision: "stop", reason: verdict.stop };
      }
      return notes.length > 0 ? { decision: "note", text: notes.join("\n\n") } : { decision: "continue" };
    }),
};

// The SDK exits when the host closes its end: the rows' own disposal (a
// session log's last write) runs first, within a bound.
const exit = process.exit.bind(process);
process.exit = (code) => {
  if (leaving) return;
  leaving = true;
  const bound = setTimeout(() => exit(code), 7000);
  (async () => {
    for (const entry of loaded.reverse()) {
      try {
        await entry.fiber.dispose?.();
      } catch (error) {
        console.error(`dsh-host: ${entry.id}: ${error?.message ?? error}`);
      }
    }
    clearTimeout(bound);
    exit(code);
  })();
};

const idle = new AbortController();
if (toolsOnly) {
  // One stand-in run for the session. A row's `apply` may still be
  // registering its tools as the adapter's handler appears: a moment.
  await new Promise((resolve) => setTimeout(resolve, 500));
  const run = { run_id: `loaded-${name}`, label: null, depth: 0, delegated_by: null, parent_run_id: null };
  const listed = [];
  let unlisted;
  try {
    for (const { handler } of [...handlers])
      listed.push(...tools(handler, (await handler.tools?.({ ...run, signal: idle.signal })) ?? [], run));
  } catch (error) {
    unlisted = error instanceof Error ? error : new Error(String(error));
  }
  definePlugin({
    name,
    tools: listed.map((tool) => ({
      ...tool,
      execute: (args, context) => {
        said();
        return tool.execute(args, context);
      },
    })),
    onInitialize() {
      // What the rows said as they loaded: now, not at the first call.
      said();
      if (unlisted) throw unlisted;
    },
  });
  await new Promise(() => {});
}
definePlugin({
  name,
  hooks,
  async onRunStart(params) {
    said();
    const run = {
      run_id: params.run_id,
      label: params.label ?? null,
      depth: params.depth ?? 0,
      delegated_by: params.delegated_by ?? null,
      parent_run_id: params.parent_run_id ?? null,
    };
    runs.set(run.run_id, run);
    // Each handler's tools; a name two offer is the first one's.
    const all = [];
    const names = new Set();
    for (const { name: handlerName, handler } of [...handlers]) {
      // One handler's failure costs the run its tools, not every plugin's.
      let specs;
      try {
        specs = (await handler.tools?.({ ...run, signal: idle.signal })) ?? [];
      } catch (error) {
        log(`[dsh] the tools of handler ${handlerName} are left out of this run: ${error?.message ?? error}`, "warn");
        continue;
      }
      const fresh = specs.filter((tool) => {
        if (!names.has(tool.name)) return names.add(tool.name);
        log(`[dsh] the tool ${tool.name} of handler ${handlerName} is left out: another handler offers one of that name`, "warn");
        return false;
      });
      all.push(...tools(handler, fresh, run));
    }
    return { tools: all };
  },
  async onRunEnd(params) {
    const run = info(params);
    try {
      for (const { handler } of [...handlers]) {
        await handler.finish?.({
          ...run,
          end: params.outcome,
          ...(params.reason ? { reason: params.reason } : {}),
          ...(params.reason && params.outcome === "failed" ? { error: params.reason } : {}),
          stop_reason: null,
          signal: idle.signal,
        });
      }
    } finally {
      runs.delete(params.run_id);
    }
  },
});
