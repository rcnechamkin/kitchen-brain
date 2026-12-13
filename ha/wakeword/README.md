# Hey Jimmy wake word

`train.py` is the upstream microWakeWord training notebook
(kahrendt/microWakeWord, pinned commit) as one resumable script, run on CPU on
Avrana: 3000 generated "hey jimmy" samples at three speeds, sound-alikes
("jimmy", "hey jim", "hey jamie", ...) trained as not-the-wake-word, the
notebook's augmentation and negative datasets (non-commercial, personal use).

    cd ~/wakeword
    docker run -d --name wakeword-train --cpus 2.5 --cpu-shares 64 --network host -v $PWD:/work -w /work python:3.10-slim sh run.sh
    tail -f train.log

Every stage is skipped once done, so a rerun picks up where it failed. The
10,000 training steps took about 35 minutes; with downloads and samples the
first run is a few hours.

Output: `trained_models/hey_jimmy/tflite_stream_state_internal_quant/stream_state_internal_quant.tflite`,
copied with a manifest to `../voice-pe/hey_jimmy/`.
