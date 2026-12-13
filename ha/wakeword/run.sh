#!/bin/sh
# Trains the "Hey Jimmy" microWakeWord model on CPU. Run on Avrana from this folder:
#   docker run -d --name wakeword-train --cpus 2.5 --cpu-shares 64 -v $PWD:/work -w /work python:3.10-slim sh run.sh
# Every stage skips work already done, so re-running resumes. Log: train.log
set -e
exec >> /work/train.log 2>&1
echo "=== start $(date)"
if ! command -v git >/dev/null; then
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -q && apt-get install -yq --no-install-recommends git wget unzip ffmpeg build-essential >/dev/null
fi
pip install -q --no-cache-dir 'git+https://github.com/whatsnowplaying/audio-metadata@d4ebb238e6a401bb1a5aaaac60c9e2b3cb30929f'
[ -d microWakeWord ] || git clone -q https://github.com/kahrendt/microWakeWord && git -C microWakeWord checkout -q 4665173cd35f1cff9a61e06fc427f124766c488e
pip install -q --no-cache-dir -e ./microWakeWord 'datasets<4' scipy tqdm
pip install -q --no-cache-dir torch torchaudio --index-url https://download.pytorch.org/whl/cpu
pip install -q --no-cache-dir piper-phonemize-cross==1.2.1
touch /work/.deps
if [ ! -d piper-sample-generator ]; then
  git clone -q https://github.com/rhasspy/piper-sample-generator
  wget -q -O piper-sample-generator/models/en_US-libritts_r-medium.pt https://github.com/rhasspy/piper-sample-generator/releases/download/v2.0.0/en_US-libritts_r-medium.pt
fi
pip install -q --no-cache-dir "piper-tts==1.3.0" webrtcvad "tensorboard~=$(python -c "import tensorflow as t;print('.'.join(t.__version__.split('.')[:2]))").0" "numpy==$(python -c "import numpy;print(numpy.__version__)")"
pip install -q --no-cache-dir --no-deps -e ./piper-sample-generator
python train.py
echo "=== done $(date)"
