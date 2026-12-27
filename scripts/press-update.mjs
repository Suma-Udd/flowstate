/*
 * Presses the real "Update" button of an installed Flowstate and checks that
 * the new installer takes over. Windows only, for CI: it changes the installed
 * copy, so never run it on a PC where Flowstate is really used.
 *
 *   node scripts/press-update.mjs --dir <install folder> --installer <new Flowstate-Setup.exe>
 *        --version <new version> --pfx <certificate for localhost, password "test"> [--seed]
 *
 * --seed first fills the old version with data, to see that it is still there
 * afterwards.
 *
 * The installed app only trusts updates signed with the release key, which is
 * a secret. So this makes a throwaway key and writes it, and a local address,
 * over the public key and the GitHub address inside the installed copy. Both
 * replacements have the same length, so nothing else in the file moves.
 */
import { spawn } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import https from 'node:https';
import path from 'node:path';
import { createRequire } from 'node:module';
import { parseArgs } from 'node:util';
import { cdp } from './cdp.mjs';

const require = createRequire(import.meta.url);
const { signManifest } = require('../src/shared/update-verify.js');
const { UPDATE_MANIFEST_URL, UPDATE_PUBLIC_KEY_PEM } = require('../src/shared/update-key.js');

const { values: options } = parseArgs({
  options: {
    dir: { type: 'string' },
    installer: { type: 'string' },
    version: { type: 'string' },
    pfx: { type: 'string' },
    seed: { type: 'boolean', default: false },
  },
});

const MANIFEST_PORT = 8099;
const DOWNLOAD_PORT = 8443;
// The Electron version hands its open port down to the installer it starts, so
// the Rust version needs another one.
const ELECTRON_PORT = 9222;
const DEBUG_PORT = 9223;
const exe = path.join(options.dir, 'Flowstate.exe');
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function keyBody(pem) {
  return pem.replace(/-----[^-]+-----|\s/g, '');
}

function replaceInFile(file, from, to) {
  const data = fs.readFileSync(file);
  if (Buffer.byteLength(from) !== Buffer.byteLength(to)) throw new Error('The replacement must have the same length.');
  let at = data.indexOf(from);
  if (at === -1) throw new Error(`${path.basename(file)} does not contain ${from}`);
  for (; at !== -1; at = data.indexOf(from, at + 1)) data.write(to, at);
  fs.writeFileSync(file, data);
}

const { publicKey, privateKey } = crypto.generateKeyPairSync('ed25519');
const testKey = keyBody(publicKey.export({ type: 'spki', format: 'pem' }));
const local = `http://127.0.0.1:${MANIFEST_PORT}/`;
const localManifest = `${local.padEnd(UPDATE_MANIFEST_URL.length - 11, 'x')}latest.json`;
const asar = path.join(options.dir, 'resources', 'app.asar');
const patched = fs.existsSync(asar) ? asar : exe;
replaceInFile(patched, keyBody(UPDATE_PUBLIC_KEY_PEM), testKey);
replaceInFile(patched, UPDATE_MANIFEST_URL, localManifest);

const installer = fs.readFileSync(options.installer);
const manifest = signManifest({
  version: options.version,
  notes: 'Update test.',
  url: `https://localhost:${DOWNLOAD_PORT}/Flowstate-Setup.exe`,
  sha256: crypto.createHash('sha256').update(installer).digest('hex'),
}, privateKey.export({ type: 'pkcs8', format: 'pem' }));

http.createServer((_request, response) => response.end(JSON.stringify(manifest))).listen(MANIFEST_PORT);
https.createServer({ pfx: fs.readFileSync(options.pfx), passphrase: 'test' }, (_request, response) => {
  response.writeHead(200, { 'content-length': installer.length });
  response.end(installer);
}).listen(DOWNLOAD_PORT);

const before = fs.statSync(exe).mtimeMs;
const app = spawn(exe, [`--remote-debugging-port=${ELECTRON_PORT}`], {
  detached: true,
  stdio: 'ignore',
  env: {
    ...process.env,
    NODE_TLS_REJECT_UNAUTHORIZED: '0',
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${DEBUG_PORT}`,
  },
});
app.unref();

/** The window, once its page can answer. */
async function openPage(port) {
  const page = await cdp(port);
  for (let tries = 0; tries < 60; tries += 1) {
    if (await page.evaluate("typeof window.flow === 'object' && document.readyState === 'complete'")) return page;
    await wait(500);
  }
  throw new Error('The page did not finish loading.');
}

const page = await openPage(patched === asar ? ELECTRON_PORT : DEBUG_PORT);
if (options.seed) {
  // What a person who used the old version would have.
  await page.evaluate(`(async () => {
    await window.flow.dict.add({ term: 'Zorblatt', soundsLike: 'zor blat' });
    await window.flow.snippets.add({ trigger: 'my sign off', expansion: 'Best wishes from the test' });
    await window.flow.scratch.set('A note from the old version');
    await window.flow.config.set({ onboarding: { completed: true }, ui: { theme: 'dark' }, llm: { enabled: false } });
    await window.flow.model.download();
  })()`);
  const model = await page.evaluate('window.flow.model.status()');
  if (model.phase !== 'ready') throw new Error(`The old version has no speech model: ${JSON.stringify(model)}`);
  console.log('The old version is filled with settings, words, a note and the speech model.');
}
const found = await page.evaluate('window.flow.update.check()');
console.log('Found:', JSON.stringify(found));
if (found.phase !== 'available' || found.version !== options.version) throw new Error('The update was not offered.');
await page.evaluate('window.flow.update.install()');

const states = new Set();
const deadline = Date.now() + 180_000;
while (Date.now() < deadline) {
  await wait(500);
  try {
    states.add((await page.evaluate('window.flow.update.state()')).phase);
  } catch {
    states.add('app closed');
  }
  if (fs.existsSync(exe) && fs.statSync(exe).mtimeMs !== before) break;
}
console.log('Went through:', [...states].join(', '));
if (!fs.existsSync(exe) || fs.statSync(exe).mtimeMs === before) throw new Error('The new version was not installed.');

// The new version has to start by itself, and still know everything.
const next = await openPage(DEBUG_PORT);
await wait(3000);
const kept = await next.evaluate(`(async () => ({
  versions: await window.flow.app.version(),
  model: (await window.flow.model.status()).phase,
  theme: (await window.flow.theme.get()).mode,
  words: (await window.flow.dict.list()).terms.map((term) => term.term),
  snippets: (await window.flow.snippets.list()).snippets.map((snippet) => snippet.trigger),
  note: (await window.flow.scratch.get()).text,
  history: (await window.flow.history.search('carried', {})).map((entry) => entry.text),
}))()`);
console.log('The new version:', JSON.stringify(kept));
console.log('Installed files:', fs.readdirSync(options.dir).join(', '));
if (!kept.versions.tauriVersion) throw new Error('That is not the new version.');
const right = kept.model === 'ready' && kept.theme === 'dark' && kept.words.includes('Zorblatt')
  && kept.snippets.includes('my sign off') && kept.note === 'A note from the old version' && kept.history.length === 1;
if (!right) throw new Error('Something got lost in the update.');
process.exit(0);
