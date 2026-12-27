# Third-party notices

Flowstate is MIT licensed (see [LICENSE](LICENSE)). It is built on the software and the model below, each under its own license.

## Speech model, downloaded on first run

**Cohere Transcribe 2.0 Nano**, converted to ONNX (int8) for sherpa-onnx.
Copyright Cohere. Licensed under the Apache License 2.0: https://www.apache.org/licenses/LICENSE-2.0
Original model: https://huggingface.co/CohereLabs/cohere-transcribe-2.0-nano
Converted files: https://huggingface.co/Sporer/sherpa-onnx-cohere-transcribe-2.0-nano-int8
The model is not part of this repository and is not bundled in the installer. Flowstate downloads one fixed revision of the converted files once, after checking the SHA-256 of each file, and changes nothing in them. Flowstate is not affiliated with or endorsed by Cohere.

## Runtime libraries

| Component | License | Link |
|---|---|---|
| sherpa-onnx (`sherpa-onnx-node`, `sherpa-onnx-win-x64`) | Apache-2.0 | https://github.com/k2-fsa/sherpa-onnx |
| ONNX Runtime (shipped inside sherpa-onnx-win-x64) | MIT | https://github.com/microsoft/onnxruntime |
| Electron | MIT | https://github.com/electron/electron |
| Chromium and its dependencies (shipped inside Electron) | various, see `LICENSES.chromium.html` in the install folder | https://www.chromium.org |
| uiohook-napi | MIT | https://github.com/SnosMe/uiohook-napi |
| libuiohook (compiled into uiohook-napi) | LGPL-3.0-or-later | https://github.com/kwhat/libuiohook |
| koffi | MIT | https://github.com/Koromix/koffi |
| better-sqlite3 | MIT | https://github.com/WiseLibs/better-sqlite3 |
| SQLite (inside better-sqlite3) | Public domain | https://sqlite.org |

### About libuiohook

libuiohook is licensed under the GNU Lesser General Public License, version 3 or later. It is compiled into the native module `uiohook-napi.node`, which Flowstate ships as a separate file, `resources\app.asar.unpacked\node_modules\uiohook-napi\...`, next to the app and not inside its archive. You can replace that file with a build of your own, made from the libuiohook and uiohook-napi sources linked above. A copy of the LGPL is at https://www.gnu.org/licenses/lgpl-3.0.html.

## Fonts

**Geist**, copyright The Geist Project Authors, and **Doto**, copyright The Doto Project Authors. Both are licensed under the SIL Open Font License 1.1. The font files and their full license texts are in `src/renderer/fonts`.

## Build tools (not shipped)

electron-builder (MIT) and @electron/rebuild (MIT) are used to build the installer. They are development dependencies and are not part of the installed app.

## Trademarks

Wispr Flow is a trademark of its owner. Flowstate is an independent project and is not affiliated with it. Windows is a trademark of Microsoft. NVIDIA is a trademark of NVIDIA Corporation.
