#!/usr/bin/env bash
# Try the coding agent (examples/coding.toml) in one command: installs
# the plugin runtimes it needs from this checkout, then runs it in the
# terminal UI.
#
#   scripts/try-coding-agent.sh              # scripted model
#   scripts/try-coding-agent.sh --live       # DeepSeek (needs DEEPSEEK_API_KEY)
#   scripts/try-coding-agent.sh --setup-only # install, don't run
#
# Other flags go to `yobuild run` unchanged. Needs Rust (cargo), Node 22.19+
# and npm 11.19+; macOS or Linux.
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
frontend="$repo/frontend"
adapters="$repo/adapters"

fail() { echo "error: $*" >&2; exit 1; }

setup_only=false
live=false
args=()
for arg in "$@"; do
  case "$arg" in
    --setup-only) setup_only=true ;;
    --live) live=true ;;
    -h|--help) sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) args+=("$arg") ;;
  esac
done

# Requirements, checked before anything is installed.
case "$(uname -s)" in
  Darwin|Linux) ;;
  *) fail "macOS or Linux only (the plugin runtimes are Unix processes)" ;;
esac
command -v cargo >/dev/null || fail "cargo not found: install Rust from https://rustup.rs"
command -v node >/dev/null || fail "node not found: install Node 22.19 or newer"
command -v npm >/dev/null || fail "npm not found (it comes with Node)"
# pi needs 22.19.
node_ok=$(node -p 'const [a, b] = process.versions.node.split(".").map(Number); a > 22 || (a === 22 && b >= 19)')
[ "$node_ok" = true ] || fail "Node 22.19 or newer is needed (found $(node --version))"
if $live && [ -z "${DEEPSEEK_API_KEY:-}" ]; then
  fail "--live needs DEEPSEEK_API_KEY in the environment"
fi

# `npm ci` in each plugin directory whose install is missing or older than
# its lockfile.
install() {
  local dir=$1 marker="$1/node_modules/.package-lock.json"
  if [ -f "$marker" ] && [ ! "$dir/package-lock.json" -nt "$marker" ]; then
    echo "up to date: ${dir#"$repo"/}"
    return
  fi
  echo "installing: ${dir#"$repo"/}"
  npm ci --prefix "$dir" --no-audit --no-fund --loglevel=error
}
install "$frontend/plugins"
# The example manifests' pinned packages are not installed here: `yobuild
# run` installs them from each manifest's lock into ~/.yobuild.
install "$adapters/pi"
install "$adapters/dsh"

if $setup_only; then
  echo "ready: run $repo/scripts/try-coding-agent.sh"
  exit 0
fi

# The scripted model unless --live; the manifest's frontend (the terminal UI).
if ! $live; then
  echo "(scripted model; add --live for DeepSeek)"
  args=(--scripted "$repo/examples/scripts/coding.json" ${args[@]+"${args[@]}"})
fi
YOBUILD_RUNTIMES=checkout exec cargo run --quiet --manifest-path "$repo/Cargo.toml" -- \
  run "$repo/examples/coding.toml" ${args[@]+"${args[@]}"}
