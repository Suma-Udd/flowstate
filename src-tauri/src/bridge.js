/*
 * Everything a page may ask of the app, as `window.flow`. It runs before the
 * page's own scripts. THEME_NOW is filled in when the window is made, because the
 * page needs it before the first paint.
 */
(function () {
  'use strict';

  const listeners = new Map();

  /* Called by the app with news for the page. */
  window.flowPush = function (channel, payload) {
    for (const listener of Array.from(listeners.get(channel) || [])) listener(payload);
  };

  function ask(channel) {
    return function (...args) {
      return window.__TAURI_INTERNALS__.invoke('flow', { channel, args }).catch(function (error) {
        throw new Error(String(error));
      });
    };
  }

  function on(channel) {
    return function (callback) {
      if (typeof callback !== 'function') throw new TypeError('a subscription callback must be a function.');
      const listener = function (payload) { callback(payload); };
      if (!listeners.has(channel)) listeners.set(channel, new Set());
      listeners.get(channel).add(listener);
      return function () { listeners.get(channel).delete(listener); };
    };
  }

  /* Microphones are only watched while somebody is listening. */
  let micListeners = 0;
  const onMics = on('mics-device-changed');
  function onDeviceChange(callback) {
    const off = onMics(callback);
    let active = true;
    micListeners += 1;
    if (micListeners === 1) ask('mics-watch-start')().catch(function () {});
    return function () {
      if (!active) return;
      active = false;
      off();
      micListeners -= 1;
      if (micListeners === 0) ask('mics-watch-stop')().catch(function () {});
    };
  }

  const flow = {
    config: { get: ask('config-get'), set: ask('config-set'), onChange: on('config-changed') },
    mics: { list: ask('mics-list'), onDeviceChange },
    micPreview: {
      start: ask('mic-preview-start'),
      stop: ask('mic-preview-stop'),
      onLevel: on('mic-preview-level'),
      onError: on('mic-preview-error'),
    },
    hotkey: {
      get: ask('hotkey-get'),
      startRebind: ask('hotkey-start-rebind'),
      cancelRebind: ask('hotkey-cancel-rebind'),
      onRebindResult: on('hotkey-rebind-result'),
    },
    model: {
      status: ask('model-status'),
      download: ask('model-download'),
      cancelDownload: ask('model-cancel-download'),
      onProgress: on('model-progress'),
    },
    dictation: {
      onStateChange: on('dictation-state-changed'),
      onLevel: on('dictation-level'),
      onResult: on('dictation-result'),
      testRun: ask('dictation-test-run'),
    },
    history: {
      search: ask('history-search'),
      recent: ask('history-recent'),
      delete: ask('history-delete'),
      clear: ask('history-clear'),
      facets: ask('history-facets'),
      paste: ask('history-paste'),
    },
    insights: {
      summary: ask('insights-summary'),
      streak: ask('insights-streak'),
      byApp: ask('insights-by-app'),
      byLanguage: ask('insights-by-language'),
    },
    dict: {
      list: ask('dict-list'),
      add: ask('dict-add'),
      update: ask('dict-update'),
      remove: ask('dict-remove'),
      import: ask('dict-import'),
      export: ask('dict-export'),
    },
    snippets: {
      list: ask('snippets-list'),
      add: ask('snippets-add'),
      update: ask('snippets-update'),
      remove: ask('snippets-remove'),
      import: ask('snippets-import'),
      export: ask('snippets-export'),
    },
    scratch: {
      get: ask('scratch-get'),
      set: ask('scratch-set'),
      setActive: ask('scratch-active'),
      onInsert: on('scratch-insert'),
      copy: ask('scratch-copy'),
      export: ask('scratch-export'),
    },
    theme: {
      initial: function () { return THEME_NOW; },
      get: ask('theme-get'),
      set: ask('theme-set'),
      onSystemChange: on('theme-system-changed'),
    },
    app: {
      version: ask('app-version'),
      diagnostics: ask('app-diagnostics'),
      openLogs: ask('app-open-logs'),
      reveal: ask('app-reveal'),
      openDoc: ask('app-open-doc'),
    },
    llm: { providers: ask('llm-providers'), test: ask('llm-test') },
    update: {
      state: ask('update-state'),
      check: ask('update-check'),
      install: ask('update-install'),
      dismiss: ask('update-dismiss'),
      onChange: on('update-changed'),
    },
    window: {
      minimise: ask('window-minimise'),
      toggleMaximise: ask('window-toggle-maximise'),
      close: ask('window-close'),
      state: ask('window-state'),
      onStateChange: on('window-state-changed'),
    },
    fixtures: { get: ask('fixture') },
  };

  for (const part of Object.values(flow)) Object.freeze(part);
  window.flow = Object.freeze(flow);

  /* The small window that only gets the speech model. */
  window.flowModel = Object.freeze({
    status: flow.model.status,
    download: flow.model.download,
    cancel: flow.model.cancelDownload,
    onStatus: flow.model.onProgress,
  });

  /* It is an app, not a web page: no reload, print or find, and the browser's
     menu only where there is text to edit. */
  window.addEventListener('keydown', function (event) {
    const browserKey = /^F(3|5|7)$/.test(event.key)
      || (event.ctrlKey && !event.altKey && /^[fgjprsu]$/i.test(event.key));
    if (browserKey) event.preventDefault();
  });
  window.addEventListener('contextmenu', function (event) {
    if (!event.target.closest('input, textarea, [contenteditable="true"]')) event.preventDefault();
  });
})();
