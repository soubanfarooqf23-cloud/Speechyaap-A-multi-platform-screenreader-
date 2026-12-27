# Speechyaap user guide

The full guide to every feature. New here? Start with the [README](https://github.com/soubanfarooqf23-cloud/Speechyaap-A-multi-platform-screenreader-#readme).

A fast, memory-efficient screen reader written in Rust for macOS, Windows and Linux.
It uses macOS Accessibility, Windows UI Automation and Linux AT-SPI to read controls.
CapsLock shortcuts work across all three backends. Browse mode provides NVDA-style structural navigation.

## Getting started

| System | Start Speechyaap |
|---|---|
| macOS | Unzip, move **Speechyaap.app** to Applications, open it. Allow it under System Settings → Privacy & Security → **Device Control and Data Access** (called **Accessibility** on earlier versions) and **Input Monitoring** (macOS asks once). |
| Windows | Unzip anywhere and run **speechyaap.exe**. |
| Linux | Untar and run `./speechyaap`. For keyboard commands, add yourself to the `input` group once: `sudo usermod -aG input $USER`, then log out and in. |

Press **CapsLock+N** for the Speechyaap menu, and **CapsLock+1** for input help, which says what each key does.

## Voice

**Eloquence is the default voice** wherever it exists: on macOS it is built in (Apple ships the
real Eloquence engine as system voices, so nothing is installed); on Windows and Linux Speechyaap
finds a licensed copy you already have (NVDA's Eloquence add-on, JAWS, Code Factory, Voxin, IBM TTS)
or uses the one set in `eci_library`. Eloquence is commercial software, so Speechyaap cannot ship it.
Without it, the bundled **natural-sounding neural voice** (Piper "Lessac", run by the sherpa-onnx
engine, offline) speaks instead, then the system voice, then eSpeak NG. Change it in
**CapsLock+N → Settings → Speech → Synthesizer**.

Rate, pitch and volume are under Settings → Speech and in the voice settings ring
(CapsLock+Control+arrows). With a licensed Eloquence engine (Windows/Linux) the same menu also has
Eloquence's own **inflection, head size, roughness and breathiness**, and **Rate boost** for a
faster top speed. Apple's Eloquence voices only offer rate, pitch and volume.

With an ECI engine (Eloquence or IBM ViaVoice, for example from NVDA's IBMTTS add-on) Speechyaap
plays the engine's sound itself, so speech starts in a few hundredths of a second, stops at once,
and follows audio ducking and sound split. Rates match NVDA's IBMTTS driver. Every language the
engine has installed appears in the voice list. Text that is known to crash or confuse these
engines is fixed before it reaches them.

**Using an Eloquence add-on file without NVDA (Windows).** Put the add-on file you have (for
example `IBMTTS-….nvda-addon`) in Downloads, Desktop or Documents and start Speechyaap: it copies
the engine into its own folder (`%APPDATA%\speechyaap\eloquence`) and speaks with it from then
on. You can also run `speechyaap --install-eloquence PATH`, where PATH is the add-on file, a
folder, or `eci.dll`. Speechyaap never downloads or includes the engine. These engines are
32-bit Windows programs, so they cannot run on a Mac; on a Mac, Eloquence means Apple's voices.
If Speechyaap does not find your engine, set `eci_library` to the full path of `eci.dll`
(Windows) or `libibmeci.so` (Linux).

### Pronunciations

Press **CapsLock+Alt+P**, type a word, an equals sign and how to say it (`GIF = jif`,
`SQL = sequel`). Plain words match as whole words in any letter case; symbols (`C# = C sharp`)
match anywhere. Type `word =` with nothing after the sign to remove a word. Entries are saved in
the `[dictionary]` section of the configuration file.

### Languages

Speechyaap switches voice by itself when text is in another language: a line in French is read by
a French voice, a WhatsApp message in Urdu by an Urdu voice, then back to English. It recognises
Urdu, Arabic, Persian, Hindi, Bengali, Punjabi, Tamil, Telugu, Chinese, Japanese, Korean, Russian,
Ukrainian, Greek, Hebrew, Thai, and French, Spanish, German, Italian, Portuguese, Dutch, Turkish and
Polish.

Each language uses the best voice available: a natural neural voice when installed; otherwise
the computer's own voice for it (about 50 languages on a Mac; eSpeak NG on Linux). The first time a
language comes up, its natural voice (about 21 MB) downloads in the background. Urdu is spoken by
the Hindi natural voice using Urdu pronunciation rules. To install voices ahead of time:

```
speechyaap --install-voice fr,ur,ar,hi,es,de
```

Turn switching or downloads off in CapsLock+N → Settings → Speech.

## Sounds

Speechyaap plays short sounds for start and exit, **text fields** (a soft
double click whenever you land in an edit box), menu open and close, OCR and AI work
starting, finishing or failing, toggles, and notifications. Turn them off under
Settings → Sounds. Switching between reading and typing is silent; turn on
"Play a sound when switching between reading and typing" under Settings → Browse mode for a cue.

## No modes to manage

You never switch between "browse mode" and "focus mode" yourself. In every application, on every
system:

- **Arrow keys read.** Where the focused control has no use for arrows (a button, a label, a
  dialog, a window with nothing focused), Up and Down move through everything in the window.
  Lists, menus, trees, tables and sliders that use arrows keep them.
- **Enter activates** what you are on. When an app accepts the press but does nothing (custom
  buttons such as WhatsApp's voice-message button), Speechyaap clicks it.
- **Just type.** On a text field, typing goes into it. Up or Down at the field's first or last
  line (when the cursor cannot move) leaves it and keeps reading. Tab into a field also types
  there. Escape leaves a field too.
- **Backspace and Delete say what they removed**: the character, or the whole word with
  Option/Control+Backspace.
- Quick-navigation letters (H, E, B...) keep working, also when you land on a field with them.

### Fast keys for every app

| Key | What it does |
|---|---|
| **W** (or CapsLock+W from anywhere) | Go to the window's main text field and type: the message box in WhatsApp, Slack, Teams, Messages; the document in an editor. Search boxes are chosen only when there is nothing else |
| **Z** (or CapsLock+Z) | The last item of the list you are in, or of the window's biggest list: the newest message in a chat, the last song, the last email |
| **Shift+Z** (or CapsLock+Control+Z) | The first item of that list |
| **D / Shift+D** | Next / previous section (chat list, conversation, sidebar, toolbar) |
| **CapsLock+Control+L** | Every item of the list you are in (all chats, all messages), gathered by scrolling through the whole list; Enter opens the one you choose |
| **CapsLock+Alt+V** | Press the voice message / record button (WhatsApp, Telegram, Messages) |
| **CapsLock+Command+Space** (Mac) or **CapsLock+Control+Space** | Actions menu, as in VoiceOver: everything the current item can do (press, show menu, reply, delete, the app's own actions), plus click and right click |
| **CapsLock+D** | The Dock (Windows: the taskbar); Enter opens the app |
| **CapsLock+Control+M** | The app's menus (arrows move through them and every item is read); press twice for the status menus: clock, battery, Wi-Fi, Control Center |
| **Left / Right on a slider** | Change it directly (Clock's timer, volume) without entering it |
| **Tab / Shift+Tab** | Next / previous control |

Controls without a name are named from their tooltip, the text inside them, or the app's internal
identifier ("playPauseButton" becomes "play pause"). A window that exposes nothing to screen
readers (custom-drawn apps, some games) is detected, and Speechyaap offers text recognition
(CapsLock+R). Only one Speechyaap runs at a time: starting it again replaces the old one, and the
background part quits with its launcher, so speech is never doubled.

Speechyaap adapts to apps by how they are built, not by their names:

- Apps built on Chromium (Electron apps such as VS Code, Slack, Discord, Teams; Chromium Embedded
  apps such as Spotify and Steam) are asked to switch on their accessibility, as VoiceOver does,
  and their window is read again until it has filled in.
- A page or app area marked `role="application"` (VS Code's workbench, web IDEs) keeps every key;
  arrows and letters are never taken from it.
- When an app's text field says how to turn on its screen reader mode ("use Shift+Option+F1",
  as VS Code and other Monaco editors do), Speechyaap presses that key once.
- Hidden stand-in text boxes of custom editors never lose the Up and Down keys.
- An arrow key the app ignores (lists that do not move, panes with nothing to select) is taken
  over and reads on, so arrows are never silent. Sliders at their limit are left alone.
- Enter that the app accepts but ignores is followed by a real click; a menu that opens, a row
  that becomes selected ("selected" is spoken) or any other change counts as having worked.
- Notification banners (messages, timers, reminders) are read aloud.

On Windows and Linux Speechyaap also sets the system's "a screen reader is running" flag, which
these apps read themselves.

Turn arrow reading in applications off under Settings → Browse mode ("Move through every
application with the arrow keys"), or for one window with CapsLock+Space.

## Browse mode (web pages)

When a web page or embedded web view contains reading material, Speechyaap enables browse shortcuts automatically. A window or web view containing only controls keeps its application keys. Tab into an edit field to type. Buttons and toggles in toolbars (such as a video call's microphone and camera) stay in browse mode. Tab back to a link or ordinary page button to resume reading. Jumping to a field with **E** keeps the reading cursor there until you press **Enter** to edit. Single letters jump: **H** heading, **1–6** heading level,
**K** link, **U**/**V** unvisited/visited link, **B** button, **E** edit, **F** form field,
**X** check box, **C** combo box, **R** radio button, **L** list, **I** list item, **T** table,
**G** graphic, **D** landmark, **Q** block quote, **S** separator, **M** frame,
**O** embedded object, **A** article, **Y** tab, **J** menu item, **P** paragraph,
**N** text after links. Add **Shift** to go backwards. **Comma** jumps past the end of a list or
table. **Control+Alt+arrows** move between table cells. Left and right arrows read by character,
and Control+arrows by word. **Enter** activates. **Escape** returns to reading from an automatically focused field.
**CapsLock+Space** locks focus mode when browsing. Press it again to resume automatic switching. **CapsLock+F7** opens the elements list: left and right arrows
change the type, typing searches, Enter moves there and Space activates. Categories include
tables and frames, as well as headings that contain links. Press **CapsLock+Shift+Space** in browse mode
to let the current web app receive character shortcuts while arrows continue reading.
Press it again to restore heading and link shortcuts. Opening a different document restores letter navigation.
**Enter** or **Space** on a button or toggle presses it without switching to focus mode, also on pages that ignore a screen reader's press (Google Meet's microphone and camera): Speechyaap then presses the key for you.
When a control changes, you hear it once, with its new label and state ("Turn on microphone, not pressed"). This happens for the control you are on, and for any check box, switch or toggle button on the page that changes state, even when a shortcut changed it while you were elsewhere. Progress bars in the app you are using are read every 10 percent and when they finish. Turn that off under Settings → Browse mode ("Announce progress bars").
Speechyaap announces containers on entry and exit ("list with 3 items", "out of table",
"row 2, column 1") and reports control states exposed by the application.

## Moving around any app (macOS, Windows, Linux)

| Key | What it does |
|---|---|
| **CapsLock+Shift+]** / **CapsLock+Shift+[** | Next / previous object in the window, in reading order: every button, text, check box and field, even ones the app never lets Tab reach (NVDA's flattened view) |
| CapsLock+Shift+arrows | NVDA object navigation: siblings, parent, first child |
| CapsLock+Enter | Activate the object (press, check, select) |
| CapsLock+Control+F, CapsLock+F3, CapsLock+Shift+F3 | Find text in a page, or in any window, then find next / previous |
| CapsLock+Alt+M | Move to the object under the mouse |
| CapsLock+X | Repeat the last thing said (twice: copy it) |
| CapsLock+Control+Shift+. | Report the focused object's shortcut key |
| CapsLock+Shift+Z | Sleep mode for this app: Speechyaap goes silent and every key goes to the app |

Dialogs read their message when they open ("Run dialog, Type the name of a program…").
On macOS Speechyaap turns on **Keyboard navigation** (System Settings → Keyboard) so Tab reaches
every control as it does on Windows; turn this off in CapsLock+N → Settings → Object presentation.

## More NVDA features

| Keys | What it does |
|---|---|
| Control+Alt+arrows, Control+Alt+Home/End/PageUp/PageDown | In a table (Excel, Numbers, file lists, data grids): move between cells, to the first/last column or row. Column and row headers are spoken. On a Mac this is Control+Option+arrows |
| CapsLock+Control+Alt+arrows | Read the whole row or column, or read on from this cell |
| CapsLock+Shift+C / CapsLock+Shift+R | Set this row as column headers / this column as row headers (twice clears) |
| CapsLock+J / CapsLock+Shift+J | Next / previous sentence in text. Alt+Down / Up also works in multiline text on Windows and Linux, and Option+Command+Down / Up on Mac |
| CapsLock+Control+[ / ] | Lock the left / right mouse button (drag and drop) |
| CapsLock+Alt+PageUp/PageDown/Home/End | Scroll up, down, left, right at the mouse |
| CapsLock+Shift+W, CapsLock+Shift+= / - | Magnifier on/off, zoom in/out. CapsLock+Shift+F colour filter, CapsLock+Shift+L overview, CapsLock+Alt+arrows pan while it is on |
| CapsLock+Alt+S | Sound split: Speechyaap in one ear, other apps in the other |
| CapsLock+Shift+D | Audio ducking: lower other apps while Speechyaap speaks (Windows, Linux) |
| CapsLock+Alt+T, CapsLock+Control+B | Braille: show speech or follow cursors; table (computer braille, English grade 1, grade 2) |
| CapsLock+Alt+= | Read math (fractions, roots, powers) and explore it with object navigation |

### Exploring any application (WhatsApp, Mail, Settings, Slack...)

Many apps let the keyboard reach only a few controls. Speechyaap **explores** such a window like a
web page on its own whenever the focused control has no use for the arrow keys (see "No modes to
manage"); CapsLock+Space also starts it by hand. In explore mode:

| Key | What it does |
|---|---|
| Down / Up arrows | Every item in reading order, with "3 of 12" in lists |
| **Tab / Shift+Tab** | Next / previous control (button, field, link, list item), even in apps with no Tab order |
| **D / Shift+D** | Next / previous section: chat lists, sidebars, toolbars, tab bars, tables |
| B, E, L, H, K... | Buttons, fields, lists, headings, links, as on a web page |
| Enter / Space | Press or open the item |
| Typing on a text field | Types into it; Up/Down at its edge or Escape returns to reading |
| CapsLock+Space | Leave explore mode for this window |

When the app moves its own focus into a text box (opening a WhatsApp chat focuses the message
box), typing goes there; Up in an empty box goes back to reading the messages. If VoiceOver, Narrator, NVDA, JAWS or Orca is also running, Speechyaap tells you, because
the other screen reader takes some keys before Speechyaap sees them.

### Commands for your applications

Press **CapsLock+Alt+H** in any app to hear the commands that matter there.

| App | Keys |
|---|---|
| Terminals (Terminal, iTerm2, Windows Terminal, GNOME Terminal, Konsole...) and **nano** | Arriving in a terminal reads the current line, not the whole screen. New output is read automatically, once it settles, as one piece (CapsLock+Shift+5 toggles). Up and Down (history), control+R and Tab (completion) read the new command line. CapsLock+Shift+E reads nano's status line, CapsLock+Control+E its shortcut help ("control O Write Out"). CapsLock+arrows review the screen |
| Browsers (Safari, Chrome, Edge, Firefox) | CapsLock+Shift+K reads the page address (twice copies it), CapsLock+Shift+T lists tabs and switches to one, plus browse mode |
| Editors (TextEdit, Notepad, Word, Pages, gedit, VS Code) | CapsLock+Shift+I: line, total lines, words and characters. Sentence keys, CapsLock+F formatting |
| Spreadsheets (Excel, Numbers, LibreOffice Calc) | Table keys above, CapsLock+Alt+F reads the formula, CapsLock+Alt+C the comment |
| Presentations (PowerPoint, Keynote) | CapsLock+Shift+P reads the speaker notes |
| Mail and chat (Mail, Outlook, Messages, WhatsApp, Slack, Teams) | CapsLock+Control+1 to 9 read the most recent messages (twice copies). Phone-style hints such as "Double tap to open chat" are left out |

### Add-ons

Put a folder with an `addon.toml` in the `addons` folder next to `speechyaap.toml` (macOS:
~/Library/Application Support/speechyaap/addons, Windows: %APPDATA%\speechyaap\addons, Linux:
~/.config/speechyaap/addons). Each command binds a key to text to say, a command whose output is
spoken, or keys to send, optionally only in some apps:

```toml
name = "Weather"
[[command]]
gesture = "speechyaap+alt+w"
description = "Speak the weather"
run = "curl -s 'wttr.in?format=3'"
```

CapsLock+Control+A lists add-ons, CapsLock+Control+Shift+A reloads them.


## Files and folders (same keys in Finder, File Explorer and Linux file managers)

| Key | What it does |
|---|---|
| **CapsLock+F6** | Put keyboard focus in the file list from the sidebar or toolbar. On a Mac, Control+Option+F6 also works when the Control+Option modifier is enabled. |
| Up / Down arrows, typing a name | Move between files: "apple.txt, 2 bytes, Plain Text, 2 of 5" |
| **Enter** | Open the file or folder (Speechyaap sends Finder's Command+Down for you), then it says "Alpha folder, 2 items" |
| **Backspace** or Alt+Up | Go up to the parent folder |
| Shift+arrows | Extend the selection: "Beta folder, 2 items selected" |
| Control+C / Control+X / Control+V | Copy, cut (move) and paste files, with spoken confirmation. On a Mac the Command versions work too |
| Control+A | Select everything |
| **Delete** | Move to the trash |
| F2 | Rename |
| Control+Shift+N | New folder |
| CapsLock+Alt+N | New empty text file |
| CapsLock+Alt+C | Copy the full path |
| CapsLock+Alt+I | File information / properties |
| CapsLock+Alt+L | Go to a folder by typing its location |
| CapsLock+Alt+W | Where am I: folder, number of items, selection |
| CapsLock+Shift+S | List the selected files |

In text, Speechyaap says what copy ("copied, Milk"), cut, paste ("pasted, ..."), select all,
undo, redo and save did. Shift+arrows announce the selected or unselected text.

## The Speechyaap menu (CapsLock+N)

The menu is a spoken, keyboard-only menu that is identical on every system: Settings (Speech,
Keyboard, Browse mode, Object presentation, Sounds, Mouse, Braille, AI agent, General),
Tools, Help (with a browsable commands reference), Save, Revert, Reset, Restart and Exit.
Up and down arrows move, Right or Enter opens, Left or Escape goes back, Space toggles,
left and right arrows change a choice or slider, and a letter jumps. Changes apply at once
and are saved when the menu closes.

## The universal Speechyaap key

**CapsLock** is the Speechyaap key on every OS. Insert also works on Windows and Linux,
and Control+Option on macOS. Every command uses the same letters everywhere:
`CapsLock+F12` gives the time on all three systems. Press CapsLock twice quickly to
toggle real Caps Lock. See `KEYS.txt` for all commands.

## AI agent (games, video, inaccessible apps)

* `CapsLock+U`: live subtitle and on-screen text reading. This uses **on-device OCR only**, so it needs no
  key and no network and only speaks new text. `CapsLock+Shift+U` picks the region.
* `CapsLock+G`: describe the window. Local OCR runs first, then a vision model if a key is set.
  You get a navigable element list: `CapsLock+Alt+Down/Up` to move, `CapsLock+Alt+Enter` to click.
* `CapsLock+Control+G`: give a goal. The model plans one step at a time (click, key, hold, type)
  and Speechyaap performs it **only after you approve each action** (`CapsLock+Alt+Enter`);
  `CapsLock+Shift+G` stops it.

Providers: set `ANTHROPIC_API_KEY`, `OPENAI_API_KEY` or `GEMINI_API_KEY`, or configure
`[agent] provider = "ollama"` to use a local model. Keys are read from the environment
and never written to the config file.

## Testing navigation

Run `speechyaap --selftest` to exercise the event loop, keyboard commands and speech
against simulated applications. On a logged-in Mac, `ci/macos-desktop-speech.py`
checks the actual speech log while navigating pages in Chrome and Safari, entering
Python code in VS Code, and reading lines in TextEdit. The runner needs Accessibility
and Input Monitoring permissions. The Linux desktop tests in `ci/` use GTK and Firefox.

For a comparison with NVDA, use the same Windows machine, application versions,
web page, speech rate and keyboard. Record whether a reader can find a heading,
follow a link, enter and leave a field, read the correct table cell, and announce
a line as it is edited in VS Code. Measure time from keypress to the first relevant
audio, and record missed announcements and wrong focus separately. Include blind screen reader users
in those task trials. The navigation design follows the
[NVDA browse-mode guide](https://download.nvaccess.org/documentation/en/userGuide.html#BrowseMode),
[VoiceOver rotor guide](https://support.apple.com/guide/voiceover/use-the-trackpad-gestures-rotor-vo28035/mac)
and [Orca web navigation preferences](https://help.gnome.org/orca/preferences_web.html).

For an existing Lumen installation, Speechyaap can use the old configuration directory,
including downloaded voices and add-ons. Existing `lumen+` shortcut definitions remain valid.

## Build

```sh
cargo test --workspace
cargo run --release -p speechyaap-app       # run (supervisor + worker)
speechyaap --check | --say "text" | --say-to-wav out.wav "text" | --voices | --keys | --bench | --selftest
packaging/native-release.sh            # build an archive on its target OS
packaging/release.sh                   # build all archives on a Mac with Docker
```

For native packages, install the second Mac target (`rustup target add x86_64-apple-darwin` on
Apple Silicon or `aarch64-apple-darwin` on Intel). On Windows, use Git Bash, the x64 MSVC
toolchain and `rustup target add i686-pc-windows-msvc` for the optional voice host.
On Debian/Ubuntu, the build needs `libasound2-dev` and `pkg-config`. The **release**
workflow builds on native Mac, Windows and Linux runners; a version tag also makes a draft release.

Config: `~/Library/Application Support/speechyaap/speechyaap.toml` (macOS),
`%APPDATA%\speechyaap\speechyaap.toml` (Windows), `~/.config/speechyaap/speechyaap.toml` (Linux).

License: GPL-2.0-or-later, matching NVDA. The voice engine (sherpa-onnx, Apache-2.0),
ONNX Runtime (MIT) and the Piper Lessac voice are redistributed under their own licenses.
The Lessac voice was trained on the Blizzard 2013 Lessac data, whose license allows
non-commercial use. That's fine for sharing Speechyaap for free. For a commercial product, swap in
a voice trained on public-domain data, such as Piper `en_US-ljspeech-medium`, in `voice/voices/`.
