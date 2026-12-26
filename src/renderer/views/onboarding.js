/* ==========================================================================
   First-run setup: six short steps, one thing on screen at a time, all
   skippable, all reachable again from Settings.

     welcome, speech model, microphone, shortcut, cleanup, try it

   The model download starts by itself on step two, because it is the one slow
   thing and everything after it can happen while it runs. The microphone is
   open on step three only.

   Nothing here is a new capability. It is the existing bridge (model, mics,
   micPreview, hotkey, config, llm) in a friendlier order.
   ========================================================================== */

(function (root, factory) {
  'use strict';
  var api = factory();
  if (typeof module === 'object' && module && module.exports) module.exports = api;
  else (root.FlowViews = root.FlowViews || {}).onboarding = api;
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  var STEPS = [
    { key: 'welcome', label: 'Welcome' },
    { key: 'model', label: 'Speech model' },
    { key: 'mic', label: 'Microphone' },
    { key: 'hotkey', label: 'Shortcut' },
    { key: 'cleanup', label: 'Cleanup' },
    { key: 'try', label: 'Try it' }
  ];

  var BAR_COUNT = 40;
  var DOT_COUNT = 40;
  var HEARD_LEVEL = 0.18;

  function stepsHtml(esc, index) {
    return STEPS.map(function (step, i) {
      return '<li class="onb-step' + (i === index ? ' is-current' : '') + (i < index ? ' is-done' : '') + '"'
        + (i === index ? ' aria-current="step"' : '') + '>'
        + '<span class="visually-hidden">' + esc(step.label) + '</span></li>';
    }).join('');
  }

  /* --- one function per step, each returning { html, mount(root, api) } --- */

  function welcomeStep() {
    return {
      html: function () {
        return '<h1 class="onb-title">Talk. It types.</h1>'
          + '<p class="onb-lead">Hold two keys, say what you want to write, let go. It lands wherever your cursor is.</p>'
          + '<p class="onb-lead">Your voice never leaves this PC.</p>';
      },
      next: 'Get started'
    };
  }

  function modelStep(ctx) {
    return {
      html: function () {
        var dots = '';
        for (var i = 0; i < DOT_COUNT; i++) dots += '<i></i>';
        return '<p class="dots-num onb-percent" aria-hidden="true" data-model-percent>0%</p>'
          + '<h1 class="onb-title">Getting the speech model</h1>'
          + '<progress class="visually-hidden" data-progress max="100" value="0" aria-label="Download">0%</progress>'
          + '<div class="onb-dots" aria-hidden="true" data-dots>' + dots + '</div>'
          + '<p class="onb-lead" data-model-detail aria-live="polite">Checking this PC.</p>'
          + '<div data-model-error aria-live="polite"></div>'
          + '<div class="btn-row">'
          + '<button type="button" class="btn" data-action="model-retry" hidden>Try again</button>'
          + '<button type="button" class="btn" data-action="model-pause" hidden>Pause</button>'
          + '</div>';
      },
      mount: function (root) {
        var bridge = ctx.bridge;
        var bar = root.querySelector('[data-progress]');
        var percentEl = root.querySelector('[data-model-percent]');
        var detail = root.querySelector('[data-model-detail]');
        var errorEl = root.querySelector('[data-model-error]');
        var retry = root.querySelector('[data-action="model-retry"]');
        var pause = root.querySelector('[data-action="model-pause"]');
        var dots = root.querySelectorAll('[data-dots] i');

        var KEEP_GOING = 'One download, about 490 MB. You can keep going while it runs.';
        var COPY = {
          checking: 'Checking this PC.',
          missing: KEEP_GOING,
          corrupt: 'The copy on this PC was damaged. Getting a fresh one.',
          downloading: KEEP_GOING,
          verifying: 'Making sure the download is complete.',
          installing: 'Unpacking. Almost there.',
          cancelled: 'Paused. What you have so far is kept.',
          error: 'The download did not finish.',
          ready: 'Done. It stays on this PC.'
        };

        function paintModel(status) {
          var phase = COPY[status && status.phase] ? status.phase : 'error';
          var percent = phase === 'ready' ? 100
            : Math.round(Math.max(0, Math.min(100, Number(status && status.percent) || 0)));
          bar.value = percent;
          percentEl.textContent = percent + '%';
          for (var i = 0; i < dots.length; i++) {
            dots[i].className = i < Math.round(percent / 100 * dots.length) ? 'is-on' : '';
          }
          if (detail.textContent !== COPY[phase]) detail.textContent = COPY[phase];
          errorEl.innerHTML = status && status.error ? ctx.lib.notice(status.error, true) : '';
          retry.hidden = !(phase === 'error' || phase === 'cancelled');
          retry.textContent = phase === 'cancelled' ? 'Resume' : 'Try again';
          pause.hidden = phase !== 'downloading';
        }

        function start() {
          retry.disabled = true;
          Promise.resolve(bridge.model.download()).then(function (status) {
            if (status) paintModel(status);
          }, function (error) {
            paintModel({ phase: 'error', error: ctx.lib.ipcErrorMessage(error) });
          }).then(function () { retry.disabled = false; });
        }

        retry.addEventListener('click', start);
        pause.addEventListener('click', function () { bridge.model.cancelDownload(); });

        var off = bridge.model.onProgress(paintModel);
        bridge.model.status().then(function (status) {
          paintModel(status);
          if (status.phase !== 'ready' && status.phase !== 'downloading'
              && status.phase !== 'verifying' && status.phase !== 'installing') {
            start();
          }
        }, function (error) {
          paintModel({ phase: 'error', error: ctx.lib.ipcErrorMessage(error) });
        });

        return function () { if (typeof off === 'function') off(); };
      },
      next: 'Next'
    };
  }

  function micStep(ctx) {
    var esc = ctx.lib.esc;
    return {
      html: function () {
        var bars = '';
        for (var i = 0; i < BAR_COUNT; i++) bars += '<span class="meter-bar"></span>';
        return ''
          + '<h1 class="onb-title">Say something</h1>'
          + '<p class="onb-lead">If the bars move, your mic works. It turns off again when you leave this step.</p>'
          + '<div class="meter" role="img" aria-label="How loud your microphone hears you">' + bars + '</div>'
          + '<div class="cluster">'
          + '<select class="select" aria-label="Microphone" data-mic-select><option>Looking for microphones</option></select>'
          + '<p class="onb-hint" data-heard aria-live="polite"></p>'
          + '</div>'
          + '<div data-mic-error aria-live="polite"></div>';
      },
      mount: function (root) {
        var bridge = ctx.bridge;
        var select = root.querySelector('[data-mic-select]');
        var bars = root.querySelectorAll('.meter-bar');
        var heard = root.querySelector('[data-heard]');
        var errorEl = root.querySelector('[data-mic-error]');
        var levels = new Array(BAR_COUNT).fill(0);
        var sawVoice = false;
        var current = null;
        var unsubscribers = [];

        function paint() {
          for (var i = 0; i < bars.length; i++) bars[i].style.setProperty('--level', String(Math.max(0.06, levels[i])));
        }
        paint();

        function begin(deviceId) {
          errorEl.innerHTML = '';
          levels.fill(0);
          paint();
          bridge.micPreview.start(deviceId).catch(function () { /* onError reports it */ });
        }

        unsubscribers.push(bridge.micPreview.onLevel(function (level) {
          levels.shift();
          levels.push(level);
          paint();
          if (!sawVoice && level >= HEARD_LEVEL) {
            sawVoice = true;
            heard.textContent = 'Got it, that works.';
          }
        }));
        unsubscribers.push(bridge.micPreview.onError(function (message) {
          errorEl.innerHTML = ctx.lib.notice(
            message + ' If Windows asked for microphone access, allow it and try again.', true);
        }));

        function paintMics(mics) {
          select.innerHTML = mics.length === 0
            ? '<option value="" disabled selected>No microphone found</option>'
            : mics.map(function (mic) {
                return '<option value="' + esc(mic.deviceId) + '"' + (mic.deviceId === current ? ' selected' : '')
                  + '>' + esc(mic.label) + (mic.isDefault ? ' (Windows default)' : '') + '</option>';
              }).join('');
        }

        select.addEventListener('change', function () {
          current = select.value;
          bridge.config.set({ audio: { deviceId: current } }).catch(function () {});
          begin(current);
        });

        bridge.config.get().then(function (config) {
          current = config.audio.deviceId;
          return bridge.mics.list();
        }).then(function (mics) {
          paintMics(mics);
          if (mics.length > 0) {
            var selected = mics.filter(function (m) { return m.deviceId === current; })[0] || mics[0];
            current = selected.deviceId;
            select.value = current;
            begin(current);
          }
        }).catch(function (error) {
          errorEl.innerHTML = ctx.lib.notice(ctx.lib.ipcErrorMessage(error), true);
        });

        unsubscribers.push(bridge.mics.onDeviceChange(paintMics));

        return function () {
          for (var i = 0; i < unsubscribers.length; i++) {
            if (typeof unsubscribers[i] === 'function') unsubscribers[i]();
          }
          bridge.micPreview.stop().catch(function () {});
        };
      },
      next: 'Next'
    };
  }

  function hotkeyStep(ctx) {
    return {
      html: function () {
        return '<div class="chord onb-chord" data-chord></div>'
          + '<h1 class="onb-title">Hold these to talk</h1>'
          + '<p class="onb-lead" data-hotkey-hint aria-live="polite">Let go when you\'re done. A quick tap does nothing, so you can\'t mess it up.</p>'
          + '<div class="btn-row"><button type="button" class="btn" data-action="change-shortcut">'
          + '<span data-label>Use other keys</span></button></div>';
      },
      mount: function (root) {
        var bridge = ctx.bridge;
        var chordEl = root.querySelector('[data-chord]');
        var hint = root.querySelector('[data-hotkey-hint]');
        var button = root.querySelector('[data-action="change-shortcut"]');
        var label = root.querySelector('[data-label]');
        var normal = hint.textContent;
        var rebinding = false;

        function paintChord(chord) { chordEl.innerHTML = ctx.lib.chordHtml(chord); }
        function setRebinding(active) {
          rebinding = active;
          label.textContent = active ? 'Cancel' : 'Use other keys';
          hint.textContent = active ? 'Hold the keys you want, then let go.' : normal;
          hint.className = 'onb-lead';
        }

        bridge.hotkey.get().then(function (value) { paintChord(value.chord); }, function () {
          paintChord(['Ctrl', 'Meta']);
        });

        var off = bridge.hotkey.onRebindResult(function (result) {
          setRebinding(false);
          if (result.status === 'accepted') paintChord(result.chord);
          else if (result.status === 'rejected') {
            hint.textContent = result.reason || 'Those keys can\'t be used.';
            hint.className = 'onb-lead onb-hint is-danger';
          }
        });

        button.addEventListener('click', function () {
          if (rebinding) {
            bridge.hotkey.cancelRebind().catch(function () {});
            setRebinding(false);
            return;
          }
          bridge.hotkey.startRebind().then(function () { setRebinding(true); }, function (error) {
            hint.textContent = ctx.lib.ipcErrorMessage(error);
            hint.className = 'onb-lead onb-hint is-danger';
          });
        });

        return function () {
          if (typeof off === 'function') off();
          if (rebinding) bridge.hotkey.cancelRebind().catch(function () {});
        };
      },
      next: 'Next'
    };
  }

  function cleanupStep(ctx) {
    return {
      html: function () {
        var provider = ctx.views && ctx.views['cleanup-provider'];
        return ''
          + '<h1 class="onb-title">Want cleaner text?</h1>'
          + '<p class="onb-lead">Add a key and a small AI fixes punctuation and filler words. Skip it and you get your exact words.</p>'
          + '<div data-provider-slot>' + (provider ? provider.shell() : '') + '</div>';
      },
      mount: function (root) {
        var provider = ctx.views && ctx.views['cleanup-provider'];
        var slot = root.querySelector('[data-provider-slot]');
        return provider ? provider.mount(slot, ctx) : function () {};
      },
      next: 'Next',
      skip: 'Skip this'
    };
  }

  function tryStep(ctx) {
    return {
      html: function () {
        return '<h1 class="onb-title">You\'re set</h1>'
          + '<p class="onb-lead">Try it here: hold <span data-try-chord></span>, say a sentence, let go.</p>'
          + '<textarea class="textarea" rows="3" aria-label="Practice box" data-try placeholder="Your words land here"></textarea>'
          + '<div data-try-status aria-live="polite"></div>'
          + '<div class="rows">' + ctx.lib.row('Start with Windows', null, 'Waits in the tray. You can change this later.',
              ctx.lib.toggle('onb-autostart', 'Start with Windows', true)) + '</div>';
      },
      mount: function (root) {
        var bridge = ctx.bridge;
        var area = root.querySelector('[data-try]');
        var status = root.querySelector('[data-try-status]');
        var chordSlot = root.querySelector('[data-try-chord]');
        var auto = root.querySelector('#onb-autostart');

        bridge.hotkey.get().then(function (value) {
          chordSlot.innerHTML = ctx.lib.chordHtml(value.chord);
        }, function () {});

        bridge.config.get().then(function (config) {
          auto.checked = config.system.autostart !== false;
        }).catch(function () {});
        auto.addEventListener('change', function () {
          bridge.config.set({ system: { autostart: auto.checked } }).catch(function () {
            auto.checked = !auto.checked;
          });
        });

        var offResult = bridge.dictation.onResult(function () {
          status.innerHTML = ctx.lib.notice('That\'s it. This works in every app.');
        });

        // Dictation pastes with Ctrl+V into whatever has focus, so the box
        // just needs focus. Nothing special is wired to it.
        setTimeout(function () { area.focus(); }, 50);

        function paintWaiting(modelStatus) {
          if (modelStatus && modelStatus.phase === 'ready') {
            if (status.getAttribute('data-waiting') === 'true') {
              status.removeAttribute('data-waiting');
              status.innerHTML = '';
            }
            return;
          }
          status.setAttribute('data-waiting', 'true');
          status.innerHTML = '<div class="notice">' + ctx.lib.icon('download')
            + '<p>The speech model is still on its way' + (modelStatus && modelStatus.percent
              ? ', ' + Math.round(modelStatus.percent) + '%' : '')
            + '. You can talk as soon as it\'s done.</p></div>';
        }
        var offModel = bridge.model.onProgress(paintWaiting);
        bridge.model.status().then(paintWaiting, function () {});

        return function () {
          if (typeof offResult === 'function') offResult();
          if (typeof offModel === 'function') offModel();
        };
      },
      next: 'Start using it'
    };
  }

  function buildSteps(ctx) {
    return [welcomeStep(ctx), modelStep(ctx), micStep(ctx), hotkeyStep(ctx), cleanupStep(ctx), tryStep(ctx)];
  }

  return {
    STEPS: STEPS,
    html: function (ctx) {
      return '<div class="onb" data-onboarding>'
        + '<div class="onb-scroll"><section class="onb-card" data-onb-card></section></div>'
        + '<footer class="onb-foot">'
        + '<div class="btn-row">'
        + '<button type="button" class="btn" data-action="back" hidden>Back</button>'
        + '<button type="button" class="btn is-quiet" data-action="skip-all">Skip setup</button>'
        + '</div>'
        + '<ol class="onb-steps" aria-label="Setup progress" data-onb-steps>' + stepsHtml(ctx.lib.esc, 0) + '</ol>'
        + '<div class="btn-row">'
        + '<button type="button" class="btn is-quiet" data-action="skip-step" hidden></button>'
        + '<button type="button" class="btn is-primary" data-action="next">Get started</button>'
        + '</div>'
        + '</footer>'
        + '</div>';
    },

    mount: function (root, ctx) {
      var bridge = ctx.bridge;
      var steps = buildSteps(ctx);
      var index = 0;
      var teardownStep = null;
      var disposed = false;

      var card = root.querySelector('[data-onb-card]');
      var pips = root.querySelectorAll('.onb-step');
      var back = root.querySelector('[data-action="back"]');
      var next = root.querySelector('[data-action="next"]');
      var skipStep = root.querySelector('[data-action="skip-step"]');

      if (!bridge) {
        card.innerHTML = '<p class="onb-lead">Setup needs the desktop app.</p>';
        return function () {};
      }

      function leaveStep() {
        if (typeof teardownStep === 'function') {
          try { teardownStep(); } catch (error) { /* a step's cleanup must not trap the user */ }
        }
        teardownStep = null;
      }

      function show(i) {
        leaveStep();
        var from = index;
        index = Math.max(0, Math.min(steps.length - 1, i));
        var step = steps[index];
        for (var p = 0; p < pips.length; p++) {
          pips[p].className = 'onb-step' + (p === index ? ' is-current' : '') + (p < index ? ' is-done' : '');
          if (p === index) pips[p].setAttribute('aria-current', 'step');
          else pips[p].removeAttribute('aria-current');
        }
        card.setAttribute('data-dir', index < from ? 'back' : 'forward');
        card.innerHTML = step.html();
        back.hidden = index === 0;
        next.textContent = step.next;
        skipStep.hidden = !step.skip;
        if (step.skip) skipStep.textContent = step.skip;
        if (typeof step.mount === 'function') teardownStep = step.mount(card) || null;
        var heading = card.querySelector('h1');
        if (heading && typeof heading.focus === 'function') { heading.setAttribute('tabindex', '-1'); heading.focus({ preventScroll: true }); }
      }

      function finish() {
        bridge.config.set({ onboarding: { completed: true } }).catch(function () {}).then(function () {
          if (!disposed) ctx.navigate('/dictation');
        });
      }

      root.addEventListener('click', function (event) {
        var button = event.target.closest('[data-action]');
        if (!button || disposed) return;
        var action = button.getAttribute('data-action');
        if (action === 'next') {
          if (index === steps.length - 1) finish();
          else show(index + 1);
        } else if (action === 'back') {
          show(index - 1);
        } else if (action === 'skip-step') {
          show(index + 1);
        } else if (action === 'skip-all') {
          finish();
        }
      });

      show(0);

      return function teardown() {
        disposed = true;
        leaveStep();
      };
    }
  };
});
