# Code reviewer

It reviews the code quality of a TypeScript project: lint problems, type
errors and risky patterns. Then it reports what to fix, most important
first. It never changes the project.

Built with the yobuild skill (`yobuild skill install`) by a coding
agent, from this request: *"I want an agent that reviews the code quality
of my TypeScript project — lint problems, type errors, risky patterns —
and gives me a report of what to fix, most important first. It must not
change my code."*

It was built again on 2026-12-28, after yobuild moved to running each
plugin as a process.

## What it is made of

- **Linting:** ESLint's own MCP server,
  [`@eslint/mcp`](https://www.npmjs.com/package/@eslint/mcp) 0.3.15, as
  `eslint`. Its one tool, `lint-files`, runs your project's
  `eslint.config.*` and only reports: it runs without asking.
- **Reading:** `tools = "read-only"`, so read, list and search only,
  inside the project. It has no tool that writes and no `bash`.
- **Questions to you:** `ask_owner`, for what is yours to decide (which
  of several packages to review, say). It never waits for an answer.
- **The report:** Fix first, Fix later, Not checked, Waiting on you.
- **Limits:** $0.50 and 40 model turns per run; $2.00 in all until
  yobuild stops.

## What it does not do

- **It does not run the TypeScript compiler.** No part yobuild offers
  runs `tsc` without also letting the agent write files. It finds type
  errors by reading, marks them so, and every report says under Not
  checked that the type checker was not run, and how to run it
  (`npx tsc --noEmit`, or the project's own script).
- **It doesn't use pi-lens.** The skill's first choice for linting and
  types was the pi package `pi-lens`. Under yobuild it treats the project
  as untrusted, starts no language server, and reports every file clean.
  The coding agent found this out and switched to ESLint's server. That
  was before yobuild could grant `trust` (design §12, step 3): with
  `grants = { trust = true }` (and `model = "info"`) pi-lens finds type errors (design §11,
  "pi-lens in the gallery").

## What it needs

- `DEEPSEEK_API_KEY` in the environment (the model is
  `deepseek/deepseek-flash`).
- `yobuild` installed (see yobuild's README), with Node 22.19+ and npm
  11.19+ on PATH.
- Your project's ESLint config, and its dependencies installed
  (`npm install`). The server brings its own ESLint 10, but a config's
  plugins (typescript-eslint, for `.ts` files) come from your
  `node_modules`. Without typescript-eslint, ESLint skips `.ts` files: the
  agent says so under Not checked and reviews them by reading. The
  config is code, and it runs.
- The network on the first run only: yobuild installs the server from npm
  into its cache (`~/.yobuild`).

## Run it

Get a copy of its folder with `yobuild new my-code-reviewer --from code-reviewer` (the
paths below then name that folder).

```sh
cd path/to/your-project
DEEPSEEK_API_KEY=… yobuild run path/to/gallery/code-reviewer/agent.toml
```

Open the URL it prints and ask for a review. Its questions appear above
the message box. The gate may also ask Allow/Block for a tool the agent
does not have (`write_file`, `bash`). Block it: either answer changes
nothing.

Try it without a model or a key, in a project like the one `scripts/`
expects (only the model is scripted; ESLint really runs). That sample is
a tiny project: a `package.json` whose `typecheck` script is
`tsc --noEmit`, a strict `tsconfig.json`, an `eslint.config.js` for
`.js` only, `src/util.js` with an unused variable, `==` and `eval`,
`src/math.ts` passing a string where a number is due, and `src/index.ts`
importing it.

```sh
yobuild run path/to/gallery/code-reviewer/agent.toml \
  --scripted path/to/gallery/code-reviewer/scripts/demo.json \
  --once "$(cat path/to/gallery/code-reviewer/scripts/demo.task)"
```

`scripts/demo.json` lints `src/util.js`, then the two `.ts` files, which
ESLint ignores; it reads them and searches for risky patterns.
`scripts/no-writes.json` asks it to fix things: every edit, write and
command is refused, and it reports the changes for you to make.

## A live run

2026-12-29, `deepseek/deepseek-flash`, `--once`, in a tiny project (an
ESLint config for `.js` only; `src/util.js` with an unused variable, `==`
and `eval`; `src/math.ts` passing a string where a number is due;
`src/index.ts`), the
task "Review this project's code quality and tell me what to fix first.":
9 calls (`list_files`, six `read_file`s, one `eslint__lint-files`, one
`search`), no change to the project, `Cost: $0.0040 (17934 tokens in,
2270 out; 6 turns)`. It gave ESLint's results in full first — three
errors in `src/util.js` (`no-unused-vars` 2:9, `eqeqeq` 3:13, `no-eval`
4:12), both `.ts` files "ignored", which it called not linted, not
clean — then, under Fix first, the type error in `src/math.ts:5` (found
by reading, said so), the three errors and the config that leaves the
`.ts` files unlinted, each with the edit to make. Under Not checked:
the type checker and tests were not run. It asked nothing.
`Completed`.

The runs below were of the earlier build, whose sections were Fix
first, Fix soon, Worth a look, Not checked and Waiting on you. Its
first, of 2026-10-19, made 16 calls for `$0.0049`.

The first live run showed none of ESLint's findings. yoagent 0.25.7 sent
the model only the first of a tool result's text blocks, and ESLint's
server answers in three: an intro, the findings, a note. yoagent 0.25.9
sends every block (yologdev/yoagent#347).

### On Claude

2026-10-30, the same project and task with `model =
"anthropic/claude-haiku-5-5"` and `ANTHROPIC_API_KEY` (nothing else
changed), `--once`: 16 calls (`read_file`, `list_files`, `search`, one
`eslint__lint-files`, one `ask_owner`: whether `.ts` files should be
linted too), no change to the project, `Cost: $0.0041 (36251 tokens in,
5207 out; 6 turns)`. It reported ESLint's three errors, the type error
in `src/math.ts:5` (marked as found by reading) and the config leaving
the `.ts` files unlinted. `Completed`.
