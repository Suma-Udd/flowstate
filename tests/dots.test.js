'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const dots = require('../src/renderer/dots');
const lib = require('../src/renderer/lib');

/* A canvas and a window whose animation frames only run when asked to. */
function fakeStage() {
  const paint = new Proxy({}, { get: (target, key) => target[key] ?? (() => {}), set: () => true });
  const frames = [];
  let now = 0;
  const window = {
    devicePixelRatio: 1,
    matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }),
    getComputedStyle: () => ({ color: 'white', getPropertyValue: () => 'white' }),
    requestAnimationFrame(callback) { frames.push(callback); return frames.length; },
    cancelAnimationFrame() { frames.length = 0; },
    ResizeObserver: class {
      constructor(callback) { this.callback = callback; }
      observe() { this.callback([]); }
      disconnect() {}
    },
    MutationObserver: class { observe() {} disconnect() {} },
    performance: { now: () => now },
    addEventListener() {},
    removeEventListener() {},
  };
  const element = () => ({
    width: 0, height: 0, clientWidth: 920, clientHeight: 250, style: {},
    getContext: () => paint,
    getBoundingClientRect: () => ({ width: 920, height: 250 }),
    addEventListener() {},
    removeEventListener() {},
    appendChild() {},
    remove() {},
  });
  const document = {
    defaultView: window, documentElement: element(), body: element(), createElement: element,
    addEventListener() {}, removeEventListener() {},
  };
  const canvas = Object.assign(element(), { ownerDocument: document });
  function run(count) {
    let ran = 0;
    while (ran < count && frames.length) {
      now += 16;
      frames.shift()(now);
      ran += 1;
    }
    return ran;
  }
  return { canvas, window, run };
}

test('digits light up the middle of the grid and nothing else', () => {
  const cells = dots.textCells('1', 9, 10);
  const rows = Array.from({ length: 10 }, (_, y) => [...cells.slice(y * 9, y * 9 + 9)].join(''));
  assert.deepEqual(rows.slice(1, 8), [
    '000010000', '000110000', '000010000', '000010000', '000010000', '000010000', '000111000',
  ]);
  assert.equal(rows[0] + rows[8] + rows[9], '0'.repeat(27));
});

test('counting lands on the number exactly, in both directions', () => {
  assert.equal(dots.countStep(0, 10, 4), 4);
  assert.equal(dots.countStep(8, 10, 4), 10);
  assert.equal(dots.countStep(10, 0, 4), 6);
  assert.equal(dots.countStep(5, 5, 1), 5);
});

test('the display stops drawing once the number has settled', () => {
  const stage = fakeStage();
  const display = dots.create(stage.canvas, { window: stage.window });
  display.setNumber(214);
  const ran = stage.run(5_000);
  assert.ok(ran > 0, 'it never drew anything');
  assert.ok(ran < 5_000, 'the loop never stopped');
  assert.equal(display.isRunning(), false);

  display.setMode('voice');
  display.push(0.6);
  assert.equal(display.isRunning(), true);
  display.destroy();
  assert.equal(stage.run(10), 0, 'it kept drawing after the screen was left');
});

test('a time reads as a clock today, a word yesterday and a date before that', () => {
  const now = new Date(2026, 9, 16, 12);
  assert.match(lib.when(new Date(2026, 9, 16, 9, 5), now), /^0?9:05$/);
  assert.match(lib.when(new Date(2026, 9, 15, 9, 5), now), /^Yesterday, 0?9:05$/);
  assert.match(lib.when(new Date(2026, 9, 1, 9, 5), now), /1 Oct/);
  assert.equal(lib.when('nonsense', now), '');
});
