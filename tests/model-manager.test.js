'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { createHash } = require('node:crypto');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const {
  MANIFEST_FILENAME,
  createModelManager,
} = require('../src/main/model-manager');

function sha256(value) {
  return createHash('sha256').update(value).digest('hex');
}

function response(body, {
  status = 200,
  contentRange = null,
} = {}) {
  return {
    ok: status >= 200 && status < 300,
    status,
    statusText: status === 206 ? 'Partial Content' : 'OK',
    headers: {
      get(name) {
        return name.toLowerCase() === 'content-range' ? contentRange : null;
      },
    },
    body: (async function* stream() {
      for (const chunk of body) yield chunk;
    }()),
  };
}

async function createHarness(t, {
  modelBytes = Buffer.from('model-data'),
  tokenBytes = Buffer.from('tokens'),
  fetchImpl,
  now,
  oldModelEntries = [],
} = {}) {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'flowstate-model-'));
  t.after(() => fs.rm(root, { recursive: true, force: true }));
  const modelName = 'test-model';
  const file = (filename, bytes, url) => ({
    filename, url: `https://example.test/${url}`, bytes: bytes.length, sha256: sha256(bytes),
  });
  const modelFiles = [
    file('model.bin', modelBytes, 'model'),
    file('tokens.txt', tokenBytes, 'tokens'),
  ];
  const requests = [];
  const errors = [];
  const createManager = () => createModelManager({
    modelsDirectory: root,
    modelName,
    modelFiles,
    oldModelEntries,
    fetchImpl: fetchImpl ?? (async (url, options = {}) => {
      requests.push({ url, options });
      return response([url.endsWith('/model') ? modelBytes : tokenBytes]);
    }),
    now,
    logger: { log() {}, error: (message) => errors.push(message) },
  });
  const directory = path.join(root, modelName);
  await fs.mkdir(directory);
  return {
    createManager,
    directory,
    errors,
    manager: createManager(),
    modelBytes,
    partial: path.join(directory, 'model.bin.partial'),
    requests,
    root,
    tokenBytes,
  };
}

test('a partial download resumes with an HTTP range and installs every file', async (t) => {
  const modelBytes = Buffer.from('model-data');
  const requests = [];
  const h = await createHarness(t, {
    modelBytes,
    fetchImpl: async (url, options = {}) => {
      requests.push({ url, options });
      if (!url.endsWith('/model')) return response([Buffer.from('tokens')]);
      return response([modelBytes.subarray(4)], {
        status: 206,
        contentRange: `bytes 4-${modelBytes.length - 1}/${modelBytes.length}`,
      });
    },
  });
  await fs.writeFile(h.partial, modelBytes.subarray(0, 4));

  assert.equal((await h.manager.inspect()).phase, 'missing', 'a paused download is not corrupt');
  const status = await h.manager.download();

  assert.equal(status.phase, 'ready');
  assert.equal(requests[0].options.headers.Range, 'bytes=4-');
  assert.deepEqual(await fs.readFile(path.join(h.directory, 'model.bin')), modelBytes);
  assert.deepEqual((await fs.readdir(h.directory)).sort(), ['model.bin', 'tokens.txt']);
  assert.equal((await h.createManager().inspect()).phase, 'ready', 'the next start finds it');
});

test('a finished model with a damaged file is corrupt, and only that file is fetched', async (t) => {
  const h = await createHarness(t);
  await h.manager.inspect();
  await h.manager.download();
  await fs.writeFile(path.join(h.directory, 'tokens.txt'), 'cut');
  h.requests.length = 0;

  const manager = h.createManager();
  assert.equal((await manager.inspect()).phase, 'corrupt');
  assert.equal((await manager.download()).phase, 'ready');
  assert.deepEqual(h.requests.map((request) => request.url), ['https://example.test/tokens']);
});

test('the model of an earlier version is replaced, and removed only once the new one works', async (t) => {
  let online = false;
  const h = await createHarness(t, {
    oldModelEntries: ['old-model', 'old-vad.onnx'],
    fetchImpl: async (url) => {
      if (!online) throw new Error('offline');
      return response([Buffer.from(url.endsWith('/model') ? 'model-data' : 'tokens')]);
    },
  });
  await fs.mkdir(path.join(h.root, 'old-model'));
  await fs.writeFile(path.join(h.root, 'old-model', 'encoder.onnx'), 'old');
  await fs.writeFile(path.join(h.root, 'old-vad.onnx'), 'old');
  await fs.writeFile(
    path.join(h.root, MANIFEST_FILENAME),
    JSON.stringify({ version: 1, modelName: 'old-model' })
  );

  const status = await h.manager.inspect();
  assert.equal(status.phase, 'missing');
  assert.equal(status.error, null);
  await assert.rejects(h.manager.download(), /offline/);
  await fs.access(path.join(h.root, 'old-model', 'encoder.onnx'));

  online = true;
  assert.equal((await h.manager.download()).phase, 'ready');
  assert.deepEqual((await fs.readdir(h.root)).sort(), [MANIFEST_FILENAME, 'test-model']);
});

test('a server that ignores Range safely restarts the partial file from zero', async (t) => {
  const h = await createHarness(t);
  await fs.writeFile(h.partial, h.modelBytes.subarray(0, 3));

  await h.manager.inspect();
  const status = await h.manager.download();

  assert.equal(status.phase, 'ready');
  assert.equal(h.requests[0].options.headers.Range, 'bytes=3-');
});

test('a SHA-256 mismatch fails loudly and removes the corrupt partial file', async (t) => {
  const expected = Buffer.from('expected-data');
  const corrupt = Buffer.from('corrupt--data');
  assert.equal(corrupt.length, expected.length);
  const h = await createHarness(t, {
    modelBytes: expected,
    fetchImpl: async (url) => (
      url.endsWith('/model') ? response([corrupt]) : response([Buffer.from('tokens')])
    ),
  });

  await h.manager.inspect();
  await assert.rejects(
    h.manager.download(),
    /failed SHA-256 verification/
  );
  assert.equal(h.manager.getState().phase, 'error');
  assert.match(h.manager.getState().error, /corrupt download was removed/);
  await assert.rejects(
    fs.access(h.partial),
    { code: 'ENOENT' }
  );
});

test('cancel keeps partial bytes and the next attempt resumes them', async (t) => {
  const modelBytes = Buffer.from('resume-this-download');
  let requestCount = 0;
  const h = await createHarness(t, {
    modelBytes,
    now: (() => {
      let value = 0;
      return () => {
        value += 101;
        return value;
      };
    })(),
    fetchImpl: async (url, options = {}) => {
      if (!url.endsWith('/model')) return response([Buffer.from('tokens')]);
      requestCount += 1;
      const offset = Number(options.headers?.Range?.match(/\d+/)?.[0] ?? 0);
      const remaining = modelBytes.subarray(offset);
      return response(
        [...remaining].map((byte) => Buffer.from([byte])),
        offset > 0
          ? {
              status: 206,
              contentRange: `bytes ${offset}-${modelBytes.length - 1}/` +
                `${modelBytes.length}`,
            }
          : {}
      );
    },
  });

  await h.manager.inspect();
  const unsubscribe = h.manager.onStatus((status) => {
    if (status.phase === 'downloading' && status.receivedBytes > 0) {
      h.manager.cancel();
    }
  });
  const cancelled = await h.manager.download();
  unsubscribe();
  assert.equal(cancelled.phase, 'cancelled');

  const partialSize = (await fs.stat(h.partial)).size;
  assert.ok(partialSize > 0 && partialSize < modelBytes.length);

  const ready = await h.manager.download();
  assert.equal(ready.phase, 'ready');
  assert.equal(requestCount, 2);
});
