'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { EventEmitter } = require('node:events');
const { DENIED_RETRY_DELAYS_MS, createRecorderManager } = require('../src/main/recorder');

const DENIED = 'Windows blocked the microphone. Try again.';
const CAUSE = { name: 'NotAllowedError', message: 'Permission denied by system' };
const microtasks = () => new Promise((resolve) => { setImmediate(resolve); });

class FakeWindow extends EventEmitter {
  constructor(id) {
    super();
    this.destroyed = false;
    this.webContents = new EventEmitter();
    this.webContents.id = id;
    this.webContents.sent = [];
    this.webContents.send = (_channel, command) => this.webContents.sent.push(command);
  }
  destroy() {
    if (this.destroyed) return;
    this.destroyed = true;
    this.emit('closed');
  }
  isDestroyed() { return this.destroyed; }
  loadFile() { return Promise.resolve(); }
}

function harness() {
  const ipcMain = new EventEmitter();
  const windows = [];
  const errors = [];
  const log = [];
  const timers = [];
  const session = {
    setPermissionCheckHandler() {},
    setPermissionRequestHandler(handler) { session.request = handler; },
  };
  const manager = createRecorderManager({
    BrowserWindow: class {
      constructor() {
        const window = new FakeWindow(windows.length + 1);
        windows.push(window);
        return window;
      }
    },
    ipcMain,
    session,
    onError: (message) => errors.push(message),
    onDiagnostic: (line) => log.push(line),
    timers: {
      setTimeout: (fn, ms) => {
        const timer = { fn, ms, live: true };
        timers.push(timer);
        return timer;
      },
      clearTimeout: (timer) => { if (timer) timer.live = false; },
    },
  });
  const event = () => ({ sender: windows.at(-1).webContents });
  return {
    errors,
    log,
    manager,
    session,
    windows,
    deny: (cause = CAUSE) => ipcMain.emit('recorder:error', event(), DENIED, cause),
    liveTimers: () => timers.filter((timer) => timer.live),
    fire: () => {
      const timer = timers.find((candidate) => candidate.live);
      timer.live = false;
      timer.fn();
    },
    open: async () => {
      windows.at(-1).webContents.emit('did-finish-load');
      ipcMain.emit('recorder:opened', event(), { contextSampleRate: 48_000 });
      await microtasks();
      assert.deepEqual(windows.at(-1).webContents.sent.at(-1), { type: 'begin' });
      ipcMain.emit('recorder:started', event());
    },
  };
}

test('a refused microphone is opened again and the same dictation carries on', async () => {
  const h = harness();
  const started = h.manager.start({ deviceId: 'mic-2' });
  h.deny();
  assert.equal(h.windows[0].isDestroyed(), true);
  assert.equal(h.windows.length, 1, 'waits before trying again');
  assert.equal(h.manager.isCapturing(), true);

  h.fire();
  assert.equal(h.windows.length, 2);
  await h.open();
  await started;
  assert.deepEqual(h.windows[1].webContents.sent[0], { type: 'open', deviceId: 'mic-2' });
  assert.deepEqual(h.errors, []);
  assert.equal(h.log.at(-1), 'Microphone opened after 1 retries.');
  h.manager.dispose();
});

test('retrying stops after the last wait and reports the refusal once', async () => {
  const h = harness();
  const started = h.manager.start();
  for (const delay of DENIED_RETRY_DELAYS_MS) {
    h.deny();
    assert.deepEqual(h.liveTimers().map((timer) => timer.ms), [delay]);
    h.fire();
  }
  h.deny();
  await assert.rejects(started, { message: DENIED });
  assert.deepEqual(h.errors, [DENIED]);
  assert.equal(h.windows.length, DENIED_RETRY_DELAYS_MS.length + 1);
  assert.equal(h.liveTimers().length, 0);
  assert.equal(h.manager.isCapturing(), false);
  h.manager.dispose();
});

test('letting go of the keys ends the retrying, in the wait and in a reopen', async () => {
  for (const reopened of [false, true]) {
    const h = harness();
    const started = h.manager.start();
    h.deny();
    if (reopened) h.fire();
    h.manager.giveUpRetrying();
    await assert.rejects(started, { message: DENIED });
    assert.equal(h.liveTimers().length, 0);
    assert.equal(h.windows.every((window) => window.isDestroyed()), true);
    h.manager.dispose();
  }
});

test('letting go during an ordinary first open does not fail the dictation', async () => {
  const h = harness();
  const started = h.manager.start();
  h.manager.giveUpRetrying();
  await h.open();
  await started;
  assert.deepEqual(h.errors, []);
  h.manager.dispose();
});

test('cancelling while a retry waits opens nothing later', async () => {
  const h = harness();
  const started = h.manager.start();
  h.deny();
  h.manager.cancel();
  await assert.rejects(started, { name: 'RecorderCancelledError' });
  assert.equal(h.liveTimers().length, 0);
  assert.equal(h.windows.length, 1);
  h.manager.dispose();
});

test('other microphone errors still fail at once', async () => {
  const h = harness();
  const started = h.manager.start();
  h.deny({ name: 'NotFoundError', message: 'Requested device not found' });
  await assert.rejects(started);
  assert.equal(h.windows.length, 1);
  assert.equal(h.liveTimers().length, 0);
  h.manager.dispose();
});

test('the log says who refused, without a device id', async () => {
  const h = harness();
  const started = h.manager.start({ deviceId: 'secret-device-id' });
  h.session.request(h.windows[0].webContents, 'media', () => {}, { mediaTypes: ['audio'] });
  h.deny();
  assert.match(h.log[0], /name=NotAllowedError detail="Permission denied by system"/);
  assert.match(h.log[0], /stage=opening .*appPermission=granted device=chosen .*attempt=1$/);
  assert.doesNotMatch(h.log[0], /secret-device-id/);
  h.manager.dispose();
  await assert.rejects(started);
});

test('the message separates a Windows refusal from the app\'s own', async () => {
  const { mediaErrorMessage } = await import('../src/renderer/recorder/audio-utils.mjs');
  const message = (text) => mediaErrorMessage({ name: 'NotAllowedError', message: text });
  assert.match(message('Permission denied by system'), /^Windows blocked/);
  assert.match(
    message('System Permissions prevented access to audio capture device'),
    /^Windows blocked/
  );
  assert.match(message('Permission denied'), /^Flowstate was refused/);
});
