#!/bin/sh
# macOS: build a debug Strand.app to try a change in the real app, and clean up after.
#
#   scripts/debug-app.sh [repository]   build, then open it as a separate Strand (on the repository, if given)
#   scripts/debug-app.sh clean          quit it, and remove the built apps so the Launchpad doesn't list extra Strands
#
# The build skips the updater packages, which need the signing key that only CI has.
set -e
cd "$(dirname "$0")/.."
LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister

if [ "$1" = "clean" ]; then
  for app in target/debug/bundle/macos/Strand.app target/release/bundle/macos/Strand.app; do
    [ -d "$app" ] || continue
    pkill -f "$PWD/$app/" 2>/dev/null || true
    "$LSREGISTER" -u "$PWD/$app" 2>/dev/null || true
    rm -rf "$app"
    echo "removed $app"
  done
  exit 0
fi

pnpm tauri build --debug --bundles app --config '{"bundle":{"createUpdaterArtifacts":false}}'
APP="$PWD/target/debug/bundle/macos/Strand.app"
if [ -n "$1" ]; then open -n "$APP" --args "$1"; else open -n "$APP"; fi
echo "opened $APP; scripts/debug-app.sh clean when done"
