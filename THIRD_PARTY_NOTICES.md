# Third-party notices

Flowstate is MIT licensed (see [LICENSE](LICENSE)). It is built on the software and the model below, each under its own license.

## Speech model, downloaded on first run

**Cohere Transcribe 2.0 Nano**, converted to ONNX (int8) for sherpa-onnx.
Copyright Cohere. Licensed under the Apache License 2.0: https://www.apache.org/licenses/LICENSE-2.0
Original model: https://huggingface.co/CohereLabs/cohere-transcribe-2.0-nano
Converted files: https://huggingface.co/Sporer/sherpa-onnx-cohere-transcribe-2.0-nano-int8
The model is not part of this repository and is not bundled in the installer. Flowstate downloads one fixed revision of the converted files once, after checking the SHA-256 of each file, and changes nothing in them. Flowstate is not affiliated with or endorsed by Cohere.

## Libraries inside the app

| Component | License | Link |
|---|---|---|
| Tauri, with its single-instance plugin, wry and tao | MIT or Apache-2.0 | https://github.com/tauri-apps |
| sherpa-onnx | Apache-2.0 | https://github.com/k2-fsa/sherpa-onnx |
| ONNX Runtime (inside sherpa-onnx) | MIT | https://github.com/microsoft/onnxruntime |
| cpal | Apache-2.0 | https://github.com/RustAudio/cpal |
| rusqlite | MIT | https://github.com/rusqlite/rusqlite |
| SQLite (inside rusqlite) | Public domain | https://sqlite.org |
| ureq | MIT or Apache-2.0 | https://github.com/algesten/ureq |
| ed25519-dalek | BSD-3-Clause | https://github.com/dalek-cryptography/curve25519-dalek |
| sha2, base64, serde, serde_json, uuid, unicode-normalization, windows-sys | MIT or Apache-2.0 | https://crates.io |
| winreg | MIT | https://github.com/gentoo90/winreg-rs |

These build on more Rust packages. The full list with exact versions is in `src-tauri/Cargo.lock`. The window is shown by Microsoft Edge WebView2, which belongs to Windows and is not shipped with Flowstate.

## Fonts

**Geist**, copyright The Geist Project Authors, and **Doto**, copyright The Doto Project Authors. Both are licensed under the SIL Open Font License 1.1. The font files and their full license texts are in `src/renderer/fonts`. The recording pill uses smaller versions of both, renamed Flowstate Text and Flowstate Dots, in `src-tauri/fonts`.

## Build tools (not shipped)

electron-builder (MIT) makes the installer. It is a development dependency and not part of the installed app. Flowstate itself no longer uses Electron.

## Trademarks

Wispr Flow is a trademark of its owner. Flowstate is an independent project and is not affiliated with it. Windows is a trademark of Microsoft.
