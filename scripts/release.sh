#!/bin/bash
# Makes target/Bookstacker.zip, signed and notarized so that it opens on any Mac.
# Needs a "Developer ID Application" certificate in the keychain, and notary credentials saved once with:
#   xcrun notarytool store-credentials rectoverso
set -euo pipefail
cd "$(dirname "$0")/.."
id=$(security find-identity -v -p codesigning | awk '/Developer ID Application/ {print $2; exit}')
[ -n "$id" ] || { echo "No Developer ID Application certificate found. In Xcode: Settings, Accounts, Manage Certificates, +." >&2; exit 1; }
xcrun notarytool history --keychain-profile rectoverso >/dev/null 2>&1 || { echo "No notary credentials. Run: xcrun notarytool store-credentials rectoverso" >&2; exit 1; }
cargo test --locked
SIGN_ID=$id scripts/bundle.sh release
app=target/Bookstacker.app zip=target/Bookstacker.zip
rm -f "$zip"
ditto -c -k --keepParent "$app" "$zip"
xcrun notarytool submit "$zip" --keychain-profile rectoverso --wait
xcrun stapler staple "$app"
rm -f "$zip"
ditto -c -k --keepParent "$app" "$zip"
spctl -a -vv "$app"
shasum -a 256 "$zip"
