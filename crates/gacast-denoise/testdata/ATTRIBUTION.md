# speech.wav

One utterance from LibriSpeech `dev-clean`, speaker 1272, chapter 128104, utterance
`1272-128104-0000`: "MISTER QUILTER IS THE APOSTLE OF THE MIDDLE CLASSES AND WE ARE GLAD TO
WELCOME HIS GOSPEL". It lasts 5.9 s.

- Corpus: LibriSpeech ASR corpus, (c) 2014 by Vassil Panayotov, from
  https://www.openslr.org/12 (`dev-clean.tar.gz`).
- License: Creative Commons Attribution 4.0 International,
  https://creativecommons.org/licenses/by/4.0/
- Changes: decoded from FLAC to 16-bit mono PCM WAV at 16 kHz with
  `ffmpeg -i 1272-128104-0000.flac -ac 1 -ar 16000 -sample_fmt s16 speech.wav`.
  The audio is otherwise unchanged.

# gtcrn_reference.safetensors

Reference vectors for the GTCRN CPU model, written by `tools/gtcrn-convert`. It runs upstream's
streaming ONNX export (`stream/onnx_models/gtcrn.onnx`, MIT, see `../models/gtcrn/SOURCE.md`)
with tract, frame by frame, over 64 hops of upstream's `stream/test_wavs/mix.wav` starting at
sample 16000. The tensors are the input samples, the input and output spectrum frames and the
overlap-added output samples. No recording is stored, only these numbers.
