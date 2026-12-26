/* ==========================================================================
   Settings, General: shortcut, microphone, languages, look.

   There is no Save button anywhere in Flowstate. Everything persists the moment
   it changes, which is why no row has a dirty state to show.

   The microphone test is the only thing in the main window that opens the
   microphone, and only between Test and Stop. An open microphone drops a
   Bluetooth headset to call quality, so it also stops by itself.
   ========================================================================== */

(function (root, factory) {
  'use strict';
  var api = factory();
  if (typeof module === 'object' && module && module.exports) module.exports = api;
  else (root.FlowViews = root.FlowViews || {})['settings-general'] = api;
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  var THEMES = [['dark', 'Dark'], ['light', 'Light'], ['system', 'Windows']];
  var ALL_LANGUAGES = ['en', 'de', 'el'];
  var METER_BARS = 48;
  var MIC_CHECK_MS = 15000;
  var SHORTCUT_HINT = 'Hold to talk, let go to paste.';

  function micOptionsHtml(esc, mics, selectedId) {
    if (mics.length === 0) return '<option value="" disabled selected>No microphone found</option>';
    return mics.map(function (mic) {
      return '<option value="' + esc(mic.deviceId) + '"'
        + (mic.deviceId === selectedId ? ' selected' : '') + '>'
        + esc(mic.label) + (mic.isDefault ? ' (Windows default)' : '') + '</option>';
    }).join('');
  }

  function languageChipsHtml(lib, enabled) {
    return ALL_LANGUAGES.map(function (code) {
      return '<button type="button" class="chip" aria-pressed="' + (enabled.indexOf(code) !== -1)
        + '" lang="' + code + '">' + lib.esc(lib.langLabel(code)) + '</button>';
    }).join('');
  }

  function meterHtml() {
    var bars = '';
    for (var i = 0; i < METER_BARS; i++) bars += '<span class="meter-bar"></span>';
    return '<div class="row-wide meter" data-meter role="img" aria-label="How loud your microphone hears you" hidden>'
      + bars + '</div>';
  }

  return {
    fixture: 'settings',

    html: function (ctx, s) {
      var lib = ctx.lib;
      var esc = lib.esc;
      var g = s.general;

      return lib.pageHead('Settings', 'Changes save on their own.')
        + ctx.tabs('/settings/general')
        + '<section class="rows" aria-label="General">'

        + '<div class="row">'
        + '<div class="row-main"><p class="row-label">Shortcut</p>'
        + '<p class="row-hint" data-shortcut-hint aria-live="polite">' + SHORTCUT_HINT + '</p></div>'
        + '<div class="row-action"><div class="chord" data-chord>' + lib.chordHtml(g.hotkey.chord) + '</div>'
        + '<button type="button" class="btn" data-action="change-shortcut">'
        + '<span data-shortcut-btn-label>Change</span></button></div>'
        + '</div>'

        + '<div class="row">'
        + '<div class="row-main"><p class="row-label">Microphone</p>'
        + '<p class="row-hint">Off unless you\'re dictating or testing it here.</p></div>'
        + '<div class="row-action">'
        + '<select class="select" aria-label="Microphone" data-mic-select>'
        + '<option selected>' + esc(g.microphone.selectedLabel) + '</option></select>'
        + '<button type="button" class="btn" data-mic-check><span data-mic-check-label>Test</span></button>'
        + '</div>'
        + meterHtml()
        + '<div class="row-wide" data-mic-error aria-live="polite"></div>'
        + '</div>'

        + lib.row('Languages', null, 'Flowstate works out which one you\'re speaking.',
            '<div class="chip-group" data-langs>' + languageChipsHtml(lib, g.languages.enabled) + '</div>')

        /* Radio inputs behind labels: one arrow-key group with the right
           semantics. The mode comes from the shell, which took it from main. */
        + lib.row('Look', null, 'Dark, light, or whatever Windows uses.',
            '<div class="segmented" role="radiogroup" aria-label="Look" data-theme-group>'
            + THEMES.map(function (theme) {
                return '<label><input type="radio" name="theme" class="visually-hidden" value="' + theme[0] + '"'
                  + (theme[0] === ctx.theme.mode ? ' checked' : '') + '>' + theme[1] + '</label>';
              }).join('')
            + '<span class="glide" aria-hidden="true"></span></div>')
        + '</section>';
    },

    mount: function (root, ctx) {
      var lib = ctx.lib;
      var esc = lib.esc;
      var bridge = ctx.bridge;
      var doc = root.ownerDocument;
      var disposed = false;
      var unsubscribers = [];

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

      /* --- look ------------------------------------------------------------ */

      var themeGroup = root.querySelector('[data-theme-group]');
      themeGroup.addEventListener('change', guarded(function (event) {
        if (event.target.name !== 'theme') return;
        ctx.setTheme(event.target.value).catch(function (error) {
          // The shell went back to the old look, so the control has to as well.
          var mode = doc.documentElement.getAttribute('data-theme-mode') || 'system';
          var actual = themeGroup.querySelector('input[value="' + mode + '"]');
          if (actual) actual.checked = true;
          log(error);
        });
      }));

      if (!bridge) return function teardown() { disposed = true; };

      /* --- shortcut -------------------------------------------------------- */

      var shortcutHint = root.querySelector('[data-shortcut-hint]');
      var shortcutButton = root.querySelector('[data-action="change-shortcut"]');
      var shortcutLabel = root.querySelector('[data-shortcut-btn-label]');
      var chordEl = root.querySelector('[data-chord]');
      var rebinding = false;

      function setRebinding(active, problem) {
        rebinding = active;
        shortcutLabel.textContent = active ? 'Cancel' : 'Change';
        shortcutHint.textContent = problem
          || (active ? 'Hold the keys you want, then let go.' : SHORTCUT_HINT);
        shortcutHint.className = 'row-hint' + (problem ? ' is-danger' : '');
      }

      function cancelRebind() {
        if (typeof bridge.hotkey.cancelRebind === 'function') bridge.hotkey.cancelRebind().catch(log);
        setRebinding(false);
      }

      if (bridge.hotkey && typeof bridge.hotkey.startRebind === 'function') {
        if (typeof bridge.hotkey.onRebindResult === 'function') {
          on(bridge.hotkey.onRebindResult(guarded(function (result) {
            var rejected = result.status === 'rejected';
            setRebinding(false, rejected ? result.reason || 'Those keys can\'t be used.' : '');
            if (result.status === 'accepted') chordEl.innerHTML = lib.chordHtml(result.chord);
          })));
        }

        shortcutButton.addEventListener('click', guarded(function () {
          if (rebinding) { cancelRebind(); return; }
          bridge.hotkey.startRebind().then(guarded(function () { setRebinding(true); }),
            guarded(function (error) { setRebinding(false, lib.ipcErrorMessage(error)); }));
        }));

        var onKeydown = guarded(function (event) {
          if (rebinding && event.key === 'Escape') cancelRebind();
        });
        doc.addEventListener('keydown', onKeydown);
        on(function () {
          doc.removeEventListener('keydown', onKeydown);
          if (rebinding) cancelRebind();
        });
      }

      /* --- microphone ------------------------------------------------------ */

      var micSelect = root.querySelector('[data-mic-select]');
      var micError = root.querySelector('[data-mic-error]');
      var micButton = root.querySelector('[data-mic-check]');
      var micLabel = root.querySelector('[data-mic-check-label]');
      var meter = root.querySelector('[data-meter]');
      var bars = root.querySelectorAll('[data-meter] .meter-bar');
      var levels = new Array(bars.length).fill(0);
      var deviceId = null;
      var micTimer = null;
      var checking = false;

      function paintLevels() {
        // Through the CSSOM: the page's policy allows no style attributes.
        for (var i = 0; i < bars.length; i++) bars[i].style.setProperty('--level', String(Math.max(0.06, levels[i])));
      }

      function showChecking(active) {
        checking = active;
        micLabel.textContent = active ? 'Stop' : 'Test';
        meter.hidden = !active;
        levels.fill(0);
        paintLevels();
      }

      function startMicCheck() {
        if (!bridge.micPreview || typeof bridge.micPreview.start !== 'function') return;
        micError.innerHTML = '';
        showChecking(true);
        clearTimeout(micTimer);
        micTimer = setTimeout(stopMicCheck, MIC_CHECK_MS);
        // A failure also arrives through onError, which has the reason.
        bridge.micPreview.start(deviceId).catch(guarded(stopMicCheck));
      }

      function stopMicCheck() {
        clearTimeout(micTimer);
        if (!checking) return;
        showChecking(false);
        bridge.micPreview.stop().catch(log);
      }

      function paintMics(mics) {
        if (mics.length && !mics.some(function (mic) { return mic.deviceId === deviceId; })) {
          deviceId = mics[0].deviceId;
        }
        micSelect.innerHTML = micOptionsHtml(esc, mics, deviceId);
      }

      if (bridge.micPreview) {
        if (typeof bridge.micPreview.onLevel === 'function') {
          on(bridge.micPreview.onLevel(guarded(function (level) {
            if (!checking) return;
            levels.shift();
            levels.push(level);
            paintLevels();
          })));
        }
        if (typeof bridge.micPreview.onError === 'function') {
          on(bridge.micPreview.onError(guarded(function (message) {
            stopMicCheck();
            micError.innerHTML = lib.notice(message, true);
          })));
        }
      }

      micButton.addEventListener('click', guarded(function () {
        if (checking) stopMicCheck();
        else startMicCheck();
      }));

      micSelect.addEventListener('change', guarded(function () {
        deviceId = micSelect.value;
        micError.innerHTML = '';
        if (checking) startMicCheck();
        if (bridge.config && typeof bridge.config.set === 'function') {
          bridge.config.set({ audio: { deviceId: deviceId } }).catch(log);
        }
      }));

      // Minimised or covered: nobody is looking at the bars, so let go.
      function onVisibilityChange() {
        if (doc.hidden) stopMicCheck();
      }
      doc.addEventListener('visibilitychange', onVisibilityChange);
      on(function () { doc.removeEventListener('visibilitychange', onVisibilityChange); });

      if (bridge.mics && typeof bridge.mics.list === 'function') {
        bridge.mics.list().then(guarded(paintMics)).catch(guarded(function (error) {
          log(error);
          paintMics([]);
          micError.innerHTML = lib.notice(lib.ipcErrorMessage(error), true);
        }));
        if (typeof bridge.mics.onDeviceChange === 'function') {
          on(bridge.mics.onDeviceChange(guarded(paintMics)));
        }
      }

      /* --- languages ------------------------------------------------------- */

      var langsEl = root.querySelector('[data-langs]');
      var languages = ALL_LANGUAGES.slice();

      /* Changes the chips that are there instead of replacing them, so they
         fade and keep keyboard focus. */
      function paintLanguages(enabled) {
        languages = enabled.slice();
        var chips = langsEl.querySelectorAll ? langsEl.querySelectorAll('.chip') : [];
        for (var i = 0; i < chips.length; i++) {
          chips[i].setAttribute('aria-pressed', String(enabled.indexOf(chips[i].getAttribute('lang')) !== -1));
        }
      }

      langsEl.addEventListener('click', guarded(function (event) {
        var chip = event.target.closest('.chip');
        if (!chip || !bridge.config) return;
        var code = chip.getAttribute('lang');
        var before = languages;
        var next = before.indexOf(code) === -1
          ? before.concat([code])
          : before.filter(function (c) { return c !== code; });
        if (next.length === 0) {
          lib.toast(doc, 'Keep at least one language on');
          return;
        }
        paintLanguages(next);
        bridge.config.set({ asr: { languages: next } }).catch(guarded(function () { paintLanguages(before); }));
      }));

      /* --- what is saved --------------------------------------------------- */

      function paintConfig(config) {
        if (!rebinding) chordEl.innerHTML = lib.chordHtml(config.hotkey.chord);
        paintLanguages(config.asr.languages);
        var saved = config.audio.deviceId || (micSelect.options[0] && micSelect.options[0].value) || null;
        if (saved === deviceId) return;
        deviceId = saved;
        micSelect.value = saved;
        if (checking) startMicCheck();
      }

      if (bridge.config && typeof bridge.config.get === 'function') {
        bridge.config.get().then(guarded(paintConfig)).catch(log);
        if (typeof bridge.config.onChange === 'function') {
          on(bridge.config.onChange(guarded(paintConfig)));
        }
      }

      return function teardown() {
        stopMicCheck();
        disposed = true;
        for (var i = 0; i < unsubscribers.length; i++) unsubscribers[i]();
      };
    }
  };
});
