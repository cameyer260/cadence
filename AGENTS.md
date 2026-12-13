# Working on Cadence

Read HANDOFF.md first. README.md gives the build commands, PRD.md defines scope, ARCHITECTURE.md describes the implementation and docs/API.md documents the client contract. Check docs/mockups/INDEX.md before changing a screen.

- Keep work local unless requested. The public origin is https://github.com/cameyer260/cadence.git. Do not access the VPS, run deploy/deploy.sh, change Cloudflare, upload a build or submit to TestFlight without an explicit request. Use synthetic fixtures and temporary data. Live speech and transcription requests transmit private content and may cost money.
- Keep one Rust server, a native Rust CLI and one deployable container. There is no Python runtime. Keep external narration, companion alignment, whole-book downloads and bookmarks. Do not add a second identity system, a voice catalog, annotation tools or per-chapter downloads.
- Keep IDs, time units, optional fields and sync ordering consistent across crates/core, crates/server, web/src and apple/Packages/CadenceKit. Preserve passive opens and the outbox across failures. Do not edit the copy of a pending event while acknowledging an older request.
- Change apple/project.yml for target configuration. Generated Xcode files are disposable. Keep credentials out of source, fixtures, logs and screenshots. Do not stage data, generated binaries or .env.
- Install locked web dependencies with `cd web && npm ci`. From the root run `./scripts/verify.sh` and `./scripts/check-browser.sh`. Confirm TypeScript and Vite were included. Use `./scripts/check-image.sh` for container changes, `./scripts/check-swift-linux.sh` for portable Swift checks and `./scripts/check-apple.sh` on macOS. Record actual checks and unresolved risks in HANDOFF.md. Update the relevant user guide with behavior changes.
- If .local-git/HEAD is present, run Git from the repository root with `git --git-dir=.local-git --work-tree=.` until normal Git discovery is restored. Never overwrite an existing .git.
