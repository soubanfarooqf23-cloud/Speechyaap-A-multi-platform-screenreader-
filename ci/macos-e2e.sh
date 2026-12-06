#!/bin/bash
# macOS end-to-end test: real apps, real AX events, real Eloquence speech, and
# keystrokes that go through Speechyaap's own keyboard hook.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
APP=${SPEECHYAAP_APP:-$ROOT/target/release/Speechyaap.app}
export SPEECHYAAP_WORKER=${SPEECHYAAP_WORKER:-$ROOT/target/release/speechyaap}
WORK=${TMPDIR:-/tmp}/speechyaap-e2e; rm -rf "$WORK"; mkdir -p "$WORK"
LOG=$WORK/speech.log; : > "$LOG"
DOC=$WORK/notes.txt; : > "$DOC"
keys() { open -n -W "$APP" --args --send-keys "$1"; }
mark() { echo "=== $1" >> "$LOG"; }

printf '[general]\nauto_say_all = false\n' > "$WORK/speechyaap.toml"
open -n --env SPEECHYAAP_WORKER="$SPEECHYAAP_WORKER" "$APP" --args --speech-log "$LOG" --exit-after 170 --config "$WORK/speechyaap.toml" --verbose
sleep 4
WPID=$(pgrep -f "speechyaap --worker" | head -1)

mark textedit
pkill -x TextEdit; sleep 1
open -a TextEdit "$DOC"; sleep 3; open -a TextEdit; sleep 1
keys "type:Hello world|key:enter|type:Second line here|sleep:400"
keys "key:upArrow|sleep:700|key:rightArrow|sleep:600|key:alt+rightArrow|sleep:700"
mark commands
keys "key:speechyaap+f12|sleep:1500|key:speechyaap+t|sleep:1500|key:speechyaap+l|sleep:1500|key:speechyaap+shift+b|sleep:1800"
keys "key:speechyaap+upArrow|sleep:900|key:speechyaap+.|sleep:900|key:speechyaap+1|sleep:600|key:speechyaap+q|sleep:900|key:speechyaap+1|sleep:700"
keys "key:speechyaap+h|sleep:900|key:speechyaap+p|sleep:900|key:speechyaap+p|sleep:900|key:speechyaap+p|sleep:900|key:speechyaap+p|sleep:700"
mark ctrl-option
keys "key:control+alt+f12|sleep:1500"
RSS_TEXTEDIT=$(ps -o rss= -p "$WPID" 2>/dev/null | tr -d ' ')
pkill -x TextEdit

mark safari
SAFARI_WAS_RUNNING=$(pgrep -x Safari >/dev/null && echo 1 || echo 0)
# Safari pops up its own "Passwords" autofill on login forms, which steals
# the keys mid-test; the Safari copy of the page leaves the password out.
grep -v 'type="password"\|for="pw"' "$ROOT/ci/test-page.html" > "$WORK/test-page.html"
# Safari sometimes starts with its Open dialog or an empty window after a
# forced quit: retry until Speechyaap has announced the page.
for try in 1 2 3; do
  open -a Safari "$WORK/test-page.html"; sleep 5
  sed -n '/=== safari/,$p' "$LOG" | grep -q "Speechyaap Test Page" && break
  keys "key:escape|sleep:800"
done
# Speechyaap enters a freshly loaded page by itself; otherwise ask it to (speechyaap+space).
ENTER=""; sed -n "/=== safari/,\$p" "$LOG" | grep -qE "document|links$" || ENTER="key:speechyaap+space|sleep:2500|"
keys "${ENTER}key:control+home|sleep:1200|key:l|sleep:1200|key:k|sleep:1200|key:h|sleep:1200|key:k|sleep:1200|key:e|sleep:1200|key:x|sleep:1200|key:b|sleep:1200|key:h|sleep:1200|key:t|sleep:1200|key:control+alt+downArrow|sleep:1200|key:shift+h|sleep:1200"
mark menu
keys "key:speechyaap+n|sleep:1500|key:downArrow|sleep:1200|key:escape|sleep:1200|key:speechyaap+f7|sleep:2000|key:escape|sleep:1200"
keys "key:speechyaap+u|sleep:3500|key:speechyaap+u|sleep:900"
mark ocr
keys "key:speechyaap+g|sleep:9000"
keys "key:speechyaap+alt+downArrow|sleep:900|key:speechyaap+alt+downArrow|sleep:900"
RSS_SAFARI=$(ps -o rss= -p "$WPID" 2>/dev/null | tr -d ' ')
if [ "$SAFARI_WAS_RUNNING" = 1 ]; then keys "key:command+w"; else keys "key:command+q"; fi
keys "key:speechyaap+q|sleep:2500"
sleep 2

echo "----- spoken by Speechyaap -----"; cat "$LOG"
echo "----- memory: TextEdit phase ${RSS_TEXTEDIT:-?} KB, Safari phase ${RSS_SAFARI:-?} KB"
fail=0
check() { if grep -qiE "$1" "$LOG"; then echo "PASS: $2"; else echo "FAIL: $2"; fail=1; fi; }
check "^Speechyaap started" "startup"
check "notes.txt|TextEdit" "window title announced on app switch"
check "^cap h$" "typed character echo through the keyboard hook"
check "^Hello world$" "up arrow reads the line under the caret"
if grep -A1 "^Hello world$" "$LOG" | grep -q "^cap s$"; then echo "PASS: right arrow reads the next character"; else echo "FAIL: right arrow reads the next character"; fail=1; fi
check "^Second$" "option+right reads the word passed (not blank)"
check "^[0-9]{1,2}:[0-9]{2} (AM|PM)$" "speechyaap+f12 reports the time (CapsLock as Speechyaap key)"
check "notes" "speechyaap+t reports the title"
check "percent|no system battery" "speechyaap+shift+b battery"
check "input help on" "speechyaap+1 input help"
check "speechyaap q: Quits Speechyaap" "input help describes instead of running"
check "symbol level (most|all|none)" "speechyaap+p cycles punctuation"
check "heading level 1, Welcome to Speechyaap" "browse mode: page load enters browse mode, control+home goes to the top"
check "heading level 2, Sign in" "browse mode: h next heading"
check "About us, link" "browse mode: k next link"
check "Submit, button" "browse mode: b next button"
check "Email, edit" "browse mode: e next edit field"
check "list with 3 items, Home, link" "browse mode: l list with item count"
check "table with 3 rows and 2 columns" "browse mode: t table (rows and columns)"
check "row 2, column 1, Monday" "browse mode: table cell navigation"
check "Remember me, check box, not checked" "browse mode: x check box"
check "^Speechyaap menu, Settings, submenu, 1 of 8" "Speechyaap menu opens"
check "^Tools, submenu, 2 of 8" "Speechyaap menu navigation"
check "Elements list" "elements list"
if grep -qi "invalid" "$LOG"; then echo "FAIL: no bogus invalid"; fail=1; else echo "PASS: no bogus invalid"; fi
check "subtitle reader on" "subtitle reader toggles"
if grep -q "Screen Recording permission is needed" "$LOG"; then echo "SKIP: speechyaap+g OCR (grant Screen Recording to test it)"; else check "text items found" "speechyaap+g describes the window (on-device OCR)"; fi
exit $fail
