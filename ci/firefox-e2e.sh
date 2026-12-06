#!/bin/bash
# End-to-end browse mode test in a real browser: Firefox ESR, real AT-SPI
# tree, real Speechyaap binary; keys go through Speechyaap's keyboard router exactly as
# the OS keyboard hook would deliver them (--key-script).
set -u
BIN=${1:-/target/debug/speechyaap}
export DISPLAY=:98 NO_AT_BRIDGE=0 GNOME_ACCESSIBILITY=1 GTK_MODULES=gail:atk-bridge MOZ_DISABLE_CONTENT_SANDBOX=1
Xvfb :98 -screen 0 1280x900x24 >/dev/null 2>&1 &
sleep 1
eval "$(dbus-launch --sh-syntax)"
/usr/libexec/at-spi-bus-launcher --launch-immediately >/dev/null 2>&1 &
sleep 1
PROF=$(mktemp -d)
cat > $PROF/user.js <<'P'
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
user_pref("accessibility.force_disabled", -1);
user_pref("browser.aboutwelcome.enabled", false);
user_pref("trailhead.firstrun.didSeeAboutWelcome", true);
P
firefox-esr --no-remote --profile $PROF file:///src/ci/test-page.html >/dev/null 2>&1 &
FF=$!
for i in $(seq 1 30); do WID=$(xdotool search --name "Speechyaap Test Page" 2>/dev/null | head -1); [ -n "$WID" ] && break; sleep 1; done
sleep 3
KEYS=/tmp/keys.txt
cat > $KEYS <<'K'
sleep 6000
control+home
h
h
h
shift+h
2
control+home
l
k
,
k
e
e
x
c
b
t
control+alt+downArrow
control+alt+rightArrow
control+alt+upArrow
q
d
shift+d
downArrow
e
enter
sleep 800
a
b
escape
speechyaap+tab
speechyaap+f7
rightArrow
o
enter
speechyaap+n
downArrow
enter
speechyaap+n
K
LOG=/tmp/ff-speech.log; : > $LOG
printf '[general]\nauto_say_all = false\n' > /tmp/ff-speechyaap.toml
$BIN --worker --synth silence --speech-log $LOG --no-input --key-script $KEYS --exit-after 45 --config /tmp/ff-speechyaap.toml 2>/tmp/ff-speechyaap.err &
LPID=$!
sleep 2
xdotool windowactivate --sync "$WID" 2>/dev/null; xdotool windowfocus --sync "$WID" 2>/dev/null
sleep 1; xdotool key F6 2>/dev/null; sleep 0.5; xdotool key Escape; sleep 0.3
# Put focus in the page body so the document receives focus.
xdotool mousemove 640 600 click 1 2>/dev/null
wait $LPID
kill $FF 2>/dev/null
echo "----- spoken by Speechyaap -----"; cat $LOG
echo "----- log -----"; grep -E "browse buffer|ERROR|WARN|key script" /tmp/ff-speechyaap.err | head -60
fail=0
check() { if grep -qiE -- "$1" $LOG; then echo "PASS: $2"; else echo "FAIL: $2"; fail=1; fi; }
check "headings?, [0-9]+ links" "page summary when the page loads"
check "^(out of landmark, )?(banner landmark, )?heading level 1, Welcome to Speechyaap$" "control+home: top of page"
check "^out of landmark, main landmark, heading level 2, Sign in$" "H: next heading, entering main"
check "^heading level 2, Opening hours$" "H: next heading"
check "^heading level 3, Notes$" "H: heading level 3"
check "^no next heading at level 2$" "2: no more level 2 headings"
check "^out of landmark, Main, navigation landmark, list with 3 items, Home, link$" "L: list with item count"
check "^About us, link$" "K: next link"
check "^out of list, out of landmark, main landmark, heading level 2, Sign in$" "comma: past the end of the list"
check "^help page, link$" "K: inline link inside a paragraph"
check "^Email, edit, required$" "E: edit field, required, no false invalid"
check "^Password, protected edit$" "E: password field"
check "^Remember me, check box, not checked$" "X: check box"
check "^Plan, combo box, collapsed, Free$" "C: combo box with its value"
check "^Submit, button$" "B: button"
check "^table with 3 rows and 2 columns, row 1, column 1, Day$" "T: table with size and first cell"
check "^row 2, column 1, Monday$" "control+alt+down: cell below"
check "^column 2, 9 to 5$" "control+alt+right: next column"
check "^row 1, column 2, Hours$" "control+alt+up: cell above"
check "^out of table, out of landmark, block quote, Accessibility is a right.$|^out of table, block quote, Accessibility is a right.$" "Q: block quote"
check "contentinfo landmark, Footer text$" "D: next landmark"
check "^out of landmark, main landmark" "shift+D: previous landmark"
# Switching is silent now: Enter on a field announces the field itself.
check "^Email, edit, required" "enter on a field: ready to type"
check "^a$" "typed characters are echoed in focus mode"
if grep -q "key script: a -> Pass" /tmp/ff-speechyaap.err && grep -q "key script: b -> Pass" /tmp/ff-speechyaap.err; then echo "PASS: focus mode passes typing through to the page"; else echo "FAIL: focus mode passes typing through to the page"; fail=1; fi
if grep -q "key script: h -> Swallow" /tmp/ff-speechyaap.err; then echo "PASS: browse mode keeps quick-nav letters from the page"; else echo "FAIL: browse mode keeps quick-nav letters from the page"; fail=1; fi
check "^reading$" "escape returns to reading"
check "^Enter your details below, or read the$" "down arrow reads paragraph text up to the inline link"
check "Elements list.*Links, 4 items\. Home, link, 1 of 4" "elements list opens on links"
check "^Headings, 4 items\. Welcome to Speechyaap, level 1, 1 of 4$" "elements list: headings"
check "^Opening hours, level 2, 3 of 4$" "elements list: type to find"
check "^out of .*heading level 2, Opening hours$|^heading level 2, Opening hours$" "elements list: enter moves there"
check "^Speechyaap menu, Settings, submenu, 1 of 8$" "Speechyaap menu opens"
check "^Tools, submenu, 2 of 8$" "menu navigation"
check "^Tools, Elements list, 1 of 9$" "submenu opens"
if grep -qx "bullet" $LOG; then echo "FAIL: no stray bullet lines"; fail=1; else echo "PASS: no stray bullet lines"; fi
if grep -qi "invalid" $LOG; then echo "FAIL: no bogus invalid announcements"; fail=1; else echo "PASS: no bogus invalid announcements"; fi
exit $fail
