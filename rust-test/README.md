# Small Rust test

A test, not a new version. It answers one question: would Flowstate be clearly lighter if it were written in Rust?

It has the parts that could go wrong (holding a shortcut anywhere in Windows, the microphone, speech recognition, pasting) and one page that measures itself against the installed Flowstate. History, settings, dictionary and cleanup are not in it.

- It installs next to Flowstate as "Flowstate Rust Test" and uses **Win + Alt**, so both can run at once.
- It changes nothing of Flowstate. It only reads the speech model from Flowstate's folder when it is there, so it is not downloaded twice.
- What you say stays in memory and is gone when it closes.

`npx @tauri-apps/cli@2 build` makes the installer (Windows only). The `rust-test` workflow does the same and runs the checks in `ci/`.
