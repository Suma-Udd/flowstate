/* ==========================================================================
   Settings, Cleanup: whether a language model tidies the text before it is
   pasted, and which one. The provider form is shared with the setup.
   ========================================================================== */

(function (root, factory) {
  'use strict';
  var api = factory();
  if (typeof module === 'object' && module && module.exports) module.exports = api;
  else (root.FlowViews = root.FlowViews || {})['settings-cleanup'] = api;
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  /* Cleanup is on but there is no key to reach the provider with. Until there
     is one, the exact words get pasted, which is a fine way to work. */
  function noticeHtml(lib, llm) {
    if (!llm.enabled || llm.apiKeyConfigured !== false) return '';
    return '<div class="notice">' + lib.icon('info')
      + '<p>There\'s no key yet, so your exact words get pasted. Add one below to turn cleanup on.</p></div>';
  }

  return {
    fixture: 'settings',

    html: function (ctx, s) {
      var lib = ctx.lib;
      var form = ctx.views && ctx.views['cleanup-provider'];
      var g = s.general;

      return lib.pageHead('Settings', 'Changes save on their own.')
        + ctx.tabs('/settings/cleanup')
        + '<section class="rows" aria-label="Cleanup">'
        + lib.row('Clean up my text', null,
            'Fixes punctuation and slips. If it takes too long, your exact words get pasted.',
            lib.toggle('cleanup', 'Clean up my text', g.cleanup.enabled))
        + '<div class="row-notice" data-cleanup-notice aria-live="polite">' + noticeHtml(lib, g.cleanup) + '</div>'
        + lib.row('Remove filler words', null, 'Drops um, uh and like, in every language you speak.',
            lib.toggle('fillers', 'Remove filler words', g.fillers.removeFillers))
        + '</section>'
        + '<section class="card" aria-label="Cleanup service">'
        + '<div data-provider-slot>' + (form ? form.shell() : '') + '</div>'
        + '</section>';
    },

    mount: function (root, ctx) {
      var lib = ctx.lib;
      var bridge = ctx.bridge;
      var disposed = false;
      var unsubscribers = [];

      if (!bridge || !bridge.config || typeof bridge.config.get !== 'function') return function () {};

      function guarded(fn) {
        return function () {
          if (!disposed) fn.apply(null, arguments);
        };
      }

      var cleanup = root.querySelector('#cleanup');
      var fillers = root.querySelector('#fillers');
      var notice = root.querySelector('[data-cleanup-notice]');

      function paint(llm) {
        cleanup.checked = llm.enabled;
        fillers.checked = llm.removeFillers;
        var next = noticeHtml(lib, llm);
        if (notice.innerHTML === '' || next === '') notice.innerHTML = next;
      }

      function save(input, key) {
        input.addEventListener('change', guarded(function () {
          var patch = {};
          patch[key] = input.checked;
          bridge.config.set({ llm: patch }).then(guarded(function (config) {
            if (config) paint(config.llm);
          })).catch(guarded(function () { input.checked = !input.checked; }));
        }));
      }
      save(cleanup, 'enabled');
      save(fillers, 'removeFillers');

      bridge.config.get().then(guarded(function (config) { paint(config.llm); })).catch(function (error) {
        if (typeof console !== 'undefined' && console.error) console.error(error);
      });
      if (typeof bridge.config.onChange === 'function') {
        unsubscribers.push(bridge.config.onChange(guarded(function (config) { paint(config.llm); })));
      }

      var form = ctx.views && ctx.views['cleanup-provider'];
      if (form) {
        unsubscribers.push(form.mount(root.querySelector('[data-provider-slot]'), ctx, { onChange: guarded(paint) }));
      }

      return function teardown() {
        disposed = true;
        for (var i = 0; i < unsubscribers.length; i++) {
          if (typeof unsubscribers[i] === 'function') unsubscribers[i]();
        }
      };
    }
  };
});
