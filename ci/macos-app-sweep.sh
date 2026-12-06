#!/bin/bash
# Sweep: open each installed app, use it the way a blind user starts out
# (arrows, Tab, quick-navigation letters; never Enter), and record what
# Speechyaap says. Reports, per app, the worst cases: keys that produced no
# speech, controls without a name, repeated speech.
#
# Keys are sent only while the app under test is frontmost. Apps that hold
# personal data get arrows only (nothing can be typed), and only counts are
# printed for them, never what was spoken.
#
# Usage: ci/macos-app-sweep.sh [App Name ...]   (default: the list below)
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
APP=${SPEECHYAAP_APP:-/Applications/Speechyaap.app}
export SPEECHYAAP_WORKER=${SPEECHYAAP_WORKER:-$ROOT/target/release/speechyaap}
WORK=${TMPDIR:-/tmp}/speechyaap-sweep; rm -rf "$WORK"; mkdir -p "$WORK"
LOG=$WORK/speech.log; : > "$LOG"
PRIVATE="WhatsApp Mail Messages Notes Contacts Photos Calendar Reminders FaceTime Phone Journal Passwords"
DEFAULT_APPS=(Calculator "System Settings" "App Store" Music Podcasts Books News Stocks Weather Clock Dictionary "Font Book" Maps Tips Chess Shortcuts Preview Safari Finder TextEdit Spotify "Visual Studio Code" "Microsoft Word" "Pages Creator Studio" "NetLogo 7.0.4" WhatsApp Mail Notes Contacts Calendar Reminders Photos)
[ $# -gt 0 ] && APPS=("$@") || APPS=("${DEFAULT_APPS[@]}")

front() { osascript -e 'tell application "System Events" to get name of first application process whose frontmost is true' 2>/dev/null; }
keys() { # expected-front keys
  [ "$(front)" = "$1" ] || { echo "=== ABORT" >> "$LOG"; return 1; }
  open -n -W "$APP" --args --send-keys "$2"
}
is_private() { case " $PRIVATE " in *" $1 "*) return 0;; esac; return 1; }

pkill -9 -f "speechyaap --worker" 2>/dev/null; sleep 1
printf '[general]\nauto_say_all = false\n[keyboard]\nspeak_typed_chars = false\n' > "$WORK/speechyaap.toml"
open -n --env SPEECHYAAP_WORKER="$SPEECHYAAP_WORKER" "$APP" --args --speech-log "$LOG" --exit-after 3600 --config "$WORK/speechyaap.toml"
sleep 5

for name in "${APPS[@]}"; do
  [ -d "/Applications/$name.app" ] || [ -d "/System/Applications/$name.app" ] || [ "$name" = Finder ] || { echo "skip $name (not installed)"; continue; }
  proc_running=$(pgrep -xf ".*/$name.app/Contents/MacOS/.*" >/dev/null && echo 1 || echo 0)
  echo "=== APP $name" >> "$LOG"
  open -a "$name"; sleep 7
  f=$(front)
  case "$f" in ""|Terminal|"Google Chrome") echo "=== SKIP front=$f" >> "$LOG"; continue;; esac
  echo "=== KEYS down" >> "$LOG"
  for i in 1 2 3 4 5 6 7 8; do echo "=== K" >> "$LOG"; keys "$f" "key:downArrow|sleep:700" || break; done
  echo "=== KEYS up" >> "$LOG"
  for i in 1 2 3; do echo "=== K" >> "$LOG"; keys "$f" "key:upArrow|sleep:700" || break; done
  echo "=== KEYS tab" >> "$LOG"
  for i in 1 2 3; do echo "=== K" >> "$LOG"; keys "$f" "key:tab|sleep:800" || break; done
  if ! is_private "$name"; then
    echo "=== KEYS letters" >> "$LOG"
    for k in h b; do echo "=== K" >> "$LOG"; keys "$f" "key:escape|sleep:300|key:$k|sleep:800" || break; done
  fi
  echo "=== END" >> "$LOG"
  if [ "$proc_running" = 0 ] && [ "$name" != Finder ]; then keys "$f" "key:escape|sleep:300|key:command+q|sleep:1500"; fi
  sleep 1
done
open -n -W "$APP" --args --send-keys "key:speechyaap+q|sleep:2000"
sleep 2

python3 - "$LOG" "$PRIVATE" <<'PY'
import sys, re
log, private = open(sys.argv[1]).read().splitlines(), set(sys.argv[2].split())
apps, cur = [], None
for line in log:
    if line.startswith("=== APP "):
        cur = {"name": line[8:], "keys": [], "pre": [], "phase": None, "skip": False}
        apps.append(cur)
    elif cur is None:
        continue
    elif line.startswith("=== SKIP") or line == "=== ABORT":
        cur["skip"] = cur["skip"] or line
    elif line.startswith("=== KEYS "):
        cur["phase"] = line[9:]
    elif line == "=== K":
        cur["keys"].append((cur["phase"], []))
    elif line == "=== END":
        cur["phase"] = "end"
    elif not line.startswith("==="):
        (cur["keys"][-1][1] if cur["keys"] and cur["phase"] != "end" else cur["pre"]).append(line)
unnamed = re.compile(r"^(button|link|image|graphic|check box|radio button|menu item|menu button|tab)(,|$)", re.I)
bad = 0
for a in apps:
    n = a["name"]; priv = n in private
    if a["skip"]:
        print(f"{n:24} SKIPPED ({a['skip']})"); continue
    silent = {}
    for phase, said in a["keys"]:
        if not said: silent[phase] = silent.get(phase, 0) + 1
    total = len(a["keys"])
    lines = [l for _, s in a["keys"] for l in s]
    noname = [l for l in lines if unnamed.match(l.strip())]
    # "bottom, ..." / "top, ..." repeated at the end of a list is the right answer.
    rep = sum(1 for i in range(2, len(lines)) if lines[i] == lines[i-1] == lines[i-2] and not re.match(r"^(top|bottom), ", lines[i]))
    flags = []
    if total and sum(silent.values()) * 2 >= total: flags.append("MOSTLY SILENT")
    if noname: flags.append(f"{len(noname)} unnamed")
    if rep: flags.append("repeats")
    if not a["pre"]: flags.append("app not announced")
    bad += bool(flags)
    print(f"{n:24} keys {total:2}  silent {dict(silent) or 0}  spoken {len(lines):3}  {' '.join(flags) or 'ok'}")
    if not priv:
        for l in (a["pre"][:2] + lines[:14]): print(f"      | {l[:110]}")
        for l in noname[:4]: print(f"      ! {l[:110]}")
print(f"\n{len(apps)} apps, {bad} with problems")
PY
