# Operations for the owner

These instructions describe a future rollout. Local verification uses a temporary library on Linux and needs no VPS deployment or tunnel changes.

## Before using the server

1. Run the local checks in [README](../README.md). Keep `web/package-lock.json` and `Cargo.lock` in the source tree. The Docker build runs `npm ci`, TypeScript checking, Vite, a `whisper.cpp` `v1.9.6` build with runtime-dispatched CPU backends (`GGML_CPU_ALL_VARIANTS=ON`), and a locked Rust release build (`cadence-server` and `cadence`).
2. Prepare the source tree under `/home/dev/projects/cadence` as the VPS user `dev`. Keep the Dockerfile, Compose file, scripts and Rust workspace together. You can clone `https://github.com/cameyer260/cadence.git` or transfer a tracked source snapshot. Keep build output, local data, secrets, `node_modules` and Git metadata out of the image.
3. In the existing Cloudflare Zero Trust team, protect the exact hostname `books.christophermeyer.dev` with a self-hosted Access application before routing traffic. Use an Allow policy for your Google identity and a Service Auth policy selecting one dedicated service token. Record the application's AUD tag. Keep the service ID and secret for the CLI and iPhone. The server needs only the team slug and AUD. Avoid bypass policies. See [Access token validation](https://developers.cloudflare.com/cloudflare-one/access-controls/applications/http-apps/authorization-cookie/validating-json/) and [service tokens](https://developers.cloudflare.com/cloudflare-one/access-controls/service-credentials/service-tokens/).
4. In the `deploy` directory, create `.env` with mode `0600` from `.env.example`. Fill in `CF_AUD`, confirm `CF_TEAM`, and optionally tune `CADENCE_KOKORO_MODEL`, `CADENCE_WHISPER_MODEL`, or `CADENCE_THREADS`. Prevent shell history, screenshots and logs from capturing credentials. No external speech or transcription API keys exist. The deployment script sets the container UID and GID from the invoking account; existing `data/` files must be writable by that account.

## Models and processing settings

All narration (Kokoro-82M, default voice `am_michael`) and companion alignment (`whisper-cli`) run locally inside the container or on your PC. Models are never downloaded during book ingestion or tests—provision them once into the persistent `data/models` directory (mounted at `/var/lib/cadence/models` inside the container).

| Variable | Default | Effect |
| --- | --- | --- |
| `CADENCE_MODELS_DIR` | `/var/lib/cadence/models` (container) / `~/.local/share/cadence/models` (native) | Directory containing `kokoro-v1/` and `whisper/` model files. |
| `CADENCE_KOKORO_MODEL` | `quantized` | Kokoro ONNX variant: `quantized` (~92 MB, default) or `fp32` (~325 MB). |
| `CADENCE_WHISPER_MODEL` | `small.en` | Whisper GGML model: `small.en` (~488 MB, default) or `turbo` (`ggml-large-v3-turbo-q5_0.bin`, ~574 MB). |
| `CADENCE_THREADS` | `2` (Compose) / `min(cores, 8)` (native) | CPU threads for Kokoro ONNX Runtime and `whisper-cli`. |
| `CADENCE_WHISPER_BIN` | `/usr/local/bin/whisper-cli` (container) / PATH lookup (native) | Path to the `whisper-cli` (`ggml-org/whisper.cpp` `v1.9.6`) executable. |

### Provisioning models in the container

After building the image, download and SHA-256-verify the pinned model files into the persistent volume using the `cadence` binary bundled in the container:

```sh
docker compose --env-file deploy/.env -f deploy/docker-compose.yml run --rm \
  --entrypoint /usr/local/bin/cadence cadence models install
docker compose --env-file deploy/.env -f deploy/docker-compose.yml run --rm \
  --entrypoint /usr/local/bin/cadence cadence models verify
```

Pass `--all` to `models install` if you also want `fp32` Kokoro and `turbo` Whisper on disk. You can check readiness any time via the authenticated `GET /api/v1/health` endpoint (`processing.kokoro_ready`, `processing.whisper_ready`, `processing.whisper_cli_ready`, `missing`, `corrupt`) or the upload form in the web UI.

If a server job fails because models are missing, install the models and click **Retry** in book details (or run `cadence retry <book_id>`). Failed jobs retain extracted text and completed checkpoints under `data/books/<id>/scratch/`.

## Start and verify

From the project root on the VPS, the manual commands are:

```sh
./deploy/deploy.sh
docker compose --env-file deploy/.env -f deploy/docker-compose.yml logs --tail=60 cadence
curl -i http://127.0.0.1:3100/api/v1/health
```

Expect HTTP `401` on the last request because it has no signed Access assertion. An unauthenticated `200` means stop and review the configuration. The service publishes only `127.0.0.1:3100`; keep the existing admin dashboard on port `3000`.

### Container limits and host sizing

`deploy/docker-compose.yml` sets `mem_limit: 2g` and `cpus: "2.0"` with `CADENCE_THREADS=2` and a `256m` `/tmp` tmpfs. In Podman cgroup testing on Linux, the previous `1g` ceiling hit 100% / OOM-killed Kokoro and squeezed Whisper `small.en` to 99.4% (`1,017 MB`), whereas `2g` kept peak cgroup memory at `≤ 1,171 MB` across all four model variants while keeping `/api/v1/books` latency at `≤ 2.3 ms`. See [benchmarks](../ARCHITECTURE.md#self-hosted-inference-and-benchmarks) for full numbers and caveats. The Docker build runs outside these runtime limits—leave free disk space for the build cache, model weights (~0.6–1.5 GB) and temporary book scratch files.

Add a hostname route for `books.christophermeyer.dev` to the existing admin-dashboard tunnel targeting `http://127.0.0.1:3100`. Preserve the existing dashboard ingress and fallback. No public firewall port is needed. Confirm a private browser session encounters Access, your approved login reaches the library, and an authenticated `GET /api/v1/health` returns database status, disk usage and `processing` model readiness. Run `cadence login` from your PC using the service token, followed by `cadence ls`.

Start with a short disposable text file processed on the server (`--where server`) and another processed on your PC (`--where pc`). Watch processing, play and seek, open Reading, add a bookmark and reload. Test companion audio separately. For long novels and multi-hour audiobooks, prefer `--where pc` so your desktop CPU handles synthesis or transcription and publishes the finished bundle cleanly to the VPS.

To rotate the Access service token, replace it in Cloudflare Access, repeat `cadence login` on your PC, and save it on the iPhone so the Watch receives it. Remove the obsolete token once both paths work.

## Data and recovery

Persistent files live in `data/` mounted at `/var/lib/cadence`. The service creates `db`, `books`, `uploads`, `backups` and `models` (when provisioned). The backup script runs SQLite `VACUUM INTO` in the running container, checks the result, replaces that day's file and removes snapshots older than 14 days. The timer runs daily at 03:15 server local time and catches up a missed run when it next activates. Each checked snapshot lives at `data/backups/cadence-YYYY-MM-DD.db` on the same disk, dated in UTC. The timer assumes `/home/dev/projects/cadence` and a user systemd manager with lingering enabled.

```sh
mkdir -p ~/.config/systemd/user
cp deploy/cadence-backup.service deploy/cadence-backup.timer ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now cadence-backup.timer
systemctl --user start cadence-backup.service
systemctl --user status cadence-backup.timer
ls -lh data/backups
```

**Snapshots contain only the database.** A disk loss can also destroy local snapshots. Re-uploading a book assigns a fresh ID; old bookmarks and progress remain tied to the original ID. A matching restore needs the original book directories (`data/books`), including the final manifest and audio. Keep a separately protected off-VPS copy of `data/books` and a matching database snapshot. Pause uploads and let jobs finish before taking a matched backup. Model weights (`data/models`) can always be re-installed with `cadence models install` and verified by SHA-256.

To restore, stop Cadence, move the current `data` tree to a safe location, and create a clean `data/db` directory. Copy the chosen snapshot to `data/db/cadence.db` and the corresponding media tree to `data/books` (and keep or reinstall `data/models`). Do not mix in WAL or SHM files from another database. Ensure the files belong to `dev`, verify the database with `PRAGMA quick_check`, then start the service and compare the library, an audio range and a bookmark. Keep the previous data until verified. Existing client queues can replay newer positions when reconnecting.

To stop the stack without deleting the bind mount, run `docker compose --env-file deploy/.env -f deploy/docker-compose.yml down`. For a code rollback, preserve data first, restore a known source revision, check schema compatibility, then rebuild with `deploy.sh`. The schema uses `CREATE TABLE IF NOT EXISTS` and has no downgrade automation.
