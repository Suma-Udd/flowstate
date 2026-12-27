/**
 * The app's frame: top bar, routes, theme, and the markup of every screen,
 * driven against a small fake document. The app behind it is tested in Rust
 * (src-tauri), and in a real window by scripts/windows-e2e.ps1.
 */

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.join(__dirname, '..');
const RENDERER = path.join(ROOT, 'src', 'renderer');
const VIEWS = path.join(RENDERER, 'views');

const read = (...parts) => fs.readFileSync(path.join(...parts), 'utf8');

const INDEX_HTML = read(RENDERER, 'index.html');
const APP_JS = read(RENDERER, 'app.js');
const LIB_JS = read(RENDERER, 'lib.js');
const BRIDGE_JS = read(ROOT, 'src-tauri', 'src', 'bridge.js');
const APP_CSS = read(RENDERER, 'styles', 'app.css');

const FlowApp = require('../src/renderer/app.js');
const FlowLib = require('../src/renderer/lib.js');

const VIEW_FILES = [
  'dictation',
  'history',
  'dictionary',
  'snippets',
  'scratchpad',
  'insights',
  'settings-general',
  'settings-cleanup',
  'settings-system',
  'settings-about',
  'onboarding',
];

const views = {};
for (const name of VIEW_FILES) views[name] = require(path.join(VIEWS, `${name}.js`));

const fixture = (name) =>
  JSON.parse(read(RENDERER, 'fixtures', `${name}.json`));

/* ---------------------------------------------------------------------------
   1. Token discipline
   --------------------------------------------------------------------------- */

const stripComments = (source) =>
  source.replace(/\/\*[\s\S]*?\*\//g, '').replace(/<!--[\s\S]*?-->/g, '');

test('the shell introduces no colour literals', () => {
  const sources = [['app.css', APP_CSS], ['index.html', INDEX_HTML],
    ['app.js', APP_JS], ['lib.js', LIB_JS]];
  for (const name of VIEW_FILES) sources.push([`views/${name}.js`, read(VIEWS, `${name}.js`)]);

  for (const [name, source] of sources) {
    const clean = stripComments(source);
    const hex = clean.match(/#(?:[0-9A-Fa-f]{3}|[0-9A-Fa-f]{6}|[0-9A-Fa-f]{8})\b/g) || [];
    assert.deepEqual(hex, [], `${name} contains colour literals: ${hex.join(', ')}`);

    const built = clean.match(/\b(?:rgba?|hsla?|oklch|lab|color-mix)\s*\(/g) || [];
    assert.deepEqual(built, [], `${name} builds colours inline: ${built.join(', ')}`);
  }
});

test('the titlebar hardcodes no lengths, durations or shadow', () => {
  // Same sweep tests/mockups.test.js runs over app.css, repeated here so a
  // regression in the block this issue added is attributed to this issue.
  const clean = stripComments(APP_CSS)
    .replace(/@media[^{]*/g, '@media ')
    .replace(/\bmax\(0px\b/g, 'max(0');
  const hits = clean.match(/(?<![\w-])\d*\.?\d+(?:px|ms|s)\b/g) || [];
  assert.deepEqual(hits, [], `app.css hardcodes lengths or durations: ${hits.join(', ')}`);

  const shadows = (APP_CSS.match(/box-shadow\s*:\s*([^;]+);/g) || [])
    .filter((declaration) => !/:\s*none\s*;/.test(declaration));
  assert.deepEqual(shadows, [], 'app.css sets a box-shadow');
});

test('only transform and opacity are animated', () => {
  const ALLOWED = new Set([
    'transform', 'opacity', 'color', 'background-color', 'border-color',
    'outline-color', 'text-decoration-color', 'stroke', 'fill', 'none',
  ]);

  const clean = stripComments(APP_CSS);
  for (const [, value] of clean.matchAll(/transition\s*:\s*([^;]+);/g)) {
    for (const part of value.split(',')) {
      const property = part.trim().split(/\s+/)[0];
      assert.ok(ALLOWED.has(property), `app.css transitions "${property}"`);
    }
  }

  // The route transition is a keyframe animation, so it is checked by hand:
  // nothing in it may lay out a frame.
  const keyframes = /@keyframes view-in\s*\{([\s\S]*?)\n\}/.exec(clean);
  assert.ok(keyframes, 'app.css has no view-in keyframes');
  const properties = [...keyframes[1].matchAll(/([a-z-]+)\s*:/g)].map((match) => match[1]);
  for (const property of properties) {
    assert.ok(ALLOWED.has(property), `the route animation animates "${property}"`);
  }
});

test('no view writes an inline style attribute', () => {
  /* index.html sets style-src 'self' with no 'unsafe-inline', so a style
     attribute in a view would silently do nothing. Geometry that comes from data
     goes through the CSSOM in mount() instead. */
  for (const name of VIEW_FILES) {
    const source = stripComments(read(VIEWS, `${name}.js`));
    assert.ok(!/style="/.test(source), `views/${name}.js writes a style attribute`);
  }
  assert.ok(!/style="/.test(stripComments(APP_JS)), 'app.js writes a style attribute');
});

/* ---------------------------------------------------------------------------
   2. Routes and chrome
   --------------------------------------------------------------------------- */

test('every route has a view, and every view is reachable', () => {
  const routed = FlowApp.ROUTES.map((route) => route.view);
  assert.deepEqual([...routed].sort(), [...VIEW_FILES].sort(),
    'the route table and views/ disagree about which screens exist');

  for (const route of FlowApp.ROUTES) {
    assert.ok(views[route.view], `${route.path} has no view module`);
    assert.equal(typeof views[route.view].html, 'function',
      `${route.view} does not render markup`);
    assert.match(INDEX_HTML, new RegExp(`views/${route.view}\\.js`),
      `index.html does not load views/${route.view}.js`);
  }
});

test('every nav item points at a route that exists', () => {
  for (const item of [...FlowApp.NAV, ...FlowApp.SETTINGS_TABS]) {
    assert.ok(FlowApp.routeFor(item.path), `${item.label} points at ${item.path}, which is not a route`);
  }

  // Every nav key is a nav target of some route, or the item can never light up.
  const navKeys = new Set(FlowApp.ROUTES.map((route) => route.nav));
  for (const item of FlowApp.NAV) {
    assert.ok(navKeys.has(item.key), `nothing ever makes ${item.key} current`);
  }
});

test('the router tolerates the hashes a real window produces', () => {
  assert.equal(FlowApp.parseRoute('#/dictation').view, 'dictation');
  assert.equal(FlowApp.parseRoute('/dictation').view, 'dictation');
  assert.equal(FlowApp.parseRoute('#/settings/general').view, 'settings-general');
  assert.equal(FlowApp.parseRoute('#/settings/general/').view, 'settings-general');
  for (const hash of ['', '#', '#/', '#/nope', '#/settings', null, undefined]) {
    assert.equal(FlowApp.parseRoute(hash), null, `${String(hash)} matched a route`);
  }
});

test('the default route is the home screen', () => {
  assert.equal(FlowApp.DEFAULT_ROUTE, '/dictation');
  assert.equal(FlowApp.routeFor(FlowApp.DEFAULT_ROUTE).view, 'dictation');
});

/* ---------------------------------------------------------------------------
   3. The shell, driven against a fake document

   Small enough to fake honestly: the shell touches three slots, the document
   element's attributes, and two event targets.
   --------------------------------------------------------------------------- */

function fakeElement(doc, tag) {
  return {
    tagName: tag,
    doc,
    attributes: {},
    listeners: {},
    innerHTML: '',
    className: '',
    value: '',          // a real input or textarea always has one
    style: { setProperty() {}, width: '', gridColumn: '', gridTemplateColumns: '' },
    ownerDocument: doc,
    setAttribute(name, value) { this.attributes[name] = String(value); },
    getAttribute(name) { return name in this.attributes ? this.attributes[name] : null; },
    removeAttribute(name) { delete this.attributes[name]; },
    addEventListener(type, handler) { (this.listeners[type] ||= []).push(handler); },
    removeEventListener(type, handler) {
      this.listeners[type] = (this.listeners[type] || []).filter((fn) => fn !== handler);
    },
    emit(type, event) {
      for (const handler of this.listeners[type] || []) handler(event || {});
    },
    /* A view's mount() looks up its own slots inside the pane it was handed.
       Every lookup resolves to a fresh element: this cannot prove a view found
       the right node, but it does prove none of them throws on a well-shaped
       document — and `npm run shell:shoot` renders them in a real one. */
    querySelector() { return fakeElement(doc, 'div'); },
    querySelectorAll() { return []; },
    get firstElementChild() { return fakeElement(doc, 'div'); },
  };
}

function fakeDom() {
  const doc = { title: '' };
  const html = fakeElement(doc, 'html');
  const slots = {
    '[data-content]': fakeElement(doc, 'main'),
    '[data-brand]': fakeElement(doc, 'div'),
    '[data-nav]': fakeElement(doc, 'nav'),
    '[data-window-controls]': fakeElement(doc, 'div'),
  };

  const media = {
    matches: false,
    listeners: {},
    addEventListener(type, handler) { (this.listeners[type] ||= []).push(handler); },
    removeEventListener() {},
    emit(matches) {
      this.matches = matches;
      for (const handler of this.listeners.change || []) handler({ matches });
    },
  };

  const view = fakeElement(doc, 'window');
  view.matchMedia = () => media;

  doc.documentElement = html;
  doc.defaultView = view;
  doc.querySelector = (selector) => slots[selector] || null;
  doc.addEventListener = () => {};
  doc.removeEventListener = () => {};

  return { doc, html, slots, window: view, media };
}

/** A bridge that behaves like the real one, with the calls it received. */
function fakeBridge({ mode = 'system', resolved = 'light', failTheme = false } = {}) {
  const calls = [];
  const state = { mode, resolved };
  const subscribers = {};
  return {
    calls,
    state,
    emitTheme(next) {
      Object.assign(state, next);
      for (const fn of subscribers.theme || []) fn({ ...state });
    },
    emitWindow(next) {
      for (const fn of subscribers.window || []) fn(next);
    },
    theme: {
      initial: () => ({ ...state }),
      get: () => Promise.resolve({ ...state }),
      set(next) {
        calls.push(['theme.set', next]);
        if (failTheme) return Promise.reject(new Error('config is read-only'));
        state.mode = next;
        state.resolved = next === 'system' ? 'light' : next;
        return Promise.resolve({ ...state });
      },
      onSystemChange(fn) { (subscribers.theme ||= []).push(fn); return () => {}; },
    },
    window: {
      minimise() { calls.push(['window.minimise']); return Promise.resolve({ maximised: false }); },
      toggleMaximise() { calls.push(['window.toggleMaximise']); return Promise.resolve({ maximised: true }); },
      close() { calls.push(['window.close']); return Promise.resolve({ closed: true }); },
      state: () => Promise.resolve({ maximised: false }),
      onStateChange(fn) { (subscribers.window ||= []).push(fn); return () => {}; },
    },
    fixtures: {
      get(name) {
        calls.push(['fixtures.get', name]);
        try { return Promise.resolve(fixture(name)); } catch (error) { return Promise.reject(error); }
      },
    },
  };
}

/* A stub view per route: the router's behaviour is what is under test here, and
   the real views' markup is checked separately below. */
function stubViews() {
  const stubs = {};
  for (const name of VIEW_FILES) {
    stubs[name] = { fixture: views[name].fixture, html: () => `<p>${name}</p>` };
  }
  return stubs;
}

function mountShell(options = {}) {
  const dom = fakeDom();
  const bridge = options.bridge || fakeBridge(options.theme);
  const shell = FlowApp.createShell({
    doc: dom.doc,
    lib: FlowLib,
    views: options.views || stubViews(),
    bridge,
    location: { hash: options.hash || '' },
  });
  return { ...dom, bridge, shell };
}

test('the shell renders the default route and lights up its nav item', async () => {
  const { shell, doc, html, slots } = mountShell();
  await shell.start();

  assert.equal(shell.route().path, '/dictation');
  assert.equal(html.getAttribute('data-route'), '/dictation');
  assert.equal(html.getAttribute('data-ready'), 'true');
  assert.equal(doc.title, 'Home · Flowstate');
  assert.match(slots['[data-nav]'].innerHTML, /href="#\/dictation"[^>]*aria-current="page"/);
  assert.match(slots['[data-content]'].innerHTML, /<div class="view"/);
  assert.match(slots['[data-brand]'].innerHTML, /Flowstate/);
});

test('the top bar has the four screens, and the rest is reachable from Settings', async () => {
  const { shell, slots } = mountShell();
  await shell.start();

  assert.deepEqual(FlowApp.NAV.map((item) => item.label), ['Home', 'History', 'Dictionary', 'Settings']);
  for (const item of FlowApp.NAV) {
    assert.match(slots['[data-nav]'].innerHTML, new RegExp(`href="#${item.path}"`), `${item.label} is missing`);
  }

  const more = read(VIEWS, 'settings-about.js');
  for (const path of ['/snippets', '/scratchpad', '/insights']) {
    assert.ok(more.includes(path), `nothing links to ${path}`);
  }
});

test('a saved route is honoured on launch, and an unknown one is sent home', async () => {
  const deep = mountShell({ hash: '#/insights' });
  await deep.shell.start();
  assert.equal(deep.shell.route().path, '/insights');

  const nonsense = mountShell({ hash: '#/does-not-exist' });
  await nonsense.shell.start();
  assert.equal(nonsense.shell.route().path, '/dictation',
    'an unknown hash should land on the home screen, not an error');
});

test('navigating writes the hash, and the hashchange renders', async () => {
  const dom = fakeDom();
  const location = { hash: '' };
  const bridge = fakeBridge();
  const shell = FlowApp.createShell({
    doc: dom.doc, lib: FlowLib, views: stubViews(), bridge, location,
  });
  await shell.start();

  await shell.navigate('/settings/system');
  assert.equal(location.hash, '#/settings/system');

  // The real window fires hashchange; the fake one has to be told.
  dom.window.emit('hashchange');
  await new Promise((resolve) => setImmediate(resolve));

  assert.equal(shell.route().path, '/settings/system');
  assert.equal(dom.doc.title, 'App settings · Flowstate');
  assert.match(dom.slots['[data-nav]'].innerHTML, /href="#\/settings\/general"[^>]*aria-current/);
});

test('every route renders and mounts the real view without throwing', async () => {
  for (const route of FlowApp.ROUTES) {
    const { shell, html } = mountShell({ hash: `#${route.path}`, views });
    await shell.start();
    assert.equal(html.getAttribute('data-ready'), 'true', `${route.path} did not render`);
  }
});

test('a screen whose data will not load says so instead of going blank', async () => {
  const bridge = fakeBridge();
  bridge.fixtures.get = () => Promise.reject(new Error('the channel is gone'));
  const { shell, html, slots } = mountShell({ bridge });
  await shell.start();

  assert.equal(html.getAttribute('data-ready'), 'error');
  assert.match(slots['[data-content]'].innerHTML, /This screen could not load/);
  assert.match(slots['[data-content]'].innerHTML, /the channel is gone/);
});

test('the titlebar has minimise, maximise and close, and each does its job', async () => {
  const { shell, slots, bridge } = mountShell();
  await shell.start();

  const titlebar = slots['[data-window-controls]'];
  for (const action of ['minimise', 'maximise', 'close']) {
    assert.match(titlebar.innerHTML, new RegExp(`data-window-action="${action}"`));
  }
  assert.match(titlebar.innerHTML, /aria-label="Minimise"/);
  assert.match(titlebar.innerHTML, /aria-label="Close"/);
  assert.match(titlebar.innerHTML, /class="titlebar-btn is-close"/);
  assert.ok(!/<div[^>]*data-window-action/.test(titlebar.innerHTML),
    'the window controls must be real buttons');

  for (const action of ['minimise', 'maximise', 'close']) {
    titlebar.emit('click', { target: { closest: () => ({ getAttribute: () => action }) } });
  }
  assert.deepEqual(bridge.calls, [
    ['fixtures.get', 'dictation'],
    ['window.minimise'],
    ['window.toggleMaximise'],
    ['window.close'],
  ]);
});

test('maximising swaps the glyph to restore', async () => {
  const { shell, slots, bridge, html } = mountShell();
  await shell.start();

  bridge.emitWindow({ maximised: true });
  assert.match(slots['[data-window-controls]'].innerHTML, /aria-label="Restore"/);
  assert.equal(html.getAttribute('data-maximised'), 'true');

  bridge.emitWindow({ maximised: false });
  assert.match(slots['[data-window-controls]'].innerHTML, /aria-label="Maximise"/);
});

/* ---------------------------------------------------------------------------
   4. Theme
   --------------------------------------------------------------------------- */

test('the theme control writes the mode through and applies the resolved theme', async () => {
  const { shell, html, bridge } = mountShell({ theme: { mode: 'system', resolved: 'light' } });
  await shell.start();

  await shell.setTheme('dark');
  assert.deepEqual(bridge.calls.at(-1), ['theme.set', 'dark']);
  assert.equal(html.getAttribute('data-theme'), 'dark');
  assert.equal(html.getAttribute('data-theme-mode'), 'dark');

  await shell.setTheme('system');
  assert.equal(html.getAttribute('data-theme-mode'), 'system');
  assert.equal(html.getAttribute('data-theme'), 'light', 'System did not resolve');
});

test('an unknown mode is refused rather than stamped', async () => {
  const { shell, html } = mountShell();
  await shell.start();
  await assert.rejects(() => shell.setTheme('sepia'), /unknown theme mode/);
  assert.equal(html.getAttribute('data-theme-mode'), null);
});

test('a theme that could not be saved does not stay on screen', async () => {
  const bridge = fakeBridge({ mode: 'light', resolved: 'light', failTheme: true });
  const { shell, html } = mountShell({ bridge });
  await shell.start();
  shell.applyTheme({ mode: 'light', resolved: 'light' });

  await assert.rejects(() => shell.setTheme('dark'), /read-only/);
  assert.equal(html.getAttribute('data-theme-mode'), 'light',
    'the control would claim a mode the next launch will not honour');
  assert.equal(html.getAttribute('data-theme'), 'light');
});

test('System mode follows Windows live, from either signal', async () => {
  const { shell, html, bridge, media } = mountShell({ theme: { mode: 'system', resolved: 'light' } });
  await shell.start();
  shell.applyTheme({ mode: 'system', resolved: 'light' });

  // the app's own event.
  bridge.emitTheme({ mode: 'system', resolved: 'dark' });
  assert.equal(html.getAttribute('data-theme'), 'dark');

  // And the renderer's own media query, in case the event never arrives.
  bridge.emitTheme({ mode: 'system', resolved: 'dark' });
  media.emit(false);
  assert.equal(html.getAttribute('data-theme'), 'light');
});

test('a pinned theme ignores the OS changing underneath it', async () => {
  const { shell, html, media } = mountShell({ theme: { mode: 'dark', resolved: 'dark' } });
  await shell.start();
  shell.applyTheme({ mode: 'dark', resolved: 'dark' });

  media.emit(false);
  assert.equal(html.getAttribute('data-theme'), 'dark', 'Dark mode followed the OS to light');
});

test('the theme is set before the stylesheets load, from a synchronous read', () => {
  // No theme flash on launch, ever. If the inline script runs after the <link>
  // elements the first frame paints in the wrong theme, and if it asks over an
  // async channel it paints before the answer arrives.
  const script = INDEX_HTML.indexOf('data-theme');
  const firstLink = INDEX_HTML.indexOf('<link rel="stylesheet"');
  assert.notEqual(script, -1, 'index.html never sets data-theme');
  assert.ok(script < firstLink, 'the theme script runs after the stylesheets');
  assert.match(INDEX_HTML, /flow\.theme\.initial\(\)/);
  assert.match(BRIDGE_JS, /initial: function \(\) \{ return THEME_NOW; \}/);
});

test('index.html loads the token stack in order', () => {
  const order = ['tokens.css', 'base.css', 'app.css', 'screens.css']
    .map((file) => INDEX_HTML.indexOf(file));
  assert.ok(order.every((at) => at !== -1), 'index.html is missing a stylesheet');
  for (let i = 1; i < order.length; i++) {
    assert.ok(order[i] > order[i - 1], 'index.html loads its stylesheets out of order');
  }
});

test('the renderer cannot reach the network', () => {
  // Only the app itself can be reached. A stray fetch() in a screen must fail
  // rather than quietly send something off the PC.
  const csp = /<meta http-equiv="Content-Security-Policy" content="([^"]+)"/.exec(INDEX_HTML);
  assert.ok(csp, 'index.html declares no CSP');
  assert.match(csp[1], /default-src 'none'/);
  assert.match(csp[1], /connect-src ipc: http:\/\/ipc\.localhost;/);
  assert.match(csp[1], /style-src 'self'(?!.*unsafe-inline)/);
});

/* ---------------------------------------------------------------------------
   5. The views' markup
   --------------------------------------------------------------------------- */

test('every view renders its screen from the real fixture', () => {
  const ctx = {
    lib: FlowLib,
    theme: { mode: 'system', resolved: 'light' },
    tabs: (active) => `<nav class="tabs">${active}</nav>`,
  };

  for (const name of VIEW_FILES) {
    // The first-run setup is a flow, not a screen: no fixture and no page
    // title. tests/onboarding.test.js covers it.
    if (name === 'onboarding') continue;
    const view = views[name];
    const html = view.html(ctx, fixture(view.fixture));

    assert.ok(html.length > 400, `${name} rendered almost nothing`);
    assert.match(html, /<h1 class="page-title">/, `${name} has no page title`);
    assert.ok(!/undefined|NaN|\[object Object\]/.test(html),
      `${name} rendered a hole in its data`);
    // An href="#" would drive the router home the moment it was clicked.
    assert.ok(!/href="#"/.test(html), `${name} has an href="#" inside a hash-routed app`);
    // Icon-only buttons say what they do.
    for (const [, attrs] of html.matchAll(/<button([^>]*class="[^"]*btn-icon[^"]*"[^>]*)>/g)) {
      assert.match(attrs, /aria-label=/, `${name} has an unlabelled icon button`);
    }
    assert.ok(!/role="button"/.test(html), `${name} fakes a button`);
  }
});

test('the settings screens carry the same three tabs', () => {
  const ctx = { lib: FlowLib, theme: { mode: 'dark', resolved: 'dark' },
    tabs: (active) => `<nav data-active="${active}"></nav>` };

  for (const [name, expected] of [
    ['settings-general', '/settings/general'],
    ['settings-system', '/settings/system'],
    ['settings-about', '/settings/about'],
  ]) {
    const html = views[name].html(ctx, fixture('settings'));
    assert.match(html, new RegExp(`data-active="${expected}"`), `${name} marks the wrong tab`);
  }
});

test('the theme control shows the mode the app is actually in', () => {
  const ctx = { lib: FlowLib, tabs: () => '', theme: { mode: 'dark', resolved: 'dark' } };
  const html = views['settings-general'].html(ctx, fixture('settings'));

  assert.match(html, /value="dark" checked/, 'the control does not reflect the current mode');
  assert.equal((html.match(/name="theme"/g) || []).length, 3, 'Light, Dark and System');
  assert.match(html, /role="radiogroup"/);
  // The mode comes from main, never from the fixture: the fixture says system.
  assert.equal(fixture('settings').general.theme.mode, 'system');
  assert.ok(!/value="system" checked/.test(html));
});

test('the cleanup settings expose the prompt-level filler preference', () => {
  const ctx = { lib: FlowLib, tabs: () => '', theme: { mode: 'system', resolved: 'light' } };
  const html = views['settings-cleanup'].html(ctx, fixture('settings'));

  assert.match(html, /Remove filler words/);
  assert.match(html, /id="fillers"/);
  assert.match(html, /aria-label="Remove filler words"/);
});

test('the views escape the text they render', () => {
  const ctx = { lib: FlowLib, tabs: () => '', theme: { mode: 'system', resolved: 'light' } };
  const data = fixture('dictionary');
  data.terms[0].term = '<script>alert(1)</script>';
  const html = views.dictionary.html(ctx, data);

  assert.ok(!/<script>alert/.test(html), 'a fixture string reached the DOM as markup');
  assert.match(html, /&lt;script&gt;/);
});

test('insights still refuses to invent a percentile', () => {
  const ctx = { lib: FlowLib, tabs: () => '', theme: { mode: 'system', resolved: 'light' } };
  const data = fixture('insights');
  assert.equal(data.wpm.percentile, null);
  const html = views.insights.html(ctx, data);
  assert.ok(!/percentile/i.test(html));
  assert.ok(!/Top \d/.test(html));
});
