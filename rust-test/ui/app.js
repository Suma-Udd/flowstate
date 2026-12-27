'use strict';

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

const ROWS = [
  ['Memory, window closed', (app) => app.idle.memory_mb, (value) => `${value.toFixed(0)} MB`],
  ['Memory, window open', (app) => app.open.memory_mb, (value) => `${value.toFixed(0)} MB`],
  ['Processor, window closed', (app) => app.idle.cpu_percent, (value) => `${value.toFixed(2)} %`],
  ['Processor, window open', (app) => app.open.cpu_percent, (value) => `${value.toFixed(2)} %`],
  ['Start until the window shows', (app) => app.start_ms, (value) => `${(value / 1000).toFixed(1)} s`],
  ['Space on the disk', (app) => app.disk_mb, (value) => `${value.toFixed(0)} MB`],
  ['Speech model in memory', (app) => app.idle.speech_mb, (value) => `${value.toFixed(0)} MB`],
];

function element(tag, text, className = '') {
  const node = document.createElement(tag);
  node.textContent = text;
  node.className = className;
  return node;
}

const HEADLINES = {
  missing: ['One download first', 'The speech model is not on this PC yet.'],
  downloading: ['Downloading', ''],
  loading: ['Loading speech', 'This takes a few seconds.'],
  ready: ['Hold Win + Alt', 'Speak, then let go. The words land where your cursor is. Your normal Ctrl + Win still belongs to Flowstate.'],
};

function showReport(report) {
  const complete = report?.flowstate && report?.rust;
  $('table').hidden = !complete;
  $('table-note').hidden = !complete;
  if (report?.error) $('compare-hint').textContent = `The last comparison did not finish: ${report.error}`;
  if (!complete) return;
  $('table').tBodies[0].replaceChildren(...ROWS.map(([name, read, format]) => {
    const row = document.createElement('tr');
    const texts = [report.flowstate, report.rust].map((app) => format(read(app)));
    const values = [report.flowstate, report.rust].map(read);
    const heading = element('th', name);
    heading.scope = 'row';
    row.append(heading, ...texts.map((text, index) => (
      element('td', text, texts[0] !== texts[1] && values[index] < values[1 - index] ? 'better' : '')
    )));
    return row;
  }));
}

function show(view) {
  const [title, hint] = HEADLINES[view.model];
  $('title').textContent = title;
  $('hint').textContent = view.model === 'downloading' ? `${view.percent} % of 520 MB` : hint;
  $('download').hidden = view.model !== 'missing';
  $('compare').disabled = view.model !== 'ready';
  $('problem').hidden = view.problem === '';
  $('problem').textContent = view.problem;
  $('recent').replaceChildren(...view.recent.map((done) => {
    const item = element('li', done.text);
    const mic = done.mic_warm ? 'mic was already open' : `mic open in ${done.mic_ms} ms`;
    item.append(element('small', `${done.seconds.toFixed(1)} s spoken, ${mic}, words after ${done.total_ms} ms`));
    return item;
  }));
  showReport(view.report);
}

$('download').addEventListener('click', () => invoke('download_model'));
$('compare').addEventListener('click', async () => {
  $('compare').disabled = true;
  try {
    await invoke('start_compare');
  } catch (error) {
    $('compare-hint').textContent = String(error);
    $('compare').disabled = false;
  }
});

listen('view', (event) => show(event.payload));
invoke('view').then(show);
