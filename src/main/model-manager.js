'use strict';

const { createHash, randomUUID } = require('node:crypto');
const { createReadStream } = require('node:fs');
const fs = require('node:fs/promises');
const path = require('node:path');
const { EventEmitter } = require('node:events');
const {
  MODEL_FILES,
  MODEL_NAME,
  OLD_MODEL_ENTRIES,
} = require('../shared/model-manifest');

const MANIFEST_FILENAME = '.flowstate-model.json';

function messageFrom(error) {
  return error instanceof Error ? error.message : String(error);
}

function isAbortError(error) {
  return error?.name === 'AbortError' || error?.code === 'ABORT_ERR';
}

function hashFile(filePath, {
  createHashImpl = createHash,
  createReadStreamImpl = createReadStream,
} = {}) {
  return new Promise((resolve, reject) => {
    const hash = createHashImpl('sha256');
    const input = createReadStreamImpl(filePath);
    input.on('data', (chunk) => hash.update(chunk));
    input.on('error', reject);
    input.on('end', () => resolve(hash.digest('hex')));
  });
}

function createModelManager({
  modelsDirectory,
  fetchImpl = globalThis.fetch,
  fileSystem = fs,
  createReadStreamImpl = createReadStream,
  modelFiles = MODEL_FILES,
  modelName = MODEL_NAME,
  oldModelEntries = OLD_MODEL_ENTRIES,
  logger = console,
  createId = randomUUID,
  now = Date.now,
} = {}) {
  if (typeof modelsDirectory !== 'string' || !path.isAbsolute(modelsDirectory)) {
    throw new TypeError('modelsDirectory must be an absolute path.');
  }
  if (typeof fetchImpl !== 'function') {
    throw new TypeError('fetchImpl must be a function.');
  }

  const events = new EventEmitter();
  const modelDirectory = path.join(modelsDirectory, modelName);
  const manifestPath = path.join(modelsDirectory, MANIFEST_FILENAME);
  const totalDownloadBytes = modelFiles.reduce((sum, file) => sum + file.bytes, 0);

  let abortController;
  let activeDownload;
  let lastProgressAt = 0;
  let state = Object.freeze({
    phase: 'checking',
    receivedBytes: 0,
    totalBytes: totalDownloadBytes,
    percent: 0,
    error: null,
    modelsDirectory,
  });

  function publish(patch, force = false) {
    const next = {
      ...state,
      ...patch,
      totalBytes: totalDownloadBytes,
    };
    next.receivedBytes = Math.max(
      0,
      Math.min(totalDownloadBytes, Number(next.receivedBytes) || 0)
    );
    next.percent = Math.round(
      (next.receivedBytes / totalDownloadBytes) * 1_000
    ) / 10;
    state = Object.freeze(next);

    const timestamp = now();
    if (force || timestamp - lastProgressAt >= 100 || next.percent === 100) {
      lastProgressAt = timestamp;
      events.emit('status', state);
    }
    return state;
  }

  async function statOrNull(filePath) {
    try {
      return await fileSystem.stat(filePath);
    } catch (error) {
      if (error?.code === 'ENOENT') return null;
      throw error;
    }
  }

  // Sizes only: every file passed its SHA-256 before it got its final name, and
  // hashing the whole model on every start would cost seconds.
  async function filesComplete() {
    const details = await Promise.all(modelFiles.map(
      (file) => statOrNull(path.join(modelDirectory, file.filename))
    ));
    return details.every(
      (entry, index) => entry?.isFile() && entry.size === modelFiles[index].bytes
    );
  }

  async function readInstallManifest() {
    try {
      return JSON.parse(await fileSystem.readFile(manifestPath, 'utf8'));
    } catch (error) {
      if (error?.code === 'ENOENT' || error instanceof SyntaxError) return null;
      throw error;
    }
  }

  async function isInstalled() {
    const manifest = await readInstallManifest();
    return (
      manifest?.version === 2
      && manifest.modelName === modelName
      && modelFiles.every((file) => manifest.files?.[file.filename] === file.sha256)
      && await filesComplete()
    );
  }

  async function cleanupOrphans() {
    const entries = await fileSystem.readdir(modelsDirectory, {
      withFileTypes: true,
    });
    await Promise.all(entries
      .filter((entry) => (
        entry.isFile()
        && entry.name.startsWith(`${MANIFEST_FILENAME}.`)
        && entry.name.endsWith('.tmp')
      ))
      .map((entry) => fileSystem.rm(path.join(modelsDirectory, entry.name), { force: true })));
  }

  // Frees the space of the model an earlier version used. A file that cannot
  // be removed only wastes disk space, so it never stops dictation.
  async function removeOldModels() {
    await Promise.all(oldModelEntries.map(async (name) => {
      try {
        await fileSystem.rm(path.join(modelsDirectory, name), { recursive: true, force: true });
      } catch (error) {
        logger.error(`Flowstate could not remove an old speech model: ${messageFrom(error)}`);
      }
    }));
  }

  async function inspect() {
    await fileSystem.mkdir(modelsDirectory, { recursive: true });
    await cleanupOrphans();
    if (await isInstalled()) {
      return publish({
        phase: 'ready',
        receivedBytes: totalDownloadBytes,
        error: null,
      }, true);
    }

    const [manifest, directory] = await Promise.all([
      readInstallManifest(),
      statOrNull(modelDirectory),
    ]);
    // Only a finished install can be corrupt. A paused download, or the model
    // of an earlier version, just means this one still has to be downloaded.
    const phase = directory && manifest?.modelName === modelName ? 'corrupt' : 'missing';
    return publish({
      phase,
      receivedBytes: 0,
      error:
        phase === 'corrupt'
          ? 'The local speech model is incomplete or failed its integrity check.'
          : null,
    }, true);
  }

  async function verifiedFile(filePath, asset) {
    const details = await statOrNull(filePath);
    if (!details?.isFile() || details.size !== asset.bytes) return false;
    const digest = await hashFile(filePath, { createReadStreamImpl });
    return digest.toLowerCase() === asset.sha256.toLowerCase();
  }

  async function downloadAsset({
    asset,
    destination,
    partial,
    completedBefore,
    label,
  }) {
    if (await verifiedFile(destination, asset)) {
      publish({ receivedBytes: completedBefore + asset.bytes }, true);
      return;
    }

    const partialDetails = await statOrNull(partial);
    let offset = partialDetails?.isFile() ? partialDetails.size : 0;
    if (offset > asset.bytes) {
      await fileSystem.rm(partial, { force: true });
      offset = 0;
    }

    if (offset < asset.bytes) {
      const headers = offset > 0 ? { Range: `bytes=${offset}-` } : undefined;
      const response = await fetchImpl(asset.url, {
        headers,
        redirect: 'follow',
        signal: abortController.signal,
      });
      if (!response.ok || !response.body) {
        throw new Error(
          `${label} download failed: HTTP ${response.status} ${response.statusText}.`
        );
      }

      let append = offset > 0 && response.status === 206;
      if (append) {
        const contentRange = response.headers?.get?.('content-range') ?? '';
        if (!contentRange.startsWith(`bytes ${offset}-`)) {
          throw new Error(`${label} server returned an invalid resume range.`);
        }
      } else if (offset > 0 && response.status === 200) {
        offset = 0;
        append = false;
      } else if (offset > 0) {
        throw new Error(
          `${label} download could not resume: HTTP ${response.status}.`
        );
      }

      const output = await fileSystem.open(partial, append ? 'a' : 'w');
      let received = offset;
      publish({ phase: 'downloading', receivedBytes: completedBefore + received }, true);
      try {
        for await (const chunk of response.body) {
          if (abortController.signal.aborted) {
            const abortError = new Error('Download cancelled.');
            abortError.name = 'AbortError';
            throw abortError;
          }
          const buffer = Buffer.from(chunk);
          await output.write(buffer);
          received += buffer.length;
          if (received > asset.bytes) {
            throw new Error(`${label} download exceeded its expected size.`);
          }
          publish({
            phase: 'downloading',
            receivedBytes: completedBefore + received,
          });
        }
      } finally {
        await output.close();
      }

      if (received !== asset.bytes) {
        throw new Error(
          `${label} download stopped at ${received} of ${asset.bytes} bytes; ` +
          'retry to resume.'
        );
      }
    }

    publish({
      phase: 'verifying',
      receivedBytes: completedBefore + asset.bytes,
    }, true);
    const digest = await hashFile(partial, { createReadStreamImpl });
    if (digest.toLowerCase() !== asset.sha256.toLowerCase()) {
      await fileSystem.rm(partial, { force: true });
      throw new Error(
        `${label} failed SHA-256 verification. The corrupt download was removed.`
      );
    }

    await fileSystem.rm(destination, { force: true });
    await fileSystem.rename(partial, destination);
  }

  async function writeInstallManifest() {
    const temporary = `${manifestPath}.${createId()}.tmp`;
    const contents = JSON.stringify({
      version: 2,
      modelName,
      files: Object.fromEntries(modelFiles.map((file) => [file.filename, file.sha256])),
      installedAt: new Date(now()).toISOString(),
    }, null, 2);
    await fileSystem.writeFile(temporary, `${contents}\n`, 'utf8');
    await fileSystem.rm(manifestPath, { force: true });
    await fileSystem.rename(temporary, manifestPath);
  }

  async function performDownload() {
    await fileSystem.mkdir(modelDirectory, { recursive: true });
    abortController = new AbortController();

    try {
      publish({ phase: 'downloading', error: null, receivedBytes: 0 }, true);
      let completedBefore = 0;
      for (const file of modelFiles) {
        const destination = path.join(modelDirectory, file.filename);
        await downloadAsset({
          asset: file,
          destination,
          partial: `${destination}.partial`,
          completedBefore,
          label: 'Speech model',
        });
        completedBefore += file.bytes;
      }

      publish({ phase: 'installing', receivedBytes: totalDownloadBytes }, true);
      await writeInstallManifest();
      if (!(await isInstalled())) {
        throw new Error(
          'The downloaded speech model did not pass its final integrity check.'
        );
      }
      await removeOldModels();
      logger.log(`Flowstate speech model ready in ${modelsDirectory}.`);
      return publish({
        phase: 'ready',
        receivedBytes: totalDownloadBytes,
        error: null,
      }, true);
    } catch (error) {
      if (isAbortError(error)) {
        return publish({
          phase: 'cancelled',
          error: null,
        }, true);
      }
      const message = messageFrom(error);
      logger.error(`Flowstate model provisioning failed: ${message}`);
      publish({ phase: 'error', error: message }, true);
      throw error;
    } finally {
      abortController = undefined;
    }
  }

  function download() {
    if (state.phase === 'ready') return Promise.resolve(state);
    if (activeDownload) return activeDownload;
    activeDownload = performDownload().finally(() => {
      activeDownload = undefined;
    });
    return activeDownload;
  }

  function cancel() {
    if (!abortController || state.phase !== 'downloading') return false;
    abortController.abort();
    return true;
  }

  return {
    cancel,
    download,
    getModelDirectory: () => modelDirectory,
    getModelsDirectory: () => modelsDirectory,
    getState: () => state,
    inspect,
    onStatus(listener) {
      events.on('status', listener);
      return () => events.off('status', listener);
    },
  };
}

module.exports = {
  MANIFEST_FILENAME,
  createModelManager,
  hashFile,
};
