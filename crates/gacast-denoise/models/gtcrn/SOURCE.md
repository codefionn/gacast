# GTCRN weights

- Model: GTCRN, "GTCRN: A Slim Architecture for Real-Time Speech Enhancement" (Rong et al.,
  ICASSP 2024). 48,245 weights, trained on DNS3.
- Upstream: https://github.com/Xiaobin-Rong/gtcrn
- Upstream commit: 502ebfab64da7c4a9af78dcb9c6ceef1ebb01c73
- License: MIT, see `LICENSE` (copied from upstream). The upstream license file covers the
  checkpoints too.
- File: `gtcrn.safetensors`, the float tensors of the `model` state dict in the checkpoint,
  named as upstream's `StreamGTCRN` expects them after `convert_to_stream`: the depth-wise
  convolutions of the GT blocks sit under `.Conv2d.` (encoder) and `.ConvTranspose2d.`
  (decoder), and the decoder ones have their 3x3 kernels flipped. The integer
  `num_batches_tracked` counters are left out. Nothing else was changed.

## Input files (SHA-256)

    250fa2820ea9947704a62dda8e642ba773a067719c5e4294ad95aeab23f06442  stream/onnx_models/model_trained_on_dns3.tar
    f648b02f2d7ff96ebcb0eec2219688a08ed12fe7e3d50f248605a90eba8cad17  stream/onnx_models/gtcrn.onnx
    8d47e1d03eeb457c2549be79c8ec33a349ccd79f21c3add05f946f8f760c5a99  stream/test_wavs/mix.wav

## Output files (SHA-256)

    2bbb14ff56e8fb0ffb2689861d7075b4ae3662f31fb0ac59bdd00e5e4702ab21  crates/gacast-denoise/models/gtcrn/gtcrn.safetensors
    26879429d5bcefbff50f0512386c1867d9816b2fa4fb8ebdb161d627f97bfe82  crates/gacast-denoise/testdata/gtcrn_reference.safetensors

## Conversion

`tools/gtcrn-convert` is a Rust program in its own workspace. It never runs code from the
checkpoint: the `.tar` is a zip with a pickle inside, read by a restricted parser that accepts
only tensors, dicts, tuples and numbers. The reference vectors come from `gtcrn.onnx`, run with
tract (pure Rust, the ONNX graph is data). Run from the repo root. The scratch dir is deleted
afterwards.

    W=$(mktemp -d ~/.cache/agent-tmp/gtcrn.XXXX)
    git clone https://github.com/Xiaobin-Rong/gtcrn $W/gtcrn
    git -C $W/gtcrn checkout 502ebfab64da7c4a9af78dcb9c6ceef1ebb01c73
    (cd tools/gtcrn-convert && CARGO_TARGET_DIR=$W/target cargo run --release -- \
        --upstream $W/gtcrn \
        --weights ../../crates/gacast-denoise/models/gtcrn/gtcrn.safetensors \
        --vectors ../../crates/gacast-denoise/testdata/gtcrn_reference.safetensors)
    rm -rf $W
