#!/usr/bin/env python3
"""Drive Speechyaap's macOS key hook against disposable browser and editor fixtures."""
import json
import os
import re
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APP = Path(os.environ.get("SPEECHYAAP_APP", ROOT / "target/release/Speechyaap.app"))
BIN = APP / "Contents/MacOS/speechyaap"


def wait_for(probe, description, seconds=12):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        result = probe()
        if result:
            return result
        time.sleep(0.2)
    raise RuntimeError("Timed out waiting for " + description)


class Desktop:
    def __init__(self, work):
        self.work = work
        self.token = work.name
        self.config = work / "speechyaap.toml"
        self.config.write_text("[general]\nauto_say_all = false\nmac_keyboard_navigation = false\n"
                               "remap_capslock = false\n[speech]\ndownload_voices = false\n"
                               "[keyboard]\nspeak_typed_chars = true\n")
        self.log = work / "speech.log"
        self.log.touch()
        self.cmd = [str(BIN), "--config", str(self.config)]

    def foreground(self):
        # The AX window title identifies our disposable document in the target
        # app. Never write the focus dump (which may contain other text) to disk.
        p = subprocess.run(self.cmd + ["--dump-focus"], capture_output=True, text=True, timeout=6)
        return any(line in self.app_names for line in p.stdout.splitlines() if line.startswith("app: ")) and any(
            line.startswith("window: ") and self.token in line for line in p.stdout.splitlines()
        )

    def open(self, app, path, names, args=()):
        self.app_names = {"app: " + name for name in names}
        if args:
            command = ["open", "-n", "-a", app, "--args", *args, str(path)]
        else:
            command = ["open", "-a", app, str(path)]
        subprocess.run(command, check=True, timeout=15)
        wait_for(self.foreground, app + " to focus the test document", 30)

    def keys(self, spec):
        if not self.foreground():
            raise RuntimeError("Test document lost focus before " + spec)
        subprocess.run(self.cmd + ["--send-keys", spec], check=True, timeout=10)

    def expect(self, spec, pattern):
        # Only accept speech dispatched after this action.
        offset = self.log.stat().st_size
        self.keys(spec)

        def said():
            with self.log.open("rb") as f:
                f.seek(offset)
                return re.search(pattern, f.read().decode(errors="replace"), re.I | re.M)

        match = wait_for(said, f"{spec} to announce /{pattern}/")
        print(f"  PASS {spec} announced {match.group().strip()}", flush=True)

    def browser(self, chrome):
        directory = self.work / ("chrome-pages" if chrome else "safari-pages")
        directory.mkdir()
        for filename in ("test-links.html", "second-page.html"):
            html = (ROOT / "ci" / filename).read_text().replace("</title>", f" {self.token}</title>")
            (directory / filename).write_text(html)
        page = directory / "test-links.html"
        if chrome:
            self.open("Google Chrome", page.as_uri(), ["Google Chrome"],
                      ["--user-data-dir=" + str(self.work / "chrome-profile"), "--no-first-run",
                       "--no-default-browser-check", "--new-window"])
        else:
            self.open("Safari", page, ["Safari"])
        self.expect("key:control+home", r"heading level 1, Links page")
        self.expect("key:k", r"Go to the second page, link")
        self.expect("key:enter", rf"Second Page {re.escape(self.token)}")
        self.expect("key:control+home", r"heading level 1, Second page")

    def vscode(self):
        code = self.work / (self.token + ".py")
        code.touch()
        profile = self.work / "code-profile"
        settings = profile / "User/settings.json"
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({"editor.accessibilitySupport": "on", "editor.quickSuggestions": False,
                                        "workbench.startupEditor": "none", "telemetry.telemetryLevel": "off"}))
        self.open("Visual Studio Code", code, ["Code", "Visual Studio Code"],
                  ["--user-data-dir", str(profile), "--disable-extensions", "--new-window"])
        self.expect("type:v", r"^(?:\[[^\n]+?\] )?v$")
        self.keys("type:alue = 42")
        self.keys("key:enter")
        self.keys("type:answer = value")
        self.keys("key:command+s")
        wait_for(lambda: code.read_text().rstrip("\n") == "value = 42\nanswer = value", "VS Code to save both lines")
        print("  PASS VS Code saved both lines of Python", flush=True)
        self.expect("key:speechyaap+l", r"answer[^\n]*value")
        self.expect("key:upArrow", r"value[^\n]*(42|forty.two)")

    def textedit(self):
        doc = self.work / (self.token + ".txt")
        doc.write_text("Cobalt notebook\nSilver pencil\n")
        self.open("TextEdit", doc, ["TextEdit"])
        self.keys("key:command+upArrow")
        self.expect("key:speechyaap+l", r"Cobalt notebook")
        self.expect("key:downArrow", r"Silver pencil")


def main():
    if sys.platform != "darwin" or not BIN.is_file():
        sys.exit("Requires macOS and a Speechyaap.app build. Set SPEECHYAAP_APP to its path.")
    work = Path(tempfile.mkdtemp(prefix="speechyaap-speech-"))
    print("Run evidence:", work, flush=True)
    desktop = Desktop(work)
    tests = [("Chrome", lambda: desktop.browser(True)), ("VS Code", desktop.vscode),
             ("TextEdit", desktop.textedit), ("Safari", lambda: desktop.browser(False))]
    failed = 0
    with (work / "worker.log").open("w") as log:
        worker = subprocess.Popen(desktop.cmd + ["--worker", "--speech-log", str(desktop.log), "--exit-after", "480"],
                                  stdout=log, stderr=subprocess.STDOUT)
        try:
            def ready():
                speech = desktop.log.read_text()
                if "Keyboard commands unavailable" in speech or "Speechyaap needs Accessibility permission" in speech:
                    raise RuntimeError(speech.strip())
                if worker.poll() is not None:
                    raise RuntimeError(f"Speechyaap exited with status {worker.returncode}. See worker.log.")
                return "Speechyaap started" in speech
            try:
                wait_for(ready, "Speechyaap startup and keyboard hook", 30)
            except RuntimeError as e:
                print(f"BLOCKED Chrome, VS Code, TextEdit, Safari: {e}")
                return 2
            for name, run in tests:
                print(name, flush=True)
                try:
                    run()
                    if desktop.foreground():
                        desktop.keys("key:command+w")
                except (RuntimeError, OSError, subprocess.SubprocessError) as e:
                    print(f"  FAIL {name}: {e}", flush=True)
                    failed += 1
        finally:
            if worker.poll() is None:
                worker.send_signal(signal.SIGTERM)
                try:
                    worker.wait(timeout=8)
                except subprocess.TimeoutExpired:
                    worker.kill()
                    worker.wait()
    print(f"{len(tests) - failed} apps passed, {failed} failed")
    return int(bool(failed))


if __name__ == "__main__":
    sys.exit(main())
