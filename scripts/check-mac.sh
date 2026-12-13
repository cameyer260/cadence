#!/bin/sh
# Run on Linux. Share only a temporary, key-free server on Mac loopback.
set -eu
cd "$(dirname "$0")/.."
case ${1:-} in
    ""|-*|*[!a-zA-Z0-9.@_-]*) echo 'Usage: ./scripts/check-mac.sh [user@]mac-host' >&2; exit 2;;
esac
host=$1
test "$#" = 1
revision=$(git rev-parse HEAD)
test -x target/release/cadence-server && test -x target/release/cadence || {
    echo 'Run ./scripts/verify.sh first.' >&2
    exit 1
}
ssh_mac() {
    ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o ConnectTimeout=12 \
        -o ServerAliveInterval=30 -o ServerAliveCountMax=4 -o ForwardAgent=no "$@"
}
# Only fast-forward a clean Cadence checkout. Never reset, stash or overwrite Mac work.
ssh_mac "$host" sh -s -- "$revision" <<'MAC'
set -eu
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
test "$(uname)" = Darwin
repo=https://github.com/cameyer260/cadence.git
mkdir -p "$HOME/code"
cd "$HOME/code"
export GIT_TERMINAL_PROMPT=0
if [ ! -e cadence ]; then git clone "$repo" cadence; fi
cd cadence
test "$(git rev-parse --show-toplevel)" = "$(pwd -P)"
case "$(git remote get-url origin)" in
    "$repo"|git@github.com:cameyer260/cadence.git) ;;
    *) echo 'Unexpected origin in ~/code/cadence.' >&2; exit 1;;
esac
if [ "$(git branch --show-current)" != main ] || [ -n "$(git status --porcelain --untracked-files=no)" ]; then
    echo 'Expected a clean main checkout in ~/code/cadence.' >&2
    exit 1
fi
git fetch origin main
test "$(git rev-parse FETCH_HEAD)" = "$1" || { echo 'Push the Linux revision to main first.' >&2; exit 1; }
git merge --ff-only "$1"
test "$(git rev-parse HEAD)" = "$1" || { echo 'The Mac has additional commits.' >&2; exit 1; }
xcodebuild -version
xcodegen --version
xcrun simctl list pairs
xcrun simctl list runtimes
./scripts/check-apple.sh
MAC

tmp=$(mktemp -d)
node scripts/simulator-library.mjs >"$tmp/server.log" 2>&1 &
server=$!
cleanup() {
    kill "$server" 2>/dev/null || true
    wait "$server" || true
    rm -rf "$tmp"
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP
n=0
until grep -q '^Simulator fixtures available' "$tmp/server.log"; do
    n=$((n+1))
    if ! kill -0 "$server" 2>/dev/null || [ "$n" -gt 1200 ]; then
        cat "$tmp/server.log" >&2
        exit 1
    fi
    sleep 0.1
done
cat "$tmp/server.log"
ssh_mac -o ExitOnForwardFailure=yes -R 127.0.0.1:38129:127.0.0.1:38129 "$host" \
    'cd "$HOME/code/cadence" && PATH="/opt/homebrew/bin:/usr/local/bin:$PATH" ./scripts/test-apple-ui.sh'
