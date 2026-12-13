# Moving Home Assistant to the smart-home box

Moves the whole voice stack off Avrana: Home Assistant, Piper, Parakeet and the
"Hey Jimmy" firmware tooling. The target is the EliteDesk 800 G3 Mini (16 GB).
Kitchen Brain stays on NetBox, so nothing on the Kitchen Brain side changes.

Expect 30-45 minutes. Voice is down for about 10 of them. Avrana's copy stays
untouched until the end, so rolling back means starting it again.

## What moves (all in `~/avrana/services/home-assistant` on Avrana)

| Path | What it is | Size |
|---|---|---|
| `docker-compose.yml` | home-assistant, wyoming-piper, parakeet, speech-to-phrase (stopped, rollback only) | |
| `config/` | all of HA's state: `.storage`, recorder DB, `packages/kitchen.yaml`, `custom_sentences/`, `backups/` | ~15 MB |
| `parakeet/`, `parakeet-data/` | Parakeet build context, model cache, wake log `heard.jsonl` | ~630 MB |
| `piper-data/` | Piper voice | ~60 MB |
| `.env` | `HASS_TOKEN` (secret: copy it, never paste it anywhere) | |
| `wake-report.py` | wake log report | |
| `~/voice-pe-firmware/` | puck firmware build folder (optional; the build cache is 3 GB, rebuildable) | |

These do **not** move:
- `speech-to-phrase/` and `kitchen-voice-sync.sh`: retired. Leave them behind.
- `~/wakeword/`: only needed to retrain Hey Jimmy. The docker image
  `local/wakeword-train:1` holds its dependencies.

## Integrations and what each needs on the new box

| Integration | Needs |
|---|---|
| ESPHome (puck 10.0.0.71) | Nothing. HA connects out to the puck using the key in `.storage/esphome.*`. **Only one HA may run at a time**, or both will fight over the puck. |
| Wyoming piper / parakeet | Nothing if they run on the same box (127.0.0.1:10200 / 10301). If Parakeet and Piper go to the G9 instead, see the last section. |
| Alexa Devices, TP-Link, Govee local | LAN access. HA uses host networking, so they work as before. TP-Link still needs its password re-entered (it already does today). |
| Matter | Not loaded today (no Matter server). Same after the move. |
| Kitchen voice (`packages/kitchen.yaml`) | Reaches Kitchen Brain at `http://10.0.0.144:8600`, unchanged. |
| Backups | The daily 04:45 HA backup goes to `config/backups`, so it moves with config. |

## Before the day

1. Install Ubuntu Server 24.04 LTS on the 800 G3 with user `cody`, plus Docker
   Engine and the compose plugin. Put Docker's data root on the internal SSD
   (the default). Avrana's stalls came from Docker living on the busy media drive.
2. Give the box a fixed address with a DHCP reservation on the router, and a
   hostname such as `smarthome`.
3. SSH keys: add the Windows PC, NetBox and Avrana keys to `~/.ssh/authorized_keys`,
   and give the box its own key, trusted by Avrana and NetBox. Add `Host smarthome` entries.
4. Pre-pull the images so the move day does no slow downloads:
   `docker pull ghcr.io/home-assistant/home-assistant@sha256:<digest from compose>`
   and the same for `rhasspy/wyoming-piper@sha256:...`.

## Move day

On Avrana:

    cd ~/avrana/services/home-assistant
    # fresh backup through HA (Settings > System > Backups > Back up now), then:
    docker compose stop home-assistant wyoming-piper parakeet
    tar czf ~/ha-move-$(date +%Y%m%d).tgz \
        docker-compose.yml .env config parakeet parakeet-data piper-data wake-report.py
    scp ~/ha-move-*.tgz smarthome:

On the new box:

    mkdir -p ~/smart-home && cd ~/smart-home && tar xzf ~/ha-move-*.tgz
    # remove the speech-to-phrase service from docker-compose.yml (retired)
    docker compose build parakeet      # needs `network: host` if BuildKit DNS fails
    docker compose up -d
    docker compose ps                  # all healthy within ~2 min

`parakeet-data` carries the model, so Parakeet starts without downloading
anything.

## Check it works

1. `http://smarthome:8123` loads and shows the same dashboards and history.
2. Settings > Devices > ESPHome: the puck shows **connected**.
3. Settings > Voice assistants: "Kern HQ Local" is preferred, with STT Parakeet and TTS Piper.
4. Say "Hey Jimmy, what's running low?" The puck should read the list back within about a second.
5. Say "Hey Jimmy, what's on the Costco list?"
6. Check that the bookshelf lights and the Library Lamp respond.
7. The next morning, check that a 04:45 backup appears under Settings > System > Backups.

Phones: the HA app and bookmarks point at Avrana's address. Change them to the
new box, by editing the server URL in the HA app.

## Rollback

On the new box `docker compose stop`, then on Avrana
`cd ~/avrana/services/home-assistant && docker compose start home-assistant wyoming-piper parakeet`.
The puck reconnects to whichever HA is running.

## After a week of it working

On Avrana, run `docker compose down` in `~/avrana/services/home-assistant`, keep
the folder for another month, then delete it. Also delete the
`speech-to-phrase` container and image.

## Later: speech on the G9

To run Parakeet and Piper on the Elite Mini 800 G9 (faster CPU, and room for a
local LLM later):
1. Copy `parakeet/`, `parakeet-data/` and `piper-data/` plus those two services
   to the G9. Bind the ports to the G9's LAN address instead of 127.0.0.1, and
   allow only the smart-home box's address through the firewall (`ufw allow from <smarthome ip> to any port 10200,10301 proto tcp`).
2. In HA: Settings > Devices > Wyoming Protocol, add `g9-host:10301` and
   `g9-host:10200`, then select them in the "Kern HQ Local" pipeline. Remove
   the old 127.0.0.1 entries.
3. Stop the two services on the smart-home box.
