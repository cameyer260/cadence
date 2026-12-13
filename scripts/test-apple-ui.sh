#!/bin/sh
# Mac only. Use an existing simulator pair. Never erase or unpair a device.
set -eu
cd "$(dirname "$0")/../apple"
curl --noproxy '*' -fsS --max-time 5 http://127.0.0.1:38129/api/v1/books | grep -q '"Morning Walk"' || {
    echo 'Start the disposable Cadence test library and loopback forward first.' >&2
    exit 1
}
if [ -z "${CADENCE_PHONE_UDID:-}" ] || [ -z "${CADENCE_WATCH_UDID:-}" ]; then
    # Select the first active pair that has both runtimes installed.
    pair=$(xcrun simctl list pairs | awk '
        /\(active,/ {active=1;watch="";next}
        /\(inactive,/ {active=0;next}
        /unavailable/ {active=0;next}
        active && /Watch: / {watch=$(NF-1)}
        active && /Phone: / && watch!="" {print $(NF-1),watch;exit}
    ' | tr -d '()')
    test -n "$pair" || { echo 'Create an iPhone and Watch pair in Xcode or set both CADENCE_*_UDID values.' >&2; exit 1; }
    CADENCE_PHONE_UDID=${pair% *}
    CADENCE_WATCH_UDID=${pair#* }
fi
for id in "$CADENCE_PHONE_UDID" "$CADENCE_WATCH_UDID"; do
    printf '%s\n' "$id" | grep -Eq '^[[:xdigit:]-]{36}$' || { echo 'Invalid simulator ID.' >&2; exit 1; }
    xcrun simctl bootstatus "$id" -b
done
xcodegen generate
out="$HOME/Library/Logs/Cadence"
mkdir -p "$out"
run=$(mktemp -d "$out/ui.XXXXXXXX")
echo "Simulator reports in $run"
test_scheme() (
    scheme=$1 platform=$2 udid=$3
    result="$run/$scheme.xcresult"
    status=0
    xcodebuild -project Cadence.xcodeproj -scheme "$scheme" -configuration Debug \
        -destination "platform=$platform Simulator,id=$udid" -resultBundlePath "$result" \
        -parallel-testing-enabled NO test || status=$?
    if test -d "$result"; then
        xcrun xcresulttool export attachments --path "$result" --output-path "$run/$scheme" || \
            echo "Open $result to view test attachments." >&2
    fi
    return "$status"
)
status=0
test_scheme Cadence iOS "$CADENCE_PHONE_UDID" || status=1
test_scheme CadenceWatch watchOS "$CADENCE_WATCH_UDID" || status=1
exit "$status"
