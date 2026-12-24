<img src="assets/sotto.svg" width="96" height="96" alt="">

# Sotto

Hold Option+Space, talk, let go, press ⌘V.

Push-to-talk dictation for macOS, written in Rust. Your voice is turned into text on your Mac and is never sent anywhere. If you turn on tidying, the written words go to Groq. It's off by default.

**[Download the latest version](https://github.com/yusheanfong/sotto/releases/latest)**

<img src="assets/settings.png" width="520" alt="Sotto's settings window, with the shortcut, microphone and speech model">

## Install

Needs a Mac with Apple silicon (M1 or newer) and macOS 14.2 or later.

1. [Download the DMG](https://github.com/yusheanfong/sotto/releases/latest), open it and drag Sotto into Applications.
2. Open Sotto. macOS blocks it the first time, because this build isn't notarized by Apple. Go to **System Settings > Privacy & Security**, scroll down and click **Open Anyway**.
3. Allow the microphone. That's the only permission Sotto needs.
4. Wait for the speech model to download once (731 MB).

## Good to know

- Change the shortcut in Settings. It needs Command, Option or Control, or can be an F-key.
- Double-tap the shortcut to talk hands-free. Press it once to stop.
- Press Escape to cancel.
- **Dictionary** fixes the spelling of names, and **Snippets** turn a short phrase into a longer saved text. Both work without internet.
- **Tidy my words** removes "um", keeps only your corrections and makes lists. It needs your own [Groq key](https://console.groq.com/keys), which Sotto keeps in your Mac's Keychain. Groq gets the written words and the spellings in your dictionary, never your voice or your snippets' saved texts. Dictations under three words aren't sent. If tidying doesn't work, you get your words as they were and Sotto says "No tidy".
- Close the window and Sotto keeps running in the menu bar, out of the Dock and ⌘Tab. Open Settings from its menu bar icon.
- **Paste for me** saves you the ⌘V. It's off by default because macOS only allows it together with a very broad permission, called System & App Protection Override or Accessibility depending on your version. An app with it can control your Mac and read your data, so only turn it on if you trust the copy of Sotto you have. Sotto shows you the steps. If a paste doesn't work, your words stay on the clipboard.
- Sotto only hears its own shortcut, never your other keys. It uses the internet only to download the speech model and, if you turn it on, to tidy your words.
- **Copy Last Dictation** in the menu bar brings back your latest words.
- Settings and models live in `~/Library/Application Support/Sotto`. If a folder called `Sotto Data` sits next to the app, everything stays in there instead. That only works on your Mac's own drive, outside Applications, and only if the folder is yours, nobody else can change it and it has no links in it.

## Build

Needs Xcode, CMake and [Rust](https://rustup.rs). `env.sh` keeps Rust and everything it downloads inside this folder, so run it before installing Rust if you want that.

```bash
git clone https://github.com/yusheanfong/sotto.git
cd sotto
source env.sh
cargo test
scripts/package.sh     # makes dist/Sotto.app and the DMG
scripts/licenses.sh    # after changing dependencies
```

To ship without the macOS warning, join the Apple Developer Program, build with `SIGN_ID="Developer ID Application: ..."`, and notarize the DMG.

## Thanks

- [Handy](https://github.com/cjpais/Handy), which inspired Sotto.
- [transcribe.cpp](https://github.com/handy-computer/transcribe.cpp), which runs the speech models.
- The speech models, which Sotto downloads and doesn't include: [Parakeet](https://huggingface.co/handy-computer/parakeet-unified-en-0.6b-gguf) by NVIDIA ([NVIDIA Open Model License](https://www.nvidia.com/en-us/agreements/enterprise-software/nvidia-open-model-license/)) and [Qwen3-ASR](https://huggingface.co/handy-computer/Qwen3-ASR-0.6B-gguf) by the Qwen team (Apache 2.0).

## License

[MIT](LICENSE). The libraries Sotto uses have their own licenses, listed in [LICENSES.md](LICENSES.md).
