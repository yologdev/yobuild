// plugins/git-history.mjs — [[plugin]] plugin = "./plugins/git-history.mjs"
//
// One tool, `release_commits`: the commits a release would hold — those
// after the last version tag (vX.Y.Z) in HEAD's history, or after a tag
// the caller names. It only reads: git is run without a shell, with fixed
// arguments, no pager, no optional locks (so no lock file and no refreshed
// index), and with the config that runs programs or changes output off.
//
// Never print to standard output here: it is the plugin protocol's.
import { definePlugin } from "yoagent-plugin";
import { execFile } from "node:child_process";

const VERSION = /^v(\d+)\.(\d+)\.(\d+)$/;
const MAX_COMMITS = 300; // commits a call returns
const MAX_FILES = 20; // files listed per commit
const MAX_BYTES = 50_000; // the result's size
const MAX_BODY = 2_000; // characters of one commit's message body
const MAX_LISTED = 30; // tags named in a "left out" line
const KNOWN = ["since"];

const GIT = [
  "--no-pager",
  "--no-optional-locks",
  "-c", "core.fsmonitor=false",
  "-c", "core.hooksPath=/dev/null",
  "-c", "log.showSignature=false",
  "-c", "column.ui=never",
  "-c", "i18n.logOutputEncoding=UTF-8",
];

function gitEnv() {
  const env = { ...process.env, GIT_NO_LAZY_FETCH: "1", GIT_OPTIONAL_LOCKS: "0", GIT_TERMINAL_PROMPT: "0", LC_ALL: "C", LANGUAGE: "C" };
  for (const name of ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_PAGER", "GIT_EXTERNAL_DIFF"]) delete env[name];
  return env;
}

// Runs git; never rejects for an exit code: answers { code, stdout, stderr }.
function git(cwd, signal, args) {
  return new Promise((resolve, reject) => {
    execFile("git", [...GIT, ...args], { cwd, signal, env: gitEnv(), maxBuffer: 64 << 20, encoding: "utf8" },
      (error, stdout, stderr) => {
        if (error && typeof error.code !== "number") return reject(error); // not started, killed, too much output
        resolve({ code: error ? error.code : 0, stdout, stderr });
      });
  });
}

// git's own reason: its `fatal:` or `error:` line, not a `warning:` before it.
function why(result) {
  const lines = result.stderr.split("\n").map((line) => line.trim()).filter(Boolean);
  const own = lines.find((line) => /^(fatal|error):/.test(line));
  return own ?? lines[lines.length - 1] ?? `git exited with ${result.code} and said nothing`;
}

class Refusal extends Error {}
const refuse = (text) => { throw new Refusal(text); };
const failed = (text) => ({ content: [{ type: "text", text }], is_error: true });

async function ok(cwd, signal, args, what) {
  const result = await git(cwd, signal, args);
  if (result.code !== 0) refuse(`${what} failed (git: ${why(result)})`);
  return result.stdout;
}

function listed(names) {
  const shown = names.slice(0, MAX_LISTED).join(", ");
  return names.length > MAX_LISTED ? `${shown}, … and ${names.length - MAX_LISTED} more` : shown;
}

function newest(tags) {
  const key = (tag) => VERSION.exec(tag).slice(1).map(Number);
  return [...tags].sort((a, b) => {
    const [x, y] = [key(a), key(b)];
    return y[0] - x[0] || y[1] - x[1] || y[2] - x[2];
  })[0];
}

async function releaseCommits(args, ctx) {
  // The arguments are the model's: check each before it goes anywhere.
  if (args === null || args === undefined) args = {};
  if (typeof args !== "object" || Array.isArray(args)) refuse("the arguments must be an object: {} or {\"since\": \"vX.Y.Z\"}");
  const unknown = Object.keys(args).filter((key) => !KNOWN.includes(key));
  if (unknown.length > 0) {
    refuse(`unknown argument ${unknown.map((key) => JSON.stringify(key)).join(", ")}: release_commits takes only \`since\` (a version tag, vX.Y.Z), or nothing`);
  }
  const since = args.since;
  if (since !== undefined && (typeof since !== "string" || !VERSION.test(since))) {
    refuse(`not a version tag (vX.Y.Z): ${JSON.stringify(since)}. Give \`since\` a tag such as v1.2.3, or leave it out for the last version tag`);
  }

  const cwd = (await ctx.host.call("workspace.cwd")).value;
  if (typeof cwd !== "string" || cwd === "") refuse("yobuild did not say which folder the agent works in");
  const signal = ctx.signal;

  const inside = await git(cwd, signal, ["rev-parse", "--is-inside-work-tree"]);
  if (inside.code !== 0) refuse(`${cwd} is not in a git repository (git: ${why(inside)})`);

  // "No commit yet" only when git says exactly that: exit 1, nothing on stderr.
  const head = await git(cwd, signal, ["rev-parse", "--verify", "-q", "HEAD^{commit}"]);
  if (head.code === 1 && head.stderr.trim() === "") refuse("this repository has no commit yet: there is nothing to draft release notes from");
  if (head.code !== 0) refuse(`HEAD could not be read (git: ${why(head)})`);

  const shallow = (await ok(cwd, signal, ["rev-parse", "--is-shallow-repository"], "asking whether the clone is shallow")).trim() === "true";

  // Every tag, and those in HEAD's history.
  const names = (out) => out.split("\0").map((name) => name.replace(/^\n/, "")).filter(Boolean);
  const all = names(await ok(cwd, signal, ["for-each-ref", "--format=%(refname:strip=2)%00", "refs/tags"], "listing the tags"));
  const merged = new Set(names(await ok(cwd, signal, ["for-each-ref", "--merged", "HEAD", "--format=%(refname:strip=2)%00", "refs/tags"], "listing the tags in HEAD's history")));
  const versions = all.filter((tag) => VERSION.test(tag));
  const reachable = versions.filter((tag) => merged.has(tag));
  const outside = versions.filter((tag) => !merged.has(tag));
  const others = all.filter((tag) => !VERSION.test(tag));

  let from;
  if (since !== undefined) {
    if (!all.includes(since)) {
      refuse(`there is no tag ${since} in this repository. Version tags in HEAD's history: ${reachable.length > 0 ? listed(reachable) : "none"}`);
    }
    if (!merged.has(since)) {
      refuse(`the tag ${since} is not in HEAD's history (it is on another line of work), so "since ${since}" is no range of this branch. Version tags in HEAD's history: ${reachable.length > 0 ? listed(reachable) : "none"}`);
    }
    from = since;
  } else if (reachable.length > 0) {
    from = newest(reachable);
  }

  const range = from === undefined ? ["HEAD"] : [`refs/tags/${from}..HEAD`];
  const total = Number((await ok(cwd, signal, ["rev-list", "--count", ...range, "--"], "counting the commits")).trim());
  if (!Number.isInteger(total)) refuse("git's count of the commits could not be read");

  const raw = await ok(cwd, signal,
    ["log", "-z", `--max-count=${MAX_COMMITS}`, "--date=short", "--format=%H%x00%h%x00%ad%x00%s%x00%b", ...range, "--"],
    "reading the commits");
  const fields = raw.split("\0");
  if (fields[fields.length - 1] === "") fields.pop();
  // A message holds no NUL, so each commit is five fields; anything else is not read as one.
  const commits = [];
  let unread = 0;
  if (fields.length % 5 !== 0) refuse(`git's log could not be read (${fields.length} fields, not five a commit): nothing is reported rather than a wrong list`);
  for (let i = 0; i < fields.length; i += 5) {
    const [hash, short, date, subject, body] = fields.slice(i, i + 5);
    if (!/^[0-9a-f]{40,64}$/.test(hash) || !/^\d{4}-\d{2}-\d{2}$/.test(date)) { unread += 1; continue; }
    commits.push({ hash, short, date, subject, body: body.trim() });
  }

  const header = [];
  if (since !== undefined) header.push(`Range: the commits after ${from} (the tag asked for) up to HEAD.`);
  else if (from !== undefined) header.push(`Range: the commits after ${from}, the last version tag (vX.Y.Z) in HEAD's history, up to HEAD.`);
  else header.push("Range: no version tag (vX.Y.Z) in HEAD's history, so every commit of HEAD's history, from the first.");
  header.push(`Commits in the range: ${total}.`);
  if (shallow) header.push("WARNING: this is a shallow clone: it holds only part of the history and perhaps not every tag, so the range and the last version tag may be wrong. Say so.");
  if (outside.length > 0) header.push(`Version tags not in HEAD's history, not counted as the last version: ${listed(outside)}.`);
  if (others.length > 0) header.push(`Tags that are not version tags (vX.Y.Z), left out: ${listed(others)}.`);
  if (total > commits.length + unread) header.push(`CUT: only the newest ${commits.length} of ${total} commits are listed below (at most ${MAX_COMMITS} a call).`);
  if (unread > 0) header.push(`NOT READ: ${unread} commit(s) whose record could not be read are missing below.`);

  const blocks = [];
  let size = Buffer.byteLength(header.join("\n"));
  let dropped = 0;
  for (const [index, commit] of commits.entries()) {
    const lines = [`${commit.short} ${commit.date} ${commit.subject}`];
    if (commit.body !== "") {
      const body = commit.body.length > MAX_BODY ? `${commit.body.slice(0, MAX_BODY)}\n(message cut: ${commit.body.length - MAX_BODY} more characters)` : commit.body;
      lines.push(...body.split("\n").map((line) => `    ${line}`));
    }
    const tree = await git(cwd, signal, ["diff-tree", "--no-commit-id", "--name-only", "-r", "-z", "--root", "--no-ext-diff", "--no-textconv", "--no-renames", commit.hash, "--"]);
    if (tree.code !== 0) {
      lines.push(`  files: unknown (git: ${why(tree)})`);
    } else {
      const files = tree.stdout.split("\0").filter(Boolean);
      if (files.length === 0) lines.push("  files: none listed (a merge, or an empty commit)");
      else {
        const shown = files.slice(0, MAX_FILES).map((file) => JSON.stringify(file).slice(1, -1)).join(", ");
        lines.push(`  files: ${shown}${files.length > MAX_FILES ? `, … and ${files.length - MAX_FILES} more` : ""}`);
      }
    }
    const block = lines.join("\n");
    size += Buffer.byteLength(block) + 2;
    if (size > MAX_BYTES) { dropped = commits.length - index; break; }
    blocks.push(block);
  }
  if (dropped > 0) header.push(`CUT: the result reached ${MAX_BYTES} bytes: the ${dropped} oldest of the commits read are missing below.`);
  if (total === 0) header.push("Nothing to release: HEAD is at that tag.");

  return [header.join("\n"), ...blocks].join("\n\n");
}

definePlugin({
  name: "git-history",
  tools: [{
    name: "release_commits",
    description:
      "Reads git history, changing nothing: the commits since the last version tag (vX.Y.Z) in HEAD's history, newest first — each with its short hash, date, subject, message body and the files it changed. With `since`, the commits after that version tag instead. With no version tag, every commit. Its first lines say the range, how many commits, which tags were left out, and whether anything was cut.",
    parameters: {
      type: "object",
      properties: {
        since: { type: "string", description: "A version tag, exactly vX.Y.Z (v1.2.3), that is in HEAD's history. Leave out for the last version tag." },
      },
      additionalProperties: false,
    },
    async execute(args, ctx) {
      try {
        return await releaseCommits(args, ctx);
      } catch (error) {
        if (error instanceof Refusal) return failed(`release_commits: ${error.message}`);
        if (error?.name === "AbortError" || error?.code === "ABORT_ERR") return failed("release_commits: stopped with the run");
        return failed(`release_commits: git could not be run (${error?.message ?? error})`);
      }
    },
  }],
});
