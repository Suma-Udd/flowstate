/* ==========================================================================
   Settings, App: starting with Windows, the speech model, and how long
   dictations are kept. The two things that cannot be undone ask first.
   ========================================================================== */

(function (root, factory) {
  'use strict';
  var api = factory();
  if (typeof module === 'object' && module && module.exports) module.exports = api;
  else (root.FlowViews = root.FlowViews || {})['settings-system'] = api;
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  /* src/main/model-manager.js getState().phase, in words. */
  var PHASE = {
    ready: 'Cohere Transcribe 2 Nano, ready to go.',
    downloading: 'Downloading',
    verifying: 'Checking the download',
    installing: 'Unpacking',
    checking: 'Checking'
  };
  var BUSY = ['downloading', 'verifying', 'installing'];

  function modelLine(state) {
    var text = PHASE[state.phase] || 'Not downloaded.';
    return BUSY.indexOf(state.phase) !== -1 && Number.isFinite(state.percent)
      ? text + ', ' + Math.round(state.percent) + '%'
      : text;
  }

  function select(esc, name, label, options, selected) {
    return '<select class="select" aria-label="' + esc(label) + '" data-' + name + '>'
      + options.map(function (option) {
          return '<option value="' + option[0] + '"' + (option[0] === selected ? ' selected' : '') + '>'
            + esc(option[1]) + '</option>';
        }).join('')
      + '</select>';
  }

  return {
    fixture: 'settings',

    html: function (ctx, s) {
      var lib = ctx.lib;
      var esc = lib.esc;
      var sys = s.system;

      return lib.pageHead('Settings', 'Changes save on their own.')
        + ctx.tabs('/settings/system')
        + '<section class="rows" aria-label="App">'
        + lib.row('Start with Windows', null, 'Waits quietly in the tray.',
            lib.toggle('autostart', 'Start with Windows', sys.autostart.enabled))
        + lib.row('Start hidden', null, 'No window when your PC starts.',
            lib.toggle('minimised', 'Start hidden', sys.startMinimised.enabled))

        + '<div class="row">'
        + '<div class="row-main"><p class="row-label">Speech model</p>'
        + '<p class="row-hint" data-model-line>' + PHASE.ready + '</p></div>'
        + '<div class="row-action">'
        + '<button type="button" class="btn is-quiet" data-action="reveal-model">Show folder</button>'
        + '<button type="button" class="btn" data-action="redownload">Download again</button></div>'
        + '<div class="row-wide" data-model-notice aria-live="polite"></div>'
        + '</div>'

        + lib.row('Free up memory after', null,
            'Unloads the model when you haven\'t dictated for a while. The next dictation then starts slower.',
            select(esc, 'unload-select', 'Free up memory after', sys.model.unloadOptions.map(function (minutes) {
              return [minutes, minutes === 0 ? 'Never' : minutes + ' minutes'];
            }), sys.model.unloadAfterMinutes))

        + lib.row('Keep history for', null, 'Older dictations get deleted.',
            select(esc, 'retention-select', 'Keep history for', sys.history.retentionOptions.map(function (option) {
              return [option.days, option.days === 0 ? 'Forever' : option.label];
            }), sys.history.retentionDays)
            + '<button type="button" class="btn is-danger" data-action="clear-history">Clear all</button>')
        + '</section>';
    },

    mount: function (root, ctx) {
      var lib = ctx.lib;
      var bridge = ctx.bridge;
      var doc = root.ownerDocument;
      var disposed = false;
      var unsubscribers = [];

      if (!bridge) return function () {};

      function on(unsubscribe) {
        if (typeof unsubscribe === 'function') unsubscribers.push(unsubscribe);
      }

      function guarded(fn) {
        return function () {
          if (!disposed) fn.apply(null, arguments);
        };
      }

      function log(error) {
        if (typeof console !== 'undefined' && console.error) console.error(error);
      }

      /* --- what is saved: one row, one key ---------------------------------- */

      var autostart = root.querySelector('#autostart');
      var minimised = root.querySelector('#minimised');
      var unload = root.querySelector('[data-unload-select]');
      var retention = root.querySelector('[data-retention-select]');
      var config = null;

      function paintConfig(next) {
        config = next;
        autostart.checked = config.system.autostart;
        minimised.checked = config.system.startMinimised;
        unload.value = String(config.asr.unloadAfterMinutes);
        retention.value = String(config.history.retentionDays);
      }

      function save(input, patch) {
        input.addEventListener('change', guarded(function () {
          bridge.config.set(patch()).catch(guarded(function (error) {
            if (config) paintConfig(config); // it did not stick, so do not show it
            lib.toast(doc, lib.ipcErrorMessage(error));
          }));
        }));
      }

      if (bridge.config && typeof bridge.config.get === 'function') {
        save(autostart, function () { return { system: { autostart: autostart.checked } }; });
        save(minimised, function () { return { system: { startMinimised: minimised.checked } }; });
        save(unload, function () { return { asr: { unloadAfterMinutes: Number(unload.value) } }; });
        save(retention, function () { return { history: { retentionDays: Number(retention.value) } }; });
        bridge.config.get().then(guarded(paintConfig)).catch(log);
        if (typeof bridge.config.onChange === 'function') on(bridge.config.onChange(guarded(paintConfig)));
      }

      /* --- speech model ----------------------------------------------------- */

      var modelLineEl = root.querySelector('[data-model-line]');
      var modelNotice = root.querySelector('[data-model-notice]');

      if (bridge.model && typeof bridge.model.status === 'function') {
        var paintModel = guarded(function (state) {
          modelLineEl.textContent = modelLine(state);
          modelNotice.innerHTML = lib.modelNoticeHtml(state);
        });
        bridge.model.status().then(paintModel).catch(log);
        if (typeof bridge.model.onProgress === 'function') on(bridge.model.onProgress(paintModel));
      }

      /* --- buttons ---------------------------------------------------------- */

      var ACTIONS = {
        'reveal-model': function () {
          return bridge.app.reveal('model');
        },
        redownload: function () {
          return lib.confirmDialog(doc, {
            title: 'Download the speech model again?',
            body: 'This removes the copy on this PC first. You can\'t dictate until the download is done.',
            confirmLabel: 'Download again'
          }).then(function (yes) {
            // A failed download shows up through onProgress.
            if (yes) bridge.model.download().catch(log);
          });
        },
        'clear-history': function () {
          return lib.confirmDialog(doc, {
            title: 'Delete every dictation?',
            body: 'Your whole history on this PC gets deleted. This can\'t be undone.',
            confirmLabel: 'Delete everything',
            danger: true
          }).then(function (yes) {
            if (!yes) return undefined;
            return bridge.history.clear().then(function () { lib.toast(doc, 'History cleared'); });
          });
        }
      };

      root.addEventListener('click', guarded(function (event) {
        var button = event.target.closest('[data-action]');
        var action = button && ACTIONS[button.getAttribute('data-action')];
        if (action) action().catch(function (error) { lib.toast(doc, lib.ipcErrorMessage(error)); });
      }));

      return function teardown() {
        disposed = true;
        for (var i = 0; i < unsubscribers.length; i++) unsubscribers[i]();
      };
    }
  };
});
