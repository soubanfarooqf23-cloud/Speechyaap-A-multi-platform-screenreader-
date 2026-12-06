#!/bin/bash
# End-to-end test on Linux: real GTK app, real AT-SPI bus, real Speechyaap binary.
set -u
BIN=${1:-/target/debug/speechyaap}
export DISPLAY=:99 NO_AT_BRIDGE=0 GTK_MODULES=gail:atk-bridge
Xvfb :99 -screen 0 1280x800x24 >/dev/null 2>&1 &
sleep 1
eval "$(dbus-launch --sh-syntax)"
/usr/libexec/at-spi-bus-launcher --launch-immediately >/dev/null 2>&1 &
sleep 1
python3 /src/ci/gtk_app.py >/dev/null 2>&1 &
sleep 2
LOG=/tmp/speech.log; : > $LOG
$BIN --worker --synth silence --speech-log $LOG --no-input --exit-after 9 2>/tmp/speechyaap.err &
LPID=$!
sleep 2
WID=$(xdotool search --name "Speechyaap Test Form" | head -1)
xdotool windowfocus --sync "$WID" 2>/dev/null
xdotool type --delay 80 "Ann"; sleep 0.6
xdotool key Tab; sleep 0.8
xdotool key space; sleep 0.8
xdotool key Tab; sleep 0.8
xdotool key shift+Tab shift+Tab; sleep 1
wait $LPID
echo "----- spoken by Speechyaap -----"; cat $LOG
echo "----- log -----"; grep -E "ready|ERROR|WARN" /tmp/speechyaap.err | head
fail=0
check() { if grep -qiE "$1" $LOG; then echo "PASS: $2"; else echo "FAIL: $2"; fail=1; fi; }
check "^Speechyaap started" "startup announcement"
check "Your name, edit" "focus on text field announced with role"
check "Your name, edit, Ann" "returning to the field reads its typed value"
check "Subscribe to newsletter, check box, not checked" "tab to unchecked check box"
check "^checked" "state change when toggled with space"
check "Submit form, button" "tab to button"
exit $fail
