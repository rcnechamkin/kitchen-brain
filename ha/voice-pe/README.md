# Kitchen puck firmware

`puck.yaml` is the official Home Assistant Voice PE factory firmware (pinned
tag) plus the "Hey Jimmy" wake word trained in `../wakeword` (model and manifest
in `hey_jimmy/`). It keeps the official name,
Wi-Fi and the API key Home Assistant set, so the puck stays paired.

Build and flash over the network from Avrana (puck at 10.0.0.71):

    cd ~/voice-pe-firmware   # puck.yaml + hey_jimmy/{hey_jimmy.json,hey_jimmy.tflite}
    docker run --rm --network host -v $PWD:/config ghcr.io/esphome/esphome:2026.11.3 run puck.yaml --device 10.0.0.71 --no-logs

To update: move the `@26.x.0` tag in `puck.yaml` to a newer release of
esphome/home-assistant-voice-pe (and the ESPHome image to a version that
release accepts), then build and flash again. The stock update check is hidden
from Home Assistant, because the official firmware would drop Hey Jimmy.

Wake word sensitivity: `probability_cutoff` in `hey_jimmy/hey_jimmy.json`
(0.6; the puck's own sensitivity setting only changes the stock wake words).
On the synthetic test set 0.6 caught about 82% with about 0.1 false wakes an
hour; lower it if Jimmy misses you, raise it if it wakes on its own. Rebuild
and flash after changing it.

To go back to stock: flash the official firmware from
https://esphome.github.io/home-assistant-voice-pe/ over USB.
