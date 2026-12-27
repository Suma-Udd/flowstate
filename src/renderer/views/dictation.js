/* ==========================================================================
   Home: today's words on the dot display, the shortcut, and what you said last.

   The display follows a real dictation while the window is open: it turns into
   your voice, sweeps while the text is cleaned up, then counts up. Opening this
   screen never opens the microphone. The microphone test lives in Settings.

   html() paints from the fixture when there is no bridge, which is what the
   tests and a page opened in a plain browser see. With a bridge the numbers
   and the list start empty instead, so made-up text is never on screen.
   ========================================================================== */

(function (root, factory) {
  'use strict';
  var api = factory();
  if (typeof module === 'object' && module && module.exports) module.exports = api;
  else (root.FlowViews = root.FlowViews || {}).dictation = api;
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  var RECENT = 4;
  var HEADLINE = { listening: 'Listening', thinking: 'Cleaning up', pasting: 'Pasting' };
  var DISPLAY = { listening: 'voice', thinking: 'thinking' };
  var MIC_IDLE = ['Mic only when you talk', 'It closes about 30 seconds after you let go'];
  var MIC_LIVE = ['Mic is on', 'Let go of the keys to stop'];
  var DOWNLOADING = { downloading: 'Getting the speech model', verifying: 'Checking the speech model', installing: 'Unpacking the speech model' };

  function headlineHtml(esc, text) {
    return '<span>' + esc(text) + '</span>';
  }

  function factHtml(esc, name, fact) {
    return '<div data-fact="' + name + '"><b>' + esc(fact[0]) + '</b><span>' + esc(fact[1]) + '</span></div>';
  }

  function micFact(lib, label, languages) {
    return [label || 'Windows default mic', languages.map(lib.langLabel).join(', ')];
  }

  function privacyFact(cleanupOn) {
    return ['Speech stays on this PC', cleanupOn
      ? 'Only the text goes out for cleanup'
      : 'Nothing goes out'];
  }

  function recentHtml(lib, entries, newId) {
    var esc = lib.esc;
    if (!entries || entries.length === 0) {
      return lib.emptyState('mic', 'No dictations yet',
        'Hold your keys in any app and start talking. What you say shows up here.', null);
    }
    return '<ul class="list" data-recent>' + entries.map(function (entry) {
      return '<li class="list-item' + (newId && entry.id === newId ? ' is-new' : '') + '">'
        + '<div>'
        + '<p class="list-title clamp-2" lang="' + esc(entry.lang) + '">' + esc(entry.text) + '</p>'
        + '<p class="list-meta">'
        + '<time datetime="' + esc(entry.at) + '">' + esc(entry.relative || lib.when(entry.at)) + '</time>'
        + (entry.app && entry.app.label ? '<span>' + esc(entry.app.label) + '</span>' : '')
        + '<span>' + lib.count(entry.words || 0, 'word', 'words') + '</span>'
        + '</p>'
        + '</div>'
        + '<button type="button" class="btn-icon" data-action="copy" aria-label="Copy">'
        + lib.icon('copy') + '</button>'
        + '</li>';
    }).join('') + '</ul>';
  }

  return {
    fixture: 'dictation',

    html: function (ctx, d) {
      var lib = ctx.lib;
      var esc = lib.esc;
      var live = Boolean(ctx.bridge && ctx.bridge.history);
      var mic = d.microphones.filter(function (m) { return m.deviceId === d.selectedDeviceId; })[0];
      var languages = d.languages.filter(function (l) { return l.enabled; })
        .map(function (l) { return l.code; });

      return ''
        + '<div class="stage"><canvas data-dots role="img" aria-label="Words dictated today"></canvas></div>'

        + '<section class="say">'
        + '<div>'
        + '<h1 class="page-title"><span class="visually-hidden" data-words>0</span> <span data-headline>'
        + headlineHtml(esc, 'words today') + '</span></h1>'
        + '<div class="chord"><span>Hold</span><span class="chord" data-chord>' + lib.chordHtml(d.hotkey.chord)
        + '</span><span>and talk, in any app</span></div>'
        + '</div>'
        + '<button type="button" class="btn is-primary is-large" data-test-run>Try it</button>'
        + '</section>'

        + '<div class="home-notices" aria-live="polite">'
        + '<div data-model-notice></div>'
        + '<div data-test-notice></div>'
        + '</div>'

        + '<section class="facts" aria-label="Status">'
        + factHtml(esc, 'state', MIC_IDLE)
        + factHtml(esc, 'mic', live ? ['Microphone', ''] : micFact(lib, mic && mic.label, languages))
        + factHtml(esc, 'privacy', privacyFact(true))
        + '</section>'

        + '<section>'
        + '<div class="section-head"><h2 class="section-title">Recent</h2>'
        + '<a class="btn is-quiet" href="#/history">See all</a></div>'
        + '<div data-recent-wrap>' + (live ? '' : recentHtml(lib, d.recent.slice(0, RECENT))) + '</div>'
        + '</section>';
    },

    mount: function (root, ctx, d) {
      var lib = ctx.lib;
      var esc = lib.esc;
      var bridge = ctx.bridge;
      var canvas = root.querySelector('[data-dots]');
      var display = ctx.dots ? ctx.dots.create(canvas) : null;
      var disposed = false;
      var unsubscribers = [];
      var recent = d.recent.slice(0, RECENT);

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

      function setFact(name, fact) {
        root.querySelector('[data-fact="' + name + '"]').innerHTML =
          '<b>' + esc(fact[0]) + '</b><span>' + esc(fact[1]) + '</span>';
      }

      /* --- the display ---------------------------------------------------- */

      var headline = root.querySelector('[data-headline]');
      var state = 'idle';

      function setWords(words) {
        if (display) display.setNumber(words);
        root.querySelector('[data-words]').textContent = lib.num(words);
        canvas.setAttribute('aria-label', lib.count(words, 'word', 'words') + ' dictated today');
      }

      function paintState(event) {
        var next = HEADLINE[event && event.state] ? event.state : 'idle';
        if (next === state) return;
        state = next;
        if (display) display.setMode(DISPLAY[state] || 'number');
        headline.innerHTML = headlineHtml(esc, HEADLINE[state] || 'words today');
        setFact('state', state === 'listening' ? MIC_LIVE : MIC_IDLE);
      }

      function refreshWords() {
        if (!bridge.insights || typeof bridge.insights.summary !== 'function') return;
        bridge.insights.summary('today').then(guarded(function (summary) {
          setWords(summary.words.period);
        })).catch(log);
      }

      /* --- recent ---------------------------------------------------------- */

      var recentWrap = root.querySelector('[data-recent-wrap]');

      function refreshRecent(isNew) {
        if (!bridge.history || typeof bridge.history.recent !== 'function') return;
        bridge.history.recent(RECENT).then(guarded(function (entries) {
          var before = recent[0] && recent[0].id;
          recent = entries;
          var first = entries[0] && entries[0].id;
          recentWrap.innerHTML = recentHtml(lib, entries, isNew && first !== before ? first : null);
        })).catch(guarded(function (error) {
          log(error);
          recentWrap.innerHTML = lib.emptyState('alert', 'Your dictations could not be loaded',
            lib.ipcErrorMessage(error), null);
        }));
      }

      recentWrap.addEventListener('click', guarded(function (event) {
        var button = event.target.closest('[data-action="copy"]');
        if (!button) return;
        var items = recentWrap.querySelectorAll('.list-item');
        var index = Array.prototype.indexOf.call(items, button.closest('.list-item'));
        if (recent[index]) void lib.copyText(button, recent[index].text);
      }));

      if (!bridge) {
        setWords(d.wordsToday || 0);
        return teardown;
      }

      if (bridge.dictation) {
        if (typeof bridge.dictation.onStateChange === 'function') {
          on(bridge.dictation.onStateChange(guarded(paintState)));
        }
        if (display && typeof bridge.dictation.onLevel === 'function') {
          on(bridge.dictation.onLevel(guarded(display.push)));
        }
        if (typeof bridge.dictation.onResult === 'function') {
          on(bridge.dictation.onResult(guarded(function (result) {
            refreshWords();
            refreshRecent(true);
            /* The words were heard but did not land. The pill is gone in three
               seconds, so this is where it says why. The text is not lost, it
               is on the clipboard. */
            if (result && result.injection && result.injection.ok === false) {
              showNotice(result.injection.message || 'That could not be pasted.', true);
            } else showNotice('');
          })));
        }
      }
      refreshWords();
      refreshRecent(false);

      /* --- try it: five seconds, shown here, never pasted ------------------ */

      var testButton = root.querySelector('[data-test-run]');
      var testNotice = root.querySelector('[data-test-notice]');

      function showNotice(text, isError) {
        testNotice.innerHTML = text ? lib.notice(text, isError) : '';
      }

      function setTesting(active) {
        testButton.disabled = active;
        testButton.textContent = active ? 'Say something' : 'Try it';
      }

      if (bridge.dictation && typeof bridge.dictation.testRun === 'function') {
        testButton.addEventListener('click', guarded(function () {
          setTesting(true);
          showNotice('');
          bridge.dictation.testRun().then(guarded(function (result) {
            setTesting(false);
            showNotice('Heard: "' + result.text + '"');
          }), guarded(function (error) {
            setTesting(false);
            showNotice(lib.ipcErrorMessage(error), true);
          }));
        }));
      }

      /* --- speech model: only worth a line when it is not ready ------------ */

      var modelNotice = root.querySelector('[data-model-notice]');

      function paintModel(model) {
        var busy = DOWNLOADING[model.phase];
        modelNotice.innerHTML = busy
          ? '<div class="notice">' + lib.icon('download') + '<p>' + busy
            + (Number.isFinite(model.percent) ? ', ' + Math.round(model.percent) + '%' : '') + '</p></div>'
          : lib.modelNoticeHtml(model,
              '<button type="button" class="btn" data-action="download">Download</button>');
      }

      if (bridge.model && typeof bridge.model.status === 'function') {
        bridge.model.status().then(guarded(paintModel)).catch(log);
        if (typeof bridge.model.onProgress === 'function') {
          on(bridge.model.onProgress(guarded(paintModel)));
        }
        modelNotice.addEventListener('click', guarded(function (event) {
          if (!event.target.closest('[data-action="download"]')) return;
          bridge.model.download().catch(function () {
            /* onProgress carries the failure into the notice. */
          });
        }));
      }

      /* --- shortcut, microphone, languages, cleanup ------------------------ */

      var config = null;
      var mics = [];

      function paintConfig() {
        if (!config) return;
        root.querySelector('[data-chord]').innerHTML = lib.chordHtml(config.hotkey.chord);
        var chosen = mics.filter(function (m) { return m.deviceId === config.audio.deviceId; })[0];
        setFact('mic', micFact(lib, chosen && chosen.label, config.asr.languages));
        setFact('privacy', privacyFact(Boolean(config.llm && config.llm.enabled
          && config.llm.apiKeyConfigured !== false)));
      }

      if (bridge.config && typeof bridge.config.get === 'function') {
        var gotConfig = guarded(function (next) { config = next; paintConfig(); });
        bridge.config.get().then(gotConfig).catch(log);
        if (typeof bridge.config.onChange === 'function') on(bridge.config.onChange(gotConfig));
      }

      if (bridge.mics && typeof bridge.mics.list === 'function') {
        var gotMics = guarded(function (list) { mics = list; paintConfig(); });
        bridge.mics.list().then(gotMics).catch(log);
        if (typeof bridge.mics.onDeviceChange === 'function') on(bridge.mics.onDeviceChange(gotMics));
      }

      function teardown() {
        disposed = true;
        if (display) display.destroy();
        for (var i = 0; i < unsubscribers.length; i++) unsubscribers[i]();
      }

      return teardown;
    }
  };
});
