#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo install --locked --path crates/cli --root "$HOME/.local"
for base in "$HOME/.agents/skills" "$HOME/.codex/skills" "$HOME/.claude/skills"; do
  mkdir -p "$base"
  if [ ! -e "$base/cadence" ] && [ ! -L "$base/cadence" ]; then
    ln -s "$PWD/skills/cadence" "$base/cadence"
  else
    echo "Existing entry left in place: $base/cadence"
  fi
done
