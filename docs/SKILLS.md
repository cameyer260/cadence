# Agent skill installation

Cadence ships one [Agent Skill](https://agentskills.io/specification), [skills/cadence](../skills/cadence/SKILL.md). It teaches an agent to drive the `cadence` CLI. `scripts/install-cli.sh` builds the CLI and links the skill directory where agent harnesses look for user skills. Symlinks keep the skill up to date with the checkout.

```sh
./scripts/install-cli.sh                  # CLI + default links (~/.agents/skills and ~/.claude/skills)
./scripts/install-cli.sh --harness all    # CLI + link into ~/.agents/skills and every harness directory
./scripts/install-cli.sh --skills-only    # skill links only
./scripts/install-cli.sh --dry-run        # report what would change
```

By default the installer creates two links. Together they reach every harness listed below.

| Link | Discovered by |
| --- | --- |
| `~/.agents/skills/cadence` | Codex, Pi, Gemini CLI, Antigravity CLI, Grok Build, Cursor, OpenCode, Copilot CLI, Kiro CLI, Qwen Code, Kimi Code |
| `$CLAUDE_CONFIG_DIR/skills/cadence`, else `~/.claude/skills/cadence` | Claude Code, which does not read `~/.agents/skills` |

Install from the main checkout. A link into a linked Git worktree breaks when that worktree is removed, and the installer prints a note when it runs from one. Start a new agent session after installing, or use the harness's reload command.

## Import and manage books

The skill imports EPUB, PDF with selectable text, ordinary UTF-8 Markdown and plain text. It can generate narration with self-hosted Kokoro (Michael, `am_michael`, by default) or align a matching MP3, M4A or M4B with local Whisper while keeping the original recording performance. It also manages jobs and the CLI library.

Every new submission requires an explicit processing location. There is no default, including after an earlier import. When the location is unspecified, the agent asks exactly **"Should I process the book on this PC or on the VPS?"** It waits for the answer and never falls back to the other machine. Upload destination (the library configured in `~/.config/cadence/config.toml`) and processing location are separate choices. Both routes publish to that same library.

```sh
# PC narration: durable background job, then upload when the server is reachable.
cadence push --where pc "/home/cam/Downloads/Book Title.epub"
# PC alignment: local Whisper, preserving the matching recording.
cadence push --where pc "/home/cam/Downloads/Book Title.epub" --audio "/home/cam/Downloads/Book Title.m4b"
# VPS processing: upload inputs and queue on the server.
cadence push --where server "/path/book.epub"
cadence push --where server "/path/book.epub" --audio "/path/book.m4b"
# Ordinary Markdown imports use the same explicit location choice.
cadence push --where pc "/path/notes.md" --title "Notes" --author "Author Name"
```

PC jobs start immediately, survive closing the terminal or agent session, and upload the finished bundle once the configured server is reachable. Add `--watch` only to stay attached. Before a PC submission, the agent checks `cadence jobs` for duplicate local work. It checks `cadence ls` only when checking the server library and the server is reachable; an offline server never blocks local processing. For a VPS submission, it runs `cadence ls` first to check connectivity and duplicates. The PC can disconnect after the server accepts the inputs. Optional flags include `--title`, `--author` and, for narration, `--voice`.

The agent reports the stable local job ID promptly for PC work and the server book ID when available. `cadence status ID` accepts either ID. Reports distinguish `processing` (extracting, narrating, transcribing, aligning or mastering), `waiting_to_upload`, `uploading`, `failed` and `ready`. Only confirmed publication is ready. After an interruption, inspect the existing ID before submitting again. `cadence retry ID` uses the original machine and reuses checkpoints or completed output without creating duplicates. Missing local models can be checked with `cadence models status` and provisioned with `cadence models install` on the selected machine.

`cadence ls` lists the server library. `cadence rm ID` deletes a cloud book only when explicitly requested; removing a local download is separate. Agents must never read or print `~/.config/cadence/config.toml` or Access service secrets. If setup is needed, the owner runs `cadence login` or `scripts/install-cli.sh` in a terminal.

## Options and safety

| Option | Effect |
| --- | --- |
| `--skills-only` | Skip `cargo install`. |
| `--harness LIST` | Comma-separated targets (default: `agents,claude`), or `all` to link `~/.agents/skills` plus every harness directory (`claude`, `codex`, `pi`, `gemini`, `antigravity`, `grok`, `cursor`, `opencode`, `copilot`, `kiro`, `qwen`, `kimi`, `devin`, `kilo`, `hermes`, `dsh`, `omp`). |
| `--dir DIR` | Also link into `DIR/cadence`. Repeatable. |
| `--prune` | Remove links to this skill that duplicate `~/.agents/skills/cadence` (see below). |
| `--force` | Replace a symlink at a target that points elsewhere, including a dangling one. |
| `--dry-run` | Print the actions and change nothing. |

- **Idempotent.** A target that already resolves to this checkout's skill is reported as `already linked` and left alone. A second run changes nothing.
- **No clobbering.** Any other file, directory or symlink at a target is left in place. The installer continues with the remaining targets and exits with status 1. `--force` replaces symlinks only. It never deletes files or directories. Invalid options exit with status 2 before anything changes.
- **No configuration edits.** The installer creates skill directories and symlinks only. It never writes a harness settings file.
- **Duplicate check.** Most harnesses read `~/.agents/skills` and also their own directory. After linking the shared directory, the installer checks each harness directory that was not selected. A symlink there to this skill is reported as a duplicate, and `--prune` removes it. The most likely case is `~/.codex/skills/cadence` from the earlier installer. Any other entry named `cadence` is reported and never removed. The Claude Code directory is never pruned. Directories that resolve to a selected target, such as `~/.pi/agent/skills` symlinked to `~/.agents/skills`, are skipped.
- **Report.** For each agent CLI found on PATH, the installer prints the link that harness reads.

## Discovery by harness

The table reflects the versions available during the December 2026 review. "Probe" means the harness listed its skills offline (see [Verification](#verification)). "Bundle" means the search paths were read from the installed program or its bundled documentation.

| Harness | Evidence | User skill directories it discovers | Same name in two directories |
| --- | --- | --- | --- |
| Claude Code 2.1.346 | Probe, [docs](https://code.claude.com/docs/en/skills) | `$CLAUDE_CONFIG_DIR/skills`, default `~/.claude/skills`. Neither `~/.agents/skills` nor `~/.codex/skills`. | "Enterprise over personal, and personal over project." |
| Codex 0.177.1 | Probe, [docs](https://learn.chatgpt.com/docs/build-skills) | `~/.agents/skills` and `$CODEX_HOME/skills`, default `~/.codex/skills` | Two separate directories with the same name are both listed. Symlinks that resolve to one directory are listed once. |
| Pi 1.9.0 | Probe, bundle, [docs](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/skills.md) | `~/.agents/skills` and `$PI_CODING_AGENT_DIR/skills`, default `~/.pi/agent/skills` | "Name collisions keep the first discovered skill and produce a warning." Symlinked aliases collapse by canonical path. |
| Gemini CLI | [Docs](https://geminicli.com/docs/cli/skills/), not installed | `~/.gemini/skills` or the `~/.agents/skills` alias | The higher-precedence location wins. Within user scope the `~/.agents/skills` alias wins. |
| Antigravity CLI 1.5.29 | Bundle, [docs](https://antigravity.google/docs/skills) | `~/.gemini/config/skills`, `~/.gemini/antigravity-cli/skills` and `~/.gemini/skills`. The installed changelog adds `~/.agents/skills`, which the web page does not yet list. | The changelog says skills in `~/.gemini` win. |
| Grok Build 1.0.106 | Probe, bundle, [docs](https://docs.grok.com/build/agents-window/skills) | `$GROK_HOME/skills` (default `~/.grok/skills`), `~/.agents/skills`, `~/.claude/skills` and `~/.cursor/skills`, in that order | "Grok deduplicates skills by name -- a higher-priority location overrides a lower one." |
| Cursor CLI 2026.12.10 | Bundle | `~/.cursor/skills` and `~/.agents/skills`. With third-party compatibility enabled, also `~/.claude/skills`, `~/.codex/skills` and `~/.grok/skills`. [cursor.com/docs/context/skills](https://cursor.com/docs/context/skills) now redirects to the Grok Build page. | Not verified offline |
| OpenCode 2.5.1 | Bundle, [docs](https://opencode.ai/docs/skills/) | `~/.config/opencode/skills` (follows `XDG_CONFIG_HOME`), `~/.claude/skills` and `~/.agents/skills` | "The source registered later supplies the skill." |
| Copilot CLI 1.0.125 | [Docs](https://docs.github.com/en/copilot/concepts/agents/about-agent-skills) | `~/.copilot/skills` or `~/.agents/skills` | Not stated |
| Kiro CLI 3.8.2 | [Docs](https://kiro.dev/docs/skills/) | `~/.kiro/skills`, and `~/.agents/skills` from 3.7.1 | "A `.kiro/skills/` skill wins over an `.agents/skills/` skill with the same name." |
| Qwen Code 0.29.9 | [Docs](https://qwenlm.github.io/qwen-code-docs/en/users/features/skills/) | `~/.qwen/skills` and `~/.agents/skills` | "The one in `~/.qwen/skills/` wins." |
| Kimi Code 2.10.0 | Bundle | `~/.agents/skills`. The installer has no separate Kimi target. | Not checked |

The [Agent Skills client guidance](https://agentskills.io/client-implementation) names `~/.<client>/skills/` and `~/.agents/skills/` as user locations, with project skills overriding user skills. Use the shared directory for the harnesses above and the dedicated directory for Claude Code.

## Auto-discovery and explicit paths

**Auto-discovery** works with the default harness settings. The default links sit in directories each harness scans at startup. This is the recommended setup.

Use **explicit paths** if a harness cannot see the default links.

- `--harness NAME` links into that harness's own directory. Use it for a build older than its `~/.agents/skills` support, or when that location has been turned off. The harness then reaches the skill through two paths. Codex and Pi were seen to collapse symlinks to one directory. Harnesses that deduplicate by name keep one entry.
- `--dir DIR` links into any directory a harness has been told to scan.
- A harness can also load the checkout directly with no link. Use Pi's `--skill <path>` option or its `skills` setting, Grok's `[skills] paths` in `~/.grok/config.toml`, or Qwen Code's `skills.directories` setting. Avoid combining these with the default links. A harness that does not deduplicate would list the skill twice.

The installer respects `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `PI_CODING_AGENT_DIR`, `GROK_HOME` and `XDG_CONFIG_HOME` for OpenCode. The other targets use fixed home paths. Run the installer with the same values the harness sees. A second Claude account with its own config directory needs another run, for example `CLAUDE_CONFIG_DIR=/path/to/account ./scripts/install-cli.sh --skills-only --harness claude`. `~/.agents/skills` has no relocation variable.

### Known overlap

Grok Build, OpenCode, Antigravity CLI, and Cursor with third-party compatibility enabled read both `~/.claude/skills` and `~/.agents/skills`. Both default links resolve to the same directory. Grok Build lists the skill once, as checked with `grok inspect`. OpenCode keeps one entry per name according to its documentation. Cursor and Antigravity CLI were not checked offline. If either lists `cadence` twice, turn off that harness's Claude compatibility and keep the Claude link. For Grok Build that is `[compat.claude]` or `GROK_CLAUDE_SKILLS_ENABLED=false`.

## Removing

Each link is a symlink, and removing it leaves the checkout intact.

```sh
for link in ~/.agents/skills/cadence "${CLAUDE_CONFIG_DIR:-$HOME/.claude}/skills/cadence"; do
  [ -L "$link" ] && rm "$link"
done
```

## Verification

`sh scripts/test-install-cli.sh` runs 13 isolated cases. Each uses an empty environment, a temporary HOME, a PATH of basic tools, a stub `cargo` and stub agent commands. The cases exercise these behaviors.

- the default targets and a byte-for-byte unchanged second run
- `CLAUDE_CONFIG_DIR`
- directories, foreign symlinks, dangling symlinks and files left in place, with and without `--force`
- duplicate reporting and `--prune`, including dry runs, the Claude directory and an alias of the shared directory
- every explicit harness target with its relocation variable
- `--dir` paths that contain spaces
- a dry run that creates nothing
- the `cargo install` arguments
- invalid options
- the PATH report
- portable SKILL.md frontmatter
- removal of obsolete writing and hosted speech instructions, and the required location prompt and both processing commands

These checks ran offline in December 2026. Each ran inside `unshare -rn`, which allows no network access, with a temporary HOME and dummy API keys. Each of these four harnesses listed `cadence` once after a default `--skills-only` install.

| Harness | Probe | Result |
| --- | --- | --- |
| Codex | `codex app-server` JSON-RPC `skills/list` | Once, also with an extra `~/.codex/skills/cadence` symlink present. Separate same-name directories in `~/.agents/skills` and `~/.codex/skills` were listed twice. |
| Claude Code | `claude -p --output-format stream-json --verbose`, reading the `skills` field of the init event, which arrives before any API request | Once, from `~/.claude/skills`, or from `$CLAUDE_CONFIG_DIR/skills` when that is set |
| Pi | `pi --mode rpc` with `get_commands` | Once, from `~/.agents/skills` |
| Grok Build | `grok inspect --json` | Once, from `~/.agents/skills`, though `~/.claude/skills/cadence` was also present |
