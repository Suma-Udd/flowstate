'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const lib = require('../src/renderer/lib');
const view = require('../src/renderer/views/dictation');
const fixture = require('../src/renderer/fixtures/dictation.json');

function element() {
  const listeners = {};
  return {
    innerHTML: '',
    textContent: '',
    value: '',
    options: [],
    style: { setProperty() {} },
    addEventListener(type, listener) { listeners[type] = listener; },
    fire(type) { listeners[type]({ target: this }); },
  };
}

async function mount(t) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const doc = Object.assign(element(), { hidden: false, removeEventListener() {} });

  const elements = new Map();
  const root = {
    ownerDocument: doc,
    querySelector(selector) {
      if (!elements.has(selector)) elements.set(selector, element());
      return elements.get(selector);
    },
    querySelectorAll: () => fixture.inputLevel.bars.map(element),
  };

  // `open` mirrors the real service: the microphone is held between start and stop.
  const mic = { starts: [], open: false };
  const config = {
    hotkey: { chord: ['Ctrl', 'Meta'] },
    asr: { languages: ['en'], unloadAfterMinutes: 15 },
    audio: { deviceId: 'mic-a' },
  };
  const bridge = {
    config: {
      get: async () => config,
      set: async () => config,
      onChange(listener) { mic.configChanged = listener; return () => {}; },
    },
    micPreview: {
      start: async (deviceId) => { mic.starts.push(deviceId); mic.open = true; },
      stop: async () => { mic.open = false; },
      onLevel(listener) { mic.level = listener; return () => {}; },
      onError(listener) { mic.error = listener; return () => {}; },
    },
  };

  const teardown = view.mount(root, { lib, bridge }, fixture);
  await new Promise((resolve) => setImmediate(resolve));
  return {
    config, doc, mic, teardown,
    button: root.querySelector('[data-mic-check]'),
    label: root.querySelector('[data-mic-check-label]'),
    peak: root.querySelector('[data-level-peak]'),
    select: root.querySelector('[data-mic-select]'),
    error: root.querySelector('[data-mic-error]'),
  };
}

test('opening the screen or changing the device never opens the microphone', async (t) => {
  const h = await mount(t);
  assert.equal(h.peak.textContent, 'Mic off');
  h.select.value = 'mic-b';
  h.select.fire('change');
  h.mic.configChanged({ ...h.config, audio: { deviceId: 'mic-c' } });
  assert.deepEqual(h.mic.starts, []);
});

test('a check opens the chosen microphone and the button stops it', async (t) => {
  const h = await mount(t);
  h.button.fire('click');
  assert.deepEqual(h.mic.starts, ['mic-a']);
  assert.equal(h.label.textContent, 'Stop');
  h.mic.level(0.5);
  assert.equal(h.peak.textContent, 'Peak 50%');

  h.select.value = 'mic-b';
  h.select.fire('change');
  assert.deepEqual(h.mic.starts, ['mic-a', 'mic-b'], 'a running check follows the device');

  h.button.fire('click');
  assert.equal(h.mic.open, false);
  assert.equal(h.label.textContent, 'Check microphone');
  assert.equal(h.peak.textContent, 'Mic off');
});

test('a check lets go of the microphone by itself after 15 seconds', async (t) => {
  const h = await mount(t);
  h.button.fire('click');
  t.mock.timers.tick(14_999);
  assert.equal(h.mic.open, true);
  t.mock.timers.tick(1);
  assert.equal(h.mic.open, false);
});

test('hiding the window, leaving the screen or an error ends a check', async (t) => {
  const h = await mount(t);
  h.button.fire('click');
  h.doc.hidden = true;
  h.doc.fire('visibilitychange');
  assert.equal(h.mic.open, false);

  h.button.fire('click');
  h.mic.error('The microphone disconnected.');
  assert.equal(h.mic.open, false);
  assert.equal(h.label.textContent, 'Check microphone');
  assert.match(h.error.innerHTML, /disconnected/);

  h.button.fire('click');
  h.teardown();
  assert.equal(h.mic.open, false);
});
