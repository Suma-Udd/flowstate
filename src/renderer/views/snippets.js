/* ==========================================================================
   Snippets: say a short trigger, get a long block of text. Persisted by main in
   snippets.json (src-tauri/core/src/snippets.rs). Works like views/dictionary.js,
   plus a field to try a trigger in and a warning when two of them overlap.
   ========================================================================== */

(function (root, factory) {
  'use strict';
  var api = factory();
  if (typeof module === 'object' && module && module.exports) module.exports = api;
  else (root.FlowViews = root.FlowViews || {}).snippets = api;
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  var SUB = 'Say the short version, get the long one.';
  var SEARCH_FROM = 12;

  /* Longest first, the order a real dictation expands in, so what this shows is
     what would be pasted. */
  function expand(snippets, text) {
    return snippets.slice().sort(function (a, b) {
      return b.trigger.length - a.trigger.length;
    }).reduce(function (out, snippet) {
      var pattern = new RegExp(snippet.trigger.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'gi');
      return out.replace(pattern, function () { return snippet.expansion; });
    }, String(text));
  }

  function conflictsHtml(lib, conflicts) {
    return conflicts.map(function (conflict) {
      return '<div class="notice is-warn">' + lib.icon('info') + '<p>' + conflict.triggers.map(function (trigger) {
        return '"' + lib.esc(trigger) + '"';
      }).join(' and ') + ' overlap. If both fit, the longer one wins.</p></div>';
    }).join('');
  }

  function rowHtml(lib, snippet, isNew) {
    var esc = lib.esc;
    return '<li class="list-item word' + (isNew ? ' is-new' : '') + '" data-snippet-id="' + esc(snippet.id) + '">'
      + '<p class="list-title">' + esc(snippet.trigger) + '</p>'
      + '<p class="dim expansion clamp-2">' + esc(snippet.expansion) + '</p>'
      + '<p class="dim num">'
      + (snippet.appScope ? 'only in ' + esc(snippet.appScope.replace(/\.exe$/i, '')) + ', ' : '')
      + (snippet.uses ? 'used ' + lib.count(snippet.uses, 'time', 'times') : 'not used yet') + '</p>'
      + '<div class="list-actions">'
      + '<button type="button" class="btn-icon" data-action="edit" aria-label="Edit ' + esc(snippet.trigger) + '">'
      + lib.icon('pencil') + '</button>'
      + '<button type="button" class="btn-icon is-danger" data-action="delete" aria-label="Remove ' + esc(snippet.trigger) + '">'
      + lib.icon('x') + '</button>'
      + '</div></li>';
  }

  function listHtml(lib, snippets, total, newId) {
    if (total === 0) {
      return lib.emptyState('bolt', 'No snippets yet',
        'Good for things you type all the time, like your email address or a sign-off.',
        '<button type="button" class="btn is-primary" data-action="add">Add snippet</button>');
    }
    if (snippets.length === 0) return lib.emptyState('search', 'Nothing found', 'Try another word.', null);
    return '<ul class="list" data-snippets>'
      + snippets.map(function (snippet) { return rowHtml(lib, snippet, snippet.id === newId); }).join('') + '</ul>';
  }

  return {
    fixture: 'snippets',
    expand: expand,

    skeleton: function (ctx) {
      return ctx.lib.skeletonList('Snippets', SUB, 6);
    },

    html: function (ctx, d) {
      var lib = ctx.lib;
      return lib.pageHead('Snippets', SUB,
          '<a class="btn is-quiet" href="#/settings/about">Back to settings</a>' + lib.importButtons()
          + '<button type="button" class="btn is-primary" data-action="add">Add snippet</button>')
        + '<section class="card stack">'
        + '<label class="field"><span class="field-label">Try one</span>'
        + '<input type="text" class="input" data-probe placeholder="Type a sentence with a trigger in it" value="'
        + lib.esc(ctx.bridge ? '' : d.testField.input) + '"></label>'
        + '<p class="try-out" data-probe-out aria-live="polite"></p>'
        + '</section>'
        + '<div class="stack">'
        + '<div class="stack is-tight" data-conflicts>' + conflictsHtml(lib, d.conflicts) + '</div>'
        + '<label class="search" data-search-wrap' + (d.snippets.length < SEARCH_FROM ? ' hidden' : '') + '>'
        + lib.icon('search')
        + '<input type="search" class="input" aria-label="Search your snippets" placeholder="Search your snippets" data-search></label>'
        + '<div data-list-region>' + listHtml(lib, d.snippets, d.snippets.length) + '</div>'
        + '</div>';
    },

    mount: function (root, ctx, d) {
      var lib = ctx.lib;
      var store = ctx.bridge && ctx.bridge.snippets;
      var doc = root.ownerDocument;
      var disposed = false;
      var hideToast = null;
      var snippets = d.snippets;
      var query = '';

      var probe = root.querySelector('[data-probe]');
      var probeOut = root.querySelector('[data-probe-out]');
      var search = root.querySelector('[data-search]');
      var importInput = root.querySelector('[data-import-input]');

      function guarded(fn) {
        return function () {
          return disposed ? undefined : fn.apply(null, arguments);
        };
      }

      function say(text) { lib.toast(doc, text, { ms: 4000 }); }
      function fail(error) { say(lib.ipcErrorMessage(error)); }

      function runProbe() { probeOut.textContent = expand(snippets, probe.value); }
      probe.addEventListener('input', guarded(runProbe));
      runProbe();

      if (!store) return function teardown() { disposed = true; };

      function renderList(newId) {
        var q = query.toLowerCase();
        var shown = snippets.filter(function (s) {
          return (s.trigger + '\n' + s.expansion).toLowerCase().indexOf(q) !== -1;
        });
        root.querySelector('[data-list-region]').innerHTML = listHtml(lib, shown, snippets.length, newId);
      }

      /* Main answers every change with the whole list. */
      var applyList = guarded(function (payload) {
        var known = snippets.map(function (s) { return s.id; });
        var added = payload.snippets.filter(function (s) { return known.indexOf(s.id) === -1; });
        snippets = payload.snippets;
        root.querySelector('[data-conflicts]').innerHTML = conflictsHtml(lib, payload.conflicts);
        root.querySelector('[data-search-wrap]').hidden = snippets.length < SEARCH_FROM && !query;
        runProbe();
        renderList(added.length === 1 ? added[0].id : null);
        return payload;
      });

      store.list().then(applyList).catch(fail);

      search.addEventListener('input', guarded(function () {
        query = search.value.trim();
        renderList();
      }));

      function edit(existing) {
        var esc = lib.esc;
        var from = existing || { trigger: '', expansion: '', appScope: '' };
        lib.formDialog(doc, {
          title: existing ? 'Edit snippet' : 'Add snippet',
          submitLabel: existing ? 'Save' : 'Add snippet',
          fields: '<label class="field"><span class="field-label">When I say</span>'
            + '<input type="text" class="input" name="trigger" maxlength="200" placeholder="my work email" value="'
            + esc(from.trigger) + '"></label>'
            + '<label class="field"><span class="field-label">Paste this</span>'
            + '<textarea class="textarea" name="expansion" rows="4" maxlength="4000">' + esc(from.expansion) + '</textarea></label>'
            + '<label class="field"><span class="field-label">Only in this app</span>'
            + '<input type="text" class="input" name="appScope" maxlength="260" placeholder="Every app" value="'
            + esc(from.appScope) + '"><span class="field-hint">Its program name, like code.exe. Leave it empty for every app.</span></label>',
          read: function (dialog) {
            var fields = dialog.querySelector('form').elements;
            var value = {
              trigger: fields.trigger.value.trim(),
              expansion: fields.expansion.value.trim(),
              appScope: fields.appScope.value.trim() || null
            };
            if (!value.trigger) throw new Error('Type what you want to say first.');
            if (!value.expansion) throw new Error('Type what should be pasted.');
            return value;
          },
          save: function (value) {
            return (existing ? store.update(existing.id, value) : store.add(value)).then(applyList);
          }
        });
      }

      /* It really is gone when the toast appears, so Undo adds it back. */
      function remove(snippet) {
        store.remove(snippet.id).then(guarded(function (payload) {
          applyList(payload);
          hideToast = lib.toast(doc, 'Removed "' + snippet.trigger + '"', {
            action: 'Undo',
            onAction: function () {
              store.add({ trigger: snippet.trigger, expansion: snippet.expansion, appScope: snippet.appScope })
                .then(applyList).catch(fail);
            }
          });
        })).catch(fail);
      }

      importInput.addEventListener('change', guarded(function () {
        lib.readJson(importInput).then(function (data) {
          return data && store.import(data).then(applyList);
        }).then(guarded(function (result) {
          if (!result) return;
          say('Added ' + lib.count(result.added || 0, 'snippet', 'snippets')
            + (result.skipped ? ', skipped ' + lib.num(result.skipped) : ''));
        })).catch(fail);
      }));

      root.addEventListener('click', guarded(function (event) {
        var button = event.target.closest('[data-action]');
        if (!button) return;
        var action = button.getAttribute('data-action');
        if (action === 'add') { edit(null); return; }
        if (action === 'import') { importInput.click(); return; }
        if (action === 'export') {
          store.export().then(guarded(function (data) {
            lib.saveJson(doc, 'flowstate-snippets.json', data);
          })).catch(fail);
          return;
        }
        var row = button.closest('[data-snippet-id]');
        var snippet = row && snippets.filter(function (s) { return s.id === row.getAttribute('data-snippet-id'); })[0];
        if (!snippet) return;
        if (action === 'edit') edit(snippet);
        else if (action === 'delete') remove(snippet);
      }));

      return function teardown() {
        disposed = true;
        if (hideToast) hideToast();
      };
    }
  };
});
