#!/bin/sh
# Parse all app sources and test only the part of CadenceKit that needs no Apple SDK.
# Run under a Linux Swift 6 toolchain. Mac verification lives in check-apple.sh.
set -eu
cd "$(dirname "$0")/.."
find apple -name .build -prune -o -name '*.swift' -print0 | xargs -0 -n 1 swiftc -parse
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/Sources/CadenceKit" "$tmp/Tests/CadenceKitTests"
for file in Models Endpoint SyncState; do
  cp "apple/Packages/CadenceKit/Sources/CadenceKit/$file.swift" "$tmp/Sources/CadenceKit/"
done
cp apple/Packages/CadenceKit/Tests/CadenceKitTests/ModelsTests.swift "$tmp/Tests/CadenceKitTests/"
cat > "$tmp/Package.swift" <<'SWIFT'
// swift-tools-version: 5.10
import PackageDescription
let package = Package(
    name: "CadenceKit",
    targets: [
        .target(name: "CadenceKit"),
        .testTarget(name: "CadenceKitTests", dependencies: ["CadenceKit"])
    ]
)
SWIFT
swift test --package-path "$tmp"
