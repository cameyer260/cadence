#!/bin/sh
# Isolated tests for scripts/install-cli.sh. Each case runs the installer with
# an empty environment, a temporary HOME and a PATH holding only basic tools, a
# stub cargo and stub agent commands. No real home directory, agent CLI or
# Cargo build is touched.
set -eu
cd "$(dirname "$0")/.."
repo=$(pwd -P)
src=$repo/skills/cadence
installer=$repo/scripts/install-cli.sh
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' INT TERM

mkdir "$tmp/bin" "$tmp/agents"
for tool in sh dirname mkdir ln rm readlink cat; do
  ln -s "$(command -v "$tool")" "$tmp/bin/$tool"
done
cat >"$tmp/bin/cargo" <<'EOF'
#!/bin/sh
printf '%s\n' "$(pwd)" "$@" >"$CARGO_LOG"
EOF
for agent in claude pi agy; do
  printf '#!/bin/sh\nexit 0\n' >"$tmp/agents/$agent"
done
chmod +x "$tmp/bin/cargo" "$tmp/agents"/*

cases=0
# begin NAME starts a case with an empty HOME.
begin() {
  cases=$((cases + 1))
  name=$1
  h=$tmp/case$cases
  mkdir "$h"
  rm -f "$tmp/cargo.log"
}
# inst [NAME=VALUE...] [installer options] runs the installer with HOME=$h.
# Assignments before the options extend the environment; PATH may be replaced.
inst() {
  rc=0
  env -i HOME="$h" PATH="$tmp/bin" CARGO_LOG="$tmp/cargo.log" sh -c '
    while [ $# -gt 0 ]; do
      case $1 in
        [A-Z]*=*) export "$1"; shift ;;
        *) break ;;
      esac
    done
    exec sh "$0" "$@"' "$installer" "$@" >"$tmp/out" 2>&1 || rc=$?
}
fail() {
  echo "FAIL [$name]: $1" >&2
  echo '--- installer output' >&2
  cat "$tmp/out" >&2 || :
  exit 1
}
rc_is() { [ "$rc" = "$1" ] || fail "exit status $rc, expected $1"; }
linked() {
  [ -L "$1" ] && [ "$(cd "$1" && pwd -P)" = "$src" ] || fail "$1 does not link $src"
}
absent() { [ ! -e "$1" ] && [ ! -L "$1" ] || fail "$1 should not exist"; }
says() { grep -F -q -- "$1" "$tmp/out" || fail "output lacks: $1"; }
quiet() { ! grep -F -q -- "$1" "$tmp/out" || fail "output unexpectedly has: $1"; }
# snapshot lists every path under HOME with symlink targets, to detect changes.
snapshot() {
  find "$h" | LC_ALL=C sort | while IFS= read -r p; do
    if [ -L "$p" ]; then echo "$p -> $(readlink "$p")"; else echo "$p"; fi
  done
}

begin 'default links shared and Claude roots only'
inst --skills-only
rc_is 0
linked "$h/.agents/skills/cadence"
linked "$h/.claude/skills/cadence"
for d in .codex .pi .gemini .grok .cursor .config .copilot .kiro .qwen .local; do
  absent "$h/$d"
done
absent "$tmp/cargo.log"
quiet 'Skill discovery'

name='rerun changes nothing'
snapshot >"$tmp/before"
inst --skills-only
rc_is 0
snapshot >"$tmp/after"
cmp -s "$tmp/before" "$tmp/after" || fail 'second run changed HOME'
says "already linked: $h/.agents/skills/cadence"
says "already linked: $h/.claude/skills/cadence"
! grep -q '^linked:' "$tmp/out" || fail 'second run created a link'

begin 'CLAUDE_CONFIG_DIR relocates the Claude link'
inst CLAUDE_CONFIG_DIR="$h/claude account" --skills-only
rc_is 0
linked "$h/claude account/skills/cadence"
linked "$h/.agents/skills/cadence"
absent "$h/.claude"

begin 'existing entries are left in place'
mkdir -p "$h/.agents/skills/cadence" "$h/.claude/skills" "$h/other"
echo mine >"$h/.agents/skills/cadence/SKILL.md"
ln -s "$h/other" "$h/.claude/skills/cadence"
inst --skills-only
rc_is 1
says "left in place: $h/.agents/skills/cadence is not a symlink"
says "left in place: $h/.claude/skills/cadence links to $h/other"
[ "$(cat "$h/.agents/skills/cadence/SKILL.md")" = mine ] || fail 'directory was changed'
[ "$(readlink "$h/.claude/skills/cadence")" = "$h/other" ] || fail 'symlink was changed'

name='--force replaces symlinks but never directories'
inst --skills-only --force
rc_is 1
linked "$h/.claude/skills/cadence"
[ -d "$h/other" ] || fail 'old symlink target was removed'
[ "$(cat "$h/.agents/skills/cadence/SKILL.md")" = mine ] || fail 'directory was replaced'

begin 'dangling symlink needs --force'
mkdir -p "$h/.claude/skills"
ln -s "$h/missing" "$h/.claude/skills/cadence"
inst --skills-only
rc_is 1
[ "$(readlink "$h/.claude/skills/cadence")" = "$h/missing" ] || fail 'dangling link was changed'
inst --skills-only --force
rc_is 0
linked "$h/.claude/skills/cadence"

begin 'a file in place of a skills directory is reported'
mkdir -p "$h/.claude"
echo keep >"$h/.claude/skills"
inst --skills-only
rc_is 1
says "left in place: $h/.claude/skills is not a directory"
[ "$(cat "$h/.claude/skills")" = keep ] || fail 'file was changed'
linked "$h/.agents/skills/cadence"

begin 'earlier Codex link is reported, then pruned'
mkdir -p "$h/.codex/skills" "$h/.pi/agent/skills/cadence"
ln -s "$src" "$h/.codex/skills/cadence"
echo copy >"$h/.pi/agent/skills/cadence/SKILL.md"
inst --skills-only
rc_is 0
says "duplicate: $h/.codex/skills/cadence also links this skill and Codex reads $h/.agents/skills"
says "check: $h/.pi/agent/skills/cadence is a separate entry that Pi may list"
linked "$h/.codex/skills/cadence"
snapshot >"$tmp/before"
inst --skills-only --prune --dry-run
rc_is 0
says "would remove $h/.codex/skills/cadence"
snapshot >"$tmp/after"
cmp -s "$tmp/before" "$tmp/after" || fail 'dry run changed HOME'
inst --skills-only --prune
rc_is 0
says "removed: $h/.codex/skills/cadence"
absent "$h/.codex/skills/cadence"
[ "$(cat "$h/.pi/agent/skills/cadence/SKILL.md")" = copy ] || fail 'separate copy was changed'
linked "$h/.agents/skills/cadence"
linked "$h/.claude/skills/cadence"
inst --skills-only --prune
rc_is 0
quiet 'removed:'

begin 'prune keeps Claude and aliases of the shared directory'
mkdir -p "$h/.claude/skills" "$h/.agents/skills" "$h/.pi/agent"
ln -s "$src" "$h/.claude/skills/cadence"
ln -s "$h/.agents/skills" "$h/.pi/agent/skills"
inst --skills-only --harness agents --prune
rc_is 0
linked "$h/.claude/skills/cadence"
linked "$h/.agents/skills/cadence"
quiet 'removed:'
quiet 'duplicate:'

begin 'explicit harness directories follow their home variables'
inst CODEX_HOME="$h/codex" PI_CODING_AGENT_DIR="$h/pi" GROK_HOME="$h/grok" \
  XDG_CONFIG_HOME="$h/xdg" --skills-only \
  --harness agents,claude,codex,pi,gemini,grok,cursor,opencode,copilot,kiro,qwen
rc_is 0
for d in .agents .claude codex pi .gemini grok .cursor xdg/opencode .copilot .kiro .qwen; do
  linked "$h/$d/skills/cadence"
done
quiet 'duplicate:'
quiet 'left in place'
snapshot >"$tmp/before"
inst CODEX_HOME="$h/codex" PI_CODING_AGENT_DIR="$h/pi" GROK_HOME="$h/grok" \
  XDG_CONFIG_HOME="$h/xdg" --skills-only --harness=agents,claude,codex,pi,gemini,grok,cursor,opencode,copilot,kiro,qwen
rc_is 0
snapshot >"$tmp/after"
cmp -s "$tmp/before" "$tmp/after" || fail 'second run changed HOME'

begin 'extra directories and a shared-only install'
inst --skills-only --harness agents --dir "$h/team skills" --dir="$h/other"
rc_is 0
linked "$h/.agents/skills/cadence"
linked "$h/team skills/cadence"
linked "$h/other/cadence"
absent "$h/.claude"

begin 'dry run changes nothing and skips the build'
inst --dry-run
rc_is 0
[ -z "$(find "$h" -mindepth 1)" ] || fail 'dry run created files'
absent "$tmp/cargo.log"
says 'would run cargo install --locked --path crates/cli'
says "would link $h/.agents/skills/cadence -> $src"
says "would link $h/.claude/skills/cadence -> $src"

begin 'CLI build installs into ~/.local'
inst PATH="$tmp/bin" --harness agents
rc_is 0
[ "$(cat "$tmp/cargo.log")" = "$repo
install
--locked
--path
crates/cli
--root
$h/.local" ] || fail "unexpected cargo call: $(cat "$tmp/cargo.log")"
says "Add $h/.local/bin to PATH"
linked "$h/.agents/skills/cadence"

begin 'invalid options change nothing'
for args in '--harness nope' '--harness kimi' '--harness ,' '--harness' '--dir' '--bogus'; do
  # shellcheck disable=SC2086 # split the option list on purpose
  inst $args
  rc_is 2
  [ -z "$(find "$h" -mindepth 1)" ] || fail "$args created files"
  absent "$tmp/cargo.log"
done
inst --harness kimi
says 'Kimi Code has no separate directory'
inst --help
rc_is 0
says '--skills-only'

begin 'agent CLIs on PATH are reported with the link they read'
inst PATH="$tmp/bin:$tmp/agents" --skills-only
rc_is 0
says "Claude Code (claude): $h/.claude/skills/cadence"
says "Pi (pi): $h/.agents/skills/cadence"
says "Gemini CLI/Antigravity (agy): $h/.agents/skills/cadence"
quiet 'Codex ('
inst PATH="$tmp/bin:$tmp/agents" --skills-only --harness agents
rc_is 0
says 'Claude Code (claude): not linked; add --harness claude'

name='skill frontmatter is portable'
skill=$src/SKILL.md
[ "$(sed -n 1p "$skill")" = '---' ] || fail 'SKILL.md must start with frontmatter'
front=$(sed -n '2,/^---$/p' "$skill")
[ "$(printf '%s\n' "$front" | tail -n 1)" = '---' ] || fail 'frontmatter must have a closing delimiter'
[ "$(printf '%s\n' "$front" | sed -n 's/^name: //p')" = cadence ] || fail 'name must match the directory'
desc=$(printf '%s\n' "$front" | sed -n 's/^description: //p')
[ -n "$desc" ] && [ "${#desc}" -le 1024 ] || fail 'description must be 1-1024 characters'

name='skill uses explicit self-hosted processing locations'
if grep -Eiq -- 'listening[[:space:]-]+brief|walk[[:space:]-]+read|audio[[:space:]-]+ready|groq|deepinfra|google|orpheus|(^|[^[:alnum:]_])auto([^[:alnum:]_]|$)|--provider|charges' "$skill"; then
  fail 'SKILL.md contains obsolete writing or hosted speech instructions'
fi
grep -Fq -- 'Should I process the book on this PC or on the VPS?' "$skill" || fail 'missing required location prompt'
for where in pc server; do
  grep -Fq -- "cadence push --where $where \"/path/book.epub\"" "$skill" || fail "missing --where $where command"
done

echo "install-cli tests passed: $cases isolated cases"
