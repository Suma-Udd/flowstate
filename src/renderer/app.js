/* ==========================================================================
   Flowstate: the app shell

   A frameless window with one top bar and a hash router under it. Vanilla JS,
   no framework, no bundler, no build step: loaded as a classic script by
   index.html and required directly by tests/shell.test.js, hence the UMD-ish
   tail.

   What lives here and what does not:

     - here: the route table, the top bar, the theme, the page transitions, the
       update card, and the lifecycle around a view (render, teardown, error);
     - in src/renderer/views/*.js: one file per screen, each a pure
       html(ctx, data) plus an optional mount(root, ctx, data).

   Two things this file is deliberately strict about:

     1. No theme flash, ever. index.html's inline <head> script has already
        stamped the resolved theme onto <html> before the first stylesheet
        paints. Everything here only *changes* the theme; nothing here
        establishes it.
     2. Nothing ticks. The shell is event-driven: hashchange, clicks and IPC.
        The one timer is the moment a page takes to leave, and it runs once per
        navigation. A loop in this window is a CPU cost for nothing.
   ========================================================================== */

(function (root, factory) {
  'use strict';
  var api = factory();
  if (typeof module === 'object' && module && module.exports) {
    module.exports = api;
    return;
  }

  root.FlowApp = api;

  /* index.html loads this last, so the document is parsed and every view has
     registered itself by the time this runs. Booting here rather than from a
     second inline <script> keeps the page's only inline block the theme
     bootstrap, which is the one that has to be inline. */
  if (root.document && root.document.querySelector('[data-content]')) {
    api.shell = api.createShell({
      doc: root.document,
      lib: root.FlowLib,
      views: root.FlowViews,
      dots: root.FlowDots,
      bridge: root.flow
    });
    void api.shell.start();
  }
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  /* ---------------------------------------------------------------------
     Routes

     One table drives the router, the top bar, the window title and the
     Settings tabs, so a route cannot exist without a way to reach it. `nav` is
     which item in the bar lights up. The order is the order on screen: going
     to a later route slides forward, going to an earlier one slides back.
     --------------------------------------------------------------------- */

  var DEFAULT_ROUTE = '/dictation';

  var ROUTES = [
    { path: '/welcome', view: 'onboarding', nav: null, title: 'Welcome' },
    { path: '/dictation', view: 'dictation', nav: 'dictation', title: 'Home' },
    { path: '/history', view: 'history', nav: 'history', title: 'History' },
    { path: '/dictionary', view: 'dictionary', nav: 'dictionary', title: 'Dictionary' },
    { path: '/settings/general', view: 'settings-general', nav: 'settings', title: 'General settings' },
    { path: '/settings/cleanup', view: 'settings-cleanup', nav: 'settings', title: 'Cleanup settings' },
    { path: '/settings/system', view: 'settings-system', nav: 'settings', title: 'App settings' },
    { path: '/settings/about', view: 'settings-about', nav: 'settings', title: 'More settings' },
    { path: '/snippets', view: 'snippets', nav: 'settings', title: 'Snippets' },
    { path: '/scratchpad', view: 'scratchpad', nav: 'settings', title: 'Scratchpad' },
    { path: '/insights', view: 'insights', nav: 'settings', title: 'Insights' }
  ];

  var NAV = [
    { key: 'dictation', label: 'Home', path: '/dictation' },
    { key: 'history', label: 'History', path: '/history' },
    { key: 'dictionary', label: 'Dictionary', path: '/dictionary' },
    { key: 'settings', label: 'Settings', path: '/settings/general' }
  ];

  /* Snippets, Scratchpad and Insights are opened from the last tab. */
  var SETTINGS_TABS = [
    { label: 'General', path: '/settings/general' },
    { label: 'Cleanup', path: '/settings/cleanup' },
    { label: 'App', path: '/settings/system' },
    { label: 'More', path: '/settings/about' }
  ];

  /* How long the old page gets to fade before the new one arrives. Shorter
     than its transition on purpose, so a click never feels like waiting. */
  var LEAVE_MS = 130;

  function tabIndex(route) {
    for (var i = 0; i < SETTINGS_TABS.length; i++) {
      if (route && SETTINGS_TABS[i].path === route.path) return i;
    }
    return -1;
  }

  var THEME_MODES = ['light', 'dark', 'system'];

  /** '#/settings/general' -> the route, or null. Trailing slashes tolerated. */
  function parseRoute(hash) {
    var path = String(hash == null ? '' : hash).replace(/^#/, '');
    if (path.length > 1) path = path.replace(/\/+$/, '');
    for (var i = 0; i < ROUTES.length; i++) {
      if (ROUTES[i].path === path) return ROUTES[i];
    }
    return null;
  }

  function routeFor(path) {
    return parseRoute('#' + path);
  }

  /* ---------------------------------------------------------------------
     The shell
     --------------------------------------------------------------------- */

  /**
   * Binds the shell to a document.
   *
   * Options:
   *   doc      the document to render into
   *   lib      FlowLib — icons, escaping, formatting
   *   views    { name: { html(ctx, data), mount?(root, ctx, data) } }
   *   dots     FlowDots, the dot display on Home
   *   bridge   window.flow, the preload bridge. Optional: without it the shell
   *            still renders its chrome and says why the data is missing,
   *            which is what a review build opened in a browser looks like.
   *   location a { hash } object; window.location by default
   */
  function createShell(options) {
    var opts = options || {};
    var doc = opts.doc;
    var lib = opts.lib;
    var views = opts.views || {};
    var bridge = opts.bridge || null;
    var loc = opts.location || (typeof location !== 'undefined' ? location : null);

    if (!doc) throw new Error('createShell needs a document');
    if (!lib) throw new Error('createShell needs FlowLib');

    var html = doc.documentElement;
    var esc = lib.esc;
    var icon = lib.icon;

    var current = null;      // the route on screen
    var previous = null;     // the one before it, for the direction to slide in
    var teardown = null;     // the current view's cleanup, if it registered one
    var renderToken = 0;     // guards against a slow fixture painting over a newer route
    var fixtures = {};       // name -> Promise, so a revisit is instant

    /* --- elements ------------------------------------------------------- */

    function el(selector) {
      var node = doc.querySelector(selector);
      if (!node) throw new Error('the shell is missing ' + selector);
      return node;
    }

    var content = el('[data-content]');
    var brandSlot = el('[data-brand]');
    var navSlot = el('[data-nav]');
    var titlebarSlot = el('[data-window-controls]');

    /* --- theme ---------------------------------------------------------

       main owns the theme: it holds the mode in config, drives
       nativeTheme.themeSource, and resolves system mode to a concrete
       light/dark. The renderer only ever stamps what main tells it, so the
       attribute on <html> and the OS are never able to disagree.
       ------------------------------------------------------------------- */

    function applyTheme(theme) {
      if (!theme) return;
      if (theme.resolved === 'light' || theme.resolved === 'dark') {
        html.setAttribute('data-theme', theme.resolved);
      }
      if (THEME_MODES.indexOf(theme.mode) !== -1) {
        html.setAttribute('data-theme-mode', theme.mode);
      }
    }

    function themeState() {
      return {
        mode: html.getAttribute('data-theme-mode') || 'system',
        resolved: html.getAttribute('data-theme') || 'light'
      };
    }

    function setTheme(mode) {
      if (THEME_MODES.indexOf(mode) === -1) {
        return Promise.reject(new Error('unknown theme mode: ' + mode));
      }
      var previous = themeState();
      // Stamp the mode immediately so the control cannot look unresponsive while
      // the write to disk completes; the resolved theme arrives with the reply,
      // because only main knows what System currently means.
      html.setAttribute('data-theme-mode', mode);
      if (!bridge || !bridge.theme) return Promise.resolve(themeState());
      return bridge.theme.set(mode).then(function (theme) {
        applyTheme(theme);
        return theme;
      }, function (error) {
        // A theme that did not persist must not stay on screen: the next launch
        // would come up in the old one and the toggle would look broken.
        applyTheme(previous);
        html.setAttribute('data-theme-mode', previous.mode);
        throw error;
      });
    }

    /* --- data ----------------------------------------------------------

       What a screen shows before its live channels answer, and all it shows
       when there is no bridge at all.
       ------------------------------------------------------------------- */

    function fixture(name) {
      if (!name) return Promise.resolve(null);
      if (!fixtures[name]) {
        if (!bridge || !bridge.fixtures) {
          fixtures[name] = Promise.reject(
            new Error('the preload bridge is unavailable, so ' + name + ' cannot be read')
          );
        } else {
          fixtures[name] = bridge.fixtures.get(name);
        }
      }
      return fixtures[name];
    }

    /* --- chrome --------------------------------------------------------- */

    /* Painted once, then only the marked item changes, so the marker behind it
       can slide from the old one to the new one. */
    function paintNav(activeKey) {
      var items = navSlot.querySelectorAll('.nav-item');
      if (items.length !== NAV.length) {
        navSlot.innerHTML = NAV.map(function (item) {
          return '<a class="nav-item" href="#' + esc(item.path) + '"'
            + (item.key === activeKey ? ' aria-current="page"' : '') + '>'
            + esc(item.label) + '</a>';
        }).join('') + '<span class="glide" aria-hidden="true"></span>';
        return;
      }
      for (var i = 0; i < items.length; i++) {
        if (NAV[i].key === activeKey) items[i].setAttribute('aria-current', 'page');
        else items[i].removeAttribute('aria-current');
      }
    }

    /* Minimise / maximise / close, in the Windows order and with the Windows
       behaviours: maximise toggles to restore, close destroys the window and
       leaves the app running in the tray. Double-clicking the drag region
       maximises too — that comes free with -webkit-app-region: drag. */
    var WINDOW_BUTTONS = [
      { action: 'minimise', label: 'Minimise', icon: 'winMinimise' },
      { action: 'maximise', label: 'Maximise', icon: 'winMaximise' },
      { action: 'close', label: 'Close', icon: 'winClose', cls: ' is-close' }
    ];

    function paintTitlebar(maximised) {
      titlebarSlot.innerHTML = WINDOW_BUTTONS.map(function (button) {
        var isMaximise = button.action === 'maximise';
        var label = isMaximise && maximised ? 'Restore' : button.label;
        var glyph = isMaximise && maximised ? 'winRestore' : button.icon;
        return '<button type="button" class="titlebar-btn' + (button.cls || '') + '"'
          + ' data-window-action="' + button.action + '" aria-label="' + esc(label) + '"'
          + ' title="' + esc(label) + '">' + icon(glyph) + '</button>';
      }).join('');
    }

    function onTitlebarClick(event) {
      var button = event.target.closest('[data-window-action]');
      if (!button || !bridge || !bridge.window) return;
      var action = button.getAttribute('data-window-action');
      if (action === 'minimise') bridge.window.minimise();
      else if (action === 'maximise') bridge.window.toggleMaximise();
      else if (action === 'close') bridge.window.close();
    }

    /* --- dictation state ------------------------------------------------

       Stamped on <html>, so any screen can react to it in CSS: the key caps
       press down and the red dot moves to the big display while you talk.
       ------------------------------------------------------------------- */

    function paintLive(event) {
      var state = event && event.state;
      if (state === 'listening' || state === 'thinking') html.setAttribute('data-live', state);
      else html.removeAttribute('data-live');
    }

    /* --- update card ----------------------------------------------------

       Main owns the updater and pushes its state. This only draws it: the
       announcement, the notes, one button to accept and one to wait. */

    var updateSlot = doc.querySelector('[data-update-card]');
    var UPDATE_PHASES = ['available', 'downloading', 'verifying', 'installing', 'error'];

    function paintUpdate(state) {
      if (!updateSlot) return;
      var phase = state && state.phase;
      // An error with no version is a failed manual check, which belongs to
      // the About screen, not to a card about an update that exists.
      if (!state || !state.version || UPDATE_PHASES.indexOf(phase) === -1) {
        updateSlot.hidden = true;
        updateSlot.innerHTML = '';
        return;
      }
      var head = '<h2 class="update-card-head">Flowstate ' + esc(state.version) + ' is here</h2>';
      var body = '';
      if (phase === 'available') {
        body = (state.notes ? '<p class="update-notes">' + esc(state.notes) + '</p>' : '')
          + '<div class="btn-row">'
          + '<button type="button" class="btn is-primary on-accent" data-update-action="install">Update</button>'
          + '<button type="button" class="btn is-quiet" data-update-action="later">Later</button></div>';
      } else if (phase === 'downloading') {
        var percent = Math.round((state.progress || 0) * 100);
        body = '<progress class="progress" max="100" value="' + percent + '">' + percent + '%</progress>'
          + '<p class="update-notes">Downloading… ' + percent + '%</p>';
      } else if (phase === 'verifying') {
        body = '<p class="update-notes">Checking the download…</p>';
      } else if (phase === 'installing') {
        body = '<p class="update-notes">Installing. Flowstate restarts by itself in a moment.</p>';
      } else if (phase === 'error') {
        body = '<div class="notice is-danger">' + icon('alert') + '<p>' + esc(state.error || 'The update failed.') + '</p></div>'
          + '<div class="btn-row">'
          + '<button type="button" class="btn" data-update-action="install">Try again</button>'
          + '<button type="button" class="btn is-quiet" data-update-action="later">Dismiss</button></div>';
      }
      updateSlot.innerHTML = head + body;
      updateSlot.hidden = false;
    }

    function onUpdateClick(event) {
      var button = event.target.closest('[data-update-action]');
      if (!button || !bridge || !bridge.update) return;
      var action = button.getAttribute('data-update-action');
      if (action === 'install') bridge.update.install().catch(report);
      else if (action === 'later') bridge.update.dismiss().then(paintUpdate).catch(report);
    }

    /* --- views ---------------------------------------------------------- */

    /* Every view is handed the same context. Nothing in views/ reaches for a
       global: what it cannot get from here it cannot do, which is what keeps
       them unit-testable without a browser. */
    function context() {
      return {
        lib: lib,
        bridge: bridge,
        dots: opts.dots || null,
        route: current,
        navigate: navigate,
        settingsTabs: SETTINGS_TABS,
        views: views,
        theme: themeState(),
        setTheme: setTheme,
        tabs: tabsMarkup
      };
    }

    function tabsMarkup(activePath) {
      return '<nav class="tabs" aria-label="Settings sections">'
        + SETTINGS_TABS.map(function (tab) {
            return '<a class="tab" href="#' + esc(tab.path) + '" aria-selected="'
              + (tab.path === activePath ? 'true' : 'false') + '">' + esc(tab.label) + '</a>';
          }).join('')
        + '<span class="glide" aria-hidden="true"></span></nav>';
    }

    function runTeardown() {
      if (typeof teardown === 'function') {
        try { teardown(); } catch (error) { report(error); }
      }
      teardown = null;
    }

    function report(error) {
      /* Renderer errors are surfaced, never swallowed: a blank pane is
         indistinguishable from a layout bug. Settings, More shows the same list
         from main's log. */
      if (typeof console !== 'undefined' && console.error) console.error(error);
    }

    function fail(error) {
      content.className = 'content';
      content.innerHTML = '<div class="view"><div class="empty">' + icon('alert')
        + '<p class="empty-title">This screen could not load</p>'
        + '<p class="empty-body">' + esc(error && error.message ? error.message : String(error))
        + '</p></div></div>';
      html.setAttribute('data-ready', 'error');
      report(error);
    }

    /* True when only the part under the settings tabs changes. */
    function isTabChange() {
      return tabIndex(previous) !== -1 && tabIndex(current) !== -1;
    }

    /* The view element is recreated on every navigation, which is what makes it
       animate in without a class-toggling reflow dance. */
    function viewMarkup(view, markup) {
      var from = ROUTES.indexOf(previous);
      var to = ROUTES.indexOf(current);
      return '<div class="view' + (view.fill ? ' is-fill' : '') + (isTabChange() ? ' is-tab' : '') + '"'
        + (previous && from !== to ? ' data-dir="' + (to > from ? 'forward' : 'back') + '"' : '')
        + '>' + markup + '</div>';
    }

    /* The tabs were rebuilt with the page, so their marker is already at the
       new place. Play the slide it would have made. */
    function slideTabs(mounted) {
      var glide = mounted.querySelector('.tabs .glide');
      var from = tabIndex(previous);
      if (!isTabChange() || !glide || typeof glide.animate !== 'function') return;
      var style = doc.defaultView.getComputedStyle(glide);
      var ms = parseFloat(style.transitionDuration) * 1000;
      if (!ms) return; // reduced motion
      glide.animate(
        [{ transform: 'translateX(' + from * 100 + '%)' }, { transform: style.transform }],
        { duration: ms, easing: style.transitionTimingFunction.split('), ')[0].replace(/\)?$/, ')') }
      );
    }

    /* The page that had focus is gone. Keyboard focus goes to the new one, or
       back to the tab that was just used. */
    function moveFocus(mounted, wasInTabs) {
      content.setAttribute('tabindex', '-1');
      if (!previous || typeof content.focus !== 'function') return;
      var active = doc.activeElement;
      if (active && active !== doc.body && content.contains(active)) return; // the view chose
      var tab = wasInTabs && mounted.querySelector('.tab[aria-selected="true"]');
      (tab || content).focus({ preventScroll: true });
    }

    function paintView(route, data) {
      var view = views[route.view];
      var ctx = context();
      var active = doc.activeElement;
      var wasInTabs = Boolean(active && active.closest && active.closest('.tabs'));

      content.className = 'content' + (view.fill ? ' is-fill' : '');
      content.innerHTML = viewMarkup(view, view.html(ctx, data));
      content.scrollTop = 0;

      var mounted = content.firstElementChild;
      slideTabs(mounted);
      if (typeof view.mount === 'function') {
        teardown = view.mount(mounted, ctx, data) || null;
      }
      moveFocus(mounted, wasInTabs);
      html.setAttribute('data-ready', 'true');
    }

    /* A screen whose data is slow gets a placeholder in its own shape instead
       of an empty window. */
    function paintSkeleton(view) {
      if (typeof view.skeleton !== 'function') return;
      content.className = 'content';
      content.innerHTML = viewMarkup(view, view.skeleton(context()));
    }

    /* Lets the page on screen fade before the next one comes in. */
    function leave() {
      var win = doc.defaultView;
      if (!previous || isTabChange() || typeof content.animate !== 'function'
          || win.matchMedia('(prefers-reduced-motion: reduce)').matches) return Promise.resolve();
      content.classList.add('is-leaving');
      return new Promise(function (resolve) { win.setTimeout(resolve, LEAVE_MS); });
    }

    function render(route) {
      var token = ++renderToken;
      var view = views[route.view];

      previous = current;
      current = route;
      html.setAttribute('data-route', route.path);
      doc.title = route.title + ' · Flowstate';
      paintNav(route.nav);
      html.removeAttribute('data-ready');
      runTeardown();

      if (!view) {
        fail(new Error('no view is registered for ' + route.path));
        return Promise.resolve();
      }

      var loaded = false;
      var data = fixture(view.fixture).then(function (value) { loaded = true; return value; });
      data.catch(function () { loaded = true; }); // handled below, once the old page has left

      return leave()
        .then(function () {
          if (token === renderToken && !loaded) paintSkeleton(view);
          return data;
        })
        .then(function (value) {
          if (token !== renderToken) return; // a newer navigation won
          paintView(route, value);
        })
        .catch(function (error) {
          if (token !== renderToken) return;
          fail(error);
        });
    }

    function navigate(path) {
      var route = routeFor(path);
      if (!route) return Promise.resolve();
      if (loc && loc.hash !== '#' + route.path) {
        loc.hash = '#' + route.path; // hashchange drives the render
        return Promise.resolve();
      }
      return render(route);
    }

    /* --- lifecycle ------------------------------------------------------ */

    function onHashChange() {
      var route = parseRoute(loc && loc.hash);
      if (!route) {
        // An unknown hash is a typo or a stale link, not a 404 page: send it
        // home rather than showing the user an error they cannot act on.
        if (loc) loc.hash = '#' + DEFAULT_ROUTE;
        return;
      }
      if (current && current.path === route.path) return;
      void render(route);
    }

    var listeners = [];

    function on(target, event, handler) {
      if (!target || typeof target.addEventListener !== 'function') return;
      target.addEventListener(event, handler);
      listeners.push([target, event, handler]);
    }

    function start() {
      brandSlot.innerHTML = '<span class="brand-mark" aria-hidden="true"></span>'
        + '<span>Flowstate</span>';
      paintTitlebar(false);
      paintNav(null);
      on(titlebarSlot, 'click', onTitlebarClick);
      on(updateSlot, 'click', onUpdateClick);
      if (bridge && bridge.update) {
        bridge.update.onChange(paintUpdate);
        bridge.update.state().then(paintUpdate).catch(report);
      }
      on(doc.defaultView, 'hashchange', onHashChange);

      if (bridge && bridge.window) {
        if (typeof bridge.window.onStateChange === 'function') {
          bridge.window.onStateChange(function (state) {
            paintTitlebar(Boolean(state && state.maximised));
            html.setAttribute('data-maximised', state && state.maximised ? 'true' : 'false');
          });
        }
        if (typeof bridge.window.state === 'function') {
          bridge.window.state().then(function (state) {
            paintTitlebar(Boolean(state && state.maximised));
          }).catch(report);
        }
      }

      /* Two independent signals for a live OS theme change, because System mode
         silently stopping to follow Windows is the kind of bug nobody notices
         for a week: main's nativeTheme event, and the renderer's own media
         query, which Chromium updates from themeSource. Both converge on
         applyTheme, and applying the same theme twice is a no-op. */
      if (bridge && bridge.theme && typeof bridge.theme.onSystemChange === 'function') {
        bridge.theme.onSystemChange(applyTheme);
      }
      var view = doc.defaultView;
      if (view && typeof view.matchMedia === 'function') {
        var dark = view.matchMedia('(prefers-color-scheme: dark)');
        var onMedia = function () {
          if (themeState().mode !== 'system') return;
          applyTheme({ mode: 'system', resolved: dark.matches ? 'dark' : 'light' });
        };
        on(dark, 'change', onMedia);
      }

      if (bridge && bridge.dictation && typeof bridge.dictation.onStateChange === 'function') {
        bridge.dictation.onStateChange(paintLive);
      }

      var route = parseRoute(loc && loc.hash) || routeFor(DEFAULT_ROUTE);
      if (loc && loc.hash !== '#' + route.path) loc.hash = '#' + route.path;
      return render(route);
    }

    function destroy() {
      runTeardown();
      for (var i = 0; i < listeners.length; i++) {
        listeners[i][0].removeEventListener(listeners[i][1], listeners[i][2]);
      }
      listeners = [];
    }

    return {
      start: start,
      destroy: destroy,
      navigate: navigate,
      route: function () { return current; },
      theme: themeState,
      setTheme: setTheme,
      /* Test and debug seams. */
      applyTheme: applyTheme,
      paintTitlebar: paintTitlebar
    };
  }

  return {
    DEFAULT_ROUTE: DEFAULT_ROUTE,
    ROUTES: ROUTES,
    NAV: NAV,
    SETTINGS_TABS: SETTINGS_TABS,
    THEME_MODES: THEME_MODES,
    parseRoute: parseRoute,
    routeFor: routeFor,
    createShell: createShell
  };
});
