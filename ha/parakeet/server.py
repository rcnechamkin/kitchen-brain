"""A small Wyoming speech-to-text server around NVIDIA Parakeet (via onnx-asr).

Home Assistant's Wyoming integration connects here like it does to any other
speech-to-text service. Unlike speech-to-phrase it hears any words, so new
items need no retraining.
"""
import argparse
import asyncio
import json
import logging
import re
import time
from functools import partial

import numpy as np
import onnx_asr
from wyoming.asr import Transcribe, Transcript
from wyoming.audio import AudioChunk, AudioChunkConverter, AudioStart, AudioStop
from wyoming.event import Event
from wyoming.info import AsrModel, AsrProgram, Attribution, Describe, Info
from wyoming.server import AsyncEventHandler, AsyncServer

log = logging.getLogger("parakeet")
MODEL = "nemo-parakeet-tdt-0.6b-v2"
# One line per request. The puck only streams audio after its wake word fires,
# so this is also the wake log: an empty or garbled line is almost always a
# false wake. ha/wake-report.py tallies it. Stays on Avrana, trimmed to 90 days.
HEARD = "/data/heard.jsonl"
KEEP_DAYS = 90


def remember(audio_s: float, text: str) -> None:
    try:
        with open(HEARD, "a", encoding="utf-8") as f:
            f.write(json.dumps({"t": time.strftime("%Y-%m-%dT%H:%M:%S%z"), "audio_s": round(audio_s, 2), "text": text}) + "\n")
    except OSError as e:
        log.warning("could not write %s: %s", HEARD, e)


def trim() -> None:
    """Drop lines older than KEEP_DAYS (run at startup)."""
    try:
        with open(HEARD, encoding="utf-8") as f:
            lines = f.readlines()
    except FileNotFoundError:
        return
    cutoff = time.strftime("%Y-%m-%d", time.localtime(time.time() - KEEP_DAYS * 86400))
    kept = [l for l in lines if l[7:17] >= cutoff]
    if len(kept) != len(lines):
        with open(HEARD, "w", encoding="utf-8") as f:
            f.writelines(kept)


def clean(text: str) -> str:
    """'Add paprika to the Target list.' -> 'Add paprika to the Target list'"""
    return re.sub(r"[.,!?;:\"]", "", text).strip()


class Handler(AsyncEventHandler):
    def __init__(self, info: Info, model, lock: asyncio.Lock, *args, **kwargs) -> None:
        super().__init__(*args, **kwargs)
        self.info, self.model, self.lock = info, model, lock
        self.audio = bytearray()
        self.convert = AudioChunkConverter(rate=16000, width=2, channels=1)

    async def handle_event(self, event: Event) -> bool:
        if Describe.is_type(event.type):
            await self.write_event(self.info.event())
            return True
        if AudioStart.is_type(event.type):
            self.audio = bytearray()
        elif AudioChunk.is_type(event.type):
            self.audio += self.convert.convert(AudioChunk.from_event(event)).audio
        elif AudioStop.is_type(event.type):
            wave = np.frombuffer(bytes(self.audio), dtype=np.int16).astype(np.float32) / 32768.0
            started = time.monotonic()
            async with self.lock:
                text = await asyncio.get_running_loop().run_in_executor(None, self.model.recognize, wave)
            text = clean(text)
            log.info("%.2fs audio -> %.2fs: %s", len(wave) / 16000, time.monotonic() - started, text)
            remember(len(wave) / 16000, text)
            await self.write_event(Transcript(text=text).event())
            return False
        elif not Transcribe.is_type(event.type):
            log.debug("ignored %s", event.type)
        return True


async def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--uri", default="tcp://0.0.0.0:10301")
    parser.add_argument("--quantization", default="int8")
    parser.add_argument("--debug", action="store_true")
    args = parser.parse_args()
    logging.basicConfig(level=logging.DEBUG if args.debug else logging.INFO, format="%(asctime)s %(levelname)s %(message)s")

    trim()
    started = time.monotonic()
    model = onnx_asr.load_model(MODEL, quantization=args.quantization)
    model.recognize(np.zeros(16000, dtype=np.float32))  # warm up
    log.info("loaded %s in %.1fs", MODEL, time.monotonic() - started)

    credit = Attribution(name="NVIDIA Parakeet via onnx-asr", url="https://github.com/istupakov/onnx-asr")
    info = Info(asr=[AsrProgram(
        name="parakeet", description="Parakeet TDT 0.6B v2 (English)", attribution=credit, installed=True, version="1.0",
        models=[AsrModel(name=MODEL, description="Parakeet TDT 0.6B v2", attribution=credit, installed=True,
                         languages=["en"], version="2")],
    )])
    server = AsyncServer.from_uri(args.uri)
    log.info("listening on %s", args.uri)
    await server.run(partial(Handler, info, model, asyncio.Lock()))


if __name__ == "__main__":
    asyncio.run(main())
