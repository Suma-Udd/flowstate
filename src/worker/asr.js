'use strict';

const { availableParallelism } = require('node:os');
const path = require('node:path');
const { performance } = require('node:perf_hooks');
const { MODEL_NAME } = require('../shared/model-manifest');

const SAMPLE_RATE = 16_000;
const DEFAULT_LANGUAGES = Object.freeze(['en', 'de', 'el']);
const DEFAULT_MODELS_DIRECTORY = path.resolve(__dirname, '..', '..', 'models');

// The model has to be told the language and never reports one, so the language
// is read back from the words it wrote. The cleanup prompt's language lock
// depends on the same answer. Function words are what separate English from
// German in a single sentence; words both languages share ("in", "was",
// "will", "also", "man", "so", "um", "er", "okay") are deliberately left out.
// An ambiguous transcript stays unknown (''), which makes cleanup fall back to
// the raw text: a skipped cleanup is harmless, a wrong language lock is the
// drift gate G3 forbids.
const languageWords = {
  de: new Set(`
    der die das den dem des ein eine einen einem einer eines
    und oder aber sondern denn doch ist sind bin bist seid war waren wäre
    sein haben habe hast hat hatte hatten werden wird wurde wurden
    ich du sie es wir ihr mich mir dich dir uns euch ihm ihn ihnen
    mein meine meinen meinem dein deine unser unsere euer
    nicht kein keine keinen ja nein auch noch schon nur sehr mal jetzt
    heute morgen gestern hier dort wie wer wo warum wann welche welcher
    dass weil wenn ob als auf aus bei mit nach von zu zum zur für über
    unter vor durch gegen ohne zwischen kann kannst können muss müssen
    soll sollte will willst möchte gibt geht gehen machen mache macht
    gut bitte danke hallo dann alles etwas viel mehr ganz gerade immer
    eigentlich vielleicht natürlich genau einfach wirklich heißt sagen
  `.trim().split(/\s+/u)),
  en: new Set(`
    the a and or but is are am were be been being have has had do does
    did done i you he she it we they me my your his her its our their
    them him us this that these those what which who whom how why when
    where can could would should shall may might must not no yes of to
    on at for with from by about if just now right there here then than
    some any all more very really too up out get got going know think
    like want need make see hear say said hello hey thanks thank please
    let don't i'm it's that's can't won't isn't you're we're they're
    gonna wanna into over again because only maybe something
    everything nothing today tomorrow yesterday sentence testing
  `.trim().split(/\s+/u)),
};

const GERMAN_LETTERS = /[äöüß]/u;
const GREEK_LETTERS = /\p{Script=Greek}/u;
// Share of a transcript's words that must be known function words before a
// language is claimed.
const MIN_EVIDENCE_SHARE = 0.15;

function languageEvidence(text) {
  const words = text.toLocaleLowerCase().match(/[\p{L}']+/gu) ?? [];
  const scores = { de: 0, en: 0, el: 0 };
  for (const word of words) {
    if (languageWords.de.has(word)) scores.de += 1;
    if (languageWords.en.has(word)) scores.en += 1;
    if (GERMAN_LETTERS.test(word)) scores.de += 1;
    if (GREEK_LETTERS.test(word)) scores.el += 1;
  }
  return { words, scores };
}

function inferTranscriptLanguage(text) {
  const letters = text.match(/\p{L}/gu) ?? [];
  const greekLetters = text.match(/\p{Script=Greek}/gu) ?? [];
  if (letters.length > 0 && greekLetters.length / letters.length > 0.5) {
    return 'el';
  }

  const { words, scores } = languageEvidence(text);

  if (scores.de === scores.en) {
    return '';
  }
  // One stray "no" in thirteen words is not English. A thin match would lock
  // the cleanup prompt to the wrong language; unknown is safe.
  const winner = scores.de > scores.en ? 'de' : 'en';
  if (scores[winner] < Math.max(1, Math.ceil(words.length * MIN_EVIDENCE_SHARE))) {
    return '';
  }
  return winner;
}

function int16ToFloat32(pcm) {
  if (!(pcm instanceof Int16Array)) {
    throw new TypeError('pcm must be an Int16Array.');
  }

  const samples = new Float32Array(pcm.length);
  for (let index = 0; index < pcm.length; index += 1) {
    samples[index] = pcm[index] / 32_768;
  }
  return samples;
}

// Loud speech peaks should reach about half of full scale. The 99.5th
// percentile is used instead of the peak so one click does not decide the
// volume, and the limit keeps an empty recording from becoming loud hiss.
const TARGET_LEVEL = 0.5;
const LEVEL_PERCENTILE = 0.995;
const MAX_GAIN = 30;

function boostQuietSpeech(pcm) {
  const samples = int16ToFloat32(pcm);
  if (samples.length === 0) return samples;

  const counts = new Uint32Array(32_769);
  for (const value of pcm) counts[Math.abs(value)] += 1;
  let remaining = Math.ceil(pcm.length * (1 - LEVEL_PERCENTILE));
  let level = counts.length - 1;
  while (level > 0 && remaining > counts[level]) {
    remaining -= counts[level];
    level -= 1;
  }

  const gain = Math.min(MAX_GAIN, TARGET_LEVEL / Math.max(level / 32_768, 1e-6));
  if (gain <= 1) return samples;
  return samples.map((value) => Math.max(-1, Math.min(1, value * gain)));
}

// The model takes about 35 s at a time. Longer audio is cut at the quietest
// moment of the last stretch before the limit, which is a pause in practice.
const MAX_CHUNK_SECONDS = 30;
const SPLIT_SEARCH_SECONDS = 10;
const SPLIT_FRAME_SECONDS = 0.1;

function splitLongAudio(samples, {
  maxSamples = MAX_CHUNK_SECONDS * SAMPLE_RATE,
  searchSamples = SPLIT_SEARCH_SECONDS * SAMPLE_RATE,
  frameSamples = Math.round(SPLIT_FRAME_SECONDS * SAMPLE_RATE),
} = {}) {
  const chunks = [];
  let start = 0;
  while (samples.length - start > maxSamples) {
    const limit = start + maxSamples;
    let quietest = Number.POSITIVE_INFINITY;
    let cut = limit;
    for (let frame = limit - searchSamples; frame + frameSamples <= limit; frame += frameSamples) {
      let energy = 0;
      for (let index = frame; index < frame + frameSamples; index += 1) {
        energy += samples[index] * samples[index];
      }
      if (energy < quietest) {
        quietest = energy;
        cut = frame + Math.floor(frameSamples / 2);
      }
    }
    chunks.push(samples.subarray(start, cut));
    start = cut;
  }
  chunks.push(samples.subarray(start));
  return chunks;
}

// sherpa-onnx stops writing after 6 tokens per second of audio, which cuts the
// last word off a short, fast sentence. Silence at the end raises that limit.
const TAIL_SHARE = 0.5;

function addTail(samples, share = TAIL_SHARE) {
  const padded = new Float32Array(samples.length + Math.round(samples.length * share));
  padded.set(samples);
  return padded;
}

function roundedMilliseconds(value) {
  return Math.round(value * 10) / 10;
}

// Words of another language are how a wrong choice shows: told German, the
// model writes a whispered English sentence as "The problem ist, dass der
// Server keeps restarting". Up to this share of the known words is a borrowed
// word and not a reason to look further.
const MAX_FOREIGN_SHARE = 0.15;

// How well a transcript fits the language the model was told.
function languageFit(text, language) {
  const { words, scores } = languageEvidence(text);
  const known = Object.values(scores).reduce((sum, score) => sum + score, 0);
  const foreign = known - scores[language];
  return {
    fit: (scores[language] - foreign) / Math.max(1, words.length),
    foreignShare: foreign / Math.max(1, known),
  };
}

/*
 * Decodes in the first language. When the words that come back are not clearly
 * of that language, the other enabled ones are tried too, starting with the one
 * it sounded like, and the transcript that fits its own language best wins.
 */
async function decodeInBestLanguage(decode, languages) {
  let best;
  const remaining = [...languages];
  while (remaining.length > 0) {
    const language = remaining.shift();
    const text = await decode(language);
    if (text === '') return best ?? { text, lang: '' };

    const lang = inferTranscriptLanguage(text);
    const { fit, foreignShare } = languageFit(text, language);
    if (lang === language && foreignShare <= MAX_FOREIGN_SHARE) return { text, lang };
    if (!best) remaining.sort((left, right) => Number(right === lang) - Number(left === lang));
    if (!best || fit > best.fit) best = { text, lang, fit };
  }
  return best;
}

// English goes first when it is on. Told English, the model still writes clear
// German as German, which is noticed and redone. Told German, it turns
// whispered English into German-sounding words that nothing here can notice.
function decodingOrder(languages) {
  const enabled = languages.length > 0 ? languages : DEFAULT_LANGUAGES;
  return [...enabled].sort((left, right) => Number(right === 'en') - Number(left === 'en'));
}

async function createAsrEngine({
  modelsDirectory = DEFAULT_MODELS_DIRECTORY,
  numThreads = Math.min(4, availableParallelism()),
  now = () => performance.now(),
  sherpaOnnx = require('sherpa-onnx-node'),
} = {}) {
  const modelDirectory = path.join(modelsDirectory, MODEL_NAME);
  const recognizer = await sherpaOnnx.OfflineRecognizer.createAsync({
    featConfig: { sampleRate: SAMPLE_RATE, featureDim: 128 },
    modelConfig: {
      cohereTranscribe: {
        encoder: path.join(modelDirectory, 'encoder.onnx'),
        decoder: path.join(modelDirectory, 'decoder.onnx'),
        language: DEFAULT_LANGUAGES[0],
        usePunct: 1,
        useItn: 0,
      },
      tokens: path.join(modelDirectory, 'tokens.txt'),
      numThreads,
      provider: 'cpu',
      debug: 0,
    },
    decodingMethod: 'greedy_search',
  });

  return {
    async transcribe({ pcm, languages = DEFAULT_LANGUAGES }) {
      const startedAt = now();
      const audio = boostQuietSpeech(pcm);
      const preparedAt = now();

      const ordered = decodingOrder(languages);
      const parts = [];
      for (const chunk of audio.length > 0 ? splitLongAudio(audio) : []) {
        const samples = addTail(chunk);
        const part = await decodeInBestLanguage(async (language) => {
          const stream = recognizer.createStream();
          stream.setOption('language', language);
          stream.acceptWaveform({ sampleRate: SAMPLE_RATE, samples });
          const result = await recognizer.decodeAsync(stream);
          return String(result.text ?? '').trim();
        }, ordered);
        if (part.text) parts.push(part);
      }

      const text = parts.map((part) => part.text).join(' ');
      const lang = parts.length === 1 ? parts[0].lang : inferTranscriptLanguage(text);
      const finishedAt = now();
      return {
        text,
        lang,
        vadMs: roundedMilliseconds(preparedAt - startedAt),
        inferMs: roundedMilliseconds(finishedAt - preparedAt),
        totalMs: roundedMilliseconds(finishedAt - startedAt),
      };
    },
  };
}

module.exports = {
  DEFAULT_MODELS_DIRECTORY,
  MODEL_NAME,
  SAMPLE_RATE,
  addTail,
  boostQuietSpeech,
  createAsrEngine,
  decodeInBestLanguage,
  inferTranscriptLanguage,
  int16ToFloat32,
  splitLongAudio,
};
