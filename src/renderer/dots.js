/* ==========================================================================
   Flowstate: the dot display on Home

   One canvas full of dots. It counts today's words, turns into your voice
   while you dictate, and sweeps while the text is being cleaned up.

   The window is drawn by the CPU, so this file is careful in two ways:

     1. It only runs while something changes. Once the dots have settled the
        loop stops completely, and an open window that nobody touches costs
        nothing. A hidden window gets no animation frames from Chromium at all.
     2. It only repaints the dots that changed. Every dot lives in its own
        cell and never leaves it, so one can be redrawn without its
        neighbours. The dots are drawn once per size and then copied.
   ========================================================================== */

(function (root, factory) {
  'use strict';
  var api = factory();
  if (typeof module === 'object' && module && module.exports) module.exports = api;
  else root.FlowDots = api;
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  /* 5x7 digits, one number per row, the highest of five bits on the left. */
  var DIGITS = {
    0: [14, 17, 19, 21, 25, 17, 14], 1: [4, 12, 4, 4, 4, 4, 14],
    2: [14, 17, 1, 2, 4, 8, 31], 3: [31, 2, 4, 2, 1, 17, 14],
    4: [2, 6, 10, 18, 31, 2, 2], 5: [31, 16, 30, 1, 1, 17, 14],
    6: [6, 8, 16, 30, 17, 17, 14], 7: [31, 1, 2, 4, 8, 8, 8],
    8: [14, 17, 17, 14, 17, 17, 14], 9: [14, 17, 17, 15, 1, 2, 12]
  };

  var COLUMNS = 92;
  var STEPS = 24;            // how many sizes a dot can have
  var REST = 0.17;           // how visible a dot is when it is off
  var RIPPLE_MS = 1100;
  var COUNT_STEP_MS = 45;
  var COUNT_STEPS = 24;      // a big jump still takes about a second
  var SLOT_MS = 16;
  var HISTORY = 128;

  /** Which cells of a cols x rows grid are lit when it shows `text`. */
  function textCells(text, cols, rows) {
    var lit = new Uint8Array(cols * rows);
    var width = text.length * 6 - 1;
    var scale = Math.max(1, Math.min(
      Math.floor((rows - 3) / 7), Math.floor((cols - 4) / width)));
    var left = Math.floor((cols - width * scale) / 2);
    var top = Math.floor((rows - 7 * scale) / 2);

    for (var c = 0; c < text.length; c++) {
      var glyph = DIGITS[text.charAt(c)];
      if (!glyph) continue;
      for (var y = 0; y < 7 * scale; y++) {
        for (var x = 0; x < 5 * scale; x++) {
          if (!(glyph[Math.floor(y / scale)] >> (4 - Math.floor(x / scale)) & 1)) continue;
          var column = left + c * 6 * scale + x;
          var row = top + y;
          if (column >= 0 && column < cols && row >= 0 && row < rows) lit[row * cols + column] = 1;
        }
      }
    }
    return lit;
  }

  /** The next number on the way from `from` to `to`. */
  function countStep(from, to, size) {
    if (Math.abs(to - from) <= size) return to;
    return from + (to > from ? size : -size);
  }

  /**
   * Binds the display to a canvas.
   *   setMode('number' | 'voice' | 'thinking')
   *   setNumber(n)   counts there from whatever is on screen
   *   push(level)    loudness 0..1, while the mode is 'voice'
   *   destroy()
   */
  function create(canvas, options) {
    var opts = options || {};
    var win = opts.window || canvas.ownerDocument.defaultView;
    var doc = canvas.ownerDocument;
    var paint = canvas.getContext('2d');
    var calm = win.matchMedia('(prefers-reduced-motion: reduce)');

    var mode = 'number';
    var shown = 0;
    var target = 0;
    var stepSize = 1;
    var lastCount = 0;

    var cols = 0;
    var rows = 0;
    var cell = 0;
    var left = 0;
    var top = 0;
    var ratio = 1;
    var value = null;        // how lit each dot is now, 0..1
    var drawn = null;        // the size step it was last painted at
    var cells = null;        // the lit cells of the current number
    var sheet = null;        // every dot size, side by side
    var signal = '';
    var back = '';

    var level = 0;
    var levels = new Float32Array(HISTORY);
    var carry = 0;
    var pointer = null;
    var born = 0;
    var last = 0;
    var frame = 0;
    var hadCore = false;
    var destroyed = false;

    function wake() {
      if (!frame && !destroyed && value) frame = win.requestAnimationFrame(tick);
    }

    function readColours() {
      var style = win.getComputedStyle(canvas);
      signal = style.getPropertyValue('--signal').trim();
      back = style.getPropertyValue('--bg').trim();
      return style.color;
    }

    function buildSheet() {
      if (!cell) return;
      var size = Math.ceil(cell * ratio);
      var ink = readColours();
      sheet = doc.createElement('canvas');
      sheet.width = size * STEPS;
      sheet.height = size;
      var draw = sheet.getContext('2d');
      draw.fillStyle = ink;
      var small = 1.05 * ratio;
      for (var i = 0; i < STEPS; i++) {
        var v = i / (STEPS - 1);
        draw.globalAlpha = REST + (1 - REST) * v;
        draw.beginPath();
        draw.arc((i + 0.5) * size, size / 2, small + (cell * 0.4 * ratio - small) * v, 0, Math.PI * 2);
        draw.fill();
      }
    }

    function resize() {
      var width = canvas.clientWidth;
      var height = canvas.clientHeight;
      if (!width || !height) return;
      ratio = Math.min(2, win.devicePixelRatio || 1);
      canvas.width = Math.round(width * ratio);
      canvas.height = Math.round(height * ratio);
      // A whole number of device pixels, so a copied dot is never blurred.
      cell = Math.max(7, Math.round(width / COLUMNS * ratio) / ratio);
      cols = Math.floor(width / cell);
      rows = Math.floor(height / cell);
      left = Math.round((width - cols * cell) / 2 * ratio) / ratio;
      top = Math.round((height - rows * cell) / 2 * ratio) / ratio;
      value = new Float32Array(cols * rows);
      drawn = new Int8Array(cols * rows).fill(-1);
      cells = textCells(String(shown), cols, rows);
      buildSheet();
      wake();
    }

    /* How lit a dot should be, before easing. dx and dy count from the middle. */
    function aim(index, x, dx, dy, middle, sweep) {
      if (mode === 'voice') {
        var loud = levels[Math.min(HISTORY - 1, Math.round(dx * 1.1))];
        var edge = dx / middle;
        var height = loud * rows * 0.46 * (1 - edge * edge * 0.75) + 0.5;
        return Math.max(0, Math.min(1, height - dy + 0.4));
      }
      if (mode === 'thinking') {
        var d = (x - middle) / middle - sweep + (Math.floor(index / cols) - rows / 2) / rows * 0.3;
        return Math.exp(-d * d * 26) * Math.max(0, 1 - dy / (rows * 0.42));
      }
      return cells[index];
    }

    function tick(now) {
      frame = 0;
      if (destroyed || !value) return;
      if (!born) born = now;
      var dt = last ? Math.min(100, now - last) : SLOT_MS;
      last = now;

      var still = calm.matches;
      var moving = mode !== 'number' && !(still && mode === 'thinking');
      var middle = (cols - 1) / 2;
      var centre = (rows - 1) / 2;
      var ripple = still ? Infinity : (now - born) / 1000 * middle * 1.5;
      if (now - born < RIPPLE_MS && !still) moving = true;

      if (mode === 'voice') {
        // Scrolls by the clock, so a slow frame does not slow the wave down.
        carry += dt;
        while (carry >= SLOT_MS) {
          carry -= SLOT_MS;
          levels.copyWithin(1, 0, HISTORY - 1);
          levels[0] = level;
        }
      }

      if (mode === 'number' && shown !== target) {
        if (still) shown = target;
        else if (now - lastCount >= COUNT_STEP_MS) {
          shown = countStep(shown, target, stepSize);
          lastCount = now;
        }
        cells = textCells(String(shown), cols, rows);
        moving = true;
      }

      var sweep = still ? 0 : ((now / 900) % 1) * 2.6 - 1.3;
      var rise = 1 - Math.pow(0.7, dt / SLOT_MS);
      var fall = 1 - Math.pow(0.84, dt / SLOT_MS);
      var size = Math.ceil(cell * ratio);
      var core = mode === 'voice';

      paint.setTransform(1, 0, 0, 1, 0, 0);
      for (var y = 0; y < rows; y++) {
        for (var x = 0; x < cols; x++) {
          var i = y * cols + x;
          var dx = Math.abs(x - middle);
          var dy = Math.abs(y - centre);
          var goal = aim(i, x, dx, dy, middle, sweep);

          if (pointer && goal < 1) {
            var px = (x + 0.5) * cell + left - pointer[0];
            var py = (y + 0.5) * cell + top - pointer[1];
            goal = Math.max(goal, 0.5 * Math.exp(-(px * px + py * py) / (cell * cell * 9)));
          }
          if (Math.sqrt(dx * dx + dy * dy * 2.56) > ripple) goal = 0;

          var gap = goal - value[i];
          if (still || Math.abs(gap) < 0.012) value[i] = goal;
          else {
            value[i] += gap * (gap > 0 ? rise : fall);
            moving = true;
          }

          var step = Math.round(value[i] * (STEPS - 1));
          var underCore = (core || hadCore) && dx < 3 && dy < 3;
          if (step === drawn[i] && !underCore) continue;
          drawn[i] = step;
          var sx = Math.round((left + x * cell) * ratio);
          var sy = Math.round((top + y * cell) * ratio);
          paint.clearRect(sx, sy, size, size);
          paint.drawImage(sheet, step * size, 0, size, size, sx, sy, size, size);
        }
      }

      /* The red dot, in the middle of your voice. */
      if (core) {
        var cx = (left + (Math.round(middle) + 0.5) * cell) * ratio;
        var cy = (top + (Math.round(centre) + 0.5) * cell) * ratio;
        paint.fillStyle = back;
        paint.beginPath();
        paint.arc(cx, cy, cell * 1.75 * ratio, 0, Math.PI * 2);
        paint.fill();
        paint.fillStyle = signal;
        paint.beginPath();
        paint.arc(cx, cy, cell * 1.1 * ratio, 0, Math.PI * 2);
        paint.fill();
      }
      hadCore = core;

      if (moving) wake();
      else last = 0;
    }

    /* The theme changed: every dot has to be painted again, in the new colour. */
    function refresh() {
      if (!value) return;
      buildSheet();
      drawn.fill(-1);
      wake();
    }

    function onMove(event) {
      var box = canvas.getBoundingClientRect();
      pointer = [event.clientX - box.left, event.clientY - box.top];
      wake();
    }
    function onLeave() { pointer = null; wake(); }

    var observer = new win.ResizeObserver(resize);
    observer.observe(canvas);
    var themes = new win.MutationObserver(refresh);
    themes.observe(doc.documentElement, { attributes: true, attributeFilter: ['data-theme'] });
    canvas.addEventListener('pointermove', onMove);
    canvas.addEventListener('pointerleave', onLeave);

    return {
      setMode: function (next) {
        if (next === mode) return;
        mode = next;
        if (mode === 'voice') { levels.fill(0); level = 0; carry = 0; }
        wake();
      },
      setNumber: function (next) {
        target = Math.max(0, Math.round(Number(next) || 0));
        stepSize = Math.max(1, Math.ceil(Math.abs(target - shown) / COUNT_STEPS));
        wake();
      },
      push: function (next) {
        // Loudness is not linear: lift ordinary speech off the floor.
        level = Math.pow(Math.max(0, Math.min(1, Number(next) || 0)), 0.65);
      },
      isRunning: function () { return frame !== 0; },
      destroy: function () {
        destroyed = true;
        if (frame) win.cancelAnimationFrame(frame);
        frame = 0;
        observer.disconnect();
        themes.disconnect();
        canvas.removeEventListener('pointermove', onMove);
        canvas.removeEventListener('pointerleave', onLeave);
      }
    };
  }

  return { create: create, textCells: textCells, countStep: countStep };
});
