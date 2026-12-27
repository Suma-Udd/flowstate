/* ==========================================================================
   Dictionary: the words the model must never get wrong. Persisted by main in
   dictionary.json (src-tauri/core/src/dictionary.rs). Snippets works the same way.
   ========================================================================== */

(function (root, factory) {
  'use strict';
  var api = factory();
  if (typeof module === 'object' && module && module.exports) module.exports = api;
  else (root.FlowViews = root.FlowViews || {}).dictionary = api;
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  var SUB = 'Names and words Flowstate should always get right.';
  var LANGUAGES = [['', 'Any language'], ['en', 'English'], ['de', 'Deutsch'], ['el', 'Ελληνικά']];
  var SEARCH_FROM = 12; // a short list does not need a search field

  /* The list is part of every cleanup prompt, so its size is not free. That is
     only worth saying once it matters. */
  function budgetHtml(lib, budget) {
    if (budget.terms < budget.warnAtTerms) return '';
    return '<div class="notice is-warn">' + lib.icon('info') + '<p>That\'s a lot of words. Past '
      + budget.warnAtTerms + ', cleanup only gets the ones that fit what you said.</p></div>';
  }

  function rowHtml(lib, term, isNew) {
    var esc = lib.esc;
    return '<li class="list-item word' + (isNew ? ' is-new' : '') + '" data-term-id="' + esc(term.id) + '">'
      + '<p class="list-title"' + (term.lang ? ' lang="' + esc(term.lang) + '"' : '') + '>' + esc(term.term) + '</p>'
      + '<p class="dim">' + (term.soundsLike ? 'sounds like "' + esc(term.soundsLike) + '"' : '') + '</p>'
      + '<p class="dim num">' + (term.corrections ? 'fixed ' + lib.count(term.corrections, 'time', 'times') : '') + '</p>'
      + '<div class="list-actions">'
      + '<button type="button" class="btn-icon" data-action="edit" aria-label="Edit ' + esc(term.term) + '">'
      + lib.icon('pencil') + '</button>'
      + '<button type="button" class="btn-icon is-danger" data-action="delete" aria-label="Remove ' + esc(term.term) + '">'
      + lib.icon('x') + '</button>'
      + '</div></li>';
  }

  function listHtml(lib, terms, total, newId) {
    if (total === 0) {
      return lib.emptyState('book', 'No words yet',
        'Add a name or word above when Flowstate keeps getting it wrong.', null);
    }
    if (terms.length === 0) return lib.emptyState('search', 'Nothing found', 'Try another spelling.', null);
    return '<ul class="list" data-terms>'
      + terms.map(function (term) { return rowHtml(lib, term, term.id === newId); }).join('') + '</ul>';
  }

  return {
    fixture: 'dictionary',

    skeleton: function (ctx) {
      return ctx.lib.skeletonList('Dictionary', SUB, 6);
    },

    html: function (ctx, d) {
      var lib = ctx.lib;
      return lib.pageHead('Dictionary', SUB, lib.importButtons())
        + '<form class="add-form" data-add novalidate>'
        + '<input type="text" class="input" name="term" maxlength="200" aria-label="Word" placeholder="Word, like Grafana">'
        + '<input type="text" class="input" name="soundsLike" maxlength="200" aria-label="Sounds like" placeholder="Sounds like (optional)">'
        + '<button type="submit" class="btn is-primary">Add word</button>'
        + '</form>'
        + '<div class="stack">'
        + '<div data-budget>' + budgetHtml(lib, d.promptBudget) + '</div>'
        + '<label class="search" data-search-wrap' + (d.terms.length < SEARCH_FROM ? ' hidden' : '') + '>'
        + lib.icon('search')
        + '<input type="search" class="input" aria-label="Search your words" placeholder="Search your words" data-search></label>'
        + '<div data-list-region>' + listHtml(lib, d.terms, d.terms.length) + '</div>'
        + '</div>';
    },

    mount: function (root, ctx, d) {
      var lib = ctx.lib;
      var dict = ctx.bridge && ctx.bridge.dict;
      var doc = root.ownerDocument;
      var disposed = false;
      var hideToast = null;
      var terms = d.terms;
      var query = '';

      if (!dict) return function () {};

      var addForm = root.querySelector('[data-add]');
      var search = root.querySelector('[data-search]');
      var importInput = root.querySelector('[data-import-input]');

      function guarded(fn) {
        return function () {
          return disposed ? undefined : fn.apply(null, arguments);
        };
      }

      function say(text) { lib.toast(doc, text, { ms: 4000 }); }
      function fail(error) { say(lib.ipcErrorMessage(error)); }

      function renderList(newId) {
        var q = query.toLowerCase();
        var shown = terms.filter(function (t) {
          return (t.term + '\n' + (t.soundsLike || '')).toLowerCase().indexOf(q) !== -1;
        });
        root.querySelector('[data-list-region]').innerHTML = listHtml(lib, shown, terms.length, newId);
      }

      /* Main answers every change with the whole list. */
      var applyList = guarded(function (payload) {
        var known = terms.map(function (t) { return t.id; });
        var added = payload.terms.filter(function (t) { return known.indexOf(t.id) === -1; });
        terms = payload.terms;
        root.querySelector('[data-budget]').innerHTML = budgetHtml(lib, payload.promptBudget);
        root.querySelector('[data-search-wrap]').hidden = terms.length < SEARCH_FROM && !query;
        renderList(added.length === 1 ? added[0].id : null);
        return payload;
      });

      dict.list().then(applyList).catch(fail);

      search.addEventListener('input', guarded(function () {
        query = search.value.trim();
        renderList();
      }));

      addForm.addEventListener('submit', guarded(function (event) {
        event.preventDefault();
        var term = addForm.elements.term.value.trim();
        if (!term) { addForm.elements.term.focus(); return; }
        dict.add({ term: term, soundsLike: addForm.elements.soundsLike.value.trim() || null, lang: null })
          .then(guarded(function (payload) {
            query = search.value = '';
            applyList(payload);
            addForm.reset();
            addForm.elements.term.focus();
          })).catch(fail);
      }));

      function edit(term) {
        var esc = lib.esc;
        lib.formDialog(doc, {
          title: 'Edit word',
          submitLabel: 'Save',
          fields: '<label class="field"><span class="field-label">Word</span>'
            + '<input type="text" class="input" name="term" maxlength="200" value="' + esc(term.term) + '"></label>'
            + '<label class="field"><span class="field-label">Sounds like</span>'
            + '<input type="text" class="input" name="soundsLike" maxlength="200" value="' + esc(term.soundsLike) + '">'
            + '<span class="field-hint">How it sounds when you say it, if that helps.</span></label>'
            + '<label class="field"><span class="field-label">Language</span>'
            + '<select class="select" name="lang">' + LANGUAGES.map(function (option) {
                return '<option value="' + option[0] + '"' + (option[0] === (term.lang || '') ? ' selected' : '') + '>'
                  + option[1] + '</option>';
              }).join('') + '</select></label>',
          read: function (dialog) {
            var fields = dialog.querySelector('form').elements;
            if (!fields.term.value.trim()) throw new Error('Type the word first.');
            return {
              term: fields.term.value.trim(),
              soundsLike: fields.soundsLike.value.trim() || null,
              lang: fields.lang.value || null
            };
          },
          save: function (value) { return dict.update(term.id, value).then(applyList); }
        });
      }

      /* It really is gone when the toast appears, so Undo adds it back. */
      function remove(term) {
        dict.remove(term.id).then(guarded(function (payload) {
          applyList(payload);
          hideToast = lib.toast(doc, 'Removed ' + term.term, {
            action: 'Undo',
            onAction: function () {
              dict.add({ term: term.term, soundsLike: term.soundsLike, lang: term.lang }).then(applyList).catch(fail);
            }
          });
        })).catch(fail);
      }

      importInput.addEventListener('change', guarded(function () {
        lib.readJson(importInput).then(function (data) {
          return data && dict.import(data).then(applyList);
        }).then(guarded(function (result) {
          if (!result) return;
          say('Added ' + lib.count(result.added || 0, 'word', 'words')
            + (result.skipped ? ', skipped ' + lib.num(result.skipped) : ''));
        })).catch(fail);
      }));

      root.addEventListener('click', guarded(function (event) {
        var button = event.target.closest('[data-action]');
        if (!button) return;
        var action = button.getAttribute('data-action');
        if (action === 'import') { importInput.click(); return; }
        if (action === 'export') {
          dict.export().then(guarded(function (data) {
            lib.saveJson(doc, 'flowstate-dictionary.json', data);
          })).catch(fail);
          return;
        }
        var row = button.closest('[data-term-id]');
        var term = row && terms.filter(function (t) { return t.id === row.getAttribute('data-term-id'); })[0];
        if (!term) return;
        if (action === 'edit') edit(term);
        else if (action === 'delete') remove(term);
      }));

      return function teardown() {
        disposed = true;
        if (hideToast) hideToast();
      };
    }
  };
});
