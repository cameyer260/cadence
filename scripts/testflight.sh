#!/bin/sh
# Explicit release command. Keep signing and App Store Connect login on the Mac.
set -eu
usage() {
    echo 'Usage: CADENCE_TEAM_ID=YOURTEAMID ./scripts/testflight.sh archive|upload BUILD_NUMBER' >&2
    exit 2
}
test "$#" = 2 || usage
case $1 in archive|upload) ;; *) usage;; esac
case $2 in ''|0*|*[!0-9]*) usage;; esac
printf '%s\n' "${CADENCE_TEAM_ID:-}" | grep -Eq '^[A-Z0-9]{10}$' || usage
test "$(uname)" = Darwin || { echo 'This command requires a Mac.' >&2; exit 1; }
cd "$(dirname "$0")/../apple"
umask 077
build=$2
root="$HOME/Library/Developer/Cadence/Archives"
folder="$root/$build"
archive="$folder/Cadence.xcarchive"
app="$archive/Products/Applications/Cadence.app"
watch="$app/Watch/CadenceWatch.app"
widget="$watch/PlugIns/ResumeWidget.appex"
if [ "$1" = archive ]; then
    mkdir -p "$root"
    mkdir "$folder" || { echo 'Build directory already exists. Choose a new build number.' >&2; exit 1; }
    xcodegen generate
    xcodebuild -project Cadence.xcodeproj -scheme Cadence -configuration Release \
        -destination 'generic/platform=iOS' -archivePath "$archive" \
        DEVELOPMENT_TEAM="$CADENCE_TEAM_ID" CURRENT_PROJECT_VERSION="$build" \
        -allowProvisioningUpdates archive
fi
for bundle in "$app" "$watch" "$widget"; do
    test -f "$bundle/Info.plist" || { echo "Incomplete archive. Missing $bundle" >&2; exit 1; }
    test "$(plutil -extract CFBundleVersion raw -o - "$bundle/Info.plist")" = "$build" || {
        echo "Unexpected build number in $bundle" >&2; exit 1
    }
    codesign --verify --strict "$bundle"
    codesign -dv "$bundle" 2>&1 | grep -Fxq "TeamIdentifier=$CADENCE_TEAM_ID" || {
        echo "Unexpected signing team for $bundle" >&2; exit 1
    }
done
if [ "$1" = archive ]; then
    echo "Checked archive at $archive. Nothing was uploaded."
    exit 0
fi
# Never call this from a build, test or post-archive hook.
cat > "$folder/ExportOptions.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
    <key>method</key><string>app-store-connect</string>
    <key>destination</key><string>upload</string>
    <key>teamID</key><string>$CADENCE_TEAM_ID</string>
    <key>signingStyle</key><string>automatic</string>
    <key>manageAppVersionAndBuildNumber</key><false/>
    <key>testFlightInternalTestingOnly</key><true/>
</dict></plist>
PLIST
xcodebuild -exportArchive -archivePath "$archive" -exportPath "$folder/export" \
    -exportOptionsPlist "$folder/ExportOptions.plist" -allowProvisioningUpdates
