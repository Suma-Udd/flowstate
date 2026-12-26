'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const {
  expandSnippets,
  fixCodingWords,
  repairDictionary,
  runPipeline,
} = require('../src/main/pipeline');

test('snippet triggers are case-insensitive, whole-phrase, punctuation-tolerant, and longest-match-first', () => {
  const snippets = [
    {
      id: 'short',
      trigger: 'status update',
      expansion: 'SHORT',
      appScope: null,
    },
    {
      id: 'long',
      trigger: 'status update template',
      expansion: 'LONG',
      appScope: null,
    },
  ];

  const result = expandSnippets(
    'Use STATUS, update template; leave homework status updater alone.',
    snippets
  );

  assert.equal(
    result.text,
    'Use LONG; leave homework status updater alone.'
  );
  assert.deepEqual(
    result.matches.map((match) => match.id),
    ['long']
  );
});

test('snippet expansion respects executable scope and never recursively expands inserted text', () => {
  const snippets = [
    {
      id: 'scoped',
      trigger: 'work signoff',
      expansion: 'second trigger',
      appScope: 'Code.exe',
    },
    {
      id: 'recursive',
      trigger: 'second trigger',
      expansion: 'must not appear',
      appScope: null,
    },
  ];

  assert.equal(
    expandSnippets('Work signoff.', snippets, { executable: 'C:\\Apps\\Code.exe' }).text,
    'second trigger.'
  );
  assert.equal(
    expandSnippets('Work signoff.', snippets, { executable: 'notepad.exe' }).text,
    'Work signoff.'
  );
});

test('dictionary repair restores an evidenced near-miss and exact casing', () => {
  const dictionary = [{ term: 'Samuel', soundsLike: null, lang: 'en' }];

  assert.equal(
    repairDictionary(
      'Samul approved it.',
      dictionary,
      {
        sourceText: 'Samuel approved it.',
        rawText: 'Samuel approved it.',
        language: 'en',
      }
    ).text,
    'Samuel approved it.'
  );
  assert.equal(
    repairDictionary(
      'samuel approved it.',
      dictionary,
      {
        sourceText: 'Samuel approved it.',
        rawText: 'Samuel approved it.',
        language: 'en',
      }
    ).text,
    'Samuel approved it.'
  );
});

test('dictionary repair never changes a near word the user actually said differently', () => {
  const result = repairDictionary(
    'Please invite Summer tomorrow.',
    [{ term: 'Samuel', soundsLike: null, lang: 'en' }],
    {
      sourceText: 'Please invite Summer tomorrow.',
      rawText: 'Please invite Summer tomorrow.',
      language: 'en',
    }
  );

  assert.equal(result.text, 'Please invite Summer tomorrow.');
  assert.deepEqual(result.corrections, []);
});

test('full pipeline expands snippets before cleanup and repairs dictionary after cleanup', async () => {
  const calls = [];
  const result = await runPipeline({
    rawText: 'Use release shortcut for Samuel.',
    snippets: [
      {
        id: 'release',
        trigger: 'release shortcut',
        expansion: 'the release checklist',
        appScope: null,
      },
    ],
    dictionaryTerms: [
      { term: 'Samuel', soundsLike: null, lang: 'en' },
    ],
    language: 'en',
    target: { exe: 'Code.exe' },
    async cleanup(text) {
      calls.push(text);
      return {
        text: 'Use the release checklist for Samul.',
        cleanupApplied: true,
        provider: 'test',
        model: 'test',
        reason: 'cleaned',
        llmMs: 1,
        usage: { inputTokens: 1, outputTokens: 1, totalTokens: 2 },
      };
    },
  });

  assert.deepEqual(calls, ['Use the release checklist for Samuel.']);
  assert.deepEqual(result.stages, {
    raw: 'Use release shortcut for Samuel.',
    snippets: 'Use the release checklist for Samuel.',
    llm: 'Use the release checklist for Samul.',
    dictionary: 'Use the release checklist for Samuel.',
    final: 'Use the release checklist for Samuel.',
  });
  assert.equal(result.text, 'Use the release checklist for Samuel.');
  assert.deepEqual(
    result.dictionaryCorrections.map(({ from, to }) => ({ from, to })),
    [{ from: 'Samul', to: 'Samuel' }]
  );
});

test('an exact sounds-like phrase is repaired even when it is spelled far from the term', () => {
  const result = repairDictionary("It's running the deep C KPI anyways.", [
    { id: 'deepseek', term: 'DeepSeek API', soundsLike: 'deep C KPI' },
  ]);
  assert.equal(result.text, "It's running the DeepSeek API anyways.");
  assert.deepEqual(result.corrections.map((entry) => entry.from), ['deep C KPI']);
});

test('dictionary repair joins a name that was heard as separate words', () => {
  const terms = [{ id: 'fs', term: 'Flowstate' }, { id: 'its', term: 'Itis' }];
  const result = repairDictionary('I opened flow state, and Flow-State works. It is fine.', terms);
  assert.equal(result.text, 'I opened Flowstate, and Flowstate works. It is fine.');
  assert.deepEqual(result.corrections.map((entry) => entry.id), ['fs', 'fs']);
});

test('words split by punctuation are not joined into a dictionary name', () => {
  const text = 'Go with the flow. State your name.';
  assert.equal(repairDictionary(text, [{ term: 'Flowstate' }]).text, text);
});

test('coding words are spelled right however they were heard', () => {
  for (const [heard, written] of [
    ['push it to git hub and open VS code', 'push it to GitHub and open VS Code'],
    ['Pie torch and num pie, please.', 'PyTorch and NumPy, please.'],
    ['a type script app with next js', 'a TypeScript app with Next.js'],
    ['run cube control on the cooper netties cluster', 'run kubectl on the Kubernetes cluster'],
    ['postgres q l or post gres', 'PostgreSQL or Postgres'],
    ['the rest api returns jay son', 'the REST API returns JSON'],
    ['written in c plus plus', 'written in C++'],
    ['GitHub, TypeScript, Node.js and C++ stay.', 'GitHub, TypeScript, Node.js and C++ stay.'],
  ]) {
    assert.equal(fixCodingWords(heard), written);
  }
});

test('normal talk, addresses and names are not turned into coding words', () => {
  for (const text of [
    'I wrote my sequel and it was a fire base.',
    'Our local host played in C sharp on a super base.',
    'Open github.com/user/javascript-app or my_api.',
    'The capital was rapid and the rest is history.',
    'Ich habe heute keine Zeit, bis morgen.',
  ]) {
    assert.equal(fixCodingWords(text), text);
  }
});

test('ambiguous phrases count in a code editor, and a terminal keeps its lower case', () => {
  assert.equal(fixCodingWords('use my sequel and c sharp', { executable: 'Code.exe' }), 'use MySQL and C#');
  assert.equal(
    fixCodingWords('npm install typescript on local host', { executable: 'WindowsTerminal.exe' }),
    'npm install typescript on localhost'
  );
});

test('the pipeline hands corrected coding words to cleanup and keeps the raw text', async () => {
  const result = await runPipeline({
    rawText: 'I use pie torch',
    language: 'en',
    cleanup: async (text) => ({ text: `${text}.` }),
  });
  assert.equal(result.text, 'I use PyTorch.');
  assert.equal(result.stages.raw, 'I use pie torch');
});

test('a snippet saved the way it is heard still expands', async () => {
  const result = await runPipeline({
    rawText: 'send my git hub link',
    snippets: [{ id: 'gh', trigger: 'git hub link', expansion: 'https://example.test/me' }],
    language: 'en',
    cleanup: async (text) => ({ text }),
  });
  assert.equal(result.text, 'send my https://example.test/me');
});
