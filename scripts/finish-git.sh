#!/bin/sh
# Restore standard Git discovery after leaving an environment with a read-only .git.
set -eu
cd "$(dirname "$0")/.."
test -f .local-git/HEAD || { echo 'No separate Git directory here.' >&2; exit 1; }
if [ -e .git ] || [ -L .git ]; then
    echo 'Leaving existing .git untouched. Inspect both histories before changing anything.' >&2
    exit 1
fi
mv .local-git .git
git status --short --branch
