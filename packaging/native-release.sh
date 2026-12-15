#!/usr/bin/env bash
# Build, test and archive the reader on its target OS.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)
out=${OUT:-"$HOME/Downloads/Speechyaap-$version-release"}
case "$(uname -s)" in
  Darwin) exec packaging/release.sh --macos-only ;;
  Linux)
    case "$(uname -m)" in
      x86_64|aarch64) platform=linux-$(uname -m) ;;
      *) echo "No bundled voice for this architecture" >&2; exit 2 ;;
    esac
    ext="" ;;
  MINGW*|MSYS*)
    platform=windows-x64
    ext=.exe
    rustc -vV | grep -qx 'host: x86_64-pc-windows-msvc' || { echo 'Use the x64 MSVC Rust toolchain.' >&2; exit 2; } ;;
  *) echo "Unsupported build host" >&2; exit 2 ;;
esac
mkdir -p "$out" target
out=$(cd "$out" && pwd)
stage=$(mktemp -d "$PWD/target/native-dist.XXXXXX")
trap 'rm -rf "$stage"' EXIT
name=Speechyaap-$version-$platform
package="$stage/$name"
mkdir -p "$package"
cargo build --locked --release -p speechyaap-app -p speechyaap-eci-host
cp "target/release/speechyaap$ext" "target/release/speechyaap-eci-host$ext" README.md docs/USER_GUIDE.md LICENSE "$package/"
if [[ $platform == windows-x64 ]]; then
  cargo build --locked --release --target i686-pc-windows-msvc -p speechyaap-eci-host
  cp target/i686-pc-windows-msvc/release/speechyaap-eci-host.exe "$package/speechyaap-eci-host-x86.exe"
fi
packaging/fetch-voice.sh "$platform" "$package"
"$package/speechyaap$ext" --keys > "$package/KEYS.txt"
"$package/speechyaap$ext" --selftest
"$package/speechyaap$ext" --say-to-wav "$stage/voice-test.wav" "Speechyaap is ready"
test -s "$stage/voice-test.wav"
if [[ $platform == windows-x64 ]]; then
  archive="$name.zip"
  (cd "$stage" && python -m zipfile -c "$archive" "$name")
else
  archive="$name.tar.gz"
  tar -czf "$stage/$archive" -C "$stage" "$name"
fi
mv "$stage/$archive" "$out/$archive"
(cd "$out" && sha256sum "$archive" > "SHA256SUMS-$platform.txt")
echo "$out/$archive"
