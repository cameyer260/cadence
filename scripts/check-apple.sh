#!/bin/sh
# Requires macOS, Xcode, XcodeGen, and both simulator runtimes.
set -eu
cd "$(dirname "$0")/../apple"
xcodegen generate
if ! xcrun simctl list runtimes | grep -E '^watchOS ' | grep -qv unavailable; then
    echo 'Missing watchOS runtime. On the Mac use xcodebuild -downloadPlatform watchOS.' >&2
    exit 1
fi
if [ -z "${CADENCE_SIMULATOR:-}" ]; then
  phone=$(xcrun simctl list devices available | awk '/^[[:space:]]+iPhone/ {print $(NF-1);exit}' | tr -d '()')
  test -n "$phone" || { echo 'Missing iPhone simulator.' >&2; exit 1; }
  CADENCE_SIMULATOR="platform=iOS Simulator,id=$phone"
fi
xcodebuild -project Cadence.xcodeproj -scheme Cadence -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO build
xcodebuild -project Cadence.xcodeproj -scheme CadenceWatch -destination 'generic/platform=watchOS Simulator' CODE_SIGNING_ALLOWED=NO build
ios_dir=$(xcodebuild -project Cadence.xcodeproj -scheme Cadence -destination 'generic/platform=iOS Simulator' -showBuildSettings | awk -F' = ' '$1 ~ /^[[:space:]]*TARGET_BUILD_DIR$/ {print $2; exit}')
app="$ios_dir/Cadence.app"
watch="$app/Watch/CadenceWatch.app"
widget="$watch/PlugIns/ResumeWidget.appex"
test -d "$app" && test -d "$watch" && test -d "$widget" || {
    echo "Expected embedded Watch app and ResumeWidget inside $app" >&2
    exit 1
}
/usr/libexec/PlistBuddy -c 'Print :UIBackgroundModes:0' "$app/Info.plist" | grep -qx 'audio'
/usr/libexec/PlistBuddy -c 'Print :UIBackgroundModes:0' "$watch/Info.plist" | grep -qx 'audio'
if /usr/libexec/PlistBuddy -c 'Print :WKBackgroundModes' "$watch/Info.plist" >/dev/null 2>&1; then
    echo "CadenceWatch Info.plist must not set WKBackgroundModes" >&2
    exit 1
fi
echo "Verified Apple bundle layout: $app (Watch + ResumeWidget + audio background modes)"
cd Packages/CadenceKit
xcodebuild -scheme CadenceKit -destination "$CADENCE_SIMULATOR" CODE_SIGNING_ALLOWED=NO test
