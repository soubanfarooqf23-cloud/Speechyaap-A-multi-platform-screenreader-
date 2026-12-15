#!/bin/bash
# Builds every release with the bundled natural voice:
#   macOS universal app (signed), Windows x64, Linux x86_64 and aarch64.
# Output: ~/Downloads/Speechyaap-<version>-release/ (override with OUT=...).
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD
VER=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
OUT=${OUT:-$HOME/Downloads/Speechyaap-$VER-release}
export PATH=/opt/homebrew/opt/rustup/bin:$PATH
STAGE=$ROOT/target/speechyaap-stage
case ${1:-} in ""|--macos-only) ;; *) echo "Usage: $0 [--macos-only]" >&2; exit 2 ;; esac
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
rm -rf "$STAGE"; mkdir -p "$STAGE"

echo "== host build, key reference"
cargo build --locked --release -p speechyaap-app -p speechyaap-eci-host
target/release/speechyaap --keys > KEYS.txt

echo "== macOS universal"
case $(uname -m) in
  arm64) other_arch=x86_64 ;;
  x86_64) other_arch=aarch64 ;;
  *) echo "Unsupported macOS architecture" >&2; exit 2 ;;
esac
cargo build --locked --release --target "$other_arch-apple-darwin" -p speechyaap-app -p speechyaap-eci-host
APP=$STAGE/Speechyaap.app
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp KEYS.txt README.md docs/USER_GUIDE.md LICENSE "$APP/Contents/Resources/"
cp packaging/macos/Info.plist "$APP/Contents/"
for b in speechyaap speechyaap-eci-host; do
  lipo -create target/release/$b "target/$other_arch-apple-darwin/release/$b" -output "$APP/Contents/MacOS/$b"
done
packaging/fetch-voice.sh macos "$APP/Contents/Resources" >/dev/null
ID="${SPEECHYAAP_SIGN_ID:-$(security find-identity -v -p codesigning | awk -F'"' '/Developer ID Application|Apple Development/{print $2; exit}')}"
# Hardened runtime needs a real identity; ad-hoc builds (SPEECHYAAP_SIGN_ID=-) skip it.
RT=(--options runtime); [ "${ID:--}" = "-" ] && RT=()
find "$APP/Contents/Resources/voice" -name '*.dylib' -exec codesign --force ${RT[@]+"${RT[@]}"} --timestamp=none --sign "${ID:--}" {} \;
codesign --force ${RT[@]+"${RT[@]}"} --sign "${ID:--}" --identifier org.lumen-sr.lumen "$APP/Contents/MacOS/speechyaap-eci-host"
codesign --force ${RT[@]+"${RT[@]}"} --sign "${ID:--}" --identifier org.lumen-sr.lumen "$APP"
codesign --verify --deep --strict "$APP"
"$APP/Contents/MacOS/speechyaap" --selftest
cp KEYS.txt README.md docs/USER_GUIDE.md LICENSE "$STAGE/"
(cd "$STAGE" && ditto -c -k --keepParent Speechyaap.app "$OUT/Speechyaap-$VER-macos-universal.zip")
# Keep the signed app next to the build for local use (same identity keeps privacy grants).
rm -rf target/release/Speechyaap.app && cp -R "$APP" target/release/Speechyaap.app

if [ "${1:-}" = "--macos-only" ]; then
  (cd "$OUT" && shasum -a 256 "Speechyaap-$VER-macos-universal.zip" > SHA256SUMS-macos.txt)
  exit 0
fi
echo "== Windows and Linux (Docker)"
docker build --platform linux/arm64 -q -t speechyaap-release -f ci/release.Dockerfile ci >/dev/null
docker run --platform linux/arm64 --rm -v "$ROOT":/src -v speechyaap-reltarget:/rt -v speechyaap-cargo:/usr/local/cargo/registry speechyaap-release bash -ec '
  cd /src
  cargo build --locked --release --target-dir /rt --target x86_64-pc-windows-gnu -p speechyaap-app -p speechyaap-eci-host
  cargo build --locked --release --target-dir /rt --target i686-pc-windows-gnu -p speechyaap-eci-host
  cargo build --locked --release --target-dir /rt --target x86_64-unknown-linux-gnu -p speechyaap-app -p speechyaap-eci-host
  cargo build --locked --release --target-dir /rt -p speechyaap-app -p speechyaap-eci-host
  mkdir -p /src/target/speechyaap-stage/bin && cd /src/target/speechyaap-stage/bin
  cp /rt/x86_64-pc-windows-gnu/release/speechyaap.exe /rt/x86_64-pc-windows-gnu/release/speechyaap-eci-host.exe .
  cp /rt/i686-pc-windows-gnu/release/speechyaap-eci-host.exe speechyaap-eci-host-x86.exe
  cp /rt/x86_64-unknown-linux-gnu/release/speechyaap speechyaap-linux-x86_64
  cp /rt/x86_64-unknown-linux-gnu/release/speechyaap-eci-host speechyaap-eci-host-linux-x86_64
  cp /rt/release/speechyaap speechyaap-linux-aarch64
  cp /rt/release/speechyaap-eci-host speechyaap-eci-host-linux-aarch64
'
BIN=$STAGE/bin
W=$STAGE/Speechyaap-$VER-windows-x64; mkdir -p "$W"
cp "$BIN/speechyaap.exe" "$BIN/speechyaap-eci-host.exe" "$BIN/speechyaap-eci-host-x86.exe" KEYS.txt README.md docs/USER_GUIDE.md LICENSE "$W/"
packaging/fetch-voice.sh windows-x64 "$W" >/dev/null
(cd "$STAGE" && zip -qr "$OUT/Speechyaap-$VER-windows-x64.zip" "Speechyaap-$VER-windows-x64")
for A in x86_64 aarch64; do
  L=$STAGE/Speechyaap-$VER-linux-$A; mkdir -p "$L"
  cp "$BIN/speechyaap-linux-$A" "$L/speechyaap"; cp "$BIN/speechyaap-eci-host-linux-$A" "$L/speechyaap-eci-host"
  cp KEYS.txt README.md docs/USER_GUIDE.md LICENSE "$L/"
  packaging/fetch-voice.sh linux-$A "$L" >/dev/null
  (cd "$STAGE" && tar czf "$OUT/Speechyaap-$VER-linux-$A.tar.gz" "Speechyaap-$VER-linux-$A")
done
(cd "$OUT" && shasum -a 256 *.zip *.tar.gz > SHA256SUMS.txt)
ls -la "$OUT"
