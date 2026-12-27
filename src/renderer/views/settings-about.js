/* ==========================================================================
   Settings, More: the extras, updates, the setup, and what to send when
   something is wrong. `app.version()` has no side effects, so it runs on every
   mount. `app.diagnostics()` is the one call that touches the clipboard.
   ========================================================================== */

(function (root, factory) {
  'use strict';
  var api = factory();
  if (typeof module === 'object' && module && module.exports) module.exports = api;
  else (root.FlowViews = root.FlowViews || {})['settings-about'] = api;
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  var EXTRAS = [
    ['Snippets', 'Say a few words, paste a longer text.', '/snippets'],
    ['Scratchpad', 'A blank page to talk into.', '/scratchpad'],
    ['Insights', 'How much you talk, and where.', '/insights']
  ];

  var STAMP = new Intl.DateTimeFormat('en-GB', {
    day: '2-digit', month: 'short', hour: '2-digit', minute: '2-digit'
  });

  /* The card in the corner announces an update. This answers "am I up to
     date?" when someone asks. */
  function updateLine(state) {
    switch (state && state.phase) {
      case 'checking': return 'Checking…';
      case 'up-to-date': return 'You have the latest version.';
      case 'available': return 'Version ' + state.version + ' is ready to install.';
      case 'downloading': return 'Downloading version ' + state.version + '…';
      case 'verifying': return 'Checking the download…';
      case 'installing': return 'Installing. Flowstate restarts by itself.';
      case 'error': return state.error || 'The update check failed.';
      default: return '';
    }
  }

  function versionsHtml(esc, a) {
    return [
      ['Speech model', a.modelVersion],
      ['sherpa-onnx', a.sherpaVersion],
      ['Tauri', a.tauriVersion],
      ['WebView2', a.webviewVersion],
      ['PC', a.platform],
      ['Settings file', a.configLocation],
      ['Logs', a.logLocation]
    ].map(function (fact) {
      return '<div><dt>' + fact[0] + '</dt><dd>' + esc(fact[1]) + '</dd></div>';
    }).join('');
  }

  function errorsHtml(esc, errors) {
    if (errors.length === 0) return '<li class="dim">Nothing went wrong since Flowstate started.</li>';
    return errors.map(function (error) {
      return '<li><time datetime="' + esc(error.at) + '">' + esc(STAMP.format(new Date(error.at)))
        + '</time><span>' + esc(error.message) + '</span></li>';
    }).join('');
  }

  function button(action, label) {
    return '<button type="button" class="btn" data-action="' + action + '">' + label + '</button>';
  }

  return {
    fixture: 'settings',

    html: function (ctx, s) {
      var lib = ctx.lib;
      var esc = lib.esc;
      var a = s.about;

      return lib.pageHead('Settings', 'Changes save on their own.')
        + ctx.tabs('/settings/about')
        + '<section class="rows" aria-label="More">'
        + EXTRAS.map(function (extra) {
            return lib.row(extra[0], null, extra[1], '<a class="btn" href="#' + extra[2] + '">Open</a>');
          }).join('')
        + '<div class="row"><div class="row-main"><p class="row-label">Updates</p>'
        + '<p class="row-hint" data-update-line aria-live="polite">You have version '
        + '<span data-app-version>' + esc(a.appVersion) + '</span>.</p></div>'
        + '<div class="row-action">' + button('check-updates', 'Check now') + '</div></div>'
        + lib.row('Setup', null, 'Go through the first steps again.', button('run-setup', 'Run setup'))
        + lib.row('Something wrong?', null, 'Copies versions and recent errors. Never your key or your text.',
            '<button type="button" class="btn is-quiet" data-action="open-logs">Open logs</button>'
            + button('copy-diagnostics', 'Copy report'))
        + '</section>'

        + '<section class="card">'
        + '<div class="card-head"><h2 class="card-title">Recent errors</h2>'
        + '<span class="card-meta" data-errors-count>' + lib.count(a.recentErrors.length, 'error', 'errors')
        + ' in 7 days</span></div>'
        + '<ul class="error-log" data-errors>' + errorsHtml(esc, a.recentErrors) + '</ul>'
        + '</section>'

        + '<section class="card">'
        + '<div class="card-head"><h2 class="card-title">What it runs on</h2></div>'
        + '<dl class="versions" data-versions>' + versionsHtml(esc, a) + '</dl>'
        + '<div class="btn-row is-spaced" data-docs>'
        /* Buttons, not links: main opens these in the browser. */
        + a.docs.map(function (link) {
            return '<button type="button" class="btn is-quiet" data-doc-key="' + esc(link.target) + '">'
              + esc(link.label) + '</button>';
          }).join('')
        + '</div>'
        + '<p class="card-note">Free and open source under the MIT license. Made by Sumayer.</p>'
        + '</section>';
    },

    mount: function (root, ctx) {
      var lib = ctx.lib;
      var esc = lib.esc;
      var bridge = ctx.bridge;
      var doc = root.ownerDocument;
      var disposed = false;
      var offUpdate = null;

      if (!bridge || !bridge.app) return function () {};

      function guarded(fn) {
        return function () {
          if (!disposed) fn.apply(null, arguments);
        };
      }

      function fail(error) {
        lib.toast(doc, lib.ipcErrorMessage(error), { ms: 4000 });
      }

      function paintVersions(data) {
        var version = root.querySelector('[data-app-version]');
        if (version) version.textContent = data.appVersion;
        root.querySelector('[data-versions]').innerHTML = versionsHtml(esc, data);
        var errors = data.recentErrors || [];
        root.querySelector('[data-errors]').innerHTML = errorsHtml(esc, errors);
        root.querySelector('[data-errors-count]').textContent =
          lib.count(errors.length, 'error', 'errors') + ' in 7 days';
      }

      if (typeof bridge.app.version === 'function') {
        bridge.app.version().then(guarded(paintVersions)).catch(function (error) {
          if (typeof console !== 'undefined' && console.error) console.error(error);
        });
      }

      var line = root.querySelector('[data-update-line]');
      var checkButton = root.querySelector('[data-action="check-updates"]');

      function paintUpdate(state) {
        var text = updateLine(state);
        if (text) line.textContent = text;
        checkButton.disabled = Boolean(state && state.phase === 'checking');
      }

      if (bridge.update && typeof bridge.update.onChange === 'function') {
        offUpdate = bridge.update.onChange(guarded(paintUpdate));
      }

      var ACTIONS = {
        'check-updates': function () {
          paintUpdate({ phase: 'checking' });
          return bridge.update.check().then(guarded(paintUpdate), guarded(function (error) {
            paintUpdate({ phase: 'error', error: lib.ipcErrorMessage(error) });
          }));
        },
        'run-setup': function () { return ctx.navigate('/welcome'); },
        'open-logs': function () { return bridge.app.openLogs(); },
        'copy-diagnostics': function () {
          return bridge.app.diagnostics().then(guarded(function (data) {
            paintVersions(data);
            lib.toast(doc, 'Report copied');
          }));
        }
      };

      root.addEventListener('click', guarded(function (event) {
        var target = event.target.closest('[data-action], [data-doc-key]');
        if (!target) return;
        var key = target.getAttribute('data-doc-key');
        if (key) bridge.app.openDoc(key).catch(fail);
        else ACTIONS[target.getAttribute('data-action')]().catch(fail);
      }));

      return function teardown() {
        disposed = true;
        if (typeof offUpdate === 'function') offUpdate();
      };
    }
  };
});
