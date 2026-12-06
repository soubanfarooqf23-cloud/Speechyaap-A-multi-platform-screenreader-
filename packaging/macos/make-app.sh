#!/bin/bash
# Builds target/release/Speechyaap.app (ad-hoc signed). Usage: packaging/macos/make-app.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
cargo build --release -p speechyaap-app -p speechyaap-eci-host
APP=target/release/Speechyaap.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp packaging/macos/Info.plist "$APP/Contents/"
cp target/release/speechyaap target/release/speechyaap-eci-host "$APP/Contents/MacOS/"
# A stable certificate keeps macOS privacy grants across rebuilds; ad-hoc
# signatures change with every build and silently lose them.
ID="${SPEECHYAAP_SIGN_ID:-$(security find-identity -v -p codesigning | awk -F'"' '/Developer ID Application|Apple Development/{print $2; exit}')}"
codesign --force --options runtime --sign "${ID:--}" --identifier org.lumen-sr.lumen "$APP/Contents/MacOS/speechyaap-eci-host"
codesign --force --options runtime --sign "${ID:--}" --identifier org.lumen-sr.lumen "$APP"
echo "signed with: ${ID:-ad-hoc}"
echo "built $APP"
