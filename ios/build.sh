#!/bin/bash
# Makes ios/Bookstacker.xcodeproj, and builds it for the simulator into target/ios.
# Needs: brew install xcodegen; rustup target add aarch64-apple-ios aarch64-apple-ios-sim
set -euo pipefail
cd "$(dirname "$0")"
xcodegen generate --quiet
xcodebuild -project Bookstacker.xcodeproj -scheme Bookstacker -configuration "${1:-Debug}" -sdk iphonesimulator -arch arm64 \
  -derivedDataPath ../target/ios CODE_SIGNING_ALLOWED=NO -quiet build
echo "target/ios/Build/Products/${1:-Debug}-iphonesimulator/Bookstacker.app"
