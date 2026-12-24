#!/bin/bash
# Run by Xcode: builds the Rust engine for the platform Xcode is building.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
# Xcode's settings would otherwise reach build tools that run on the Mac.
unset SDKROOT LIBRARY_PATH
case "$PLATFORM_NAME" in iphonesimulator) target=aarch64-apple-ios-sim ;; *) target=aarch64-apple-ios ;; esac
case "$CONFIGURATION" in Release) profile=release ;; *) profile=fast ;; esac
cargo rustc --locked --lib --profile "$profile" --target "$target" --crate-type staticlib
cp "target/$target/$profile/libbookstacker.a" "$BUILT_PRODUCTS_DIR/"
