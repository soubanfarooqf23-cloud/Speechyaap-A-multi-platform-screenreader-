#!/bin/bash
# macOS end-to-end test of the NVDA-parity features on real apps: sentences
# and document statistics in TextEdit, nano in Terminal (status line, help
# line, new output), the page address in Safari, flattened navigation,
# repeat last, sleep mode, magnifier and sound split. Keys go through
# Speechyaap's own keyboard hook. Only files in a temporary folder are written.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
APP=${SPEECHYAAP_APP:-$ROOT/target/release/Speechyaap.app}
export SPEECHYAAP_WORKER=${SPEECHYAAP_WORKER:-$ROOT/target/release/speechyaap}
WORK=${TMPDIR:-/tmp}/speechyaap-features; rm -rf "$WORK"; mkdir -p "$WORK"
LOG=$WORK/speech.log; : > "$LOG"
DOC=$WORK/letter.txt; : > "$DOC"
keys() { open -n -W "$APP" --args --send-keys "$1"; }
mark() { echo "=== $1" >> "$LOG"; }
section() { sed -n "/=== $1\$/,/=== /p" "$LOG"; }

printf '[general]\nauto_say_all = false\n' > "$WORK/speechyaap.toml"
open -n --env SPEECHYAAP_WORKER="$SPEECHYAAP_WORKER" "$APP" --args --speech-log "$LOG" --exit-after 200 --config "$WORK/speechyaap.toml"
sleep 4

mark textedit
pkill -x TextEdit; sleep 1
open -a TextEdit "$DOC"; sleep 3; open -a TextEdit; sleep 1
keys "type:Dear Ann. Thanks for the books. See you soon.|sleep:1500"
keys "key:command+upArrow|sleep:1200"
mark sentence
keys "key:alt+command+downArrow|sleep:1200|key:alt+command+upArrow|sleep:1200"
mark stats
keys "key:speechyaap+shift+i|sleep:1500"
mark repeat
keys "key:speechyaap+x|sleep:1500"
mark flow
keys "key:speechyaap+shift+]|sleep:1200|key:speechyaap+shift+]|sleep:1200|key:speechyaap+shift+[|sleep:1200"
mark sleep
keys "key:speechyaap+shift+z|sleep:1200|key:speechyaap+t|sleep:1200|key:speechyaap+shift+z|sleep:1200"
mark apphelp
keys "key:speechyaap+alt+h|sleep:2500|key:control|sleep:300"
keys "key:command+s|sleep:1500"
pkill -x TextEdit

mark nano
printf '#!/bin/bash\nnano %s/n.txt\n' "$WORK" > "$WORK/run-nano.command"; chmod +x "$WORK/run-nano.command"
open -a Terminal "$WORK/run-nano.command"; sleep 4
keys "type:hello from nano|sleep:500|key:control+o|sleep:800|key:enter|sleep:1500"
mark nano-status
keys "key:speechyaap+shift+e|sleep:1500"
mark nano-help
keys "key:speechyaap+control+e|sleep:3000|key:control|sleep:300"
keys "key:control+x|sleep:1500|key:command+w|sleep:1000"

mark safari
SAFARI_WAS_RUNNING=$(pgrep -x Safari >/dev/null && echo 1 || echo 0)
cp "$ROOT/ci/test-links.html" "$WORK/"
# Safari can start with its Open dialog after a quit: dismiss it and retry.
for try in 1 2 3; do
  open -a Safari "$WORK/test-links.html"; sleep 6
  section safari | grep -q "Open dialog" || break
  keys "key:escape|sleep:800"; echo "=== safari" >> "$LOG"
done
mark address
keys "key:speechyaap+shift+k|sleep:1500"

mark magnifier
keys "key:speechyaap+shift+w|sleep:2500|key:speechyaap+shift+w|sleep:2000"
mark split
keys "key:speechyaap+alt+s|sleep:1500|key:speechyaap+alt+s|sleep:1500|key:speechyaap+alt+s|sleep:1500"
if [ "$SAFARI_WAS_RUNNING" = 1 ]; then keys "key:command+w"; else keys "key:command+q"; fi
keys "key:speechyaap+q|sleep:2500"
sleep 2

echo "----- spoken by Speechyaap -----"; cat "$LOG"
fail=0
check() { if section "$1" | grep -qiE "$2"; then echo "PASS: $3"; else echo "FAIL: $3"; fail=1; fi; }
if section textedit | grep -q "unselected"; then echo "FAIL: typing capitals must not say unselected"; fail=1; else echo "PASS: typing capitals does not say unselected"; fi
check sentence "^Thanks for the books\.$" "TextEdit: next sentence"
check sentence "^Dear Ann\.$" "TextEdit: previous sentence"
check stats "words, 45 characters" "TextEdit: document statistics"
check repeat "words, 45 characters" "repeat last spoken"
check flow "." "flattened navigation speaks objects"
check sleep "sleep mode on" "sleep mode on"
check sleep "sleep mode off" "sleep mode off"
if section sleep | grep -q "letter"; then echo "FAIL: sleep mode keeps Speechyaap silent"; fail=1; else echo "PASS: sleep mode keeps Speechyaap silent"; fi
check apphelp "editor commands" "per-app help in TextEdit"
check nano-status "Wrote 1 line" "nano: status line"
check nano-help "control (G|X|O)" "nano: shortcut help"
check address "file://.*test-links" "Safari: page address"
check magnifier "magnifier on|Use keyboard shortcuts to zoom" "magnifier responds"
if section magnifier | grep -q "Make Text Bigger"; then echo "FAIL: magnifier keys must not reach the app"; fail=1; else echo "PASS: magnifier keys never reach the app"; fi
check split "Speechyaap on the left" "sound split"
check split "sound split off" "sound split back off"
exit $fail
