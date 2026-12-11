#!/bin/sh
set -eu
umask 077
cd "$(dirname "$0")"
if [ -z "${CADENCE_BACKUP_ROOT:-}" ]; then
  exec docker compose --env-file .env -f docker-compose.yml exec -T cadence \
    env CADENCE_BACKUP_ROOT=/var/lib/cadence sh -s < backup-db.sh
fi
cd "$CADENCE_BACKUP_ROOT"
test -s db/cadence.db
mkdir -p backups
out="backups/cadence-$(date -u +%F).db"
tmp="$out.$$.tmp"
trap 'rm -f "$tmp"' EXIT
sqlite3 -cmd '.timeout 10000' db/cadence.db "VACUUM INTO '$tmp'"
test "$(sqlite3 "$tmp" 'PRAGMA quick_check')" = ok
mv "$tmp" "$out"
find backups -type f -name 'cadence-????-??-??.db' -mtime +13 -delete
