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
| Recording pill: floating bar with live level and timer, then "Transcribing…" and "Inserted N words" / "Didn't catch that" / errors | Working on macOS: doesn't take focus, clicks pass through. Windows: rounded corners on Windows 11, shown without activating. **Not yet run on a Windows PC.** Turn it off with `"show_pill": false`. |
| First-run setup window: mic level check, model download progress, macOS Accessibility permission, practice box | Working on macOS. Opens on first launch; reopen from the tray menu with **Setup and test…** or `HUSHTYPE_SETUP=1`. Windows uses WebView2, which ships with Windows 11 and current Windows 10. **Not yet run on a Windows PC.** |
| Settings window: shortcut recorder, hold or toggle mode, model cards, language, recording bar switch, words & names, replacements, history with Copy | Working on macOS. Saves straight away, with no restart. |
| Mac app (`scripts/build-mac.sh` → `dist/Hushtype.app`) | Own icon, microphone prompt, menu-bar only. Ad-hoc signed for testing on this Mac; not notarized. |
| Free trial and license keys: 14-day trial, then dictation pauses until a Gumroad key is entered (License tab in Settings). Keys are checked online once when activated and quietly every 30 days; dictation never needs the internet. One key works on up to 5 computers (Windows or Mac) | Built and unit-tested. Connected to the draft Gumroad product (unpublished). Override with `HUSHTYPE_GUMROAD_PRODUCT_ID` / `HUSHTYPE_BUY_URL` when building. |
| Live movie subtitles (menu → **Start movie subtitles**): listens to what the computer plays (macOS ScreenCaptureKit, Windows WASAPI loopback), cuts it at pauses, translates any language to English with Whisper `medium-q5`, and shows two lines in a click-through strip over full-screen video. Nothing is saved | Working on macOS (Tamil/Hindi/English clips through the speakers came out correctly, about 2 s after each sentence). Windows builds; **not yet run on a Windows PC**. Next: subtitles in other languages (Tamil etc.) with an M2M100 translation model |
| Installer, Windows icon, code signing | Not started |

## The pill
![Listening](docs/pill-1-listening.png)
![Transcribing](docs/pill-2-working.png)
![Inserted](docs/pill-3-done.png)

Preview every state without speaking: `HUSHTYPE_DEMO=1 cargo run --release`, or render them to PNG with `cargo run --release --example pill_preview -- out/`.

## First-run setup
![Setup in progress](docs/setup-in-progress.png)
![Setup done](docs/setup-done.png)

## Settings
![General](docs/settings-general.png)
![Words & names](docs/settings-words.png)
![History](docs/settings-history.png)

## License
![Trial](docs/license-trial.png)
![Trial ended](docs/license-expired.png)

The trial and key are stored in `license.json` next to the history file. To try the "trial ended" screen, set `first_run` in that file to a date more than 14 days ago and restart the app.

Build against a different Gumroad product:
```sh
HUSHTYPE_GUMROAD_PRODUCT_ID=xxxx HUSHTYPE_BUY_URL=https://you.gumroad.com/l/hushtype ./scripts/build-mac.sh
HUSHTYPE_GUMROAD_PRODUCT_ID=xxxx HUSHTYPE_BUY_URL=https://you.gumroad.com/l/hushtype ./scripts/build-windows.sh
```
On Gumroad, turn on **Generate a unique license key per sale** for the product; the product id is shown there.

## Live subtitles
![Subtitles](docs/subtitles.png)

Test without the menu: `HUSHTYPE_SUBTITLES=1 ./target/release/hushtype` starts subtitles at launch and also prints each line.

## Use
- **Hotkey:** default `Ctrl+Shift+Space`. Hold it to talk, or set `"mode": "toggle"` to press once to start and again to stop.
- **Settings:** in the tray or menu-bar menu choose **Settings…**. Settings are saved to a file:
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
./scripts/build-mac.sh                                         # Mac app -> dist/Hushtype.app
```

`vendor/whisper-rs-sys` is whisper-rs-sys 0.15.0 with one fix: its build script checked the build machine's OS instead of the target's, which broke cross-compiling.

## Subtitles in your language on any video site (Chrome extension)

The `extension/` folder is a Chrome extension. It works on YouTube, Netflix, Prime Video, Hotstar
and any other site with a video player. It finds the subtitles the site already sends to the
browser:
- the site's list of subtitle tracks (Netflix, Prime Video);
- the subtitle files the player downloads (WebVTT, SRT, TTML/DFXP, and YouTube's captions,
  including automatic ones, which are grouped from single words into whole lines);
- the player's text tracks;
- on other sites, the subtitle text the player shows on the page.

On YouTube it turns CC on by itself and shows whole translated lines by the video clock.

If the site has your language, the extension uses it as it is. Otherwise the Hushtype app
translates the lines offline, ahead of the playback position, into everyday spoken style
(Tamil) or formal style. When the site's own subtitles are on, each translated line appears the
moment the site shows that line, and the site's own subtitle is hidden.

When a video has no subtitles at all (or **Subtitles from → Always listen to the audio** is
chosen), the extension asks the app to listen instead (`POST /listen`): the app hears what the
computer plays and the extension shows it translated, a quick draft about a second after it's
said, then the finished line.

1. Keep Hushtype running (it does the translating; nothing leaves the computer).
2. Chrome → `chrome://extensions` → turn on **Developer mode** → **Load unpacked** → pick the `extension` folder.
3. Click the extension's icon and choose a language. Play a video with the player's English
   subtitles on (on YouTube, the extension turns CC on for you).

The app serves translations on `127.0.0.1:47321`, and only to the extension: web pages and other hosts get 403.
Tests: `node extension/test.js`.

### The translator

Translation runs on Gemma 3 4B (`src/gemma.rs`, 2.5 GB download the first time), on the Mac's
graphics chip: about a second per line. It is told to write the way people talk (for Tamil:
பேச்சு தமிழ், with the English words people really say kept in English) and shown a few worked
examples. Those instructions are read once per language and the model's state after them is kept,
so each line costs only its own words. `src/gemma3.rs` is our copy of candle's Gemma 3 with two
fixes (continuing after the saved state, and the model's position scaling, without which it lost
track of the instructions and repeated words).

On 24 test lines (film dialogue and everyday YouTube talk) it got the meaning right on about 15,
against about 9 for the previous translator (MADLAD-400), and reads as spoken Tamil. Try it:
`cargo run --release --example gemma -- <model.gguf> <tokenizer.json> ta lines.txt`.

Gemma is provided under and subject to the Gemma Terms of Use found at
https://ai.google.dev/gemma/terms, including its Prohibited Use Policy
(https://ai.google.dev/gemma/prohibited_use_policy).
