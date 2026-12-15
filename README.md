# Speechyaap

**A free screen reader that talks you through your computer. For Mac, Windows and Linux.**

Speechyaap reads your screen out loud, so you can use your computer without seeing it.
Press a key, and it tells you where you are and what you can do.

### [Download Speechyaap](https://soubanfarooqf23-cloud.github.io/Speechyaap-A-multi-platform-screenreader-/)

[All releases](https://github.com/soubanfarooqf23-cloud/Speechyaap-A-multi-platform-screenreader-/releases) ·
[User guide](docs/USER_GUIDE.md) ·
[All keys](KEYS.txt) ·
[Report a problem](https://github.com/soubanfarooqf23-cloud/Speechyaap-A-multi-platform-screenreader-/issues/new/choose) ·
[Help build it](CONTRIBUTING.md)

## Why Speechyaap?

- **The same keys everywhere.** Learn it once, then use it on Mac, Windows and Linux.
- **No modes to learn.** Arrow keys read. Enter opens. On a text box, just type.
- **Made to be fast.** It is written in Rust and built to start speaking right away.
- **A natural voice is included.** It works without the internet.
- **It speaks many languages.** It can change voice by itself when the text changes language.
- **It can read pictures of text.** This helps with videos, games and apps that other tools cannot read.
- **Free and open.** Anyone can use it, read the code and make it better.

## Get started

1. **Download** the file for your computer from the [download page](https://soubanfarooqf23-cloud.github.io/Speechyaap-A-multi-platform-screenreader-/).
2. **Unzip** it and **open** Speechyaap. The download page has the steps for each system.
3. **Press CapsLock + 1**, then press any key to hear what it does. Press CapsLock + 1 again to stop.

Turn off any other screen reader first (VoiceOver, Narrator, NVDA, JAWS or Orca). Two at once will clash.

## Your first keys

CapsLock is the Speechyaap key. Hold it and press another key.

| Press | What happens |
|---|---|
| **Up / Down arrow** | Read the previous or next item |
| **Enter** | Open or press the item you are on |
| **Tab** | Go to the next button, link or box |
| **H** | Go to the next heading on a web page |
| **CapsLock + N** | Open the Speechyaap menu and settings |
| **CapsLock + 1** | Learn what each key does |
| **CapsLock + F12** | Hear the time |
| **CapsLock twice, quickly** | Turn normal Caps Lock on or off |

There is much more in the [user guide](docs/USER_GUIDE.md).

## Is it ready?

Speechyaap is young, at version 0.2. Please keep your current screen reader installed as a backup.

| System | How well it is tested |
|---|---|
| **Mac** (macOS 13 or newer) | Used and tested the most, in real apps |
| **Linux** (64-bit PC or ARM) | Tested automatically with simple apps and Firefox |
| **Windows** (64-bit) | New. It has had very little testing on real computers, so your reports help a lot |

## Your privacy

- Normal reading happens **on your computer**.
- Reading text from pictures happens **on your computer** too.
- Password boxes are protected. Speechyaap does not read out what you type in them.
- Natural voices for other languages are downloaded from GitHub the first time they are needed. You can turn this off.
- The AI helper is optional. If **you** add a key for an online AI service, pictures of your window are sent to that service when you use the helper.

## Help us make it better

You do not need to write code. Trying Speechyaap and telling us what went wrong is a big help,
above all if you use a screen reader every day.

- [Report a problem or share an idea](https://github.com/soubanfarooqf23-cloud/Speechyaap-A-multi-platform-screenreader-/issues/new/choose)
- [Work on the code](CONTRIBUTING.md)
- [Report a security problem privately](SECURITY.md)

## For developers

```sh
git clone https://github.com/soubanfarooqf23-cloud/Speechyaap-A-multi-platform-screenreader-.git Speechyaap
cd Speechyaap
cargo test --workspace
cargo run --release -p speechyaap-app
```

| Folder | What is inside |
|---|---|
| `crates/speechyaap-core` | The brain: keys, commands, reading and speech queue |
| `crates/speechyaap-speech` | Voices and sound |
| `crates/speechyaap-platform` | The parts that talk to macOS, Windows and Linux |
| `crates/speechyaap-agent` | Text recognition and the optional AI helper |
| `crates/speechyaap-app` | The program you run |
| `crates/speechyaap-eci-host` | Runs an Eloquence voice you already own |
| `site` | The download page |

## License

Speechyaap is free software under [GPL-2.0-or-later](LICENSE).

The downloads also include sherpa-onnx (Apache-2.0), ONNX Runtime (MIT) and the Piper "Lessac" voice.
The Lessac voice was trained on data that allows **non-commercial use only**. If you want to sell a
product based on Speechyaap, replace that voice first.
