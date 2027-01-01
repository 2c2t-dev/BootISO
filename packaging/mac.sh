#!/bin/bash
# Makes the disk image for macOS, for Apple and Intel chips: packaging/mac.sh BootISO.dmg
# Needs Xcode, Node.js and Rust with both Apple targets. To sign and notarize it:
#   APPLE_SIGNING_IDENTITY                       a "Developer ID Application" identity of the keychain
#   APPLE_API_ISSUER, APPLE_API_KEY, APPLE_API_KEY_PATH   an App Store Connect key (issuer, id, .p8 file)
set -euo pipefail
# Apple's own tools first: Python brings another "xattr".
export PATH=/usr/bin:$PATH
out=$1
cd "$(dirname "$0")/.."
target=${CARGO_TARGET_DIR:-target}/universal-apple-darwin/release/bundle
rm -rf "$target/dmg" "$target/macos"
(cd ui && npm ci --silent)
# CI=true: the image is laid out without opening the Finder.
CI=true npx --yes @tauri-apps/cli@2 build --target universal-apple-darwin --bundles app,dmg
cp "$target"/dmg/*.dmg "$out"
if [ -n "${APPLE_API_KEY:-}" ]; then
  # The application is already notarized: the image is too, so it opens without a network.
  xcrun notarytool submit "$out" --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER" --wait
  xcrun stapler staple "$out"
fi
