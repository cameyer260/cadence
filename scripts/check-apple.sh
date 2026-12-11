#!/bin/sh
# Requires macOS, Xcode, XcodeGen, and both simulator runtimes.
set -eu
cd "$(dirname "$0")/../apple"
xcodegen generate
xcodebuild -project Cadence.xcodeproj -scheme Cadence -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO build
xcodebuild -project Cadence.xcodeproj -scheme CadenceWatch -destination 'generic/platform=watchOS Simulator' CODE_SIGNING_ALLOWED=NO build
cd Packages/CadenceKit
xcodebuild -scheme CadenceKit -destination "${CADENCE_SIMULATOR:-platform=iOS Simulator,name=iPhone 16}" CODE_SIGNING_ALLOWED=NO test
