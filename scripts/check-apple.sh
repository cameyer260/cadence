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
cd Packages/CadenceKit
xcodebuild -scheme CadenceKit -destination "$CADENCE_SIMULATOR" CODE_SIGNING_ALLOWED=NO test
