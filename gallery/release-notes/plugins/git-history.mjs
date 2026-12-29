// plugins/git-history.mjs — [[plugin]] plugin = "./plugins/git-history.mjs"
//
// One tool, `release_commits`: the commits since the last version tag
// (vX.Y.Z, the highest by number among the tags in HEAD's history) or since
// a tag the caller names. It only reads: git is run with fixed arguments,
// no subcommand that writes, no lock file, no pager, and the config that
// would run a program or change the output turned off.
//
// Never print to standard output here: it is the plugin protocol's.
import { definePlugin } from "yoagent-plugin";
import { execFile } from "node:child_process";
import { readFile, stat } from "node:fs/promises";
import { isAbsolute, join } from "node:path";

const MAX_COMMITS = 300; // commits a call lists
const MAX_FILES = 20; // files listed per commit
const MAX_MESSAGE = 2000; // characters of a commit message
const MAX_BYTES = 50_000; // bytes a call returns, in all
const MAX_NAMES = 30; // tag names in one list
const MAX_NAME = 120; // characters of a tag, author or path shown
const MAX_CHECKED = 20; // tags outside HEAD's history looked at one by one
const GIT_TIME = 60_000; // ms one git command may take
const GIT_OUTPUT = 64 * 1024 * 1024; // bytes one git command may write

// A version tag: v1.2.3, no leading zeros (so no two tags are one version).
const VERSION = /^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;
const LEADING_ZEROS = /^v\d+\.\d+\.\d+$/;
const HASH = /^[0-9a-f]{40}([0-9a-f]{24})?$/;
const DATE = /^\d{4}-\d{2}-\d{2}T/;
const STATUS = /^[ACDMRTUXB]\d*$/;

const GIT = [
  "--no-pager",
  "--no-optional-locks",
  "--no-replace-objects",
  "-c", "core.fsmonitor=false",
  "-c", "core.hooksPath=/dev/null",
  "-c", "core.quotePath=false",
  "-c", "log.showSignature=false",
  "-c", "log.showRoot=true",
  "-c", "log.diffMerges=off",
  "-c", "column.ui=never",
  "-c", "color.ui=never",
  "-c", "i18n.logOutputEncoding=UTF-8",
];

const refused = (text) => ({ content: [{ type: "text", text }], is_error: true });

/** What the caller is told instead of an answer. */
class Refusal extends Error {}

const bytes = (text) => Buffer.byteLength(text, "utf8");
const decode = (buffer) => new TextDecoder("utf-8").decode(buffer ?? new Uint8Array());

/** `text` cut to `max` whole characters, the cut shown. */
function short(text, max = MAX_NAME) {
  const characters = Array.from(text);
  return characters.length > max ? `${characters.slice(0, max).join("")}…` : text;
}

/** A name on one line: one holding a control character is shown as JSON text. */
const oneLine = (name) => (/[\u0000-\u001f\u007f-\u009f\u2028\u2029]|, |^[\s"]|\s$/.test(name) ? JSON.stringify(name) : name);
/** A message without the control characters a terminal would obey (line breaks and tabs kept). */
const printable = (text) => text.replace(/\r\n?/g, "\n").replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g, "\ufffd");

/** The line of git's stderr that says what went wrong: its `fatal:` or `error:` line. */
function errorLine(stderr) {
  const lines = stderr.split("\n").map((line) => line.trim()).filter(Boolean);
  const said = lines.find((line) => /^(fatal|error):/.test(line)) ?? lines[lines.length - 1];
  return said ? short(said, 400) : "it wrote nothing on its standard error";
}

function gitEnvironment() {
  const env = { ...process.env, GIT_NO_LAZY_FETCH: "1", GIT_OPTIONAL_LOCKS: "0", GIT_TERMINAL_PROMPT: "0", LC_ALL: "C", LANGUAGE: "C" };
  for (const name of ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_EXTERNAL_DIFF", "GIT_CONFIG_PARAMETERS"]) delete env[name];
  return env;
}

/**
 * One git command, to its end. Resolves `{ code, stdout, stderr }` when git
 * ran and exited (whatever its exit code: the caller reads it with the
 * output); rejects with a Refusal saying which when it did not start, was
 * killed, wrote too much, or the run was stopped.
 */
function git(repo, args) {
  const said = `git ${args[0]}`;
  const began = Date.now();
  return new Promise((resolve, reject) => {
    execFile(
      "git",
      [...GIT, ...args],
      { cwd: repo.cwd, signal: repo.signal, env: repo.env, encoding: "buffer", maxBuffer: GIT_OUTPUT, timeout: GIT_TIME, windowsHide: true },
      (error, stdout, stderr) => {
        const out = decode(stdout);
        const err = decode(stderr);
        if (!error) {
          for (const line of err.split("\n").map((l) => l.trim()).filter(Boolean)) repo.warned.add(short(line, 300));
          return resolve({ code: 0, stdout: out, stderr: err });
        }
        if (error.name === "AbortError" || error.code === "ABORT_ERR") {
          return reject(new Refusal(`stopped: the run was stopped while ${said} ran; nothing was listed`));
        }
        if (error.code === "ERR_CHILD_PROCESS_STDIO_MAXBUFFER") {
          return reject(new Refusal(`${said} wrote more than ${GIT_OUTPUT / 1024 / 1024} MB, more than this tool reads: nothing was listed`));
        }
        if (typeof error.code === "string") {
          // Node says `spawn git ENOENT` for a working folder that is not there too: look which.
          return folderProblem(repo.cwd).then((problem) =>
            reject(new Refusal(problem ?? `git could not be started (${error.code}: ${short(String(error.message), 300)}); the agent's folder is there`)),
          );
        }
        if (error.signal || error.killed) {
          const late = Date.now() - began >= GIT_TIME ? `: it ran past this tool's limit of ${GIT_TIME / 1000} s` : "";
          return reject(new Refusal(`${said} was killed (${error.signal ?? "no signal named"})${late}; nothing was listed`));
        }
        if (typeof error.code === "number") return resolve({ code: error.code, stdout: out, stderr: err });
        reject(new Refusal(`${said} failed in a way this tool does not know: ${short(String(error.message), 300)}`));
      },
    );
  });
}

/** Why `folder` cannot be worked in, or null when it is a folder that is there. */
async function folderProblem(folder) {
  try {
    return (await stat(folder)).isDirectory() ? null : `the tool failed: the agent's folder is not a folder (${short(folder, 300)})`;
  } catch (error) {
    return `the tool failed: the agent's folder cannot be looked at (${short(folder, 300)}: ${error?.code ?? short(String(error), 200)})`;
  }
}

/** A git command that must exit 0; else a Refusal with git's own error line. */
async function mustGit(repo, args, doing) {
  const result = await git(repo, args);
  if (result.code !== 0) throw new Refusal(`git failed while ${doing} (git ${args[0]} exited ${result.code}): ${errorLine(result.stderr)}${repo.shallowSaid ?? ""}`);
  return result.stdout;
}

/** The tag names of a `for-each-ref --format=%(refname:strip=2)%00` listing. */
function tagNames(listing) {
  return listing.split("\0").map((name) => name.replace(/^\n/, "")).filter((name) => name !== "");
}

function numbers(tag) {
  const [, major, minor, patch] = VERSION.exec(tag);
  return [BigInt(major), BigInt(minor), BigInt(patch)];
}

function newestFirst(a, b) {
  const [x, y] = [numbers(a), numbers(b)];
  for (let i = 0; i < 3; i += 1) if (x[i] !== y[i]) return x[i] > y[i] ? -1 : 1;
  return 0;
}

/** Up to MAX_NAMES names on a line, the rest counted. */
function listed(names) {
  const shown = names.slice(0, MAX_NAMES).map((name) => short(oneLine(name))).join(", ");
  return names.length > MAX_NAMES ? `${shown}, and ${names.length - MAX_NAMES} more` : shown;
}

function checkArguments(args) {
  if (args === undefined || args === null) return undefined;
  if (typeof args !== "object" || Array.isArray(args)) throw new Refusal(`the arguments must be an object: {} or {"since": "v1.2.3"}`);
  const unknown = Object.keys(args).filter((key) => key !== "since");
  if (unknown.length) throw new Refusal(`unknown argument: ${listed(unknown)} (it takes only the optional \`since\`, a version tag like v1.2.3)`);
  const { since } = args;
  if (since === undefined || since === null) return undefined;
  if (typeof since !== "string" || !VERSION.test(since)) {
    throw new Refusal(`\`since\` is not a version tag (vX.Y.Z, numbers without leading zeros, like v1.2.3): ${short(JSON.stringify(since) ?? String(since), 200)}. Nothing was run`);
  }
  return since;
}

async function workingFolder(ctx) {
  let answer;
  try {
    answer = await ctx.host.call("workspace.cwd");
  } catch (error) {
    const granted = Array.isArray(ctx?.host?.functions) && !ctx.host.functions.includes("workspace.cwd") ? "; workspace.cwd is not among the host functions this plugin was granted" : "";
    throw new Refusal(`the tool failed: asking yobuild for the agent's folder (workspace.cwd) failed: ${short(String(error?.message ?? error), 300)}${granted}`);
  }
  const cwd = answer?.value;
  if (typeof cwd !== "string" || cwd === "") throw new Refusal("the tool failed: workspace.cwd did not answer a folder");
  const problem = await folderProblem(cwd);
  if (problem) throw new Refusal(problem);
  return cwd;
}

/** The commits where a shallow clone's history is cut off, or why they are not known. */
async function cutOffCommits(repo) {
  try {
    const path = (await mustGit(repo, ["rev-parse", "--git-path", "shallow"], "finding where the history is cut off")).replace(/\n$/, "");
    const file = await readFile(isAbsolute(path) ? path : join(repo.cwd, path), "utf8");
    return { known: true, commits: new Set(file.split("\n").map((line) => line.trim()).filter((line) => HASH.test(line))) };
  } catch (error) {
    if (error instanceof Refusal && /^stopped:/.test(error.message)) throw error;
    return { known: false, commits: new Set() };
  }
}

/** The records of `log -z --format=%H%x00%P%x00%aI%x00%an%x00%B`: five fields a commit. */
function readCommits(output) {
  const fields = output.split("\0");
  if (fields[fields.length - 1] === "") fields.pop();
  const commits = [];
  let unread = 0;
  for (let i = 0; i < fields.length; i += 5) {
    const [hash, parents, date, author, message] = fields.slice(i, i + 5);
    const whole = message !== undefined && HASH.test(hash) && DATE.test(date) && parents.split(" ").filter(Boolean).every((parent) => HASH.test(parent));
    if (!whole) {
      unread += 1;
      continue;
    }
    commits.push({ hash, parents: parents.split(" ").filter(Boolean), date, author, message });
  }
  return { commits, unread };
}

/**
 * The files of `log -z --name-status --format=%H`, by commit. Each commit is
 * its hash, then pairs of a status and a path; a hash is taken as one only
 * where a status could stand, and only when it is the next commit expected.
 */
function readFiles(output, commits) {
  const tokens = output.split("\0");
  if (tokens[tokens.length - 1] === "") tokens.pop();
  const files = new Map();
  const hashes = new Set(commits.map((commit) => commit.hash));
  const seen = new Set();
  let current = null; // the hash of the commit being read
  let unread = 0;
  for (let i = 0; i < tokens.length; i += 1) {
    const token = tokens[i].replace(/^\n+/, "");
    if (hashes.has(token) && !seen.has(token)) {
      current = token;
      seen.add(token);
      files.set(token, []);
    } else if (current && STATUS.test(token) && i + 1 < tokens.length) {
      i += 1;
      files.get(current).push({ status: token, path: tokens[i] });
    } else {
      unread += 1;
      if (current) files.delete(current); // its list cannot be trusted, nor what follows up to the next commit
      current = null;
    }
  }
  return { files, unread };
}

function commitBlock(commit, files, cutOff) {
  const lines = [];
  const cut = cutOff.commits.has(commit.hash) || (!cutOff.known && commit.parents.length === 0);
  const kind = commit.parents.length > 1 ? ", a merge" : cut ? ", older history cut off here" : commit.parents.length === 0 ? ", the first commit" : "";
  lines.push(`commit ${commit.hash.slice(0, 10)} (${commit.date.slice(0, 10)}, ${short(printable(commit.author).replace(/\s+/g, " ")) || "no author name"}${kind})`);
  const message = printable(commit.message).replace(/\s+$/, "");
  const characters = Array.from(message);
  const kept = characters.length > MAX_MESSAGE ? characters.slice(0, MAX_MESSAGE).join("") : message;
  for (const line of (kept === "" ? "(no message)" : kept).split("\n")) lines.push(`    ${line}`);
  if (characters.length > MAX_MESSAGE) lines.push(`    [message cut: ${characters.length - MAX_MESSAGE} more of its ${characters.length} characters are left out]`);
  if (cut) {
    lines.push("  files: not known (this clone's history is cut off at this commit, so git would show every file as added)");
  } else if (files === undefined) {
    lines.push("  files: not known (git's list of files for this commit could not be read)");
  } else if (files.length === 0) {
    lines.push(commit.parents.length > 1 ? "  files: not listed for a merge" : "  files: none changed");
  } else {
    // One file a line, so no name can be read as two.
    lines.push(`  files (${files.length}):`);
    for (const file of files.slice(0, MAX_FILES)) lines.push(`    ${file.status} ${oneLine(short(file.path))}`);
    if (files.length > MAX_FILES) lines.push(`    [${files.length - MAX_FILES} more files of this commit are not listed]`);
  }
  return `${lines.join("\n")}\n`;
}

async function releaseCommits(args, ctx) {
  const since = checkArguments(args);
  const repo = { cwd: await workingFolder(ctx), signal: ctx?.signal, env: gitEnvironment(), warned: new Set(), shallowSaid: "" };

  // HEAD: a commit, no commit yet, or broken. Exit 1 with nothing said is "no commit yet".
  const head = await git(repo, ["rev-parse", "--verify", "-q", "HEAD"]);
  if (head.code === 1 && head.stderr.trim() === "" && head.stdout.trim() === "") {
    // git is as silent for a branch with no commit as for one whose ref is broken: tell them apart.
    const branch = await git(repo, ["symbolic-ref", "-q", "HEAD"]);
    let ref = branch.code === 0 ? branch.stdout.replace(/\n$/, "") : "";
    if (branch.code !== 0) {
      // git (2.51) answers "No such ref: HEAD" when the branch's ref is broken: read which branch HEAD names.
      try {
        const path = (await mustGit(repo, ["rev-parse", "--git-path", "HEAD"], "finding HEAD")).replace(/\n$/, "");
        const named = /^ref: (refs\/\S+)\s*$/.exec(await readFile(isAbsolute(path) ? path : join(repo.cwd, path), "utf8"));
        if (named) [, ref] = named;
      } catch (error) {
        if (error instanceof Refusal && /^stopped:/.test(error.message)) throw error;
      }
    }
    if (!ref.startsWith("refs/") || /[\u0000-\u0020\u007f]/.test(ref)) {
      throw new Refusal(`HEAD cannot be read (git rev-parse exited 1 without a word; git symbolic-ref exited ${branch.code}${branch.stderr.trim() ? `: ${errorLine(branch.stderr)}` : ""}). Nothing was listed`);
    }
    const listing = await git(repo, ["for-each-ref", "--format=%(refname)", ref]);
    if (branch.code === 0 && listing.code === 0 && listing.stdout.trim() === "" && listing.stderr.trim() === "") {
      return `No commit yet: HEAD names the branch ${short(ref.replace(/^refs\/heads\//, ""))}, which has no commit, so there is nothing to list and no range to cover.`;
    }
    const said = listing.stderr.trim() ? errorLine(listing.stderr) : listing.code !== 0 ? `git for-each-ref exited ${listing.code}` : listing.stdout.trim() ? "git lists it, yet does not read HEAD" : `git symbolic-ref exited ${branch.code}: ${errorLine(branch.stderr)}`;
    throw new Refusal(`this repository is broken, not empty: HEAD names the branch ${short(ref.replace(/^refs\/heads\//, ""))}, which cannot be read (${said}). Nothing was listed`);
  }
  if (head.code !== 0) throw new Refusal(`git failed while reading HEAD (git rev-parse exited ${head.code}): ${errorLine(head.stderr)}`);
  const headHash = head.stdout.trim();
  if (!HASH.test(headHash)) throw new Refusal(`git answered something that is no commit id for HEAD: ${short(JSON.stringify(headHash), 200)}`);
  const there = await git(repo, ["cat-file", "-e", `${headHash}^{commit}`]);
  if (there.code !== 0) {
    throw new Refusal(`this repository is broken, not empty: HEAD names ${headHash.slice(0, 10)}, which is missing or not a commit (git cat-file exited ${there.code}: ${errorLine(there.stderr)}). Nothing was listed`);
  }

  const shallowAnswer = (await mustGit(repo, ["rev-parse", "--is-shallow-repository"], "asking whether this is a shallow clone")).trim();
  if (shallowAnswer !== "true" && shallowAnswer !== "false") throw new Refusal(`git did not say whether this is a shallow clone (it answered ${short(JSON.stringify(shallowAnswer), 100)})`);
  const shallow = shallowAnswer === "true";
  if (shallow) repo.shallowSaid = ". This is a shallow clone: it has only part of the history and of the tags, so a tag or commit missing here is most likely cut off, not absent from the project (`git fetch --unshallow --tags` brings the rest; this tool does not fetch)";
  const cutOff = shallow ? await cutOffCommits(repo) : { known: true, commits: new Set() };

  // Tags: all of them, and those in HEAD's history.
  const all = tagNames(await mustGit(repo, ["for-each-ref", "--format=%(refname:strip=2)%00", "refs/tags"], "listing the tags"));
  const merged = new Set(tagNames(await mustGit(repo, ["for-each-ref", "--format=%(refname:strip=2)%00", "--merged", "HEAD", "refs/tags"], "listing the tags in HEAD's history")));
  const versions = all.filter((name) => VERSION.test(name) && merged.has(name)).sort(newestFirst);
  const outside = all.filter((name) => VERSION.test(name) && !merged.has(name)).sort(newestFirst);
  const leftOut = all.filter((name) => !VERSION.test(name));
  const reach = shallow ? "the part of HEAD's history this shallow clone has" : "HEAD's history";
  const inHistory = versions.length ? `version tags in ${reach}: ${listed(versions)}` : `there is no version tag (vX.Y.Z) in ${reach}`;

  let base = null;
  if (since !== undefined) {
    const named = await git(repo, ["rev-parse", "--verify", "-q", `refs/tags/${since}^{commit}`]);
    if (named.code === 1 && named.stderr.trim() === "") {
      if (all.includes(since)) throw new Refusal(`the tag ${since} is there, but it does not name a commit that can be read here; ${inHistory}${repo.shallowSaid}`);
      throw new Refusal(`there is no tag ${since} here; ${inHistory}${repo.shallowSaid}`);
    }
    if (named.code !== 0) throw new Refusal(`git failed while reading the tag ${since} (git rev-parse exited ${named.code}): ${errorLine(named.stderr)}${repo.shallowSaid}`);
    const ancestor = await git(repo, ["merge-base", "--is-ancestor", `refs/tags/${since}`, "HEAD"]);
    if (ancestor.code === 1 && ancestor.stderr.trim() === "") {
      const where = shallow
        ? `the tag ${since} is not in the part of HEAD's history this shallow clone has`
        : `the tag ${since} is not in HEAD's history: it names a commit on another line of work, so "since ${since}" has no meaning for what is checked out`;
      throw new Refusal(`${where}; ${inHistory}${repo.shallowSaid}`);
    }
    if (ancestor.code !== 0) throw new Refusal(`git failed while checking that ${since} is in HEAD's history (git merge-base exited ${ancestor.code}): ${errorLine(ancestor.stderr)}${repo.shallowSaid}`);
    base = since;
  } else if (versions.length) {
    [base] = versions;
  }

  // The version tags outside HEAD's history: on another line of work, or unreadable.
  const outsideSaid = [];
  for (const name of outside.slice(0, MAX_CHECKED)) {
    const named = await git(repo, ["rev-parse", "--verify", "-q", `refs/tags/${name}^{commit}`]);
    if (named.code === 0) outsideSaid.push(`${short(name)} (${shallow ? "outside the history this shallow clone has" : "on another line of work"})`);
    else outsideSaid.push(`${short(name)} (it cannot be read as a commit)`);
  }
  if (outside.length > MAX_CHECKED) outsideSaid.push(`and ${outside.length - MAX_CHECKED} more not looked at`);

  const range = base ? `refs/tags/${base}..HEAD` : "HEAD";
  const count = (await mustGit(repo, ["rev-list", "--count", range, "--"], "counting the commits")).trim();
  if (!/^\d+$/.test(count)) throw new Refusal(`git did not answer a number of commits (it answered ${short(JSON.stringify(count), 100)})`);
  const total = Number(count);

  const logged = await mustGit(repo, ["log", "-z", `--max-count=${MAX_COMMITS}`, "--format=%H%x00%P%x00%aI%x00%an%x00%B", range, "--"], "reading the commits");
  const { commits, unread } = readCommits(logged);
  const expected = Math.min(total, MAX_COMMITS);

  let files = new Map();
  let filesUnread = 0;
  let filesWhy = "";
  if (commits.length) {
    try {
      const listing = await mustGit(
        repo,
        ["log", "-z", `--max-count=${MAX_COMMITS}`, "--name-status", "--no-renames", "--no-relative", "--no-ext-diff", "--no-textconv", "--format=%H", range, "--"],
        "reading the files each commit changed",
      );
      ({ files, unread: filesUnread } = readFiles(listing, commits));
    } catch (error) {
      if (!(error instanceof Refusal) || /^stopped:/.test(error.message)) throw error;
      filesWhy = error.message;
    }
  }

  // The lines above the commits, but for the count (it depends on what fits).
  const head1 = [];
  if (base && since !== undefined) head1.push(`Range covered: ${base}..HEAD — the commits after the tag ${base}, which you named, up to HEAD (${headHash.slice(0, 10)}).`);
  else if (base) head1.push(`Range covered: ${base}..HEAD — the commits after ${base}, the highest version tag by number in HEAD's history, up to HEAD (${headHash.slice(0, 10)}).`);
  else head1.push(`Range covered: every commit up to HEAD (${headHash.slice(0, 10)}) — there is no version tag (vX.Y.Z) in ${shallow ? "the part of HEAD's history this shallow clone has" : "HEAD's history"} to start from, so this is the whole history${shallow ? " this clone has" : ""}, not "since the last version".`);
  const notes = [];
  if (versions.length) notes.push(`Version tags in HEAD's history, highest first: ${listed(versions)}.`);
  if (outsideSaid.length) notes.push(`Version tags NOT in HEAD's history, not used: ${outsideSaid.join(", ")}.`);
  if (leftOut.length) {
    const plain = (name) => name.replace(/\d+/g, (digits) => String(BigInt(digits)));
    const said = leftOut.slice(0, MAX_NAMES).map((name) => {
      if (!LEADING_ZEROS.test(name)) return short(name);
      const twin = all.includes(plain(name)) ? `the same version as the tag ${plain(name)}` : `version ${plain(name)}, which no other tag names`;
      const where = merged.has(name) ? "it is in HEAD's history and may be the newer version: this tool cannot start from it" : "it is not in HEAD's history";
      return `${short(name)} (${twin}, written with leading zeros, so not read as a version; ${where})`;
    });
    if (leftOut.length > MAX_NAMES) said.push(`and ${leftOut.length - MAX_NAMES} more`);
    notes.push(`Tags left out because they are not vX.Y.Z (never taken as "the last version"): ${said.join(", ")}.`);
  }
  if (shallow) {
    notes.push(`This is a SHALLOW clone: it has only part of the history and of the tags. Commits and tags older than where it is cut off are missing here, not absent from the project, so the range above may be incomplete or start at the wrong place${cutOff.known ? "" : "; where it is cut off could not be read, so a commit below may show every file as changed"}.`);
  }
  if (filesWhy) notes.push(`The files of the commits are not known: ${filesWhy}.`);
  if (filesUnread) notes.push(`${filesUnread} part(s) of git's list of files could not be read: the commits concerned say their files are not known.`);
  const warnings = [...repo.warned];
  for (const line of warnings.slice(0, 10)) notes.push(`git warned: ${line}`);
  if (warnings.length > 10) notes.push(`git warned ${warnings.length - 10} more time(s), not shown.`);
  if (warnings.length) notes.push(`Because git warned, what it skipped (a tag it could not read, say) is not counted above: the last version tag may be another than the one used.`);

  // The commits that fit under the size cap, newest first.
  const fixed = bytes(`${head1.join("\n")}\n${notes.join("\n")}\n`) + 600; // 600: the count line and the last line
  const blocks = [];
  let used = fixed;
  for (const commit of commits) {
    const known = filesWhy ? undefined : files.get(commit.hash); // not in git's list: not known
    const block = commitBlock(commit, known, cutOff);
    if (used + bytes(block) + 1 > MAX_BYTES) break;
    blocks.push(block);
    used += bytes(block) + 1;
  }

  const missing = expected - commits.length;
  let counted = `${blocks.length} of ${total} commits in the range are listed below, newest first`;
  if (total === 0) counted = base ? `0 commits: nothing was committed after ${base} (HEAD is at that tag's commit)` : "0 commits";
  else if (blocks.length < total) {
    const why = [];
    if (total > MAX_COMMITS) why.push(`at most ${MAX_COMMITS} commits`);
    if (blocks.length < commits.length) why.push(`at most ${MAX_BYTES / 1000} KB`);
    if (missing > 0 || unread > 0) why.push(`not the ${Math.max(missing, unread)} commit record(s) it could not read`);
    const which = missing > 0 || unread > 0 ? "" : ", all older,";
    counted += `; the other ${total - blocks.length}${which} are NOT listed (a call returns ${why.join(" and ")}): say so, do not describe them`;
  }
  const text = `${head1.join("\n")}\n${counted}.\n${notes.length ? `${notes.join("\n")}\n` : ""}\n${blocks.join("\n")}`;
  return blocks.length < total && total > 0 ? `${text}\n[end: ${blocks.length} of ${total} commits listed]\n` : text;
}

definePlugin({
  name: "git-history",
  tools: [
    {
      name: "release_commits",
      description:
        "Lists the commits for release notes, newest first: those after the last version tag (vX.Y.Z; the highest by number among the tags in HEAD's history), or after the version tag given as `since`. Each commit comes with its date, author, whole message and the files it changed. The result's first lines say the range covered, how many commits are listed of how many, the tags left out, and anything cut or unknown. It reads only: it never changes the repository. Without a version tag it lists the whole history and says so.",
      parameters: {
        type: "object",
        properties: {
          since: { type: "string", description: "Optional. A version tag to start after, like v1.2.3 (it must be in HEAD's history). Left out: the last version tag." },
        },
        additionalProperties: false,
      },
      async execute(args, ctx) {
        try {
          return await releaseCommits(args, ctx);
        } catch (error) {
          if (error instanceof Refusal) return refused(error.message);
          return refused(`the tool failed: ${short(String(error?.stack ?? error), 600)}`);
        }
      },
    },
  ],
});
