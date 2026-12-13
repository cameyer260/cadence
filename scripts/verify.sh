#!/bin/sh
# Local checks only. Tests use temporary storage, in-process routing and loopback fixtures.
set -eu
cd "$(dirname "$0")/.."
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
target/release/cadence push --help >/dev/null
node scripts/simulator-library.mjs --check
node web/tests/model.mjs
node web/tests/api.mjs
sh scripts/test-install-cli.sh
node --check web/worker.js
node --check web/vite.config.js
for f in deploy/*.sh scripts/*.sh; do sh -n "$f"; done
CF_AUD=local-placeholder docker compose --env-file deploy/.env.example -f deploy/docker-compose.yml config --quiet
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/db"
sqlite3 "$tmp/db/cadence.db" < crates/server/schema.sql >/dev/null
CADENCE_BACKUP_ROOT="$tmp" deploy/backup-db.sh
# A second run should replace today's snapshot and prune only expired Cadence files.
snapshot=$(find "$tmp/backups" -name 'cadence-*.db')
test "$(sqlite3 "$snapshot" 'pragma quick_check')" = ok
sqlite3 "$tmp/db/cadence.db" "INSERT INTO google_tts_usage(month,chars,reserved_at) VALUES('2001-01',123,'fixture');"
expired="$tmp/backups/cadence-2001-01-01.db"
unrelated="$tmp/backups/unrelated.db"
fresh="$tmp/backups/cadence-2001-01-02.db"
touch -t 200101010000 "$expired" "$unrelated"
touch "$fresh"
CADENCE_BACKUP_ROOT="$tmp" deploy/backup-db.sh
test ! -e "$expired"
test -e "$unrelated"
test -e "$fresh"
test "$(sqlite3 "$snapshot" 'SELECT sum(chars) FROM google_tts_usage')" = 123
if test -x web/node_modules/.bin/vite; then
  (cd web && npm run check && npm run build)
else
  echo 'Full web checks skipped. Install web dependencies to run tsc and Vite.' >&2
  esbuild web/src/main.tsx --bundle --format=esm --packages=external --outdir="$tmp/web"
fi
