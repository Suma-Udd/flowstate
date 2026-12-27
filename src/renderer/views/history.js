/* ==========================================================================
   History: everything you said, by day, with what was heard next to what was
   pasted. Search runs in main against the full-text index in src/main/db.js.
   ========================================================================== */

(function (root, factory) {
  'use strict';
  var api = factory();
  if (typeof module === 'object' && module && module.exports) module.exports = api;
  else (root.FlowViews = root.FlowViews || {}).history = api;
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  var SUB = 'Everything you\'ve said, saved only on this PC.';
  var PAGE = 50;
  var SEARCH_DEBOUNCE_MS = 120;
  var CLOCK = new Intl.DateTimeFormat('en-GB', { hour: '2-digit', minute: '2-digit' });

  /* The index folds case, accents and ß, so a highlight that did not would
     mark nothing for "grusse" in "Grüße". Fold char by char and keep an offset
     map back to the original text; matches are word prefixes, like the index. */
  function foldChar(ch) {
    return ch.normalize('NFKD').replace(/\p{M}+/gu, '').toLowerCase().replace(/ß/g, 'ss');
  }

  function queryTerms(query) {
    return foldChar(query).split(/[^\p{L}\p{N}]+/u).filter(Boolean).slice(0, 12);
  }

  function highlight(esc, text, terms) {
    text = String(text);
    if (!terms.length) return esc(text);
    var folded = '';
    var map = [];
    var at = 0;
    Array.from(text).forEach(function (ch) {
      var f = foldChar(ch);
      for (var k = 0; k < f.length; k++) map.push(at);
      folded += f;
      at += ch.length;
    });
    var ranges = [];
    var wordRe = /[\p{L}\p{N}]+/gu;
    var m;
    while ((m = wordRe.exec(folded))) {
      for (var t = 0; t < terms.length; t++) {
        if (m[0].indexOf(terms[t]) === 0) {
          var lastChar = map[m.index + terms[t].length - 1];
          ranges.push([map[m.index], lastChar + (text.codePointAt(lastChar) > 0xffff ? 2 : 1)]);
          break;
        }
      }
    }
    var out = '';
    var pos = 0;
    ranges.forEach(function (r) {
      if (r[0] < pos) return;
      out += esc(text.slice(pos, r[0])) + '<mark class="hit">' + esc(text.slice(r[0], r[1])) + '</mark>';
      pos = r[1];
    });
    return out + esc(text.slice(pos));
  }

  function dayKey(ms) {
    var d = new Date(ms);
    return d.getFullYear() + '-' + d.getMonth() + '-' + d.getDate();
  }

  function dayLabel(iso, now) {
    var ms = Date.parse(iso);
    if (dayKey(ms) === dayKey(now)) return 'Today';
    if (dayKey(ms) === dayKey(now - 86400000)) return 'Yesterday';
    var sameYear = new Date(ms).getFullYear() === new Date(now).getFullYear();
    return new Date(ms).toLocaleDateString('en-GB', {
      weekday: 'long', day: 'numeric', month: 'long', year: sameYear ? undefined : 'numeric'
    });
  }

  function paneHtml(esc, label, lang, text) {
    return '<div class="compare-pane"><h3 class="compare-label">' + label + '</h3>'
      + '<p class="compare-text" lang="' + esc(lang) + '">' + text + '</p></div>';
  }

  /* <details>, so a row opens from the keyboard and is announced properly. */
  function entryHtml(lib, e, terms, open) {
    var esc = lib.esc;
    var pasted = e.text || e.cleaned || e.raw || '';
    var meta = [
      '<time datetime="' + esc(e.at) + '">' + CLOCK.format(new Date(e.at)) + '</time>',
      '<span>' + esc(e.app.label || 'Unknown app') + '</span>'
    ];
    if (e.lang) meta.push('<span>' + esc(lib.langLabel(e.lang)) + '</span>');
    meta.push('<span>' + lib.count(e.words || 0, 'word', 'words') + '</span>');
    if (e.pasteStatus === 'failed') meta.push('<span class="badge is-danger">not pasted</span>');

    return '<li data-id="' + esc(e.id) + '"><details class="entry"' + (open ? ' open' : '') + '>'
      + '<summary class="list-item"><div>'
      + '<p class="list-title clamp-2" lang="' + esc(e.lang) + '">' + highlight(esc, pasted, terms) + '</p>'
      + '<p class="list-meta">' + meta.join('') + '</p>'
      + '</div>' + lib.icon('chevronDown', 'entry-caret') + '</summary>'
      + '<div class="entry-body">'
      + '<div class="compare">'
      + paneHtml(esc, 'What you said', e.lang, highlight(esc, e.raw || pasted, terms))
      + paneHtml(esc, e.pasteStatus === 'failed' ? 'What should have been pasted' : 'What got pasted',
          e.lang, highlight(esc, pasted, terms))
      + '</div>'
      + '<div class="btn-row">'
      + '<button type="button" class="btn" data-action="copy">Copy</button>'
      + '<button type="button" class="btn" data-action="paste">Paste again</button>'
      + '<button type="button" class="btn is-quiet is-danger" data-action="delete">Delete</button>'
      + '</div></div></details></li>';
  }

  function dayHtml(label, items) {
    return '<section><h2 class="day">' + label + '</h2><ul class="list">' + items + '</ul></section>';
  }

  function emptyHtml(lib, total) {
    return total === 0
      ? lib.emptyState('clock', 'Nothing dictated yet',
          'Hold your keys in any app and talk. Everything you say is kept here.',
          '<a class="btn is-primary" href="#/dictation">Go home</a>')
      : lib.emptyState('search', 'Nothing found', 'Try another word or app.', null);
  }

  function chipsHtml(esc, apps) {
    return '<button type="button" class="chip" aria-pressed="true" data-app="">All</button>'
      + apps.map(function (app) {
          return '<button type="button" class="chip" aria-pressed="false" data-app="' + esc(app.exe) + '">'
            + esc(app.label) + '</button>';
        }).join('');
  }

  function isLive(ctx) {
    return Boolean(ctx.bridge && ctx.bridge.history && ctx.bridge.history.facets);
  }

  return {
    fixture: 'history',
    highlight: highlight,
    queryTerms: queryTerms,
    dayLabel: dayLabel,

    skeleton: function (ctx) {
      return ctx.lib.skeletonList('History', SUB, 8);
    },

    html: function (ctx, d) {
      var lib = ctx.lib;
      var live = isLive(ctx);
      var list = '';
      if (!live) {
        list = d.days.length === 0
          ? emptyHtml(lib, d.totals.dictations)
          : d.days.map(function (day) {
              return dayHtml(lib.esc(day.label), day.entries.map(function (e) {
                return entryHtml(lib, e, [], e.id === d.expandedId);
              }).join(''));
            }).join('');
      }
      return lib.pageHead('History', SUB)
        + '<div class="filters">'
        + '<label class="search">' + lib.icon('search')
        + '<input type="search" class="input" aria-label="Search your dictations" placeholder="Search your dictations" data-search></label>'
        + '<div class="chip-group" role="group" aria-label="App" data-apps>'
        + chipsHtml(lib.esc, live ? [] : d.filters.apps) + '</div>'
        + '</div>'
        + '<div class="stack is-loose" data-list>' + list + '</div>'
        + '<div data-sentinel></div>';
    },

    mount: function (root, ctx) {
      if (!isLive(ctx)) return null;

      var lib = ctx.lib;
      var bridge = ctx.bridge;
      var doc = root.ownerDocument;
      var win = doc.defaultView;
      var listEl = root.querySelector('[data-list]');
      var appsEl = root.querySelector('[data-apps]');
      var searchEl = root.querySelector('[data-search]');

      var disposed = false;
      var entries = [];
      var fetched = 0;       // rows main has handed out, which is the next offset
      var total = 0;
      var expanded = {};
      var query = '';
      var terms = [];
      var app = '';
      var generation = 0;
      var exhausted = false;
      var loading = false;
      var searchTimer = null;
      var pending = null;    // hidden, but not deleted until Undo runs out

      function fail(error) {
        if (!disposed) lib.toast(doc, lib.ipcErrorMessage(error), { ms: 4000 });
      }

      function render() {
        if (entries.length === 0) {
          listEl.innerHTML = emptyHtml(lib, query || app ? Math.max(1, total) : total);
          return;
        }
        var now = Date.now();
        var groups = [];
        entries.forEach(function (e) {
          var label = dayLabel(e.at, now);
          var group = groups[groups.length - 1];
          if (!group || group.label !== label) groups.push(group = { label: label, items: '' });
          group.items += entryHtml(lib, e, terms, Boolean(expanded[e.id]));
        });
        listEl.innerHTML = groups.map(function (g) { return dayHtml(g.label, g.items); }).join('');
      }

      function load(reset) {
        if (disposed || (!reset && (exhausted || loading))) return Promise.resolve();
        if (reset) { generation++; fetched = 0; exhausted = false; }
        loading = true;
        var mine = generation;
        var filters = { limit: PAGE, offset: fetched };
        if (app) filters.app = app;
        return bridge.history.search(query, filters).then(function (rows) {
          if (disposed || mine !== generation) return;
          loading = false;
          fetched += rows.length;
          exhausted = rows.length < PAGE;
          rows = rows.filter(function (e) { return !pending || e.id !== pending.id; });
          entries = reset ? rows : entries.concat(rows);
          render();
        }).catch(function (error) {
          if (disposed || mine !== generation) return;
          loading = false;
          listEl.innerHTML = lib.emptyState('alert', 'Your history could not be opened',
            lib.ipcErrorMessage(error), null);
        });
      }

      function loadFacets() {
        return bridge.history.facets().then(function (facets) {
          if (disposed) return;
          total = facets.total;
          appsEl.innerHTML = facets.apps.length > 1 ? chipsHtml(lib.esc, facets.apps) : '';
          pickApp(app);
        });
      }

      function pickApp(exe) {
        app = exe;
        var chips = appsEl.querySelectorAll('.chip');
        for (var i = 0; i < chips.length; i++) {
          chips[i].setAttribute('aria-pressed', String(chips[i].getAttribute('data-app') === exe));
        }
      }

      /* --- delete, with a way back ------------------------------------------ */

      function commitDelete() {
        if (!pending) return;
        var gone = pending;
        pending = null;
        gone.hide();
        clearTimeout(gone.timer);
        bridge.history.delete(gone.id).then(function () {
          if (gone.generation === generation) fetched = Math.max(0, fetched - 1);
          total = Math.max(0, total - 1);
        }).catch(fail);
      }

      function remove(entry) {
        commitDelete();
        var before = entries;
        entries = entries.filter(function (e) { return e.id !== entry.id; });
        render();
        pending = {
          id: entry.id,
          generation: generation,
          timer: setTimeout(commitDelete, 5000),
          hide: lib.toast(doc, 'Deleted', {
            action: 'Undo',
            onAction: function () {
              if (!pending || pending.id !== entry.id) return;
              clearTimeout(pending.timer);
              var same = pending.generation === generation;
              pending = null;
              if (same) { entries = before; render(); } else void load(true);
            }
          })
        };
      }

      var ACTIONS = {
        copy: function (entry) {
          win.navigator.clipboard.writeText(entry.text || entry.cleaned || entry.raw || '').then(
            function () { lib.toast(doc, 'Copied'); },
            function () { lib.toast(doc, 'That could not be copied'); });
        },
        paste: function (entry) {
          bridge.history.paste(entry.id).then(function (result) {
            if (disposed) return;
            lib.toast(doc, result.ok ? 'Pasted again'
              : result.onClipboard ? 'That app blocked it. The text is on your clipboard.' : 'That could not be pasted',
              { ms: 4000 });
          }).catch(fail);
        },
        delete: remove
      };

      function onClick(event) {
        var chip = event.target.closest('[data-app]');
        if (chip) {
          pickApp(chip.getAttribute('data-app'));
          void load(true);
          return;
        }
        var button = event.target.closest('[data-action]');
        var row = button && button.closest('[data-id]');
        var entry = row && entries.filter(function (e) { return e.id === row.getAttribute('data-id'); })[0];
        if (entry) ACTIONS[button.getAttribute('data-action')](entry);
      }

      function onToggle(event) {
        var row = event.target.closest('[data-id]');
        if (row) expanded[row.getAttribute('data-id')] = event.target.open;
      }

      function onInput() {
        clearTimeout(searchTimer);
        searchTimer = setTimeout(function () {
          query = searchEl.value.trim();
          terms = queryTerms(query);
          void load(true);
        }, SEARCH_DEBOUNCE_MS);
      }

      root.addEventListener('click', onClick);
      root.addEventListener('toggle', onToggle, true);
      searchEl.addEventListener('input', onInput);
      win.addEventListener('pagehide', commitDelete);

      var observer = new win.IntersectionObserver(function (items) {
        if (items[0].isIntersecting && entries.length > 0) void load(false);
      }, { rootMargin: '400px' });
      observer.observe(root.querySelector('[data-sentinel]'));

      /* A dictation made while this is open shows up, unless that would throw
         away the pages someone has scrolled through. */
      var offResult = bridge.dictation && typeof bridge.dictation.onResult === 'function'
        ? bridge.dictation.onResult(function () {
            if (fetched <= PAGE) void loadFacets().then(function () { return load(true); }).catch(fail);
          })
        : null;

      loadFacets().catch(fail).then(function () { return load(true); });

      return function teardown() {
        commitDelete();
        disposed = true;
        clearTimeout(searchTimer);
        observer.disconnect();
        win.removeEventListener('pagehide', commitDelete);
        if (typeof offResult === 'function') offResult();
      };
    }
  };
});
