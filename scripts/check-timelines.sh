#!/bin/sh
# Share the local Rust processing pipeline's actual JSON with both client implementations.
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/fixtures" "$tmp/models"
CADENCE_MODELS_DIR="$tmp/models" CADENCE_TEST_TIMELINES="$tmp/fixtures" cargo test --locked -p cadence-server tests::pipeline
node scripts/timelines/check.mjs "$tmp/fixtures"
cp apple/Packages/CadenceKit/Sources/CadenceKit/Models.swift scripts/timelines/main.swift "$tmp"
if command -v swiftc >/dev/null; then
  (cd "$tmp" && swiftc Models.swift main.swift -o check && ./check)
else
  podman run --rm --network none -v "$tmp:/check:ro" -w /check docker.io/library/swift:6.2 \
    sh -ec 'swiftc Models.swift main.swift -o /tmp/check && /tmp/check'
fi
