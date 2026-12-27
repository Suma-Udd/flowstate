/* ==========================================================================
   Insights: everything counted, never estimated.

   A figure the queries cannot produce honestly is left out rather than filled
   in. There is no "faster than 90% of people" here, because there is nobody to
   compare one person against.
   ========================================================================== */

(function (root, factory) {
  'use strict';
  var api = factory();
  if (typeof module === 'object' && module && module.exports) module.exports = api;
  else (root.FlowViews = root.FlowViews || {}).insights = api;
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  var DOTS = 24;          // one usage bar
  var COUNT_UP_MS = 1100;
  var PERIODS = [['last7', '7 days'], ['last30', '30 days'], ['all', 'All time']];
  var DEFAULT_PERIOD = 'last30';

  var DATE_FMT = new Intl.DateTimeFormat('en-GB', {
    day: 'numeric', month: 'long', year: 'numeric'
  });

  /* Density buckets are quartiles of the non-empty days, so the ramp always uses
     all four steps regardless of how busy the period was. A fixed threshold
     would make a quiet month look like an empty one. */
  function levels(days) {
    var active = days.filter(function (day) { return day.count > 0; })
      .map(function (day) { return day.count; })
      .sort(function (a, b) { return a - b; });

    function quantile(p) {
      if (!active.length) return 0;
      return active[Math.min(active.length - 1, Math.floor(active.length * p))];
    }

    var q1 = quantile(0.25);
    var q2 = quantile(0.5);
    var q3 = quantile(0.75);

    return function (count) {
      if (count === 0) return '';
      if (count <= q1) return ' is-l1';
      if (count <= q2) return ' is-l2';
      if (count <= q3) return ' is-l3';
      return ' is-l4';
    };
  }

  function dayLabel(day) {
    var when = DATE_FMT.format(new Date(day.date + 'T12:00:00Z'));
    if (day.count === 0) return 'No dictations on ' + when;
    return day.count + (day.count === 1 ? ' dictation on ' : ' dictations on ') + when;
  }

  function heatmapHtml(lib, streak) {
    var level = levels(streak.days);
    var last = streak.days.length - 1;
    /* Monday first. The void cells before the first day keep the weeks lined up
       without pretending a day existed outside the window. */
    var lead = (new Date(streak.days[0].date + 'T12:00:00Z').getUTCDay() + 6) % 7;
    var cells = '';
    for (var i = 0; i < lead; i++) cells += '<span class="heat-cell is-void"></span>';
    streak.days.forEach(function (day, index) {
      cells += '<span class="heat-cell' + level(day.count) + (index === last ? ' is-today' : '')
        + '" title="' + lib.esc(dayLabel(day)) + '"></span>';
    });
    return '<div class="heatmap-grid" role="img" aria-label="You dictated on ' + streak.activeDays
      + ' of the last ' + streak.windowDays + ' days">' + cells + '</div>';
  }

  function numberHtml(lib, value) {
    return '<p class="dots-num" data-count-to="' + value + '">' + lib.num(value) + '</p>';
  }

  function tileHtml(lib, value, label, note) {
    return '<section class="card tile">'
      + (value == null ? '<p class="dots-num">-</p>' : numberHtml(lib, value))
      + '<div><p>' + label + '</p><p class="card-note">' + lib.esc(note) + '</p></div></section>';
  }

  function usageHtml(lib, title, rows) {
    return '<section class="card"><div class="card-head"><h2 class="card-title">' + title + '</h2></div>'
      + (rows.length === 0 ? '<p class="card-note">No dictations in this period.</p>'
        : '<div class="usage">' + rows.map(function (row) {
            var lit = Math.max(1, Math.round(row.percent / 100 * DOTS));
            var dots = '';
            for (var i = 0; i < DOTS; i++) dots += '<i' + (i < lit ? ' class="is-on"' : '') + '></i>';
            return '<div class="usage-row"><span class="usage-name">' + lib.esc(row.label) + '</span>'
              + '<span class="usage-dots" aria-hidden="true">' + dots + '</span>'
              + '<span class="usage-value">' + Math.round(row.percent) + '%</span></div>';
          }).join('') + '</div>')
      + '</section>';
  }

  function headHtml(lib) {
    return lib.pageHead('Insights', 'How much you talk, and where.',
      '<a class="btn is-quiet" href="#/settings/about">Back to settings</a>');
  }

  function tabsHtml(selected) {
    return '<div class="tabs" role="tablist" aria-label="Period">'
      + PERIODS.map(function (period) {
          return '<button type="button" class="tab" role="tab" data-period="' + period[0]
            + '" aria-selected="' + (period[0] === selected) + '">' + period[1] + '</button>';
        }).join('')
      + '<span class="glide" aria-hidden="true"></span></div>';
  }

  /* Fresh install: a grid of zeroes would only be noise. */
  function emptyAll(lib) {
    return lib.emptyState('chart', 'Nothing to count yet',
      'Dictate a few things, then come back.',
      '<a class="btn is-primary" href="#/dictation">Go home</a>');
  }

  function body(ctx, d) {
    var lib = ctx.lib;
    var streak = d.streak;
    return '<div class="tiles">'
      + tileHtml(lib, d.words.period, 'words you didn\'t type',
          lib.count(d.dictations.period, 'dictation', 'dictations') + ', ' + lib.num(d.words.allTime) + ' words in total')
      + tileHtml(lib, d.wpm.median, 'words a minute', d.wpm.median == null
          ? 'Nothing timed in this period'
          : 'The middle of ' + lib.count(d.wpm.sampleSize, 'dictation', 'dictations'))
      + tileHtml(lib, d.fixes.wordsChanged, 'words fixed for you',
          lib.num(d.fixes.dictionaryCorrections) + ' from your dictionary')
      + '</div>'
      + '<div class="grid is-2">'
      + usageHtml(lib, 'Where you talk', d.byApp)
      + usageHtml(lib, 'What you speak', d.byLanguage)
      + '</div>'
      + '<section class="card streak">'
      + '<div class="streak-figures">'
      + '<div>' + numberHtml(lib, streak.current) + '<p>' + (streak.current === 1 ? 'day' : 'days') + ' in a row</p></div>'
      + '<div>' + numberHtml(lib, streak.longest) + '<p>is your record</p></div>'
      + '</div>'
      + heatmapHtml(lib, streak)
      + '</section>';
  }

  /* Numbers roll up and the dots light one after the other. Returns a stop
     function. Delays go through the CSSOM: the page allows no style attributes. */
  function animate(root) {
    var win = root.ownerDocument.defaultView;
    if (win.matchMedia('(prefers-reduced-motion: reduce)').matches) return function () {};
    var bars = root.querySelectorAll('.usage-dots');
    for (var b = 0; b < bars.length; b++) {
      for (var i = 0; i < bars[b].children.length; i++) bars[b].children[i].style.animationDelay = i * 18 + 'ms';
    }
    var numbers = Array.prototype.slice.call(root.querySelectorAll('[data-count-to]'));
    var format = new Intl.NumberFormat('en-GB');
    var start = null;
    var frame = win.requestAnimationFrame(function step(now) {
      if (start === null) start = now;
      var t = Math.min(1, (now - start) / COUNT_UP_MS);
      numbers.forEach(function (node) {
        node.textContent = format.format(Math.round(node.getAttribute('data-count-to') * (1 - Math.pow(1 - t, 4))));
      });
      if (t < 1) frame = win.requestAnimationFrame(step);
    });
    return function () { win.cancelAnimationFrame(frame); };
  }

  function isLive(ctx) {
    return Boolean(ctx.bridge && ctx.bridge.insights && ctx.bridge.insights.summary);
  }

  return {
    fixture: 'insights',
    body: body,
    emptyAll: emptyAll,

    skeleton: function (ctx) {
      return headHtml(ctx.lib);
    },

    html: function (ctx, d) {
      var live = isLive(ctx);
      return headHtml(ctx.lib) + tabsHtml(live ? DEFAULT_PERIOD : d.period.key)
        + '<div class="stack" data-body>' + (live ? '' : body(ctx, d)) + '</div>';
    },

    mount: function (root, ctx) {
      if (!isLive(ctx)) return null;

      var lib = ctx.lib;
      var insights = ctx.bridge.insights;
      var bodyEl = root.querySelector('[data-body]');
      var disposed = false;
      var generation = 0;
      var stop = function () {};

      function show(markup) {
        stop();
        bodyEl.innerHTML = markup;
        stop = animate(bodyEl);
      }

      /* The streak does not depend on the period. Main caches all four until
         something new is dictated. */
      function load(period) {
        var mine = ++generation;
        Promise.all([
          insights.summary(period), insights.byApp(period), insights.byLanguage(period), insights.streak()
        ]).then(function (parts) {
          if (disposed || mine !== generation) return;
          var data = Object.assign({}, parts[0], { byApp: parts[1], byLanguage: parts[2], streak: parts[3] });
          show(data.dictations.allTime === 0 ? emptyAll(lib) : body(ctx, data));
        }).catch(function (error) {
          if (disposed || mine !== generation) return;
          show(lib.emptyState('alert', 'Insights could not be loaded', lib.ipcErrorMessage(error), null));
        });
      }

      root.addEventListener('click', function (event) {
        var tab = event.target.closest('[data-period]');
        if (!tab || tab.getAttribute('aria-selected') === 'true') return;
        var tabs = root.querySelectorAll('[data-period]');
        for (var i = 0; i < tabs.length; i++) tabs[i].setAttribute('aria-selected', String(tabs[i] === tab));
        load(tab.getAttribute('data-period'));
      });
      load(DEFAULT_PERIOD);

      return function teardown() {
        disposed = true;
        stop();
      };
    }
  };
});
