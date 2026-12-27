'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const {
  SAMPLE_RATE, addTail, boostQuietSpeech, createAsrEngine, decodeInBestLanguage,
  splitLongAudio,
} = require('../src/worker/asr');

const SPOKEN = {
  en: 'I think the server is down again',
  de: 'Ich komme heute nicht nach Hause',
};

// A recogniser that writes `answers[language]` for the language it is told.
function fakeSherpa(answers) {
  const told = [];
  const lengths = [];
  class OfflineRecognizer {
    static async createAsync() {
      return new OfflineRecognizer();
    }

    createStream() {
      return {
        setOption(key, value) { this[key] = value; },
        acceptWaveform({ samples }) { lengths.push(samples.length); },
      };
    }

    async decodeAsync(stream) {
      told.push(stream.language);
      return { text: ` ${answers[stream.language] ?? ''} ` };
    }
  }
  return { sherpaOnnx: { OfflineRecognizer }, told, lengths };
}

const second = () => new Int16Array(SAMPLE_RATE).fill(3000);

test('a quiet whisper is raised to a normal level and loud speech is left alone', () => {
  const whisper = Int16Array.from({ length: 16_000 }, (_, i) => Math.round(1_000 * Math.sin(i / 5)));
  const peak = (samples) => samples.reduce((top, value) => Math.max(top, Math.abs(value)), 0);
  assert.ok(Math.abs(peak(boostQuietSpeech(whisper)) - 0.5) < 0.01);

  const loud = whisper.map((value) => value * 25);
  assert.ok(Math.abs(peak(boostQuietSpeech(loud)) - (25_000 / 32_768)) < 0.01);
});

test('one click does not stop a whisper from being raised', () => {
  const whisper = new Int16Array(16_000).fill(500);
  whisper[8_000] = 32_767;
  const boosted = boostQuietSpeech(whisper);
  assert.ok(boosted[0] > 0.4);
  assert.equal(boosted[8_000], 1);
});

test('near silence is raised by a limited amount, and an empty capture is fine', () => {
  assert.ok(boostQuietSpeech(new Int16Array(16_000).fill(2))[0] < 0.01);
  assert.equal(boostQuietSpeech(new Int16Array(16_000))[0], 0);
  assert.equal(boostQuietSpeech(new Int16Array(0)).length, 0);
});

test('long audio is cut in a pause, and nothing is lost', () => {
  const samples = new Float32Array(1_000).fill(0.5).fill(0, 330, 350);
  const chunks = splitLongAudio(samples, { maxSamples: 400, searchSamples: 200, frameSamples: 10 });
  assert.equal(chunks[0].length, 335);
  assert.ok(chunks.every((chunk) => chunk.length <= 400));
  assert.equal(chunks.reduce((sum, chunk) => sum + chunk.length, 0), 1_000);
});

test('the tail is silence after the untouched speech', () => {
  const padded = addTail(Float32Array.of(1, 1, 1, 1), 0.5);
  assert.deepEqual([...padded], [1, 1, 1, 1, 0, 0]);
});

test('speech in the usual language takes one pass', async () => {
  const { sherpaOnnx, told } = fakeSherpa({ en: SPOKEN.en });
  const engine = await createAsrEngine({ sherpaOnnx });
  const result = await engine.transcribe({ pcm: second(), languages: ['en', 'de'] });
  assert.equal(result.text, SPOKEN.en);
  assert.equal(result.lang, 'en');
  assert.deepEqual(told, ['en']);
});

test('another language is found, starting with the one it sounded like', async () => {
  const { sherpaOnnx, told } = fakeSherpa({ en: SPOKEN.de, de: SPOKEN.de });
  const engine = await createAsrEngine({ sherpaOnnx });
  const result = await engine.transcribe({ pcm: second(), languages: ['el', 'de', 'en'] });
  assert.equal(result.lang, 'de');
  assert.deepEqual(told, ['en', 'de'], 'English goes first, then the likely one');
});

test('a language that is switched off is never used', async () => {
  const { sherpaOnnx, told } = fakeSherpa({ en: SPOKEN.de });
  const engine = await createAsrEngine({ sherpaOnnx });
  const result = await engine.transcribe({ pcm: second(), languages: ['en'] });
  assert.equal(result.text, SPOKEN.de);
  assert.deepEqual(told, ['en']);
});

test('a text of no clear language keeps the first result', async () => {
  const { sherpaOnnx } = fakeSherpa({ en: 'Flowstate', de: 'Flow Staat' });
  const engine = await createAsrEngine({ sherpaOnnx });
  const result = await engine.transcribe({ pcm: second(), languages: ['en', 'de'] });
  assert.equal(result.text, 'Flowstate');
  assert.equal(result.lang, '');
});

test('silence is one pass and an empty capture is none', async () => {
  const { sherpaOnnx, told } = fakeSherpa({});
  const engine = await createAsrEngine({ sherpaOnnx });
  assert.equal((await engine.transcribe({ pcm: second() })).text, '');
  assert.equal(told.length, 1);
  assert.equal((await engine.transcribe({ pcm: new Int16Array(0) })).text, '');
  assert.equal(told.length, 1);
});

test('a dictation over the model limit is decoded in parts and joined', async () => {
  const { sherpaOnnx, lengths } = fakeSherpa({ en: SPOKEN.en });
  const engine = await createAsrEngine({ sherpaOnnx });
  const result = await engine.transcribe({ pcm: new Int16Array(SAMPLE_RATE * 40).fill(3000) });
  assert.equal(result.text, `${SPOKEN.en} ${SPOKEN.en}`);
  assert.equal(result.lang, 'en');
  assert.equal(lengths.length, 2);
});

test('the transcript that fits its own language best wins', async () => {
  const english = 'The problem is that the server keeps restarting';
  const answers = { de: 'The problem ist, dass der Server keeps restarting und dann', en: english };
  const seen = [];
  const result = await decodeInBestLanguage(async (language) => {
    seen.push(language);
    return answers[language];
  }, ['de', 'en']);
  assert.deepEqual(result, { text: english, lang: 'en' });
  assert.deepEqual(seen, ['de', 'en']);
});
