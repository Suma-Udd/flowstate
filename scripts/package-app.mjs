// Builds Flowstate.exe and lays out the folder the installer is made from.
//
//   npm run dist
//
// Cargo has to start inside src-tauri, because the settings that build the
// Visual C++ runtime into the program are in src-tauri/.cargo.

import { spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, rmSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const crate = join(root, 'src-tauri');
const app = join(root, 'dist', 'app');

const { status } = spawnSync(
  'cargo',
  ['build', '--release', '--locked', '--features', 'custom-protocol'],
  { cwd: crate, stdio: 'inherit' },
);
if (status !== 0) process.exit(status ?? 1);

rmSync(app, { recursive: true, force: true });
mkdirSync(app, { recursive: true });
cpSync(join(crate, 'target', 'release', 'flowstate.exe'), join(app, 'Flowstate.exe'));
for (const file of ['LICENSE', 'THIRD_PARTY_NOTICES.md']) cpSync(join(root, file), join(app, file));
console.log(`Ready to pack: ${app}`);
