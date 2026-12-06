#!/bin/bash
# Real apps on macOS: following links with Enter in Safari and Chrome, and
# explore mode (speechyaap+space) in Calendar, App Store, VS Code, WhatsApp, Xcode.
# Read-only: no messages are sent and no files are changed.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
APP=${SPEECHYAAP_APP:-/Applications/Speechyaap.app}
WORK=${TMPDIR:-/tmp}/speechyaap-apps; rm -rf "$WORK"; mkdir -p "$WORK"
cp "$ROOT/ci/test-links.html" "$ROOT/ci/second-page.html" "$WORK/"
LOG=$WORK/speech.log; : > "$LOG"
printf '[general]\nauto_say_all = false\n' > "$WORK/speechyaap.toml"
keys() { open -n -W "$APP" --args --send-keys "$1"; }
mark() { echo "=== $1" >> "$LOG"; }
running() { pgrep -xq "$1" && echo 1 || echo 0; }
W_SAF=$(running Safari); W_CHR=$(running "Google Chrome"); W_CAL=$(running Calendar); W_APS=$(running "App Store"); W_WA=$(running WhatsApp); W_XC=$(running Xcode)
VSC_WAS=$(pgrep -f "Visual Studio Code.app/Contents/MacOS" >/dev/null && echo 1 || echo 0)
open -n --env SPEECHYAAP_LOG_TIMES=1 --env SPEECHYAAP_WORKER="${SPEECHYAAP_WORKER:-}" "$APP" --args --speech-log "$LOG" --exit-after 400 --config "$WORK/speechyaap.toml"
sleep 4
enter_page() { sed -n "/=== $1/,\$p" "$LOG" | grep -qE "document|links$" || keys "key:speechyaap+space|sleep:2500"; }

mark safari
for try in 1 2 3; do
  open -a Safari "$WORK/test-links.html"; sleep 5
  sed -n '/=== safari/,$p' "$LOG" | grep -q "Links Page" && break
  keys "key:escape|sleep:800"
done
enter_page safari
keys "key:control+home|sleep:1200"
keys "key:k|sleep:1200|key:enter|sleep:4000|key:h|sleep:1500"
# Chrome is skipped while a call is running in it (keys would reach the call).
if [ "${SKIP_CHROME:-0}" = 0 ]; then
mark chrome
open -a "Google Chrome" "$WORK/test-links.html"; sleep 8; enter_page chrome
keys "key:k|sleep:1200|key:enter|sleep:4500|key:h|sleep:1500"
fi

APPS=${APPS-Calendar|App Store|Visual Studio Code|WhatsApp|Xcode}
IFS='|'; for A in $APPS; do unset IFS
  mark "$A"
  open -a "$A"; sleep 9
  [ "$A" = Xcode ] && sleep 10
  keys "key:speechyaap+space|sleep:6000|key:downArrow|sleep:1200|key:downArrow|sleep:1200|key:b|sleep:1500|key:h|sleep:1500|key:speechyaap+space|sleep:1200"
done
keys "key:speechyaap+q|sleep:2500"
# Close only what this test opened.
[ "$W_SAF" = 0 ] && pkill -x Safari
[ "$W_CHR" = 0 ] && pkill -x "Google Chrome"
[ "$W_CAL" = 0 ] && pkill -x Calendar
[ "$W_APS" = 0 ] && pkill -x "App Store"
[ "$W_WA" = 0 ] && pkill -x WhatsApp
[ "$W_XC" = 0 ] && pkill -x Xcode
[ "$VSC_WAS" = 0 ] && pkill -f "Visual Studio Code.app/Contents/MacOS/Electron"
echo "----- spoken by Speechyaap -----"; cat "$LOG"
fail=0
sec() { sed -n "/=== $1/,/=== /p" "$LOG"; }
check() { if sec "$1" | grep -qiE -- "$2"; then echo "PASS: $3"; else echo "FAIL: $3"; fail=1; fi; }
check safari "Go to the second page, link" "Safari: K finds the link"
check safari "^\[[0-9:.]*\] Second Page" "Safari: Enter opens the linked page and says its title"
check safari "Second Page, document" "Safari: the new page is announced in browse mode"
if [ "${SKIP_CHROME:-0}" = 0 ]; then
check chrome "Go to the second page, link" "Chrome: K finds the link"
check chrome "heading level 1, Second page" "Chrome: Enter opens the page, browse mode follows"
fi
IFS='|'; for A in $APPS; do unset IFS
  check "$A" "explore mode" "$A: explore mode starts"
  check "$A" "[0-9]+ items\\." "$A: the whole window is read"
  check "$A" "explore mode off" "$A: explore mode ends, app keys work again"
done
exit $fail
