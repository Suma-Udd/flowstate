# Contributing

Thanks for wanting to help. Flowstate is a small, focused app and the aim is to keep it that way: light when idle, private by default, and easy for anyone to install.

## Get it running

You need Windows, [Rust](https://rustup.rs) with the Visual Studio C++ build tools, Node.js 24 or newer and git.

```
git clone https://github.com/Suma-Udd/flowstate.git
cd flowstate
npm ci
npm test
npm run test:core
npm start
```

Give the dev app its own data so it never touches an installed Flowstate. In PowerShell:

```
$env:FLOWSTATE_DATA_DIR = "$env:TEMP\flowstate-dev"
npm start
```

The dev app and an installed Flowstate cannot both listen for the shortcut, so quit the installed one first.

## How the code is laid out

| Folder | What is in it |
|---|---|
| `src-tauri/src` | the app: shortcut, microphone, speech, pasting, recording pill, windows, tray, updater. Everything that talks to Windows |
| `src-tauri/core` | what needs no Windows, so it is tested anywhere: settings, history, dictionary, snippets, the cleanup prompt and guard, update signatures |
| `src/renderer` | the screens. Plain JavaScript and CSS, no framework and no build step. `views/` has one file per screen, `styles/tokens.css` holds every colour |
| `src/shared` | the update key and the signing code the release uses |
| `tests` | the tests of the screens, run with `npm test` |
| `scripts` | build, version and release helpers |
| `tools` | developer tools, such as the screenshot generator |

The path of one dictation is: `hotkey.rs` to `dictation.rs`, then `mic.rs` for audio, `speech.rs` and `asr.rs` for speech to text, `core/src/pipeline.rs`, `cleanup.rs` and `core/src/guard.rs` for the text, `core/src/history.rs` to keep it, and `paste.rs` to paste. A screen asks for things with `window.flow` from `bridge.js`, and `bridge.rs` answers.

## Rules that keep it healthy

- **Runtime dependencies are a closed list**: what is in `src-tauri/Cargo.toml` and `src-tauri/core/Cargo.toml`. Please do not add another without opening an issue first. The Rust standard library and `windows-sys` cover most needs. A development dependency needs a clear reason.
- **Colours live only in `tokens.css`.** No colour literals, no `box-shadow`, and animate only `transform` and `opacity`. `tests/tokens.test.js` and `tests/shell.test.js` check this.
- **The renderer has no network access.** Its Content Security Policy forbids it. Anything that needs the network happens in `src-tauri/src`.
- **No inline `style` attributes** in views (the CSP blocks them). Set values from data through the CSSOM.
- **Secrets stay in `config.json`.** Never log an API key, a transcript or a window title at a level a user would copy into an issue.
- **Cleanup must never invent content.** Changes to the prompt or the guard need a test in `src-tauri/core/src/guard.rs` or `prompt.rs`.
- **Idle must stay idle.** No timers or animation loops in a window that is not on screen, and a closed window is gone completely.

## Making a change

1. Fork, then make a branch.
2. Make the change and add a test that fails without it.
3. Run `npm test` and `npm run test:core`. Both must pass.
4. If you changed something you can see, run it with `npm start` and look at it in light and dark.
5. Open a pull request that says what changed and why, in plain words.

Small, single-purpose pull requests are easiest to review. For a big idea, open an issue first.

## Releases

A maintainer releases from the **windows-build** workflow on GitHub Actions. It sets the version, builds the installer, tests it on a clean runner, signs `latest.json` and publishes the release. Run it with no version for a test build. Every pull request gets that test build automatically, with the installer and screenshots of the main screens attached to the run.

## Working without a Windows PC

You do not need Windows to work on Flowstate. `npm ci`, `npm test` and `npm run test:core` run on Linux, and every pull request is built and smoke-tested on a clean Windows runner by GitHub Actions. See [AGENTS.md](AGENTS.md) for how to read those results and what they cannot prove (the microphone, the global hotkey and pasting into other apps need a real PC).

By contributing you agree that your work is released under the [MIT license](LICENSE).
