#!/bin/sh
# Run after scripts/verify.sh. Only start local servers with synthetic data.
set -eu
cd "$(dirname "$0")/../web"
tmp=$(mktemp -d)
pid=
stop_server() {
  if [ -n "$pid" ]; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    pid=
  fi
}
trap 'stop_server; rm -rf "$tmp"' EXIT
check() {
  port=$1 task=$2
  shift 2
  ./node_modules/.bin/vite "$@" --host 127.0.0.1 --port "$port" --strictPort > "$tmp/vite.log" 2>&1 &
  pid=$!
  tries=0
  until grep -q "127.0.0.1:$port" "$tmp/vite.log"; do
    if ! kill -0 "$pid" 2>/dev/null || [ "$tries" -ge 100 ]; then
      cat "$tmp/vite.log" >&2
      exit 1
    fi
    tries=$((tries+1))
    sleep 0.1
  done
  BASE_URL="http://127.0.0.1:$port/" npm run "$task"
  stop_server
}
check 5173 test:browser
check 4173 test:shell preview
node tests/integration.mjs
