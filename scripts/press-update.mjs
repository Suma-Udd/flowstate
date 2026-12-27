/*
 * Presses the real "Update" button of an installed Flowstate and checks that
 * the new installer takes over. Windows only, for CI: it changes the installed
 * copy, so never run it on a PC where Flowstate is really used.
 *
 *   node scripts/press-update.mjs --dir <install folder> --installer <new Flowstate-Setup.exe>
 *        --version <new version> --pfx <certificate for localhost, password "test">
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
  },
});

const MANIFEST_PORT = 8099;
const DOWNLOAD_PORT = 8443;
const DEBUG_PORT = 9222;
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
const app = spawn(exe, [`--remote-debugging-port=${DEBUG_PORT}`], {
  detached: true,
  stdio: 'ignore',
  env: {
    ...process.env,
    NODE_TLS_REJECT_UNAUTHORIZED: '0',
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${DEBUG_PORT}`,
  },
});
app.unref();

const page = await cdp(DEBUG_PORT);
const found = await page.evaluate('window.flow.update.check()');
console.log('Found:', JSON.stringify(found));
if (found.phase !== 'available' || found.version !== options.version) throw new Error('The update was not offered.');
await page.evaluate('window.flow.update.install()');

const states = new Set();
const deadline = Date.now() + 180_000;
while (Date.now() < deadline) {
  await wait(1000);
  try {
    states.add((await page.evaluate('window.flow.update.state()')).phase);
  } catch {
    states.add('app closed');
  }
  if (fs.existsSync(exe) && fs.statSync(exe).mtimeMs !== before) break;
}
console.log('Went through:', [...states].join(', '));
if (!fs.existsSync(exe) || fs.statSync(exe).mtimeMs === before) throw new Error('The new version was not installed.');
await wait(20_000);
console.log('Installed files:', fs.readdirSync(options.dir).join(', '));
process.exit(0);
