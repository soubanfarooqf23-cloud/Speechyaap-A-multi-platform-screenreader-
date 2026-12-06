#!/bin/bash
# Real Finder test: navigation, Enter to open, Backspace to go up, universal
# file commands, selection, and speed. Uses a scratch folder only.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
APP=${SPEECHYAAP_APP:-/Applications/Speechyaap.app}
WORK=${TMPDIR:-/tmp}/speechyaap-finder; rm -rf "$WORK"; mkdir -p "$WORK"
T=$HOME/Downloads/Speechyaap-Finder-Test; rm -rf "$T"; mkdir -p "$T/Alpha folder/Inside" "$T/Beta folder"
echo hello > "$T/Alpha folder/inner note.txt"; echo a > "$T/apple.txt"; echo b > "$T/banana.txt"; echo t > "$T/trash-me.txt"
LOG=$WORK/speech.log; : > "$LOG"
printf '[general]\nauto_say_all = false\n' > "$WORK/speechyaap.toml"
keys() { open -n -W "$APP" --args --send-keys "$1"; }
mark() { echo "=== $1" >> "$LOG"; }
open -n --env SPEECHYAAP_WORKER="${SPEECHYAAP_WORKER:-}" "$APP" --args --speech-log "$LOG" --exit-after 120 --config "$WORK/speechyaap.toml"
sleep 4
# List view, sorted by name, so the order is known.
open "$T"; sleep 3
keys "key:command+2|sleep:1500"
mark list
keys "key:downArrow|sleep:900|key:downArrow|sleep:900|key:upArrow|sleep:900"
mark open
keys "type:Alph|sleep:1200|key:enter|sleep:2200"
keys "key:downArrow|sleep:900"
mark parent
keys "key:backspace|sleep:2200"
mark where
keys "key:speechyaap+alt+w|sleep:1500"
mark select
keys "type:app|sleep:900|key:downArrow|sleep:700|key:shift+downArrow|sleep:900|key:speechyaap+shift+s|sleep:1500"
mark copy
keys "key:control+c|sleep:1200"
mark newfile
keys "key:speechyaap+alt+n|sleep:1500"
mark typeahead
keys "type:t|sleep:1200"
mark trash
keys "key:delete|sleep:1500"
mark speed
T0=$(python3 -c 'import time;print(time.time())')
keys "key:downArrow"
for i in $(seq 1 50); do n=$(sed -n '/=== speed/,$p' "$LOG" | wc -l); [ "$n" -gt 1 ] && break; sleep 0.02; done
T1=$(python3 -c 'import time;print(time.time())')
keys "key:speechyaap+q|sleep:2000"
osascript -e 'tell application "Finder" to close every window whose name is "Speechyaap-Finder-Test"' >/dev/null 2>&1
echo "----- spoken by Speechyaap -----"; cat "$LOG"
echo "----- key to speech: $(python3 -c "print(round(($T1-$T0)*1000))") ms (includes the key sender start-up)"
fail=0
sec() { sed -n "/=== $1/,/=== /p" "$LOG"; }
check() { if sec "$1" | grep -qiE -- "$2"; then echo "PASS: $3"; else echo "FAIL: $3"; fail=1; fi; }
check list "Beta folder|apple" "arrows read file names in the list"
check list "of [0-9]+" "position in the folder is reported"
check open "Alpha folder, [0-9]+ item|Alpha folder, empty" "enter opens the folder and says its name and size"
check open "Inside|inner note" "moving inside the opened folder"
check parent "Speechyaap-Finder-Test, [0-9]+ items" "backspace goes up and announces the folder"
check where "Speechyaap-Finder-Test, [0-9]+ items" "speechyaap+alt+w reports the folder"
check select "2 items selected" "shift+arrow selection is counted"
if grep -q "tree view item\|level 1" "$LOG"; then echo "FAIL: file rows are read without noise"; fail=1; else echo "PASS: file rows are read without noise"; fi
check copy "copied" "control+c copies files and says so"
check newfile "created untitled" "speechyaap+alt+n creates a text file"
check typeahead "trash.me" "typing a letter jumps to a file"
check trash "moved to the trash" "delete moves to the trash"
[ -f "$T/untitled.txt" ] && echo "PASS: the new file exists on disk" || { echo "FAIL: the new file exists on disk"; fail=1; }
[ ! -f "$T/trash-me.txt" ] && echo "PASS: trash-me.txt is in the Trash" || { echo "FAIL: trash-me.txt is in the Trash"; fail=1; }
exit $fail
