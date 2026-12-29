# Release notes

It drafts release notes for a git project. It takes every commit since the
last version tag (`v1.2.3`) and groups them into features, fixes and other
changes, in plain words for the people who use the project. It then says
which commits it was not sure how to group. It only reads: it never
commits, tags or changes a file.

Built with the yobuild skill (`yobuild skill install`) by a coding agent,
from this request: *"I want an agent that drafts release notes for my
project: everything since the last version tag, grouped into features,
fixes and other changes, in plain words for the people who use it. It
should only read: never commit, tag or change my files. At the end, give
me the draft and tell me which commits it wasn't sure how to group. Show
me what it does on my project, and what it does when there is no tag
yet."*

It is the gallery's agent with **a tool of its own**. None of the parts
yobuild lists reads git history in an agent that may not write. So the
coding agent wrote one small plugin for it, and that plugin is the
whole of its custom code.

It was built again on 2026-12-28, after yobuild moved to running each
plugin as a process: the plugin is now written with yobuild's plugin
SDK from the start. A review of that build's tool found states of a
repository it told wrongly (a broken tag, a broken HEAD, a shallow
clone, a message cut inside an emoji); the skill was corrected and the
agent built once more on 2026-12-29. Two more reviews that day found
a few more (a branch whose ref is broken, a grafts file, a branch name
that begins another's, a tag named in another case), and each time the
skill was corrected and the same builder brought the agent in line.
That build is the one here.

## What it is made of

- **Its tool:** `plugins/git-history.mjs`, a yoagent plugin: one file,
  started as a process of its own (`plugin = "./plugins/git-history.mjs"`),
  with no package to install. It offers
  one tool, allowed: `release_commits`. It returns the commits after the
  highest `vX.Y.Z` tag in HEAD's history, or after the tag you name as
  `since`, newest first, each with its short hash, date, subject, body
  and changed files.
  - **What it says, not just what it found:** a tag that does not exist,
    or is not in HEAD's history, is an error. It lists the tags it left
    out and why (`1.0`, `beta`, a tag on another line of work, one that
    cannot be read, one written with leading zeros). In a shallow clone
    it says so, in its refusals too, and that the oldest commit's files
    are not known. What git warns of is passed on. A broken repository
    is not told as an empty one. It says when it cut the list, as so
    many of so many commits: 300 commits, 20 files a commit, 2,000
    characters of a commit's message (cut on whole characters), 50 KB
    in all.
  - **How it runs git:** with fixed arguments and only commands that read.
    It uses no lock file, and the repository's own config is kept from
    running programs (hooks, fsmonitor, external diffs) or changing
    the output (signatures, columns).
  - **Its grant:** `workspace`, which gives it the folder yobuild runs in.
- **Reading:** `tools = "read-only"`: read, list and search only, inside
  the project. It has no `bash` and no tool that writes.
- **The report:** "Range covered", "Release notes draft" and "Grouping
  unsure".
- **Limits:** $0.25 and 20 model turns per run; $1 in all until yobuild
  stops.

## What it does not do

- **It does not tag or publish.** The draft is its last answer; the
  release is yours.
- **It does not read the changes themselves.** It reads each commit's
  message and the files it touched, and the files as they are now.
- **Its plugin is your code, not a sandbox.** yobuild's gate judges the
  agent's tool calls, not what a plugin runs. This one runs only the git
  commands written in it. Read `plugins/git-history.mjs` before you change
  it.

## What it needs

- `DEEPSEEK_API_KEY` in the environment (the model is
  `deepseek/deepseek-flash`).
- `yobuild` installed (see yobuild's README), with Node 22.19+ and npm
  11.19+ on PATH, and `git`.

## Run it

Get a copy of its folder with `yobuild new my-release-notes --from
release-notes` (the paths below then name that folder).

```sh
cd path/to/your-project
DEEPSEEK_API_KEY=… yobuild run path/to/gallery/release-notes/agent.toml
```

Open the URL it prints and ask it to draft the release notes.

Try it without a model or a key, in a repository like the one `scripts/`
expects (`tests/gallery_test.rs` makes it with fixed dates, so its hashes
are the reply files'): a tiny CLI tagged `v0.1.0` and `v0.2.0`, then a fix,
a feature and a docs change. Only the model is scripted; git really runs.

```sh
yobuild run path/to/gallery/release-notes/agent.toml \
  --scripted path/to/gallery/release-notes/scripts/demo.json \
  --once "$(cat path/to/gallery/release-notes/scripts/demo.task)"
```

The other reply files show the rest, each on that history changed a
little:
- `notag.json`: no version tag yet (only `beta`). The notes cover every
  commit, as a first release.
- `offhead.json`: a `1.0` tag and a `v0.3.0` outside HEAD's history,
  each left out and said; asked to start from `v0.3.0`, the tool
  refuses. The notes start from `v0.2.0`.
- `refusals.json`: a `since` of `--output=/tmp/x` and an unknown argument
  (`until`) are refused, and so is a tag that does not exist (`v9.9.9`);
  then `v0.1.0` works.

## A live run

2026-12-29, `deepseek/deepseek-flash`, `--once`, in the sample repository
the tests make, with the agent as it is here. The task was
`scripts/demo.task`:
- **Calls:** one `release_commits` and three `read_file`s. Plugin time
  was 542 ms.
- **Cost:** `Cost: $0.0011 (5915 tokens in, 359 out; 3 turns)`.
- **Range covered:** from `v0.2.0`, the highest version tag in HEAD's
  history, to HEAD; 3 of 3 commits listed; nothing cut, left out or
  warned of.
- **The draft:**
  - Features: the `shout` command;
  - Fixes: the greeting's punctuation;
  - Other changes: the README now describes the commands.

  Each entry is in plain words, without its hash.
- **Grouping unsure:** none.

`Completed`; nothing in the repository changed.

An earlier build (the third, then a rutis plugin) was run live on
2026-10-30, for `$0.0010`: its draft gave each entry its hash, and it
put the docs commit under Features, saying it was unsure.
