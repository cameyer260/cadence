#!/bin/sh
set -eu
cd "$(dirname "$0")"
test -s .env || { echo 'Copy .env.example to .env and fill in Access and local model settings.' >&2; exit 1; }
chmod 600 .env
mkdir -p ../data/db ../data/backups
chmod 700 ../data
CADENCE_UID=$(id -u)
CADENCE_GID=$(id -g)
export CADENCE_UID CADENCE_GID
docker compose -f docker-compose.yml --env-file .env config --quiet
docker compose -f docker-compose.yml --env-file .env up --build -d
docker compose -f docker-compose.yml --env-file .env ps
