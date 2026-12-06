#!/bin/bash
# Download the bundled neural voice (sherpa-onnx engine + Piper "lessac"
# voice) for one platform into DEST/voice. Cached in packaging/.cache.
#   fetch-voice.sh <macos|windows-x64|linux-x86_64|linux-aarch64> <DEST>
set -euo pipefail
PLAT=$1; DEST=$2
V=v1.13.8
VOICE=vits-piper-en_US-lessac-medium
HERE=$(cd "$(dirname "$0")" && pwd)
CACHE=$HERE/.cache; mkdir -p "$CACHE"
B=https://github.com/k2-fsa/sherpa-onnx/releases/download
case $PLAT in
  macos)         PKG=sherpa-onnx-$V-osx-universal2-shared-lib ;;
  windows-x64)   PKG=sherpa-onnx-$V-win-x64-shared-MT-Release-lib ;;
  linux-x86_64)  PKG=sherpa-onnx-$V-linux-x64-shared-lib ;;
  linux-aarch64) PKG=sherpa-onnx-$V-linux-aarch64-shared-cpu-lib ;;
  *) echo "unknown platform $PLAT"; exit 2 ;;
esac
get() { [ -s "$CACHE/$1" ] || curl -fsSL -o "$CACHE/$1.part" "$2/$1" && { [ -s "$CACHE/$1" ] || mv "$CACHE/$1.part" "$CACHE/$1"; }; }
get $PKG.tar.bz2 $B/$V
get $VOICE.tar.bz2 $B/tts-models
OUT=$DEST/voice; rm -rf "$OUT"; mkdir -p "$OUT/lib" "$OUT/voices"
T=$(mktemp -d)
tar xjf "$CACHE/$PKG.tar.bz2" -C "$T"
# Only the C API library and ONNX Runtime are needed.
find "$T" \( -name '*sherpa-onnx-c-api*' -o -name '*onnxruntime*' \) \( -name '*.dll' -o -name '*.dylib' -o -name '*.so*' \) -exec cp -P {} "$OUT/lib/" \;
tar xjf "$CACHE/$VOICE.tar.bz2" -C "$T"
VD=$OUT/voices/en_US-lessac-medium; mkdir -p "$VD"
cp "$T/$VOICE"/*.onnx "$VD/"; cp "$T/$VOICE/tokens.txt" "$VD/"; cp -R "$T/$VOICE/espeak-ng-data" "$VD/"
cp "$T/$VOICE/MODEL_CARD" "$VD/" 2>/dev/null || true
rm -rf "$T"
ls -la "$OUT/lib"; du -sh "$OUT"
