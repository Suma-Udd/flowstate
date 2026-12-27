'use strict';

const path = require('node:path');

const MAX_CAPTURE_SECONDS = 120;
const OUTPUT_SAMPLE_RATE = 16_000;
const AMPLITUDE_INTERVAL_MS = 1000 / 30;
const wall = () => performance.timeOrigin + performance.now();

// How long the open microphone is kept after a dictation, so a quick second
// press starts instantly instead of paying the cold open again. Past this the
// recorder window is destroyed, so Windows stops showing the
// microphone-in-use indicator. A fresh parked window (see park) replaces it.
const DEFAULT_WARM_HOLD_MS = 30_000;
// A first-key "arm" that never becomes a dictation (Ctrl+C) lets go quickly.
const DEFAULT_SPECULATIVE_HOLD_MS = 1_500;
// A refused microphone is opened again from scratch, after these waits, while
// the keys are still held. The refusal is sometimes temporary.
const DENIED_RETRY_DELAYS_MS = Object.freeze([250, 600, 1_200]);

class RecorderCancelledError extends Error {
  constructor(message = 'Recorder capture was cancelled.') {
    super(message);
    this.name = 'RecorderCancelledError';
  }
}

function errorMessage(error) {
  return error instanceof Error ? error.message : String(error);
}

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, resolve, reject };
}

function createRecorderManager({
  BrowserWindow,
  ipcMain,
  session,
  preloadPath = path.join(__dirname, 'recorder-preload.js'),
  rendererPath = path.join(__dirname, '..', 'renderer', 'recorder', 'index.html'),
  onAmplitude = () => {},
  onError = () => {},
  onMarks = () => {},
  // One line of plain text per microphone problem, for the log file.
  onDiagnostic = () => {},
  getWarmHoldMs = () => DEFAULT_WARM_HOLD_MS,
  speculativeHoldMs = DEFAULT_SPECULATIVE_HOLD_MS,
  retryDelaysMs = DENIED_RETRY_DELAYS_MS,
  timers = { setTimeout, clearTimeout },
  now = () => performance.now(),
} = {}) {
  if (typeof BrowserWindow !== 'function') {
    throw new TypeError('BrowserWindow is required.');
  }
  if (!ipcMain || typeof ipcMain.on !== 'function') {
    throw new TypeError('ipcMain is required.');
  }
  if (
    !session
    || typeof session.setPermissionCheckHandler !== 'function'
    || typeof session.setPermissionRequestHandler !== 'function'
  ) {
    throw new TypeError('An Electron session is required.');
  }

  // `win` is the recorder renderer and its open microphone graph. It outlives a
  // single dictation (warm hold). `active` is the one dictation using it.
  let win;
  let active;
  let holdTimer = null;
  let disposed = false;
  let parking = false;
  const listeners = new Map();

  function senderIsWindow(event) {
    return Boolean(
      win
      && !win.window.isDestroyed()
      && event?.sender?.id === win.window.webContents.id
    );
  }

  function senderIsActive(event) {
    return Boolean(active && senderIsWindow(event));
  }

  function permissionIsRecorderAudio(webContents, permission, details) {
    return Boolean(
      win?.wanted
      && webContents?.id === win.window.webContents.id
      && permission === 'media'
      && (!details?.mediaTypes || details.mediaTypes.includes('audio'))
    );
  }

  session.setPermissionCheckHandler(
    (webContents, permission, _origin, details) =>
      permissionIsRecorderAudio(webContents, permission, details)
  );
  session.setPermissionRequestHandler(
    (webContents, permission, callback, details) => {
      const granted = permissionIsRecorderAudio(webContents, permission, details);
      if (win && webContents?.id === win.window.webContents.id) {
        win.permission = granted ? 'granted' : 'refused';
      }
      callback(granted);
    }
  );

  function addListener(channel, listener) {
    listeners.set(channel, listener);
    ipcMain.on(channel, listener);
  }

  function clearHold() {
    if (holdTimer !== null) timers.clearTimeout(holdTimer);
    holdTimer = null;
  }

  function destroyWindow() {
    clearHold();
    const closing = win;
    win = undefined;
    if (closing && !closing.window.isDestroyed()) closing.window.destroy();
  }

  // Drop the window and its microphone, and leave a parked one in its place.
  function retireWindow() {
    destroyWindow();
    if (parking && !disposed) createWindow();
  }

  // Keep the microphone open for `ms`, then drop the whole renderer.
  function holdThenClose(ms) {
    clearHold();
    if (!win) return;
    if (!(ms > 0)) {
      retireWindow();
      return;
    }
    const holding = win;
    holdTimer = timers.setTimeout(() => {
      holdTimer = null;
      if (win === holding && !active) retireWindow();
    }, ms);
  }

  function settleFailure(capture, reason) {
    if (!capture || capture.settled) return;
    capture.settled = true;
    if (capture.retryTimer !== null) timers.clearTimeout(capture.retryTimer);
    capture.retryTimer = null;
    const error = reason instanceof Error ? reason : new Error(String(reason));
    capture.started.reject(error);
    capture.completed.reject(error);
  }

  function failCapture(capture, reason, { surface = true } = {}) {
    if (!capture || active !== capture) return;
    const error = reason instanceof Error ? reason : new Error(String(reason));
    settleFailure(capture, error);
    active = undefined;
    retireWindow();
    if (surface) onError(error.message);
  }

  // Never a device name or anything that was said: the log file is something a
  // user may copy into a public issue.
  function describeFailure(cause, reason) {
    const clean = (value) =>
      String(value ?? '').replace(/\s+/g, ' ').trim().slice(0, 200) || 'none';
    return (
      `Microphone error name=${clean(cause?.name)} `
      + `detail="${clean(cause?.message || reason)}" `
      + `stage=${win.opened ? 'open' : 'opening'} `
      + `afterMs=${Math.round(wall() - win.marks.call)} `
      + `appPermission=${win.permission} `
      + `device=${win.deviceId === null ? 'default' : 'chosen'} `
      + `dictating=${active ? 'yes' : 'no'} `
      + `attempt=${(active?.retries ?? 0) + 1}`
    );
  }

  function diagnose(line) {
    try {
      onDiagnostic(line);
    } catch {
      // Logging must never decide whether a dictation works.
    }
  }

  // The microphone was refused before it opened: throw the window away and try
  // a new one. False when this failure is not one a retry could help.
  function retryDenied(capture, cause, error) {
    if (
      win.opened
      || cause?.name !== 'NotAllowedError'
      || capture.retries >= retryDelaysMs.length
    ) {
      return false;
    }
    const delay = retryDelaysMs[capture.retries];
    capture.retries += 1;
    capture.lastDenial = error;
    destroyWindow();
    capture.retryTimer = timers.setTimeout(() => {
      capture.retryTimer = null;
      if (active !== capture || capture.settled || disposed) return;
      beginWhenOpen(capture, ensureWindow(capture.deviceId));
    }, delay);
    return true;
  }

  addListener('recorder:opened', (event, metadata) => {
    if (!senderIsWindow(event) || win.opened) return;
    if (
      !metadata
      || !Number.isFinite(metadata.contextSampleRate)
      || metadata.contextSampleRate <= 0
    ) {
      const error = new Error('Recorder returned invalid startup metadata.');
      win.ready.reject(error);
      if (active) failCapture(active, error);
      else destroyWindow();
      return;
    }
    win.opened = true;
    win.marks.opened = wall();
    win.info = Object.freeze({
      contextSampleRate: metadata.contextSampleRate,
      deviceId: typeof metadata.deviceId === 'string' ? metadata.deviceId : null,
      deviceLabel: typeof metadata.deviceLabel === 'string' ? metadata.deviceLabel : null,
    });
    win.ready.resolve();
  });

  addListener('recorder:started', (event) => {
    if (!senderIsActive(event) || active.settled || active.startedResolved) return;
    active.startedResolved = true;
    active.marks.started = wall();
    if (active.retries > 0) {
      diagnose(`Microphone opened after ${active.retries} retries.`);
    }
    active.started.resolve(win.info);
    onMarks(Object.freeze({
      ...win.marks,
      ...active.marks,
      warm: active.warm,
    }));
  });

  addListener('recorder:marks', (event, marks) => {
    if (!senderIsWindow(event) || !marks || typeof marks !== 'object') return;
    win.marks = { ...win.marks, ...marks };
  });

  addListener('recorder:amplitude', (event, value) => {
    if (!senderIsActive(event) || active.settled || !active.startedResolved) return;
    const amplitude = Number(value);
    if (!Number.isFinite(amplitude)) return;
    const timestamp = now();
    if (
      active.lastAmplitudeAt !== null
      && timestamp - active.lastAmplitudeAt < AMPLITUDE_INTERVAL_MS
    ) {
      return;
    }
    active.lastAmplitudeAt = timestamp;
    onAmplitude(Math.min(1, Math.max(0, amplitude)));
  });

  addListener('recorder:complete', (event, payload) => {
    if (!senderIsActive(event) || active.settled || !active.startedResolved) return;
    const pcm = payload?.pcm;
    const metadata = payload?.metadata;
    if (
      !(pcm instanceof Int16Array)
      || pcm.length === 0
      || pcm.length > MAX_CAPTURE_SECONDS * OUTPUT_SAMPLE_RATE
      || !metadata
      || metadata.outputSampleRate !== OUTPUT_SAMPLE_RATE
    ) {
      failCapture(active, new Error('Recorder returned invalid PCM.'));
      return;
    }

    const capture = active;
    capture.settled = true;
    active = undefined;
    capture.completed.resolve(Object.freeze({
      pcm,
      metadata: Object.freeze({
        capturedSeconds: Number(metadata.capturedSeconds),
        outputSampleRate: OUTPUT_SAMPLE_RATE,
      }),
    }));
    holdThenClose(getWarmHoldMs());
  });

  addListener('recorder:error', (event, message, cause) => {
    if (!senderIsWindow(event)) return;
    const reason =
      typeof message === 'string' && message.trim()
        ? message.trim().slice(0, 500)
        : 'Microphone capture failed.';
    diagnose(describeFailure(cause, reason));
    if (active) {
      const error = new Error(reason);
      if (!retryDenied(active, cause, error)) failCapture(active, error);
      return;
    }
    // A warm, idle microphone that goes away (unplugged, sleep) is not a
    // dictation failure: drop it silently and open a fresh one next time.
    win.ready.reject(new Error(reason));
    retireWindow();
  });

  function lose(lost, error) {
    if (win !== lost) return;
    lost.ready.reject(error);
    if (active) failCapture(active, error);
    // Not replaced: a parked window that cannot load would be recreated
    // forever. The next press opens a new one.
    else destroyWindow();
  }

  // Loads the recorder page without touching the microphone. It opens the
  // microphone only once openMicrophone() has claimed it.
  function createWindow() {
    const callAt = wall();
    const window = new BrowserWindow({
      title: 'Flowstate Recorder',
      width: 1,
      height: 1,
      show: false,
      frame: false,
      skipTaskbar: true,
      focusable: false,
      webPreferences: {
        preload: preloadPath,
        contextIsolation: true,
        nodeIntegration: false,
        sandbox: true,
        // A parked page has been hidden for a long time when it is needed.
        // Chromium would slow its timers to one a minute, and with them the
        // check that notices a microphone that delivers no audio.
        backgroundThrottling: false,
      },
    });
    const created = {
      window,
      deviceId: null,
      wanted: false,
      loaded: false,
      opened: false,
      info: null,
      permission: 'not-asked',
      speculative: false,
      ready: deferred(),
      marks: { call: callAt, created: wall() },
    };
    // Rejected when the window dies before the microphone opens; whoever is
    // waiting handles it, nobody else should see an unhandled rejection.
    created.ready.promise.catch(() => {});
    win = created;

    window.webContents.once('did-finish-load', () => {
      created.marks.loaded = wall();
      created.loaded = true;
      if (created.wanted) sendOpen(created);
    });
    window.webContents.once('did-fail-load', (_event, code, description) => {
      lose(created, new Error(`Recorder renderer failed to load (${code}: ${description}).`));
    });
    window.webContents.once('render-process-gone', (_event, details) => {
      lose(created, new Error(`Recorder renderer stopped unexpectedly (${details.reason}).`));
    });
    window.once('closed', () => {
      if (win === created) {
        lose(created, new Error('Recorder window closed unexpectedly.'));
      }
    });

    void window.loadFile(rendererPath).catch((error) => {
      lose(created, new Error(`Recorder renderer failed to load: ${errorMessage(error)}`));
    });
    return created;
  }

  function sendOpen(target) {
    if (win !== target || target.window.isDestroyed()) return;
    target.marks.cmdSent = wall();
    target.window.webContents.send('recorder:command', {
      type: 'open',
      deviceId: target.deviceId,
    });
  }

  // The window with `deviceId` open or opening: the current one, the parked
  // one, or a new one.
  function ensureWindow(deviceId) {
    if (win?.wanted && win.deviceId !== deviceId) destroyWindow();
    const target = win ?? createWindow();
    if (!target.wanted) {
      target.wanted = true;
      target.deviceId = deviceId;
      target.marks.call = wall();
      if (target.loaded) sendOpen(target);
    }
    return target;
  }

  // From now on keep a recorder page loaded, with the microphone closed,
  // whenever no microphone is open. A press then waits only for the microphone
  // itself, not for a new process and page as well.
  function park() {
    if (disposed) return;
    parking = true;
    if (!win) createWindow();
  }

  function beginWhenOpen(capture, target) {
    target.ready.promise.then(
      () => {
        if (
          active === capture
          && !capture.settled
          && win === target
          && !target.window.isDestroyed()
        ) {
          target.window.webContents.send('recorder:command', { type: 'begin' });
        }
      },
      () => {}
    );
  }

  function start({ deviceId = null } = {}) {
    if (disposed) {
      return Promise.reject(new Error('Recorder manager has been disposed.'));
    }
    if (active) {
      return Promise.reject(new Error('A recorder capture is already active.'));
    }
    if (deviceId !== null && typeof deviceId !== 'string') {
      return Promise.reject(new TypeError('deviceId must be a string or null.'));
    }

    const target = ensureWindow(deviceId);
    clearHold();
    target.speculative = false;
    const capture = {
      started: deferred(),
      completed: deferred(),
      startedResolved: false,
      settled: false,
      lastAmplitudeAt: null,
      deviceId,
      retries: 0,
      retryTimer: null,
      lastDenial: null,
      warm: target.opened,
      marks: { startCall: wall() },
    };
    // A cancelled start is commonly ignored by the debounce path. Attaching a
    // handler here prevents that intentional rejection becoming process noise.
    capture.completed.promise.catch(() => {});
    active = capture;
    beginWhenOpen(capture, target);
    return capture.started.promise;
  }

  // Open the microphone ahead of the real press (first chord key down).
  // Idempotent; does nothing while a dictation owns the recorder.
  function prewarm({ deviceId = null } = {}) {
    if (disposed || active) return;
    if (deviceId !== null && typeof deviceId !== 'string') return;
    if (win?.wanted && win.deviceId === deviceId) return;
    ensureWindow(deviceId).speculative = true;
    holdThenClose(speculativeHoldMs);
  }

  // The speculative open was a false alarm (an ordinary Ctrl shortcut).
  function cancelPrewarm() {
    if (win?.speculative && !active) retireWindow();
  }

  // The keys were let go. A microphone that is still being retried has missed
  // everything that was said, so report the refusal instead of opening it.
  function giveUpRetrying() {
    if (active?.lastDenial && !active.startedResolved) {
      failCapture(active, active.lastDenial);
    }
  }

  function stop() {
    if (!active || active.settled || !active.startedResolved) {
      return Promise.reject(new Error('No started recorder capture is active.'));
    }
    win.window.webContents.send('recorder:command', { type: 'stop' });
    return active.completed.promise;
  }

  function cancel() {
    if (!active) return;
    const capture = active;
    active = undefined;
    settleFailure(capture, new RecorderCancelledError());
    if (win && !win.window.isDestroyed()) {
      if (win.opened) win.window.webContents.send('recorder:command', { type: 'abort' });
      holdThenClose(getWarmHoldMs());
    }
  }

  function dispose() {
    if (disposed) return;
    disposed = true;
    const capture = active;
    active = undefined;
    settleFailure(capture, new RecorderCancelledError());
    destroyWindow();
    for (const [channel, listener] of listeners) {
      ipcMain.removeListener(channel, listener);
    }
    listeners.clear();
    session.setPermissionCheckHandler(null);
    session.setPermissionRequestHandler(null);
  }

  return {
    cancel,
    cancelPrewarm,
    dispose,
    giveUpRetrying,
    isCapturing: () => Boolean(active),
    isWarm: () => Boolean(win?.opened),
    park,
    prewarm,
    start,
    stop,
  };
}

module.exports = {
  AMPLITUDE_INTERVAL_MS,
  DEFAULT_SPECULATIVE_HOLD_MS,
  DEFAULT_WARM_HOLD_MS,
  DENIED_RETRY_DELAYS_MS,
  MAX_CAPTURE_SECONDS,
  OUTPUT_SAMPLE_RATE,
  RecorderCancelledError,
  createRecorderManager,
};
