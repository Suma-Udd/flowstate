'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { EventEmitter } = require('node:events');
const path = require('node:path');
const { createAsrWorkerManager } = require('../src/main/asr-worker');
const { createWorkerRuntime, modelsDirectoryFromArgs } = require('../src/worker');

class FakePort extends EventEmitter {
  constructor() {
    super();
    this.messages = [];
  }

  postMessage(message) {
    this.messages.push(message);
  }

  send(message) {
    this.emit('message', { data: message });
  }
}

test('the utility worker accepts only an absolute model-cache argument', () => {
  assert.equal(
    modelsDirectoryFromArgs(['electron', 'worker.js', 'C:\\cache\\models']),
    'C:\\cache\\models'
  );
  assert.equal(
    modelsDirectoryFromArgs(['electron', 'worker.js', 'relative-models']),
    undefined
  );
});

class FakeChild extends EventEmitter {
  constructor() {
    super();
    this.killed = false;
    this.messages = [];
  }

  kill() {
    this.killed = true;
  }

  postMessage(message) {
    this.messages.push(message);
  }
}

function nextTurn() {
  return new Promise((resolve) => setImmediate(resolve));
}

test('worker announces ready only after the warm engine has loaded', async () => {
  const port = new FakePort();
  let finishLoading;
  const engineLoaded = new Promise((resolve) => {
    finishLoading = resolve;
  });
  const runtime = createWorkerRuntime({
    port,
    loadEngine: () => engineLoaded,
    onFatal: assert.fail,
  });

  port.send({
    type: 'transcribe',
    id: 'too-early',
    pcm: new Int16Array([1]),
  });
  assert.deepEqual(port.messages, [
    {
      type: 'error',
      id: 'too-early',
      message: 'ASR worker is not ready.',
    },
  ]);

  finishLoading({
    transcribe: async () => ({
      text: '',
      lang: '',
      vadMs: 0,
      inferMs: 0,
      totalMs: 0,
    }),
  });
  await runtime.loaded;

  assert.equal(runtime.isReady(), true);
  assert.equal(
    port.messages.filter((message) => message.type === 'ready').length,
    1
  );
});

test('worker protocol correlates a stub transcript and timing fields', async () => {
  const port = new FakePort();
  const pcm = new Int16Array([0, 12_000, -12_000, 0]);
  const runtime = createWorkerRuntime({
    port,
    loadEngine: async () => ({
      async transcribe(request) {
        assert.equal(request.pcm, pcm);
        assert.equal(request.hintLang, 'de');
        return {
          text: 'Guten Morgen.',
          lang: 'de',
          vadMs: 2.5,
          inferMs: 41.2,
          totalMs: 44.1,
        };
      },
    }),
    onFatal: assert.fail,
  });
  await runtime.loaded;

  port.send({
    type: 'transcribe',
    id: 'dictation-7',
    pcm,
    hintLang: 'de',
  });
  await nextTurn();

  assert.deepEqual(port.messages.at(-1), {
    type: 'result',
    id: 'dictation-7',
    text: 'Guten Morgen.',
    lang: 'de',
    vadMs: 2.5,
    inferMs: 41.2,
    totalMs: 44.1,
  });
});

test('main rejects pending work, respawns once, then surfaces an error', async () => {
  const children = [];
  const states = [];
  const manager = createAsrWorkerManager({
    fork(workerPath, workerArgs) {
      assert.equal(path.basename(workerPath), 'index.js');
      assert.deepEqual(workerArgs, ['C:\\model-cache']);
      const child = new FakeChild();
      children.push(child);
      return child;
    },
    workerPath: path.join('src', 'worker', 'index.js'),
    workerArgs: ['C:\\model-cache'],
    onStateChange: (state) => states.push(state),
  });

  manager.start();
  children[0].emit('message', { type: 'ready' });
  const interrupted = manager.transcribe({
    id: 'first',
    pcm: new Int16Array([1, 2]),
  });
  children[0].emit('exit', 9);

  await assert.rejects(interrupted, /exited unexpectedly/);
  assert.equal(children.length, 2);
  assert.equal(manager.getState().status, 'restarting');

  children[1].emit('message', { type: 'ready' });
  const completed = manager.transcribe({
    id: 'second',
    pcm: new Int16Array([3, 4]),
  });
  children[1].emit('message', {
    type: 'result',
    id: 'second',
    text: 'hello',
    lang: 'en',
    vadMs: 1,
    inferMs: 20,
    totalMs: 22,
  });
  assert.equal((await completed).text, 'hello');

  children[1].emit('exit', 7);
  assert.equal(children.length, 2);
  assert.equal(manager.getState().status, 'error');
  assert.match(manager.getState().error, /exited unexpectedly/);
  assert.ok(states.some((state) => state.status === 'ready'));
  assert.ok(states.some((state) => state.status === 'restarting'));
});

function fakeTimers() {
  const scheduled = [];
  return {
    scheduled,
    setTimeout(fn, ms) {
      const handle = { ms, cleared: false, unref() {} };
      handle.fn = () => {
        handle.cleared = true;
        fn();
      };
      scheduled.push(handle);
      return handle;
    },
    clearTimeout(handle) {
      handle.cleared = true;
    },
    live: () => scheduled.filter((handle) => !handle.cleared),
  };
}

test('model unloads after the idle delay and a dictation reloads it transparently', async () => {
  const children = [];
  const timers = fakeTimers();
  const manager = createAsrWorkerManager({
    fork() {
      const child = new FakeChild();
      children.push(child);
      return child;
    },
    workerPath: path.join('src', 'worker', 'index.js'),
    getUnloadAfterMs: () => 15 * 60_000,
    timers,
  });

  manager.start();
  children[0].emit('message', { type: 'ready' });
  assert.equal(timers.live().length, 1);
  assert.equal(timers.live()[0].ms, 15 * 60_000);

  timers.live()[0].fn();
  assert.equal(manager.getState().status, 'unloaded');
  assert.equal(children[0].killed, true);
  assert.equal(timers.live().length, 0);
  children[0].emit('exit', 0);
  assert.equal(manager.getState().status, 'unloaded');
  assert.equal(children.length, 1);

  const completed = manager.transcribe({ id: 'cold', pcm: new Int16Array([1]) });
  assert.equal(children.length, 2);
  assert.equal(manager.getState().status, 'loading');
  assert.equal(manager.getState().waking, true);
  children[1].emit('message', { type: 'ready' });
  await Promise.resolve();
  await Promise.resolve();
  children[1].emit('message', {
    type: 'result', id: 'cold', text: 'hi', lang: 'en', vadMs: 1, inferMs: 1, totalMs: 2,
  });
  assert.equal((await completed).text, 'hi');
  assert.equal(timers.live().length, 1, 'idle timer re-armed after the result');
});

test('unload delay of zero never arms a timer, and work in flight blocks unload', () => {
  const children = [];
  const timers = fakeTimers();
  let unloadMs = 0;
  const manager = createAsrWorkerManager({
    fork() {
      const child = new FakeChild();
      children.push(child);
      return child;
    },
    workerPath: path.join('src', 'worker', 'index.js'),
    getUnloadAfterMs: () => unloadMs,
    timers,
  });
  manager.start();
  children[0].emit('message', { type: 'ready' });
  assert.equal(timers.live().length, 0);

  unloadMs = 60_000;
  manager.refreshIdleTimer();
  assert.equal(timers.live().length, 1);
  void manager.transcribe({ id: 'busy', pcm: new Int16Array([1]) }).catch(() => {});
  assert.equal(timers.live().length, 0, 'timer cleared while transcribing');
  manager.unload();
  assert.equal(manager.getState().status, 'ready');
});

test('the current languages travel with every request', () => {
  const child = new FakeChild();
  let languages = ['en'];
  const manager = createAsrWorkerManager({
    fork: () => child,
    workerPath: path.join('src', 'worker', 'index.js'),
    getLanguages: () => languages,
  });
  manager.start();
  child.emit('message', { type: 'ready' });
  void manager.transcribe({ id: 'one', pcm: new Int16Array([1]) });
  languages = ['de', 'en'];
  void manager.transcribe({ id: 'two', pcm: new Int16Array([1]) });
  assert.deepEqual(child.messages.map((message) => message.languages), [['en'], ['de', 'en']]);
});
