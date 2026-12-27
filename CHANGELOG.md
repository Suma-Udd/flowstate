# Changelog

All notable changes to Flowstate. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [semantic versioning](https://semver.org/).

## [0.3.0]

### Changed
- Flowstate is rebuilt in Rust. It looks and works the same, and your settings, history, dictionary, snippets, Scratchpad and speech model stay where they are.
- Much smaller and lighter: the download is about 7 MB instead of 108 MB, and with the window closed the app itself needs only a few MB of memory. The speech model still needs about 500 MB while it is loaded.
- The recording pill is drawn by the app itself instead of by a browser window, with the same look.
- If you had picked a microphone in Settings, General, pick it again after the update. Until then Flowstate uses the Windows default.
- The microphone turns off as soon as you let go of the keys, instead of 30 seconds later. It also no longer opens for a moment when you press only a part of the shortcut, such as Ctrl in Ctrl+C. Bluetooth headsets go back to their normal sound sooner. Start talking when "Get ready" is gone from the pill: a Bluetooth microphone can need a moment to turn on.

### Fixed
- The line on Home, in the recording pill and in the microphone tests now clearly moves when you talk or whisper. With a quiet microphone, such as a Bluetooth headset, it hardly moved.
- The line also moves when you press Try it on Home. In 0.2.0 it stayed flat there.
- The setup now also says "Got it, that works" with a quiet microphone.

### Removed
- Electron, and with it Chromium and Node.js. The window now uses the WebView2 that is part of Windows.

## [0.2.0]

### Added
- Flowstate knows common programming words. "pie torch", "type script" and "git hub" come out as PyTorch, TypeScript and GitHub, with no key and no download. In a terminal, commands keep their lower case.
- With a cleanup key, cleanup may also repair a misheard technical term when it sounds like what was said.

### Changed
- A new look for every screen, the recording pill, the setup and the update card: black, white and grey with one red dot, larger type, and motion between screens. It follows the reduced motion setting in Windows.
- Home shows the words you dictated today in a dot display that turns into your voice while you talk.
- Four screens in a bar at the top: Home, History, Dictionary and Settings. Snippets, Scratchpad and Insights are under Settings, More.
- Settings has four tabs: General, Cleanup, App and More.
- Deleting a dictation can be undone.
- Nothing opens the microphone just because a screen is open. The level meter now runs only when you press Test in Settings, General, and stops after 15 seconds, when you leave the screen or when the window is minimised. Bluetooth headsets keep their normal sound quality while the screen is open.
- New speech model: Cohere Transcribe 2 Nano replaces NVIDIA Parakeet. It makes fewer mistakes and understands whispering far better. It still runs on your PC and your audio still never leaves it. After the update Flowstate downloads the new model once, about 520 MB, and then removes the old one.
- Quiet speech is made louder before it is recognised, and nothing is cut out as silence any more.
- Flowstate now recognises only the languages it lists in Settings: English, German and Greek. The old model also wrote down other languages, without cleanup.
- Dictionary terms no longer steer the speech model, because the new one cannot take them. A name heard as separate words ("flow state") is now joined to your spelling, and "sounds like" hints work as before.

### Fixed
- When Windows refuses the microphone, Flowstate tries again with a freshly opened one while the keys are held, instead of losing the dictation at the first refusal.
- The message now says whether Windows or Flowstate refused the microphone, and the log file records the exact reason.
- Less of the first word is cut off when you have not dictated for a while. The recorder now stays ready in the background with the microphone off, so a press only waits for the microphone itself.

## [0.1.0]

First public release.

### Dictation
- Hold-to-talk dictation: hold Ctrl + Win, speak, let go, and the text is pasted at the cursor in any app. The shortcut can be changed.
- Speech recognition runs locally on the CPU with NVIDIA Parakeet TDT 0.6B v3 and Silero voice activity detection. Audio never leaves the PC.
- The speech worker unloads after a period without dictation, so Flowstate stays light when idle.
- Dictionary with sounds-like hints that also steer recognition, and snippets that expand trigger phrases.
- History with full-text search and re-paste, a Scratchpad you can dictate into, and Insights.

### Cleanup
- Optional cleanup through any OpenAI-compatible service: DeepSeek, OpenAI, Groq, OpenRouter, or a custom base URL and model (for example a local Ollama).
- A guard rejects any cleanup result that is not an edit of what was said, and the original words are pasted instead.
- With no key, Flowstate pastes the raw transcript and explains it once.
- Keys are stored only in `%APPDATA%\flowstate\config.json`.

### Getting started
- First-run setup: welcome, speech model download with progress, microphone check with a live level meter, the shortcut, an optional cleanup key, and a place to try it. It can be skipped and re-run from Settings, About.
- One installer, `Flowstate-Setup.exe`, per-user, no administrator rights needed.

### Updates
- Flowstate checks GitHub for a new version after it starts and every six hours, shows what changed, and installs it on request after verifying a SHA-256 checksum and an Ed25519 signature.
- Settings, About has a Check for updates button.
