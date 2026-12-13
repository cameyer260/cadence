# Operations for the owner

These instructions describe a future rollout. The simulator workflow uses a temporary library on Linux and needs no VPS deployment or tunnel changes.

## Before using the server

1. Run the local checks in [README](../README.md). Keep `web/package-lock.json` and `Cargo.lock` in the source tree. The Docker build runs `npm ci`, TypeScript checking, Vite and a locked Rust release build.
2. Prepare the source tree under `/home/dev/projects/cadence` as the VPS user dev. Keep the Dockerfile, Compose file, scripts and Rust workspace together. You can clone `https://github.com/cameyer260/cadence.git` or transfer a tracked source snapshot. Keep build output, local data, secrets, node_modules and Git metadata out of the image.
3. In the existing Cloudflare Zero Trust team, protect the exact hostname `books.christophermeyer.dev` with a self-hosted Access application before routing traffic. Use an Allow policy for your Google identity and a Service Auth policy selecting one dedicated service token. Record the application's AUD tag. Keep the service ID and secret for the CLI and iPhone. The server needs only the team slug and AUD. Avoid bypass policies. See [Access token validation](https://developers.cloudflare.com/cloudflare-one/access-controls/applications/http-apps/authorization-cookie/validating-json/) and [service tokens](https://developers.cloudflare.com/cloudflare-one/access-controls/service-credentials/service-tokens/).
4. In the deploy directory, create .env with mode 0600 from .env.example. Fill in CF_AUD, confirm CF_TEAM, set TTS_DEFAULT_PROVIDER and add only the keys you will use. Prevent shell history, screenshots and logs from capturing credentials. The deployment script sets the container UID and GID from the invoking account. Existing data must be writable by that account.

## Narration settings

[Monthly estimates](../ARCHITECTURE.md#provider-costs) cover both generated speech and companion recordings.

Supply keys only in the server environment. Compose reads `deploy/.env`. The bare Linux executable reads exported variables at startup. Recreate the container after an environment change. The browser, CLI and Apple clients need no speech credentials.

| Variable | Effect |
| --- | --- |
| `TTS_DEFAULT_PROVIDER` | `auto` unless set. An upload can override it. |
| `TTS_FALLBACK_PROVIDER` | `deepinfra-kokoro` by default. The other choice is `deepinfra-orpheus`. |
| `DEEPINFRA_API_KEY` | Required for paid fallback and explicit DeepInfra jobs. |
| `GOOGLE_CLOUD_TTS_KEY` | Optional Cloud Text-to-Speech API key. The server sends it in the X-Goog-Api-Key header. |
| `GOOGLE_TTS_MONTHLY_LIMIT` | Whole number from 0 through 950000. Default and hard ceiling are 950000. Larger values are clamped. Zero blocks all Google submissions, including explicit uploads. |
| `GROQ_API_KEY` | Required to transcribe a companion recording for alignment. |

For **no Google TTS charges from Cadence**, keep the Google key blank and set the limit to zero. Auto uses DeepInfra for every new book. An explicit Google job will fail. Changing only the default provider does not disable Google.

To try Google first, review [Google's billing requirements](https://docs.cloud.google.com/text-to-speech/docs/get-started) and [Chirp 3 HD pricing](https://cloud.google.com/text-to-speech/pricing). Enable Cloud TTS on a billing-enabled project, restrict the key to that API and the server's egress IP when practical, and supply both providers' keys. Check whether other users or applications share the allowance. Lower the local limit to account for any prior or shared usage. Avoid running independent instances with the same allowance. Keep the server clock synchronized.

Check the upload form or the authenticated `GET /api/v1/health` response. Its `tts` object reports enabled state, limit, reservations and remaining units. Cadence estimates conservatively and counts even failed Google submissions. It has no view of Google billing. A book can change voices once at a sentence boundary. A persistent Google 429 also triggers fallback in Auto. Other errors such as rejected credentials require correction and retry. A failed job retains its checkpoints. [Routing details](../ARCHITECTURE.md#narration-and-the-google-allowance) explain retries near the monthly boundary.

## Start and verify

From the project root on the VPS, the manual commands are

```sh
./deploy/deploy.sh
docker compose --env-file deploy/.env -f deploy/docker-compose.yml logs --tail=60 cadence
curl -i http://127.0.0.1:3100/api/v1/health
```

Expect a 401 on the last request because it has no signed assertion. An unauthenticated 200 means stop and review the configuration. The service publishes only 127.0.0.1 port 3100. Keep the existing dashboard on port 3000. The container has a 1 GB memory ceiling and a 1.5 CPU allowance. The build itself runs outside these limits. Keep space available for the build and concurrent source and scratch copies.

Add a hostname route for the books host to the existing admin-dashboard tunnel targeting `http://127.0.0.1:3100`. Preserve the existing dashboard ingress and fallback. Use the existing tunnel management method. No public firewall port is needed. Confirm a private browser session encounters Access, your approved login reaches the library, and an authenticated GET /api/v1/health returns database status and disk usage. Run cadence login from your local computer using the service token, followed by cadence ls. If both clients are rejected, check the team slug, application audience, server time and access to the public key endpoint.

Start with a short disposable text file. Watch processing, play and seek, open Reading, add a bookmark and reload. Test companion audio separately. Look for 429 errors, free space and unexpected container restarts. Retry failed jobs from the library after addressing their cause. To rotate the machine credential, replace it in Access, repeat CLI login and save it on the iPhone so the Watch receives it. Remove the obsolete credential once both paths work.

## Data and recovery

Persistent files are in the project’s data directory mounted at /var/lib/cadence. The service creates db, books, uploads and backups. The backup script runs SQLite VACUUM INTO in the running container, checks the result, replaces that day's file and removes snapshots older than 14 days. The timer runs daily at 03:15 server local time and catches up a missed run when it next activates. Each checked snapshot lives at `data/backups/cadence-YYYY-MM-DD.db` on the same disk, dated in UTC. The timer assumes the path above and a user systemd manager with lingering enabled.

```sh
mkdir -p ~/.config/systemd/user
cp deploy/cadence-backup.service deploy/cadence-backup.timer ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now cadence-backup.timer
systemctl --user start cadence-backup.service
systemctl --user status cadence-backup.timer
ls -lh data/backups
```

**Snapshots contain only the database.** A disk loss can also destroy local snapshots. Re-uploading a book assigns a fresh ID and can cost money again. Old bookmarks and progress remain tied to the original ID. A matching restore needs the original book directories, including the final manifest and audio. Keep a separately protected copy of books and a matching snapshot away from the VPS. Pause uploads and let jobs finish before taking a matched backup. Include uploads if active sessions need to survive. Neither project source nor a database snapshot can reconstruct lost audio or ebook bytes.

**Before restoring an old database or starting over after data loss**, remove the Google key and set `GOOGLE_TTS_MONTHLY_LIMIT=0` for the rest of the affected month. Restoring a snapshot also rolls back reservations. Wait for a fresh allowance before enabling Google again. Deleting a book through Cadence preserves reservations.

To restore, stop Cadence, move the current data tree to a safe location, and create a clean data/db directory. Copy the chosen snapshot to data/db/cadence.db and the corresponding media tree to data/books. Do not mix in WAL or SHM files from another database. Ensure the files belong to dev, verify the database with PRAGMA quick_check, then start the service and compare the library, an audio range and a bookmark. Keep the previous data until verified. Existing client queues can replay newer positions when reconnecting.

To stop the stack without deleting the bind mount, run `docker compose --env-file deploy/.env -f deploy/docker-compose.yml down`. For a code rollback, preserve data first, restore a known source revision, check schema compatibility, then rebuild with deploy.sh. The initial schema uses CREATE TABLE IF NOT EXISTS and has no downgrade automation.
