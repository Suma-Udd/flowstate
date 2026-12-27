/*
 * Captures the README screenshots from the real screens with placeholder data,
 * in an installed Chrome or Edge without a window. Nothing is read from or
 * written to your own settings or history.
 *
 *   npm run screenshots
 *   npm run screenshots -- --out some/folder --browser path/to/chrome
 *
 * Output: docs/screenshots/<screen>-<theme>.png
 */

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import { cdp } from '../scripts/cdp.mjs';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const renderer = path.join(root, 'src', 'renderer');
const { values: options } = parseArgs({
  options: {
    out: { type: 'string', default: path.join(root, 'docs', 'screenshots') },
    browser: { type: 'string' },
  },
});

const SCREENS = [
  ['dictation', '/dictation'],
  ['history', '/history'],
  ['dictionary', '/dictionary'],
  ['settings', '/settings/general'],
  ['welcome', '/welcome'],
];
const PORT = 9333;
const BROWSERS = [
  'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',
  'C:/Program Files/Google/Chrome/Application/chrome.exe',
  '/usr/bin/google-chrome',
  '/usr/bin/chromium',
];

const fixture = (name) => JSON.parse(fs.readFileSync(path.join(renderer, 'fixtures', `${name}.json`), 'utf8'));
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function answers(theme) {
  const history = fixture('history');
  const entries = history.days.flatMap((day, back) => day.entries.map((entry) => {
    const at = new Date(entry.at);
    const today = new Date();
    at.setFullYear(today.getFullYear(), today.getMonth(), today.getDate() - back);
    return { ...entry, text: entry.cleaned, at: at.toISOString() };
  }));
  return {
    'config-get': {
      hotkey: { chord: ['Ctrl', 'Meta'] },
      audio: { deviceId: null },
      asr: { languages: ['en', 'de', 'el'], unloadAfterMinutes: 15 },
      llm: { provider: 'deepseek', baseUrl: '', model: '', enabled: true, removeFillers: true, apiKeyConfigured: true },
      ui: { theme },
      system: { autostart: true, startMinimised: true },
      history: { retentionDays: 0 },
      onboarding: { completed: true },
    },
    'history-recent': entries.slice(0, 5),
    'history-search': entries,
    'history-facets': { total: entries.length, languages: ['en', 'de', 'el'], apps: history.filters.apps },
    'dict-list': fixture('dictionary'),
    'llm-providers': [{ id: 'deepseek', label: 'DeepSeek', baseUrl: '', model: '', requiresApiKey: true, keyDoc: 'key-deepseek' }],
    'model-status': { phase: 'ready', percent: 100, totalBytes: 487170055, modelsDirectory: '%LOCALAPPDATA%\\flowstate\\models' },
    'insights-summary': {
      dictations: { period: 9, allTime: 1204 },
      words: { period: fixture('dictation').wordsToday, allTime: 38912 },
    },
    'mics-list': [{ deviceId: 'default', label: 'Studio microphone', isDefault: true }],
    'hotkey-get': { chord: ['Ctrl', 'Meta'] },
    'theme-get': { mode: theme, resolved: theme },
    'update-state': { phase: 'idle', currentVersion: '0.0.0' },
    'window-state': { maximised: false },
  };
}

/* The app's own bridge, with these answers where the app would be. */
function pageScript(theme) {
  const bridge = fs.readFileSync(path.join(root, 'src-tauri', 'src', 'bridge.js'), 'utf8')
    .replace('THEME_NOW;', `${JSON.stringify({ mode: theme, resolved: theme })};`);
  const fixtures = Object.fromEntries(fs.readdirSync(path.join(renderer, 'fixtures'))
    .map((file) => [path.basename(file, '.json'), fixture(path.basename(file, '.json'))]));
  return `
    window.__TAURI_INTERNALS__ = {
      invoke(_command, { channel, args }) {
        const answers = ${JSON.stringify(answers(theme))};
        const fixtures = ${JSON.stringify(fixtures)};
        if (channel === 'fixture') return Promise.resolve(fixtures[args[0]]);
        return channel in answers ? Promise.resolve(answers[channel]) : Promise.resolve({});
      },
    };
    ${bridge}`;
}

const browserPath = options.browser ?? BROWSERS.find((file) => fs.existsSync(file));
if (!browserPath) throw new Error('No Chrome or Edge found. Name one with --browser.');
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'flowstate-shots-'));
const browser = spawn(browserPath, [
  '--headless=new', '--no-sandbox', '--hide-scrollbars', '--allow-file-access-from-files',
  `--remote-debugging-port=${PORT}`, `--user-data-dir=${profile}`, pathToFileURL(path.join(renderer, 'index.html')).href,
], { stdio: 'ignore' });

const problems = [];
let captured = 0;
try {
  fs.mkdirSync(options.out, { recursive: true });
  const page = await cdp(PORT, { timeoutMs: 20_000 });
  await page.send('Page.enable');
  await page.send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
  for (const theme of ['light', 'dark']) {
    const { identifier } = await page.send('Page.addScriptToEvaluateOnNewDocument', { source: pageScript(theme) });
    for (const [name, route] of SCREENS) {
      const target = pathToFileURL(path.join(renderer, 'index.html'));
      // The query makes every screen a fresh page instead of a jump inside it.
      target.search = `?${name}`;
      target.hash = route;
      await page.send('Page.navigate', { url: target.href });
      // Until the page has arrived and the words have counted up.
      await wait(3000);
      const { ready, shown } = await page.evaluate(
        '({ ready: document.documentElement.dataset.ready, shown: document.documentElement.dataset.route })');
      if (ready !== 'true' || shown !== route) problems.push(`${name} ${theme}: ${ready} on ${shown}`);
      const { data } = await page.send('Page.captureScreenshot', { format: 'png' });
      fs.writeFileSync(path.join(options.out, `${name}-${theme}.png`), Buffer.from(data, 'base64'));
      captured += 1;
    }
    await page.send('Page.removeScriptToEvaluateOnNewDocument', { identifier });
  }
  page.close();
} finally {
  browser.kill();
}
console.log(`${captured} pictures in ${options.out}`);
for (const problem of problems) console.error(problem);
process.exit(problems.length ? 1 : 0);
