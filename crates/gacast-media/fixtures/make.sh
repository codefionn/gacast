#!/usr/bin/env bash
# Writes the decoder fixtures: 0.3 s of a 440 Hz tone, mono, in each format
# decode.rs reads. Needs ffmpeg with libmp3lame, libvorbis and libopus.
set -euo pipefail
cd "$(dirname "$0")"
S=(-f lavfi -i sine=frequency=440:duration=0.3:sample_rate=22050 -ac 1)
ffmpeg -loglevel error -y "${S[@]}" -sample_fmt s16 -ar 8000 tone.wav
ffmpeg -loglevel error -y "${S[@]}" -c:a libmp3lame -b:a 32k tone.mp3
ffmpeg -loglevel error -y "${S[@]}" -c:a aac -b:a 32k tone.m4a
ffmpeg -loglevel error -y "${S[@]}" -ar 8000 -c:a flac tone.flac
ffmpeg -loglevel error -y "${S[@]}" -c:a libvorbis -q:a 0 tone.ogg
ffmpeg -loglevel error -y -f lavfi -i sine=frequency=440:duration=0.3:sample_rate=48000 -ac 1 \
  -c:a libopus -b:a 16k tone.opus
