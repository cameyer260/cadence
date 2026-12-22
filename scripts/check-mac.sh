#!/bin/sh
# Run on Linux. Send a private, tracked snapshot and share only a test server.
# CADENCE_ALLOW_DIRTY=1 still sends HEAD, never uncommitted working-tree files.
set -eu
cd "$(dirname "$0")/.."
case ${1:-} in
    ""|-*|*[!a-zA-Z0-9.@_-]*) echo 'Usage: ./scripts/check-mac.sh [user@]mac-host' >&2; exit 2;;
esac
host=$1
test "$#" = 1
repo=$(pwd -P)
git_repo() {
    if [ -f .local-git/HEAD ]; then
        git --git-dir=.local-git --work-tree=. "$@"
    else
        git "$@"
    fi
}
revision=$(git_repo rev-parse HEAD)
working_changes=$(git_repo status --porcelain --untracked-files=all)
if [ -n "$working_changes" ]; then
    if [ "${CADENCE_ALLOW_DIRTY:-0}" != 1 ]; then
        echo 'Working tree has tracked or untracked edits. Commit or remove them before testing the reviewed HEAD.' >&2
        echo 'CADENCE_ALLOW_DIRTY=1 tests committed HEAD only; it does not include local edits.' >&2
        exit 1
    fi
    echo "Warning: ignoring working-tree edits; testing committed HEAD $revision only." >&2
fi
test -x target/release/cadence-server && test -x target/release/cadence || {
    echo 'Run ./scripts/verify.sh first.' >&2
    exit 1
}
phone=${CADENCE_PHONE_UDID:-}
watch=${CADENCE_WATCH_UDID:-}
if [ -n "$phone$watch" ]; then
    for id in "$phone" "$watch"; do
        printf '%s\n' "$id" | grep -Eq '^[[:xdigit:]-]{36}$' || {
            echo 'Set both CADENCE_PHONE_UDID and CADENCE_WATCH_UDID to simulator IDs.' >&2; exit 2;
        }
    done
fi
ssh_mac() {
    # A private connection prevents cleanup from affecting a user's SSH master.
    set -- -o BatchMode=yes -o StrictHostKeyChecking=yes -o ConnectTimeout=12 \
        -o ServerAliveInterval=30 -o ServerAliveCountMax=4 -o ForwardAgent=no \
        -o ControlMaster=no -o ControlPath=none -o ForkAfterAuthentication=no "$@"
    if [ "${cadence_ssh_exec:-0}" = 1 ]; then exec ssh "$@"; fi
    ssh "$@"
}
quote() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }
valid_run() { printf '%s\n' "$1" | LC_ALL=C grep -Eq '^/.*/CadenceRuns/run\.[a-zA-Z0-9]{8}$'; }
valid_report() { printf '%s\n' "$1" | LC_ALL=C grep -Eq '^/.*/Library/Logs/Cadence/ui\.[a-zA-Z0-9]{8}$'; }

umask 077
reports_root=${CADENCE_MAC_REPORTS_DIR:-/tmp/cadence-mac-reports}
mkdir -p "$reports_root"
reports_root=$(cd "$reports_root" && pwd -P)
case "$reports_root/" in
    "$repo/"*) echo 'CADENCE_MAC_REPORTS_DIR must be outside the working tree.' >&2; exit 2;;
esac
reports=$(mktemp -d "$reports_root/run-$revision-$(date -u +%Y%m%dT%H%M%SZ).XXXXXXXX")
tmp=$(mktemp -d)
run= run_q= server= forward= worker=
cleanup() {
    result=$?
    trap - 0
    trap '' INT TERM HUP
    set +e
    quiesced=0 copied_logs=0 copied_ui=0 report=
    if [ -n "$run" ]; then
        # Stop only this run's test process tree and simulators it booted.
        if ssh_mac "$host" "sh -s -- $run_q" <<'MAC'
set -eu
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
run=$1
stop_tree() {
    for child in $(ps -axo pid=,ppid= | awk -v parent="$1" '$2 == parent {print $1}'); do
        stop_tree "$child"
    done
    kill -TERM "$1" 2>/dev/null || :
}
if [ -f "$run/worker.pid" ]; then
    pid=$(cat "$run/worker.pid")
    case $pid in ''|*[!0-9]*) exit 1;; esac
    if kill -0 "$pid" 2>/dev/null; then
        command=$(ps -ww -p "$pid" -o command=)
        case $command in
            *"$run"*) ;;
            *) echo 'Refusing to stop a process outside this Mac run.' >&2; exit 1;;
        esac
        stop_tree "$pid"
        n=0
        while kill -0 "$pid" 2>/dev/null; do
            n=$((n+1))
            test "$n" -le 30 || { echo 'Mac test process did not stop.' >&2; exit 1; }
            sleep 1
        done
    fi
fi
if [ -f "$run/booted-simulators" ]; then
    while IFS= read -r id; do
        printf '%s\n' "$id" | grep -Eq '^[[:xdigit:]-]{36}$' || exit 1
        xcrun simctl shutdown "$id" || :
    done <"$run/booted-simulators"
fi
mkdir -p "$run/logs"
MAC
        then quiesced=1; else result=1; fi
    fi
    for pid in "$worker" "$forward" "$server"; do
        if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || :; wait "$pid" 2>/dev/null || :; fi
    done
    if [ -n "$run" ] && [ "$quiesced" = 1 ]; then
        if ssh_mac "$host" "tar -cf - -C $run_q logs" >"$tmp/logs.tar" &&
            tar -xf "$tmp/logs.tar" -C "$reports"; then
            copied_logs=1
        else
            echo 'Could not retrieve all Mac build/test logs.' >&2
            result=1
        fi
        if [ -f "$reports/logs/test-apple-ui.log" ]; then
            report=$(sed -n 's/^Simulator reports in //p' "$reports/logs/test-apple-ui.log")
        fi
        if [ -n "$report" ]; then
            case $report in *'
'*) report=invalid;; esac
            if valid_report "$report"; then
                report_q=$(quote "$report")
                # Keep result bundles, exported screenshots and readable summaries.
                ssh_mac "$host" "sh -s -- $report_q" <<'MAC' || :
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
for scheme in Cadence CadenceWatch; do
    bundle="$1/$scheme.xcresult"
    if [ -d "$bundle" ]; then
        xcrun xcresulttool get test-results summary --path "$bundle" \
            >"$1/$scheme-summary.json" 2>"$1/$scheme-summary.log" || :
    fi
done
MAC
                mkdir -p "$reports/simulator"
                if ssh_mac "$host" "tar -cf - -C $report_q ." >"$tmp/ui.tar" &&
                    tar -xf "$tmp/ui.tar" -C "$reports/simulator"; then
                    copied_ui=1
                else
                    echo "Report retrieval failed; preserving Mac reports at $report" >&2
                    result=1
                fi
            else
                echo 'Refusing an unexpected Mac simulator report path.' >&2
                result=1
            fi
        fi
        if [ "$copied_logs" = 1 ] && { [ -z "$report" ] || [ "$copied_ui" = 1 ]; }; then
            # Paths were validated and quoted; never remove tools, runtimes or pairs.
            remove="rm -rf -- $run_q"
            if [ "$copied_ui" = 1 ]; then remove="$remove $report_q"; fi
            ssh_mac "$host" "$remove" || result=1
        else
            echo "Preserving Mac run for recovery: $run" >&2
        fi
    elif [ -n "$run" ]; then
        echo "Could not stop Mac tests; preserving run for recovery: $run" >&2
    fi
    rm -rf "$tmp"
    echo "Mac test reports saved to $reports"
    exit "$result"
}
trap cleanup 0
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

candidate_run=$(ssh_mac "$host" 'set -eu
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
test "$(uname)" = Darwin
umask 077 && mkdir -p "$HOME/CadenceRuns" && mktemp -d "$HOME/CadenceRuns/run.XXXXXXXX"')
case $candidate_run in *'
'*) echo 'Unexpected Mac snapshot path.' >&2; exit 1;; esac
valid_run "$candidate_run" || { echo 'Unexpected Mac snapshot path.' >&2; exit 1; }
run=$candidate_run
run_q=$(quote "$run")
echo "Testing local revision $revision in Mac snapshot $run"
# A marker also checks the producer's exit status without non-POSIX pipefail.
(git_repo archive "$revision" && : >"$tmp/archive-ok") | ssh_mac "$host" "tar -xf - -C $run_q"
test -f "$tmp/archive-ok" || { echo 'git archive failed.' >&2; exit 1; }
ssh_mac "$host" "mkdir -p $run_q/logs"

mac_check() {
    # With cadence_ssh_exec=1, the background PID is SSH itself, not a wrapper.
    ssh_mac "$host" "sh -s -- $run_q '$1' $(quote "$phone") $(quote "$watch")" <<'MAC'
set -eu
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
run=$1 mode=$2
cd "$run"
printf '%s\n' "$$" >"$run/worker.pid"
trap 'rm -f "$run/worker.pid"' 0
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP
if [ "$mode" = check-apple ]; then
    phone=$3 watch=$4
    if [ -z "$phone$watch" ]; then
        pair=$(xcrun simctl list pairs | awk '
            /\(active,/ {active=1;watch="";next}
            /\(inactive,/ {active=0;next}
            /unavailable/ {active=0;next}
            active && /Watch: / {watch=$(NF-1)}
            active && /Phone: / && watch!="" {print $(NF-1),watch;exit}
        ' | tr -d '()')
        test -n "$pair" || { echo 'Select an existing available iPhone/Watch simulator pair.' >&2; exit 1; }
        phone=${pair% *} watch=${pair#* }
    fi
    printf '%s\n' "$phone" >"$run/phone"
    printf '%s\n' "$watch" >"$run/watch"
    for id in "$phone" "$watch"; do
        printf '%s\n' "$id" | grep -Eq '^[[:xdigit:]-]{36}$' || exit 1
        device=$(xcrun simctl list devices available | grep -F "($id)")
        case $device in
            *'(Booted)'*) ;; # Preserve simulators already running before this run.
            *'(Shutdown)'*)
                printf '%s\n' "$id" >>"$run/booted-simulators"
                xcrun simctl bootstatus "$id" -b
                ;;
            *) echo "Simulator $id is not available in a stable state." >&2; exit 1;;
        esac
    done
else
    phone=$(cat "$run/phone") watch=$(cat "$run/watch")
fi
export CADENCE_PHONE_UDID=$phone CADENCE_WATCH_UDID=$watch
export CADENCE_SIMULATOR="platform=iOS Simulator,id=$phone"
./scripts/"$mode".sh >"$run/logs/$mode.log" 2>&1 &
child=$!
status=0
wait "$child" || status=$?
cat "$run/logs/$mode.log"
exit "$status"
MAC
}
cadence_ssh_exec=1 mac_check check-apple >"$reports/check-apple-ssh.log" 2>&1 &
worker=$!
status=0
wait "$worker" || status=$?
worker=
cat "$reports/check-apple-ssh.log"
test "$status" = 0 || exit "$status"

node scripts/simulator-library.mjs >"$reports/server.log" 2>&1 &
server=$!
n=0
until grep -q '^Simulator fixtures available' "$reports/server.log"; do
    n=$((n+1))
    if ! kill -0 "$server" 2>/dev/null || [ "$n" -gt 1200 ]; then
        cat "$reports/server.log" >&2
        exit 1
    fi
    sleep 0.1
done
cat "$reports/server.log"
cadence_ssh_exec=1 ssh_mac -n -N -T -o ExitOnForwardFailure=yes \
    -R 127.0.0.1:38129:127.0.0.1:38129 "$host" >"$reports/ssh-forward.log" 2>&1 &
forward=$!
n=0
until ssh_mac "$host" 'curl --noproxy "*" -fsS --max-time 2 http://127.0.0.1:38129/api/v1/books' >"$tmp/forward-probe" 2>/dev/null &&
    grep -q '"Morning Walk"' "$tmp/forward-probe"; do
    n=$((n+1))
    if ! kill -0 "$forward" 2>/dev/null || [ "$n" -gt 30 ]; then
        cat "$reports/ssh-forward.log" >&2
        echo 'Mac loopback forward did not become ready.' >&2
        exit 1
    fi
    sleep 1
done
kill -0 "$forward" # Do not mistake a pre-existing listener for our forward.
cadence_ssh_exec=1 mac_check test-apple-ui >"$reports/test-apple-ui-ssh.log" 2>&1 &
worker=$!
status=0
wait "$worker" || status=$?
worker=
cat "$reports/test-apple-ui-ssh.log"
exit "$status"
