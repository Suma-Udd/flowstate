'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.join(__dirname, '..');
const read = (file) => fs.readFileSync(path.join(root, file), 'utf8');

test('the installer and the app carry the same version', () => {
  const { version } = JSON.parse(read('package.json'));
  assert.equal(JSON.parse(read('package-lock.json')).version, version);
  for (const file of ['src-tauri/Cargo.toml', 'src-tauri/Cargo.lock']) {
    assert.equal(/name = "flowstate"\r?\nversion = "([^"]+)"/.exec(read(file))[1], version, file);
  }
});
