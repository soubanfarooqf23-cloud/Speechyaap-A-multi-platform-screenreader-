#!/bin/bash
# Rebuild the signed Speechyaap.app with the bundled voice and install it in /Applications.
set -euo pipefail
cd "$(dirname "$0")/../.."
packaging/macos/make-app.sh >/dev/null
APP=target/release/Speechyaap.app
mkdir -p "$APP/Contents/Resources"
[ -d target/release/voice ] || packaging/fetch-voice.sh macos target/release >/dev/null
cp -R target/release/voice "$APP/Contents/Resources/"
ID="${SPEECHYAAP_SIGN_ID:-$(security find-identity -v -p codesigning | awk -F'"' '/Developer ID Application|Apple Development/{print $2; exit}')}"
find "$APP/Contents/Resources/voice" -name '*.dylib' -exec codesign --force --options runtime --timestamp=none --sign "$ID" {} \; 2>/dev/null
codesign --force --options runtime --sign "$ID" --identifier org.lumen-sr.lumen "$APP" 2>/dev/null
rm -rf /Applications/Speechyaap.app && cp -R "$APP" /Applications/
echo "installed /Applications/Speechyaap.app (signed: $ID)"
