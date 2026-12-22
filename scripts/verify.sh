#!/bin/sh
# Local checks only. Tests use temporary storage, in-process routing and loopback fixtures.
set -eu
cd "$(dirname "$0")/.."
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
target/release/cadence push --help >/dev/null
target/release/cadence models --help >/dev/null
node scripts/simulator-library.mjs --check
node web/tests/model.mjs
node web/tests/api.mjs
sh scripts/test-install-cli.sh
node --check web/worker.js
node --check web/vite.config.js
node --check scripts/simulator-library.mjs
node --check web/tests/integration.mjs
for f in deploy/*.sh scripts/*.sh; do sh -n "$f"; done
CF_AUD=local-placeholder docker compose --env-file deploy/.env.example -f deploy/docker-compose.yml config --quiet
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/db"
sqlite3 "$tmp/db/cadence.db" < crates/server/schema.sql >/dev/null
sqlite3 "$tmp/db/cadence.db" <<'SQL'
PRAGMA foreign_keys=ON;
CREATE TABLE IF NOT EXISTS published_imports(client_job_id TEXT PRIMARY KEY, book_id TEXT NOT NULL REFERENCES books(id));
INSERT INTO books(id,data) VALUES('backup-book','{"title":"Backup fixture","provider":"kokoro"}');
INSERT INTO jobs(book_id,status,progress_pct,stage_label,attempts,last_error)
  VALUES('backup-book','QUEUED',0,'Queued',0,NULL);
INSERT INTO published_imports(client_job_id,book_id) VALUES('local-job-fixture','backup-book');
SQL
CADENCE_BACKUP_ROOT="$tmp" deploy/backup-db.sh
# A second run should replace today's snapshot and prune only expired Cadence files.
snapshot="$tmp/backups/cadence-$(date -u +%F).db"
test "$(sqlite3 "$snapshot" 'pragma quick_check')" = ok
test "$(sqlite3 "$snapshot" 'SELECT status FROM jobs')" = QUEUED
sqlite3 "$tmp/db/cadence.db" "UPDATE jobs SET status='FAILED',progress_pct=25,stage_label='Narrating',attempts=2,last_error='missing local models' WHERE book_id='backup-book';"
expired="$tmp/backups/cadence-2001-01-01.db"
unrelated="$tmp/backups/unrelated.db"
fresh="$tmp/backups/cadence-2001-01-02.db"
touch -t 200101010000 "$expired" "$unrelated"
touch "$fresh"
CADENCE_BACKUP_ROOT="$tmp" deploy/backup-db.sh
test ! -e "$expired"
test -e "$unrelated"
test -e "$fresh"
# Recover from the replacement snapshot and preserve retry state and publication identity.
cp "$snapshot" "$tmp/recovered.db"
for db in "$snapshot" "$tmp/recovered.db"; do
  test "$(sqlite3 "$db" 'pragma quick_check')" = ok
  test -z "$(sqlite3 "$db" 'pragma foreign_key_check')"
  test "$(sqlite3 "$db" 'SELECT id,data,deleted_at FROM books')" = 'backup-book|{"title":"Backup fixture","provider":"kokoro"}|'
  test "$(sqlite3 "$db" 'SELECT book_id,status,progress_pct,stage_label,attempts,last_error FROM jobs')" = 'backup-book|FAILED|25|Narrating|2|missing local models'
  test "$(sqlite3 "$db" 'SELECT client_job_id,book_id FROM published_imports')" = 'local-job-fixture|backup-book'
done
(cd web && npm run check && npm run build)
