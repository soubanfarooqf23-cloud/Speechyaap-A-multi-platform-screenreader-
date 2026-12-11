# Speechyaap — Initial Engineering Audit (Phase 1–2)

Date: 2026-12-11 · Scope: working tree at `cb5ea4a` + uncommitted changes (23 files, new `core/src/sync.rs`).
Method: Opus-led; architecture trace by researcher (Haiku), three independent read-only bug audits by
reviewer (Sonnet) agents; every P1/P2 claim below re-checked by Opus against the code.

## Baseline (measured 2026-12-11, macOS arm64)

| Check | Result |
|---|---|
| `cargo test --workspace` | 96 unit tests, all pass |
| `cargo clippy --workspace --all-targets` (macOS) | 0 warnings |
| `cargo clippy --workspace --target x86_64-pc-windows-msvc` | 0 warnings (compile only; no Windows machine) |
| `cargo build --release -p speechyaap-app` | OK, 3.3 MB binary |
| `cargo audit` | **not run** — cargo-audit not installed |
| Real-app e2e (macOS / Linux Docker / Firefox), selftest | **not re-run** in this phase |
| Windows runtime, NVDA/Orca/VoiceOver interop | **never tested on real hardware** |

## Architecture: accessibility event → speech

```
Launcher (supervise, main.rs:258) ──spawn──> Worker (--worker)
  OS events ─┬ macOS: AXObserver cb (events.rs:56) + 180 ms focus poll, thread "ax-events"
             ├ Windows: UIA handlers + foreground thread (windows/mod.rs:58)
             └ Linux: AT-SPI D-Bus signal thread (atspi.rs:440)
        └──> EventSink ──mpsc<AppEvent>──> App::run (app.rs:355, single thread)
                                             └ on_focus (app.rs:842): walks ancestors (sync AX/UIA calls),
                                               builds text (speak_object), say_now → speak_interrupt
  Keys: CGEventTap / WH_KEYBOARD_LL / evdev grab → InputRouter::handle (router.rs:178)
        → keymap lookup → AppEvent::Command / KeyPassed / KeyActivity (→ cancel speech)
SpeechManager (manager.rs) ──mpsc<Msg>──> speech thread `run` (queue, priority, watchdog)
        → Synth: eloquence (eci-host subprocess) | neural (sherpa-onnx + cpal Player) | native | espeak | speechd
```

Strengths: speech is fully decoupled from event handling (fixed tiny latency to synth call);
process supervisor restarts a crashed worker; macOS tap re-enables after timeout, all FFI callbacks
are wrapped in `catch_unwind`; CF retain/release discipline is correct; AX messaging timeout is
process-wide 0.4 s; poison-tolerant locks (`LockExt`) are being rolled out; clippy-clean.

Weaknesses / high-risk areas: (1) one single-threaded App loop makes synchronous IPC to other apps;
(2) several "silent death" paths where a component dies and nothing notices (synth host, Linux key
thread, router sink, supervisor); (3) resource lifetimes of synth/audio threads; (4) test suite is
mostly unit + selftest; Windows has never run.

## Bug register

Status: **C** = confirmed by Opus in code, **S** = suspected (plausible, needs repro).

| ID | P | OS | Component | Status | Summary |
|---|---|---|---|---|---|
| APP-2 | **P1** | all | supervisor `main.rs:295` | C | After 6 crashes/min supervisor exits silently; no backoff, nothing spoken → user loses screen reader with no indication. |
| CORE-1 | **P1** | all | router `router.rs:174` | C | `send` ignores a dead receiver; bound keys still return `Swallow` → if App loop dies, all Speechyaap keys (and CapsLock chords) are eaten. |
| CORE-2 | **P1** | win/linux | Eloquence `eci.rs:143-180` | C | eci-host process death is never detected or respawned; `is_speaking()` returns false so utterances are silently dropped forever. |
| PLAT-4 | **P1** | linux | evdev `linux/input.rs:144,166` | C | Any `fetch_events` error (unplug, resume) ends key capture permanently; no `catch_unwind` around `router.handle`; no hot-plug. |
| APP-1 | **P1** | mac (app-dependent) | `app.rs:1453 on_caret`, `ax.rs:466` | C (code) / S (reach) | Real password value is stored for PasswordEdit; `on_caret`, review and braille have no protected-field guard → may speak/buffer password if an app exposes it. Also DevInfo logs it (APP-6). |
| CORE-4 | P2 | all | `audio.rs:84` Player | C | "audio-out" thread loops forever, owns cpal stream, `Player` has no `Drop` → each neural voice/language switch/restart leaks a thread + output stream. |
| CORE-3 | P2 | win/linux | `eci.rs:185` Drop | C | `child.wait()` with no timeout on the speech thread → hung host freezes all speech on voice switch/shutdown. Error paths in `spawn_with` leak the child. |
| CORE-7 | P2 | all | watchdog `manager.rs:370` | C | Deadline assumes ≥8 chars/s; slow rates (≈6–7 chars/s) cancel long utterances mid-sentence. |
| APP-4 | P2 | all | `config.rs:282` | C | Parse error → defaults, and next save overwrites the user's file; no `.bad` / `.bak`. |
| APP-5 | P2 | all | `logger.rs:34` | C | Log rotates only at startup → unbounded growth in long sessions. |
| APP-6 | P2 | all | DevInfo `app.rs:1867` | C | Developer info (incl. password field value) written to log and clipboard. |
| PLAT-1 | P2 | mac | `events.rs:212` | C | `AXObserverAddNotification` result ignored; a slow-starting app whose registration fails never gets value/caret events. |
| APP-3 | P2 | unix | `main.rs:645` | S | `replaced_by_another` trusts `kill(pid,0)`; pid reuse can suppress restart after a crash. |
| APP-7 | P2 | all | App loop `app.rs:842` | S | Ancestor walk = up to MAX_DEPTH sequential IPC calls (each ≤0.4 s on mac) on the only event thread; hung app ⇒ multi-second freeze. (Original claim "no per-app AX timeout" was **rejected**: system-wide timeout is process-global.) |
| PLAT-2/3 | P2 | linux | `atspi.rs:16,455` | S | Session-bus `GetAddress` has no timeout; blocking `app_name()` on event thread. |
| PLAT-6 | P2 | win | `uia.rs:78` | S | No UIA Connection/Transaction timeout set. |
| PLAT-7 | P2 | win | `windows/input.rs` | S | LL hook silently removed if callback exceeds LowLevelHooksTimeout; no reinstall. Minor: `DOWN.lock_ok()`/`typed_char` outside `catch_unwind`. |
| CORE-5/6 | P2 | all/linux | audio start, speechd | S | No retry when output device absent at launch; speechd stale replies, no reconnect, up to 4 s blocking on speech thread. |
| ROUTER-HELD | P2 | win/linux | `router.rs` | S | `reset_held_keys` only called on macOS; a missed CapsLock key-up on Win/Linux makes every key a swallowed chord. |
| APP-8/9 | P3 | unix | signals, pid file | C | Non-async-signal-safe handler; pid-file check-then-write race (≤1 s double speech). |
| PLAT-5/8/9 | P3 | linux/mac | grab, run-loop source, brlapi | S/C | Stuck key at grab; leaked run-loop sources; brlapi framing desync on >64 KB packet. |
| CORE-8..16 | P3 | various | speech | S | Multi-language Now race, idle flag race, speechd non-ASCII slice, espeak argv limit, O(n²) chunker, cancel/stale-audio races, history lock held during observer, host orphan. |

## Prioritized execution plan

Each item: Sonnet implements with a regression test → `cargo test` + clippy (mac + windows target) →
Opus reviews diff → selftest / relevant e2e → mark resolved.

1. **Batch A — "never leave the user without control or speech" (P1):** CORE-1, APP-2, CORE-2 (+CORE-3),
   PLAT-4, ROUTER-HELD. All unit-testable except PLAT-4 (Linux Docker).
2. **Batch B — privacy (P1/P2):** APP-1 + APP-6: protected-field guard in on_caret / review / braille / DevInfo; stop storing plaintext.
3. **Batch C — robustness (P2):** CORE-4, CORE-7, APP-4, APP-5, PLAT-1, APP-3.
4. **Batch D — performance baseline then fix:** measure key→speech and focus→speech with `SPEECHYAAP_LATENCY`,
   RSS/CPU idle; then APP-7 (stale focus work), PLAT-2/3/6.
5. **Batch E — P3 cleanup**, `cargo audit` (needs install approval), docs (compat matrix, test strategy).

Out of reach from this machine: real Windows, Orca on a desktop session, NVDA interop, blind-user testing — will be listed as unverified, not passed.

## Batch A + B results (2026-12-11)

Workflow: Sonnet developer per batch in isolated worktrees → Opus diff review → merged to `main` → full verification.

| ID | Status | Commit | Notes |
|---|---|---|---|
| CORE-1 (re-scoped) | **Fixed** | 1e4ca69 | Reported "dead receiver" is near-unreachable (App runs on main thread; its death exits the process). Real risk is a *hung* loop: router now fails open (passes all keys) after 3 s busy; `loop-watchdog` exits the worker after 20 s so the supervisor restarts it. Dead receiver also fails open. |
| APP-2 | **Fixed** | 4c2ac77, 7787052 | Exponential backoff 2→60 s forever, spoken via OS voice (`say` / PowerShell SAPI with CREATE_NO_WINDOW / spd-say→espeak). |
| APP-3 | **Fixed** | 4c2ac77 | `replaced_by_another` ignores the exited child's pid and verifies `--worker` via ps. |
| CORE-2, CORE-3 | **Fixed** | 4c2ac77 | eci-host death detected, respawned ≤1×/5 s with voice/rate/pitch/volume/params restored; Drop bounded to 500 ms then kill; error paths reap the child. Unit tests with fake hosts. CORE-16 rejected (host already exits on stdin EOF). |
| PLAT-4 | **Fixed (compile + unit only)** | 1e4ca69, f39c72e | catch_unwind around router; failed device released; 2 s hot-plug rescan; own virtual keyboard excluded. |
| ROUTER-HELD | **Partly fixed** | 1e4ca69, f39c72e | Linux reconciles held keys with kernel state (keys in the current batch excluded — Opus caught a regression that would have broken double-tap CapsLock). **Windows reconcile removed by Opus**: GetAsyncKeyState does not reflect keys the LL hook swallowed, so it would have broken all CapsLock chords. Windows missed key-up (secure desktop) remains **open**. |
| PLAT-7 (minor part) | **Fixed** | 1e4ca69 | Windows hook state/typed_char now inside catch_unwind. Hook-removal watchdog still open. |
| APP-1, APP-6 | **Fixed** | 75a4699 | Platform masks password value and `text()` (char count preserved; caret offsets are char offsets on all platforms, verified). App guards: on_caret, value change, review, CurrentLine/Selection, read-from-caret, DevInfo. Selftest check with plaintext fake node. |

Verification on merged `main` (7799a5c):
- macOS: `cargo test --workspace` 104 pass; clippy `-D warnings` clean; `speechyaap --selftest` **204/204 pass**.
- Windows: `cargo clippy --target x86_64-pc-windows-msvc -D warnings` clean. **No runtime test.**
- Linux (Docker): `cargo test --workspace` pass; `ci/linux-e2e.sh` 6/6 pass. Clippy not in image. evdev code compiled but **not exercised** (no input devices in container).
- Not run: macOS real-app e2e (drives the user's live desktop), VoiceOver/NVDA/Orca interop.

Open from A/B: Windows missed key-up after secure desktop; Windows LL-hook removal watchdog; Linux hot-plug polls `evdev::enumerate()` every 2 s (inotify would be cheaper); a permanently failing uinput would re-grab every 2 s.

## Batch C results (2026-12-11)

| ID | Status | Commit | Notes |
|---|---|---|---|
| CORE-4 | **Fixed** | 50bd817 | `Player` has a stop flag set in `Drop`; audio-out thread exits within ~100 ms and drops the stream. Thread exit not observed (needs an output device in tests). |
| CORE-7 | **Fixed** | 50bd817 | Watchdog budget = 4 s + (300 − 2.5·rate) ms/char; rate tracked from `Msg::Rate` (sent at startup by app.rs:840). |
| CORE-15 | **Fixed** | 50bd817 | History guard dropped before observer runs. |
| CORE-10 | **Fixed** | 50bd817 | speechd reply parsing uses checked slicing, skips non-ASCII codes. |
| APP-4 | **Fixed** | 3b044d8 | Broken config kept as `config.toml.bad` (user told so); last good config kept as `.toml.bak`; tmp file fsynced before rename. |
| APP-5 | **Fixed** | 3b044d8 | Log rotates at 2 MB while running. |
| PLAT-1, PLAT-8 | **Fixed (compile only)** | 3b044d8 | Observer registration counted; retry every 2 s up to 5 times; run-loop source removed on drop. |

Verification on merged `main`: macOS 110 unit tests pass, clippy clean (macOS + Windows target), selftest 204/204.
Linux Docker: unit tests pass; `ci/linux-e2e.sh` 6/6 on first run in a fresh container.

Test-harness finding (pre-existing, reproduced on b951c79): running `ci/linux-e2e.sh` a second time in the same
container fails 5/6 checks. CI runs it once per container so CI is unaffected, but the script is not re-entrant
(likely leftover AT-SPI/GTK state). Logged as TEST-1, P3.

## Batch D — performance (2026-12-11, macOS arm64)

### Baseline measurements
| Metric | Result | How |
|---|---|---|
| Focus event → synth call (synthetic) | p50 9–14 µs, p99 19–36 µs | `speechyaap --bench`, 2000 events, 3 runs |
| Keyboard hook decision | ~80 ns/key | `--bench` |
| Browse buffer, 19 000 items | 2.5–2.9 ms build; 22–35 ns/heading jump | `--bench` |
| Focus handling, real apps | p50 0.4 ms, max 19 ms (n=15) | `SPEECHYAAP_LATENCY=1` + ci/macos-e2e.sh (TextEdit, Safari) |
| Foreground (app switch) handling | p50 8.8 ms, max 15 ms (n=6) | same |
| Audio first callback after push | 4–9 ms (stream running); 31–41 ms (after idle pause) | `--bench` (new section) |
| Open output stream cost (idle) | **2.52 s CPU / 20 s = 12.6 % of a core** (our process + coreaudiod); 0.01 s when paused | `BENCH_AUDIO_CPU=1 --bench`, user idle throughout |
| Worker RSS in e2e | 49–58 MB (Eloquence voice) | ci/macos-e2e.sh |

Earlier "key to speech 1.7 s" log lines were a measurement artifact (stale key timestamp consumed by an
unrelated later announcement); fixed in 1e244d0 so normal-priority speech also consumes the timer.

APP-7 (synchronous ancestor walk on focus) is **not optimised**: measured focus handling is ≤19 ms in
responsive apps, and hung apps are bounded by the 0.4 s AX timeout + the 3 s keyboard fail-open.

### Changes
| ID | Commit | Change | Measured effect |
|---|---|---|---|
| PERF-1 | f2e1602, 3da9aed | Pause the cpal output stream after 30 s of silence; resume on push via condvar wake (no 100 ms tick). | Idle stream cost 12.6 % → ~0 % of a core. Cost: first sound after ≥30 s silence starts ~30 ms later. (macOS Eloquence speech does not use this path; it affects sounds and the neural voice.) |
| PERF-2 | f2e1602 | Notification Center banner poll walks text only when a window/child signature changes (forced walk every 10 s). | Ablation earlier: disabling the walk entirely cut idle CPU ~50 %; post-change A/B noisy (user active), new build lower in 3/3 pairs. |
| PERF-3 | f2e1602 | Focus poll skips pid IPC when focus element unchanged. | Not separately measured. |
| PERF-4 | e388f12 | MultiSynth no longer "downloads" an already-installed voice; this rebuilt the language synth on every switch when the neural engine is unavailable (seen in the log: Portuguese 5× in 2 min). | Compile + unit tests only. |

### Open
- **MEM-1 (P2, open):** worker footprint grows with accessibility activity (14 → 37 MB over 8 min while the user
  was working; flat when idle). `leaks`: 0 unreachable bytes. Not our caches (checked). An autorelease pool on the
  ax-events thread did **not** help (tested, reverted). Likely framework-internal (HIServices/AVSpeech); needs a
  longer soak with MallocStackLogging on a debuggable build.
- macOS real-app e2e on the final build **not re-run**: the first attempt ran against a locked screen
  (`loginwindow`), the user was active afterwards. Earlier run on 1e244d0 (before PERF-1..4): 26/26 pass, OCR skipped.
- Windows/Linux performance not measured.

Verification on `main` (e388f12): 113+ unit tests pass, clippy clean (macOS + Windows target), selftest 204/204, Linux Docker unit + e2e 6/6.

## Batch E results (2026-12-11)

| ID | Status | Commit | Notes |
|---|---|---|---|
| ROUTER-HELD (Windows) | **Fixed (compile only)** | a926a27 | Foreground thread checks the input desktop every ~300 ms; secure desktop (UAC / Ctrl+Alt+Del / lock) → Default resets held Speechyaap keys. GetAsyncKeyState deliberately not used. |
| PLAT-7 | **Fixed (compile only)** | a926a27, 552afb2 | 5 s timer on the hook thread; if GetLastInputInfo is >1 s newer than the last hook callback, the LL hook is reinstalled (logged at debug: mouse input also triggers it). |
| PLAT-6 | **Fixed (compile only)** | a926a27 | IUIAutomation6 Connection/Transaction timeouts 1 s / 2 s. |
| CORE-8 | **Fixed** | 46eafad | One message per utterance; Now cancels once, runs queued in order. Test (20 iterations). |
| CORE-9 | **Fixed** | 46eafad | Pending-message counter; `is_idle` = no pending && idle. Test is weak (race not deterministic). |
| CORE-11 | **Fixed** | 46eafad | eSpeak text via `--stdin`, NULs stripped, spawn failure logged. Linux e2e passes with it. |
| CORE-12 | **Fixed** | 46eafad | Linear chunker; CJK punctuation breaks; 200-char hard split only when no break (soft limit 120 unchanged). Test. |
| CORE-13 | **Fixed** | 46eafad | `Player::push_if` checks generation under the queue lock. No test (needs real engine). |
| APP-8 | **Fixed** | 0180522 | Signal handler only stores an atomic; watchdog thread sends Quit. |
| APP-9 | **Fixed** | 0180522 | `flock` on speechyaap.pid.lock around take-over + pid write. |
| PLAT-2 | **Fixed** | 0180522 | Session-bus connection 2 s method timeout. Compiled + Linux e2e. |
| PLAT-5 | **Fixed** | 0180522 | Wait ≤1 s for no keys down before evdev grab. Compiled; not exercised (no input devices in Docker). |
| PLAT-9 | **Fixed** | 0180522 | brlapi oversized packets drained; 1 s write timeout. Test with 70 000-byte packet. |

Verification on `main` (dc02e15): macOS 119 unit tests, clippy clean (macOS + Windows target), selftest 204/204;
Linux Docker 114 unit tests, e2e 6/6. macOS real-app e2e not re-run (user active, VoiceOver on, Safari open).

### Remaining open items
- MEM-1 (P2): footprint grows with accessibility activity; cause not found (see Batch D).
- macOS real-app e2e on the final build; Windows runtime testing of everything Windows-specific; VoiceOver/NVDA/Orca interop; blind-user testing.
- `cargo audit` not run (tool not installed; awaiting approval).
- CORE-14 (ECI "E" vs next "B" flag race), CORE-5/6 (audio start retry, speechd reconnect), TEST-1 (linux-e2e not re-entrant), Linux hot-plug via inotify instead of 2 s polling.
