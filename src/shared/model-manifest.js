'use strict';

const MODEL_NAME = 'cohere-transcribe-2.0-nano-int8';

// Pinned to one revision: together with the SHA-256 of every file, a later
// change to that repository can never reach anyone's PC.
const REPOSITORY = 'Sporer/sherpa-onnx-cohere-transcribe-2.0-nano-int8';
const REVISION = '9bff1a1247b6d156ed361deecbebbc644faeba79';

function modelFile(filename, bytes, sha256) {
  return Object.freeze({
    filename,
    url: `https://huggingface.co/${REPOSITORY}/resolve/${REVISION}/${filename}`,
    bytes,
    sha256,
  });
}

const MODEL_FILES = Object.freeze([
  modelFile('encoder.onnx', 2_434_985,
    'c4ef6ee9a3f15c99b3ee709de848e1336fc1cc4d64480ab2edae7abecf9bf76c'),
  modelFile('encoder.onnx.data', 371_791_872,
    '3598ea22525ec29c7a4f59b13833fd98c68efb9df9cb84702de1c848307ddece'),
  modelFile('decoder.onnx', 452_998,
    '0550d6079c2e8e8dcf459efc915d31592a711d627bf4e480d1ae7bb74d160a4f'),
  modelFile('decoder.onnx.data', 143_052_800,
    'edcf36a57a2e885e1c1b0af3748481a068bc768226ec23b06d9307e14482a866'),
  modelFile('tokens.txt', 207_432,
    '21ab6cd6f8e45f78021764f2e904e66434ff3a82508463a7f0a218eada320899'),
]);

// What Flowstate 0.1.0 left in the models folder.
const OLD_MODEL_NAME = 'sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8';
const OLD_MODEL_ENTRIES = Object.freeze([
  OLD_MODEL_NAME,
  `${OLD_MODEL_NAME}.tar.bz2`,
  `${OLD_MODEL_NAME}.tar.bz2.partial`,
  'silero_vad.onnx',
  'silero_vad.onnx.partial',
  'hotwords',
]);

module.exports = {
  MODEL_FILES,
  MODEL_NAME,
  OLD_MODEL_ENTRIES,
};
