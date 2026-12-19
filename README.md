# Hushtype: offline dictation into any app

Hold a hotkey, speak, and let go. The text is typed wherever your cursor is: email, Word, Slack, a browser or an IDE.
Speech recognition runs on your computer with whisper.cpp. No audio leaves the machine, and nothing runs in the cloud.

## Status (2026-12-19)
| Part | State |
|---|---|
| Speech engine (whisper.cpp through whisper-rs) | Working. On a Mac M4, a 7.1 s clip transcribes in about 0.2–0.45 s. |
| Text cleanup: removes "um"/"uh", spoken "new line" and "new paragraph", custom replacements, vocabulary casing, silence filtering | Working, unit-tested |
| Tray app: global hotkey (hold or toggle), paste into the focused app, restore the clipboard | Builds and runs on macOS (0% CPU idle, about 290 MB RAM with the base.en model). **Hotkey and paste not yet tested by hand.** |
| Windows build | `scripts/build-windows.sh` cross-compiles `dist/hushtype.exe` on a Mac: 6.3 MB, no Visual C++ runtime needed, AVX2 CPUs (Intel 2013+, AMD 2015+). **Not yet run on a Windows PC.** The GitHub Actions workflow is blocked by an account billing lock. |
| Installer, code signing, license keys, settings window | Not started |

## Use
- **Hotkey:** default `Ctrl+Shift+Space`. Hold it to talk, or set `"mode": "toggle"` to press once to start and again to stop.
- **Settings:** in the tray menu choose **Open settings…**, edit, then choose **Reload settings**.
  - Windows: `%APPDATA%\Hushtype\Hushtype\config\settings.json`
  - macOS: `~/Library/Application Support/app.Hushtype.Hushtype/settings.json`
- **Settings fields:**
  - `model`:
    - `base.en`: fast, 142 MB
    - `small.en`: 466 MB
    - `small`: 99 languages
    - `large-v3-turbo-q5`: best, 547 MB
  - `language`: `en` or `auto`.
  - `vocabulary`: names and jargon, which make recognition more likely to get them right and fix their casing.
  - `replacements`: `[{ "from": "hush type", "to": "Hushtype" }]`.
- **Model download:** the chosen model downloads once on first run, from the whisper.cpp model repository on Hugging Face.
- **macOS:** grant Accessibility permission so the app can paste, and Microphone permission.

## Develop
```sh
cargo test --lib
cargo run --release --example transcribe -- clip.wav base.en   # same pipeline on a WAV file
VOCAB="Priya,Kubernetes" cargo run --release --example transcribe -- clip.wav
cargo run --release                                            # tray app
./scripts/build-windows.sh                                     # Windows .exe -> dist/
```

`vendor/whisper-rs-sys` is whisper-rs-sys 0.15.0 with one fix: its build script checked the build machine's OS instead of the target's, which broke cross-compiling.
