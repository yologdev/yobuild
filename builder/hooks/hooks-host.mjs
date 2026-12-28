// yobuild's hooks adapter (design §19, step E): one plugin that runs other
// agents' hook scripts, unchanged.
//
//   node --import <sdk>/node/register.mjs hooks-host.mjs <hooks file> <name>
//
// A hook script is a command that gets one JSON object on its standard
// input and answers with its exit code and, optionally, JSON on its
// standard output. The hooks file is the settings shape those agents
// share:
//
//   { "hooks": { "PreToolUse": [ { "matcher": "Bash",
//       "hooks": [ { "type": "command", "command": "./check.sh", "timeout": 30 } ] } ] } }
//
// What is run, and as which of yoagent's hooks:
//
//   PreToolUse        before_tool   allow, deny, ask the owner, new arguments
//   PostToolUse       after_tool    what it says is added to the tool's result
//   UserPromptSubmit  input         block; what it adds reaches the model as a note
//   Stop              stop          block: the agent goes on, told why
//
// Every other event, and every hook that is not a command, has no place in
// yoagent: listed once, as it starts, and not run.
//
// Where this adapter is stricter than the agents the scripts were written
// for: a PreToolUse hook that fails — it cannot be started, it runs out of
// time, it exits with anything but 0 or 2 — denies the call. A policy that
// cannot answer does not allow.
import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { definePlugin, log } from "yoagent-plugin";

const [file, name = "hooks"] = process.argv.slice(2);
const EVENTS = ["PreToolUse", "PostToolUse", "UserPromptSubmit", "Stop"];
const TIMEOUT = 600; // seconds, the shared default
const OUTPUT_MAX = 1024 * 1024; // of a hook's stdout and of its stderr, each

// ---- the hooks file ------------------------------------------------------

/** The file's groups by event, and what of it has no place here. */
export function read(text) {
  const settings = JSON.parse(text);
  const given = settings?.hooks;
  if (given === null || typeof given !== "object" || Array.isArray(given))
    throw new Error("no `hooks` object (an event's name, then its hooks)");
  const groups = {};
  const ignored = [];
  for (const [event, list] of Object.entries(given)) {
    if (!EVENTS.includes(event)) {
      ignored.push(`${event} hooks`);
      continue;
    }
    if (!Array.isArray(list)) throw new Error(`hooks.${event} is not a list`);
    groups[event] = [];
    for (const [at, group] of list.entries()) {
      const where = `hooks.${event}[${at}]`;
      if (group === null || typeof group !== "object") throw new Error(`${where} is not an object`);
      if (group.matcher !== undefined && typeof group.matcher !== "string")
        throw new Error(`${where}.matcher is not text`);
      if (!Array.isArray(group.hooks)) throw new Error(`${where}.hooks is not a list`);
      const commands = [];
      for (const [n, hook] of group.hooks.entries()) {
        const here = `${where}.hooks[${n}]`;
        if (hook === null || typeof hook !== "object") throw new Error(`${here} is not an object`);
        if (hook.type !== "command") {
          ignored.push(`a ${event} hook of type ${JSON.stringify(hook.type)}`);
          continue;
        }
        if (typeof hook.command !== "string" || hook.command.trim() === "")
          throw new Error(`${here}.command is not a command`);
        // (The longest a hook has is the default: the host waits that long
        // for a hook's answer, and no longer.)
        if (hook.timeout !== undefined && !(typeof hook.timeout === "number" && hook.timeout > 0 && hook.timeout <= TIMEOUT))
          throw new Error(`${here}.timeout is not a number of seconds above 0, at most ${TIMEOUT}`);
        // (A hook the agent it was written for would not wait for decides
        // nothing; here every hook is waited for.)
        commands.push({ command: hook.command, timeout: hook.timeout ?? TIMEOUT });
      }
      // (A group whose matcher is no regular expression fails here, as it
      // starts, not at the first call. Only tool events match by a tool.)
      if (TOOL_EVENTS.includes(event)) {
        try {
          matches(group.matcher, "x");
        } catch (error) {
          throw new Error(`${where}.matcher: ${error.message}`);
        }
      }
      if (commands.length > 0) groups[event].push({ matcher: group.matcher, commands });
    }
    if (groups[event].length === 0) delete groups[event];
  }
  return { groups, ignored: [...new Set(ignored)] };
}

/** Whether a group's matcher takes `tool`: all, a name, a list, or a regex. */
const TOOL_EVENTS = ["PreToolUse", "PostToolUse"];

export function matches(matcher, tool) {
  if (matcher === undefined || matcher === "" || matcher === "*") return true;
  if (/^[A-Za-z0-9_\- ,|]+$/.test(matcher))
    return matcher
      .split(/[|,]/)
      .map((part) => part.trim())
      .includes(tool);
  return new RegExp(matcher).test(tool);
}

// ---- tools, as the scripts know them --------------------------------------

/** A yoagent tool call under the name and argument names hook scripts match. */
export function shared(tool, args) {
  const a = args ?? {};
  const only = (object) => Object.fromEntries(Object.entries(object).filter(([, v]) => v !== undefined));
  switch (tool) {
    case "bash":
      return { tool_name: "Bash", tool_input: only({ command: a.command, timeout: a.timeout }) };
    case "read_file":
      return { tool_name: "Read", tool_input: only({ file_path: a.path, offset: a.offset, limit: a.limit }) };
    case "write_file":
      return { tool_name: "Write", tool_input: only({ file_path: a.path, content: a.content }) };
    case "edit_file":
      return {
        tool_name: "Edit",
        tool_input: only({ file_path: a.path, old_string: a.old_text, new_string: a.new_text }),
      };
    case "list_files":
      return { tool_name: "Glob", tool_input: only({ pattern: a.pattern, path: a.path }) };
    case "search":
      return { tool_name: "Grep", tool_input: only({ pattern: a.pattern, path: a.path, glob: a.include }) };
  }
  // An MCP server's tool, `<server>__<tool>` here.
  if (tool.includes("__")) return { tool_name: `mcp__${tool}`, tool_input: a };
  return { tool_name: tool, tool_input: a };
}

/** A script's `updatedInput` back under yoagent's argument names. */
export function unshared(tool, input, args) {
  const names = {
    read_file: { file_path: "path" },
    write_file: { file_path: "path" },
    edit_file: { file_path: "path", old_string: "old_text", new_string: "new_text" },
    search: { glob: "include" },
  }[tool];
  if (!names) return input;
  // (The script saw only the arguments it knows: the others stay.)
  const back = { ...args };
  for (const [key, value] of Object.entries(input)) back[names[key] ?? key] = value;
  return back;
}

// ---- running one -----------------------------------------------------------

// The hooks running now, each a process group of its own: stopped when this
// process goes (the host ends this one's group, not theirs).
const running = new Set();
const stopAll = () => {
  for (const pid of running) {
    try {
      process.kill(-pid, "SIGKILL");
    } catch {}
  }
  running.clear();
};
process.on("exit", stopAll);
for (const signal of ["SIGTERM", "SIGHUP", "SIGINT"])
  process.on(signal, () => {
    stopAll();
    process.exit(1);
  });

/** How long a hook that has exited is given to finish writing (a child of it may hold its output open). */
const DRAIN = 200;

/** Runs `command` with `input` on its stdin: `{ code, stdout, stderr }`, or `{ failed }`. */
function run({ command, timeout }, input, signal) {
  return new Promise((resolve) => {
    let child;
    try {
      child = spawn("/bin/sh", ["-c", command], {
        cwd: process.cwd(),
        env: { ...process.env, CLAUDE_PROJECT_DIR: process.cwd() },
        stdio: ["pipe", "pipe", "pipe"],
        detached: true, // a group of its own: stopped whole
      });
    } catch (error) {
      resolve({ failed: `it could not be started: ${error.message}` });
      return;
    }
    if (child.pid !== undefined) running.add(child.pid);
    const out = { stdout: "", stderr: "" };
    let over = false; // an answer cut short is no answer
    for (const stream of ["stdout", "stderr"]) {
      // (Decoded as one text: a character split between two chunks stays whole.)
      child[stream].setEncoding("utf8");
      child[stream].on("data", (chunk) => {
        if (out[stream].length < OUTPUT_MAX) out[stream] += chunk;
        else if (stream === "stdout") over = true;
      });
    }
    let ended;
    const kill = () => {
      try {
        process.kill(-child.pid, "SIGKILL");
      } catch {
        child.kill("SIGKILL");
      }
    };
    const stop = (why) => {
      if (ended) return;
      ended = why;
      kill();
    };
    let done = false;
    const finish = (code, killedBy) => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      signal?.removeEventListener("abort", aborted);
      running.delete(child.pid);
      // (What it left behind in its group goes with it.)
      kill();
      if (ended) resolve({ failed: ended });
      else if (code === null) resolve({ failed: `it was ended by ${killedBy}` });
      else if (over) resolve({ failed: `it wrote more than ${OUTPUT_MAX} characters` });
      else resolve({ code, stdout: out.stdout, stderr: out.stderr.trim() });
    };
    const timer = setTimeout(() => stop(`it did not end within ${timeout} s`), timeout * 1000);
    const aborted = () => stop("the call was given up");
    signal?.addEventListener("abort", aborted, { once: true });
    // (Given up before it was started: no event comes for that.)
    if (signal?.aborted) aborted();
    child.on("error", (error) => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      signal?.removeEventListener("abort", aborted);
      running.delete(child.pid);
      resolve({ failed: `it could not be started: ${error.message}` });
    });
    // Its exit decides; what it wrote is read to the end, or for a moment
    // more when something it started still holds its output open.
    child.on("exit", (code, killedBy) => setTimeout(() => finish(code, killedBy), DRAIN));
    child.on("close", finish);
    // (A script that does not read its input is no failure.)
    child.stdin.on("error", () => {});
    child.stdin.end(JSON.stringify(input));
  });
}

/** An answer that began as JSON and does not read: no answer to go by. */
const UNREADABLE = { unreadable: true };

/** A hook's stdout as its JSON answer, nothing (plain text, or none), or `UNREADABLE`. */
function answer(stdout) {
  const text = stdout.trim();
  if (!text.startsWith("{")) return undefined;
  try {
    const value = JSON.parse(text);
    return value !== null && typeof value === "object" && !Array.isArray(value) ? value : UNREADABLE;
  } catch {
    return UNREADABLE;
  }
}

/** Every command of the groups that take `tool` (all, for an event without tools), run at once. */
async function all(event, tool, input, signal) {
  const commands = (found.groups[event] ?? [])
    .filter((group) => tool === undefined || matches(group.matcher, tool))
    .flatMap((group) => group.commands);
  // (One command named by two groups runs once, with the longer of its limits.)
  const byCommand = new Map();
  for (const hook of commands) {
    const same = byCommand.get(hook.command);
    if (!same || hook.timeout > same.timeout) byCommand.set(hook.command, hook);
  }
  const once = [...byCommand.values()];
  const results = await Promise.all(once.map((hook) => run(hook, input, signal)));
  return once.map((hook, at) => ({ hook, ...results[at] }));
}

const short = (command) => (command.length > 80 ? `${command.slice(0, 79)}…` : command);

// ---- the plugin ------------------------------------------------------------

let found;
try {
  found = read(readFileSync(file, "utf8"));
} catch (error) {
  found = { groups: {}, ignored: [], failure: `${file}: ${error.message}` };
}

let session; // this session's id, asked of the host once
const common = async (context, event) => {
  if (session === undefined) {
    try {
      session = (await context.host.call("session.info", {})).value?.id ?? "";
    } catch {
      session = "";
    }
  }
  return {
    session_id: session,
    transcript_path: "",
    cwd: process.cwd(),
    permission_mode: "default",
    hook_event_name: event,
  };
};

const notes = new Map(); // run_id -> what UserPromptSubmit hooks added, for the model

const hooks = {};
if (found.groups.PreToolUse)
  hooks.beforeTool = async (params, context) => {
    const call = shared(params.call.name, params.call.arguments);
    const input = { ...(await common(context, "PreToolUse")), ...call, tool_use_id: params.call.id };
    const results = await all("PreToolUse", call.tool_name, input, context.signal);
    const denied = [];
    const asked = [];
    let updated;
    for (const { hook, failed, code, stdout, stderr } of results) {
      const who = `hook \`${short(hook.command)}\``;
      if (failed !== undefined) {
        denied.push(`${who} could not judge the call (${failed}): not run unjudged`);
        continue;
      }
      const said = code === 0 ? answer(stdout) : undefined;
      if (said === UNREADABLE) {
        denied.push(`${who} could not judge the call (its answer is not the JSON it began as): not run unjudged`);
        continue;
      }
      const specific = said?.hookSpecificOutput;
      if (specific !== undefined && (specific === null || typeof specific !== "object")) {
        denied.push(`${who} could not judge the call (its hookSpecificOutput is no object): not run unjudged`);
        continue;
      }
      const own = specific ?? {};
      // (The older spelling: `decision` "block" / "approve" with `reason`;
      // any other word there is no decision, as below.)
      const decision =
        own.permissionDecision ?? { block: "deny", approve: "allow" }[said?.decision] ?? said?.decision ?? undefined;
      const reason = own.permissionDecisionReason ?? said?.reason;
      if (code === 2) denied.push(reason ?? (stderr || `${who} blocked it`));
      else if (code !== 0)
        denied.push(`${who} could not judge the call (it exited with ${code}${stderr ? `: ${stderr}` : ""}): not run unjudged`);
      else if (decision === "deny") denied.push(reason ?? `${who} denied it`);
      else if (said?.continue === false) denied.push(said.stopReason ?? `${who} stopped it`);
      else if (decision === "ask") asked.push(reason ?? `${who} asks`);
      else if (decision !== undefined && decision !== "allow" && decision !== "defer")
        denied.push(`${who} answered ${JSON.stringify(decision)}, which is no decision: not run unjudged`);
      if (own.updatedInput !== null && typeof own.updatedInput === "object" && decision !== "deny") {
        const theirs = unshared(params.call.name, own.updatedInput, params.call.arguments ?? {});
        // (Two hooks rewriting one call differently: neither is the call.)
        if (updated !== undefined && JSON.stringify(updated) !== JSON.stringify(theirs))
          denied.push(`${who} and another hook each gave the call other arguments: not run`);
        updated = theirs;
      }
    }
    // Deny first, then ask, then allow.
    if (denied.length > 0) return { decision: "deny", reason: denied.join("; ") };
    if (asked.length > 0) {
      let verdict;
      try {
        verdict = (
          await context.host.call("approval.ask", {
            question: `Run ${params.call.name}? A hook asks`,
            // (What would run: the arguments a hook gave it, when one did.)
            details: [
              ...asked,
              ...(updated ? [`A hook changed its arguments to: ${JSON.stringify(updated)}`] : []),
            ].join("\n"),
          })
        ).value;
      } catch (error) {
        return { decision: "deny", reason: `a hook asked for the owner, who could not be asked: ${error.message}` };
      }
      if (verdict !== "allow")
        return {
          decision: "deny",
          reason: verdict === "block" ? "the owner blocked it" : "a hook asked for the owner, and nobody answered",
        };
    }
    return updated ? { decision: "modify", arguments: updated } : { decision: "allow" };
  };
if (found.groups.PostToolUse)
  hooks.afterTool = async (params, context) => {
    const call = shared(params.call.name, params.call.arguments);
    const content = params.output?.content ?? [];
    const text = content
      .filter((block) => block.type === "text")
      .map((block) => block.text)
      .join("\n");
    const input = {
      ...(await common(context, "PostToolUse")),
      ...call,
      tool_response: params.output?.is_error ? text : { content: text },
      tool_use_id: params.call.id,
    };
    const added = [];
    for (const { hook, failed, code, stdout, stderr } of await all("PostToolUse", call.tool_name, input, context.signal)) {
      if (failed !== undefined) {
        log(`hook \`${short(hook.command)}\` (PostToolUse): ${failed}`, "warn");
        continue;
      }
      const said = code === 0 ? answer(stdout) : undefined;
      if (said === UNREADABLE) log(`hook \`${short(hook.command)}\` (PostToolUse): its answer is not the JSON it began as`, "warn");
      if (code === 2 && stderr) added.push(stderr);
      else if (code !== 0 && code !== 2) log(`hook \`${short(hook.command)}\` (PostToolUse) exited with ${code}: ${stderr}`, "warn");
      if (said?.decision === "block" && typeof said.reason === "string") added.push(said.reason);
      const more = said?.hookSpecificOutput?.additionalContext ?? said?.additionalContext;
      if (typeof more === "string" && more.trim() !== "") added.push(more);
    }
    // (The tool ran: what the hooks say goes after its result, for the model.)
    if (added.length === 0) return {};
    return { content: [...content, { type: "text", text: added.map((line) => `[hook] ${line}`).join("\n") }] };
  };
if (found.groups.UserPromptSubmit) {
  hooks.input = async (params, context) => {
    const input = { ...(await common(context, "UserPromptSubmit")), prompt: params.text };
    const added = [];
    for (const { hook, failed, code, stdout, stderr } of await all("UserPromptSubmit", undefined, input, context.signal)) {
      const who = `hook \`${short(hook.command)}\``;
      // (An input check that cannot answer rejects.)
      if (failed !== undefined) return { decision: "reject", reason: `${who} could not check the prompt (${failed})` };
      if (code === 2) return { decision: "reject", reason: stderr || `${who} blocked the prompt` };
      if (code !== 0)
        return { decision: "reject", reason: `${who} could not check the prompt (it exited with ${code}${stderr ? `: ${stderr}` : ""})` };
      const said = answer(stdout);
      if (said === UNREADABLE)
        return { decision: "reject", reason: `${who} could not check the prompt (its answer is not the JSON it began as)` };
      if (said?.decision === "block") return { decision: "reject", reason: said.reason ?? `${who} blocked the prompt` };
      if (said?.continue === false) return { decision: "reject", reason: said.stopReason ?? `${who} stopped it` };
      const more = said ? said.hookSpecificOutput?.additionalContext : stdout.trim();
      if (typeof more === "string" && more !== "") added.push(more);
    }
    if (added.length > 0) notes.set(params.run_id, added.join("\n"));
    return { decision: "pass" };
  };
  // What the prompt's hooks added, once, with the run's first request.
  hooks.beforeModel = async (params) => {
    const note = notes.get(params.run_id);
    if (note === undefined) return { decision: "continue" };
    notes.delete(params.run_id);
    return { decision: "note", text: note };
  };
}
if (found.groups.Stop)
  hooks.stop = async (params, context) => {
    const input = {
      ...(await common(context, "Stop")),
      stop_hook_active: (params.continues ?? 0) > 0,
      last_assistant_message: params.answer ?? "",
    };
    const reasons = [];
    for (const { hook, failed, code, stdout, stderr } of await all("Stop", undefined, input, context.signal)) {
      if (failed !== undefined) {
        log(`hook \`${short(hook.command)}\` (Stop): ${failed}`, "warn");
        continue;
      }
      const said = code === 0 ? answer(stdout) : undefined;
      if (said === UNREADABLE) log(`hook \`${short(hook.command)}\` (Stop): its answer is not the JSON it began as`, "warn");
      if (code === 2) reasons.push(stderr || `hook \`${short(hook.command)}\` asks for more`);
      else if (code !== 0) log(`hook \`${short(hook.command)}\` (Stop) exited with ${code}: ${stderr}`, "warn");
      else if (said?.decision === "block") reasons.push(said.reason ?? `hook \`${short(hook.command)}\` asks for more`);
    }
    return reasons.length > 0 ? { decision: "continue", text: reasons.join("\n") } : { decision: "accept" };
  };

// (Not when imported by a test of the parts above.)
if (file !== undefined)
  definePlugin({
    name,
    hooks,
    // A call another plugin rewrote after these hooks judged it is judged
    // again, as it will run.
    rechecksModifiedCalls: found.groups?.PreToolUse !== undefined,
    onInitialize() {
      if (found.failure) throw new Error(found.failure);
    },
    onRunStart() {
      // What of the file is not run: said once, with the first run (the
      // host names a line's plugin from `initialize`'s answer).
      if (found.ignored.length > 0) log(`[hooks] not available in yoagent, ignored: ${found.ignored.join("; ")}`);
      found.ignored = [];
      return {};
    },
    onRunEnd(params) {
      notes.delete(params.run_id);
    },
  });
