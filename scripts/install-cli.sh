#!/bin/sh
# Build the cadence CLI and link the Cadence agent skill where agent harnesses
# discover user skills. docs/SKILLS.md records each harness's search paths.
set -eu

usage() {
  cat <<'EOF'
Usage: scripts/install-cli.sh [--skills-only] [--harness LIST] [--dir DIR]...
                              [--prune] [--force] [--dry-run]

Builds the cadence CLI into ~/.local/bin and links skills/cadence into user
skill directories. Existing entries are left in place, so rerunning is safe.

  --skills-only   Link the skill without building the CLI.
  --harness LIST  Comma-separated link targets (default: agents,claude), or
                  `all` to link ~/.agents/skills and every supported harness
                  directory on this machine.
                    agents  ~/.agents/skills, read by Codex, Pi, Gemini CLI,
                            Antigravity, Grok, Cursor, OpenCode, Copilot,
                            Kiro, Qwen Code and Kimi Code
                    claude  $CLAUDE_CONFIG_DIR/skills, else ~/.claude/skills
                    codex, pi, gemini, antigravity, grok, cursor, opencode,
                    copilot, kiro, qwen, kimi, devin, kilo, hermes, dsh, omp
                            each harness's own user skill directory
                    all     agents plus every harness directory above
  --dir DIR       Also link into DIR (repeatable), for a harness configured
                  with an explicit skills path.
  --prune         Remove links to this skill from harness directories that
                  duplicate ~/.agents/skills, such as ~/.codex/skills/cadence.
  --force         Replace a symlink that points elsewhere. Files and
                  directories are never replaced.
  --dry-run       Report what would change and change nothing.
EOF
}

die() {
  echo "install-cli: $1" >&2
  exit 2
}

# harness NAME sets label, bins (commands that indicate it is installed), dir
# (its own user skill directory) and shared (yes if it also reads
# ~/.agents/skills). Keep this table in step with docs/SKILLS.md.
harness() {
  bins=$1 shared=yes
  case $1 in
    agents) label='Agent Skills' bins= dir=$HOME/.agents/skills ;;
    claude) label='Claude Code' dir=${CLAUDE_CONFIG_DIR:-$HOME/.claude}/skills shared=no ;;
    codex) label=Codex dir=${CODEX_HOME:-$HOME/.codex}/skills ;;
    pi) label=Pi dir=${PI_CODING_AGENT_DIR:-$HOME/.pi/agent}/skills ;;
    gemini) label='Gemini CLI' bins=gemini dir=$HOME/.gemini/skills ;;
    antigravity) label='Antigravity CLI' bins=agy dir=$HOME/.gemini/config/skills ;;
    grok) label='Grok Build' dir=${GROK_HOME:-$HOME/.grok}/skills ;;
    cursor) label=Cursor bins='cursor-agent cursor' dir=$HOME/.cursor/skills ;;
    opencode) label=OpenCode dir=${XDG_CONFIG_HOME:-$HOME/.config}/opencode/skills ;;
    copilot) label='Copilot CLI' dir=$HOME/.copilot/skills ;;
    kiro) label='Kiro CLI' bins=kiro-cli dir=$HOME/.kiro/skills ;;
    qwen) label='Qwen Code' dir=$HOME/.qwen/skills ;;
    kimi) label='Kimi Code' dir=$HOME/.kimi-code/skills ;;
    devin) label=Devin dir=${XDG_CONFIG_HOME:-$HOME/.config}/devin/skills ;;
    kilo) label=Kilo dir=${XDG_CONFIG_HOME:-$HOME/.config}/kilo/skills ;;
    hermes) label=Hermes dir=$HOME/.hermes/skills ;;
    dsh) label=DSH dir=$HOME/.dsh/skills ;;
    omp) label=OMP dir=$HOME/.omp/agent/skills ;;
    *) return 1 ;;
  esac
}
known='claude codex pi gemini antigravity grok cursor opencode copilot kiro qwen kimi devin kilo hermes dsh omp'

# canon PATH prints the physical directory PATH resolves to, or fails.
canon() {
  (cd "$1" 2>/dev/null && pwd -P)
}

run() {
  if [ "$dry" = 0 ]; then "$@"; fi
}

say() {
  if [ "$dry" = 1 ]; then echo "would $1"; else echo "$2"; fi
}

: "${HOME:?HOME must be set}"
root=$(cd "$(dirname "$0")/.." && pwd -P)
src=$root/skills/cadence
test -f "$src/SKILL.md" || die "missing $src/SKILL.md"

skills_only=0 dry=0 prune=0 force=0 targets=agents,claude dirs=
nl='
'
while [ $# -gt 0 ]; do
  case $1 in
    --skills-only) skills_only=1 ;;
    --harness)
      [ $# -ge 2 ] || die '--harness needs a value'
      targets=$2
      shift
      ;;
    --harness=*) targets=${1#*=} ;;
    --dir)
      [ $# -ge 2 ] && [ -n "$2" ] || die '--dir needs a directory'
      dirs=$dirs$2$nl
      shift
      ;;
    --dir=?*) dirs=$dirs${1#*=}$nl ;;
    --prune) prune=1 ;;
    --force) force=1 ;;
    --dry-run) dry=1 ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      usage >&2
      die "unknown option: $1"
      ;;
  esac
  shift
done

# Validate every name before changing anything.
selected=' '
old_ifs=$IFS
IFS=,
set -f
for name in $targets; do
  if [ "$name" = all ]; then
    set +f
    IFS=$old_ifs
    for item in agents $known; do
      case $selected in *" $item "*) ;; *) selected="$selected$item " ;; esac
    done
    IFS=,
    set -f
    continue
  fi
  harness "$name" || die "unknown harness: $name"
  [ -n "$dir" ] || die "$label has no separate directory; it reads ~/.agents/skills"
  case $selected in *" $name "*) ;; *) selected="$selected$name " ;; esac
done
set +f
IFS=$old_ifs
[ "$selected" != ' ' ] || [ -n "$dirs" ] || die 'no link targets selected'

if [ "$skills_only" = 0 ]; then
  say 'run cargo install --locked --path crates/cli --root ~/.local' \
    "Installing the cadence CLI into $HOME/.local/bin"
  (cd "$root" && run cargo install --locked --path crates/cli --root "$HOME/.local")
  case :$PATH: in
    *":$HOME/.local/bin:"*) ;;
    *) echo "Add $HOME/.local/bin to PATH to run cadence." ;;
  esac
fi

if [ -f "$root/.git" ]; then
  echo "note: $root is a linked Git worktree; its skill links break if the worktree is removed." >&2
fi

status=0
linked=' '
target_dirs=$nl

# link NAME DIR makes DIR/cadence resolve to the skill unless another entry is there.
link() {
  entry=$2/cadence
  have=$(canon "$entry") || have=
  if [ "$have" = "$src" ]; then
    echo "already linked: $entry"
    linked="$linked$1 "
    return
  fi
  if [ -L "$entry" ]; then
    if [ "$force" = 0 ]; then
      echo "left in place: $entry links to $(readlink "$entry"); --force replaces this symlink" >&2
      status=1
      return
    fi
    say "replace the symlink $entry" "replacing the symlink $entry"
    run rm -f "$entry"
  elif [ -e "$entry" ]; then
    echo "left in place: $entry is not a symlink and is never replaced" >&2
    status=1
    return
  elif [ -e "$2" ] && [ ! -d "$2" ]; then
    echo "left in place: $2 is not a directory" >&2
    status=1
    return
  fi
  run mkdir -p "$2"
  run ln -s "$src" "$entry"
  say "link $entry -> $src" "linked: $entry -> $src"
  linked="$linked$1 "
}

# add_target DIR records the directory a target resolves to.
add_target() {
  where=$(canon "$1") || where=$1
  target_dirs=$target_dirs$where$nl
}

for name in $selected; do
  harness "$name"
  link "$name" "$dir"
  add_target "$dir"
done
while IFS= read -r extra; do
  if [ -n "$extra" ]; then
    link dir "$extra"
    add_target "$extra"
  fi
done <<EOF
$dirs
EOF

# A harness that reads ~/.agents/skills also discovers a cadence entry in its
# own directory. Report such entries and prune links to this skill. Claude Code
# does not read ~/.agents/skills, so its link is never a duplicate. Directories
# that resolve to a selected target, such as an alias of ~/.agents/skills, are
# skipped.
shared_dir=$HOME/.agents/skills
case $linked in
  *' agents '*)
    for name in $known; do
      harness "$name"
      [ -n "$dir" ] && [ "$shared" = yes ] || continue
      case $selected in *" $name "*) continue ;; esac
      entry=$dir/cadence
      [ -e "$entry" ] || [ -L "$entry" ] || continue
      where=$(canon "$dir") || where=$dir
      case $target_dirs in *"$nl$where$nl"*) continue ;; esac
      have=$(canon "$entry") || have=
      if [ -L "$entry" ] && [ "$have" = "$src" ]; then
        if [ "$prune" = 1 ]; then
          run rm -f "$entry"
          say "remove $entry, which duplicates $shared_dir/cadence for $label" \
            "removed: $entry, which duplicated $shared_dir/cadence for $label"
        else
          echo "duplicate: $entry also links this skill and $label reads $shared_dir; --prune removes it" >&2
        fi
      else
        echo "check: $entry is a separate entry that $label may list beside $shared_dir/cadence" >&2
      fi
    done
    ;;
esac

# Say where each agent CLI found on PATH discovers the skill.
header=0
for name in $known; do
  harness "$name"
  found=
  for bin in $bins; do
    if command -v "$bin" >/dev/null 2>&1; then found=$bin && break; fi
  done
  [ -n "$found" ] || continue
  [ "$header" = 1 ] || echo 'Skill discovery for agent CLIs on PATH:'
  header=1
  case $linked in
    *" $name "*) at=$dir/cadence ;;
    *' agents '*) if [ "$shared" = yes ]; then at=$shared_dir/cadence; else at=; fi ;;
    *) at= ;;
  esac
  if [ -n "$at" ]; then
    echo "  $label ($found): $at"
  elif [ -n "$dir" ]; then
    echo "  $label ($found): not linked; add --harness $name"
  else
    echo "  $label ($found): not linked; add --harness agents"
  fi
done

exit "$status"
