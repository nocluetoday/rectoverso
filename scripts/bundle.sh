#!/bin/bash
# Builds target/Bookstacker.app. Pass a cargo profile (default: release).
# Set SIGN_ID to a Developer ID to sign for distribution; otherwise the signature is local only.
set -euo pipefail
cd "$(dirname "$0")/.."
profile=${1:-release}
MACOSX_DEPLOYMENT_TARGET=12.0 cargo build --locked --profile "$profile"
app=target/Bookstacker.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "target/$profile/bookstacker" "$app/Contents/MacOS/bookstacker"
cp mac/Info.plist "$app/Contents/Info.plist"
cp mac/Bookstacker.icns LICENSE THIRD-PARTY.txt "$app/Contents/Resources/"
if [ -n "${SIGN_ID:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$SIGN_ID" "$app"
else
  codesign --force --options runtime --sign - "$app"
fi
du -sh "$app"
