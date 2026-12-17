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

import os

import numpy as np
import onnx_asr
from correct import Vocab, correct
from wyoming.asr import Transcribe, Transcript
from wyoming.audio import AudioChunk, AudioChunkConverter, AudioStart, AudioStop
from wyoming.event import Event
from wyoming.info import AsrModel, AsrProgram, Attribution, Describe, Info
from wyoming.server import AsyncEventHandler, AsyncServer

log = logging.getLogger("parakeet")
MODEL = "nemo-parakeet-tdt-0.6b-v2"
# One line per request. The puck only streams audio after its wake word fires,
# so this is also the wake log: an empty or garbled line is almost always a
# false wake. ha/wake-report.py tallies it. Stays on the box, trimmed to 90 days.
# "text" is what Home Assistant got; "raw" (only when different) is what Parakeet heard.
HEARD = "/data/heard.jsonl"
KEEP_DAYS = 90


def remember(audio_s: float, text: str, raw: str | None = None) -> None:
    row = {"t": time.strftime("%Y-%m-%dT%H:%M:%S%z"), "audio_s": round(audio_s, 2), "text": text}
    if raw is not None and raw != text:
        row["raw"] = raw  # what Parakeet heard before the household-vocabulary correction
    try:
        with open(HEARD, "a", encoding="utf-8") as f:
            f.write(json.dumps(row) + "\n")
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


class Corrector:
    """Household-vocabulary correction (correct.py). The vocabulary files are re-read when they
    change (checked at most every 30 s), so vocab-refresh.sh needs no restart."""

    VOCAB, CORR = "/data/vocab.json", "/data/corrections.txt"
    CORR_DEFAULT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "corrections.txt")

    def __init__(self, enabled: bool) -> None:
        self.enabled, self.vocab, self.stamp, self.checked = enabled, Vocab(), None, 0.0

    def _paths(self):
        return self.VOCAB, self.CORR if os.path.exists(self.CORR) else self.CORR_DEFAULT

    def refresh(self) -> None:
        if not self.enabled or time.monotonic() - self.checked < 30:
            return
        self.checked = time.monotonic()
        paths = self._paths()
        stamp = tuple((p, os.path.getmtime(p) if os.path.exists(p) else None) for p in paths)
        if stamp != self.stamp:
            self.vocab, self.stamp = Vocab.load(*paths), stamp
            log.info("vocabulary: %d names, %d fixed corrections", len(self.vocab.entries), len(self.vocab.rules))

    def __call__(self, text: str) -> str:
        if not self.enabled or not text:
            return text
        try:
            self.refresh()
            out, changes = correct(text, self.vocab)
        except Exception:  # never lose a request to the corrector
            log.exception("correction failed; using the raw transcript")
            return text
        for heard, said in changes:
            log.info("corrected %r -> %r", heard, said)
        return out


def clean(text: str) -> str:
    """'Add paprika to the Target list.' -> 'Add paprika to the Target list'"""
    return re.sub(r"[.,!?;:\"]", "", text).strip()


class Handler(AsyncEventHandler):
    def __init__(self, info: Info, model, lock: asyncio.Lock, fix: Corrector, *args, **kwargs) -> None:
        super().__init__(*args, **kwargs)
        self.info, self.model, self.lock, self.fix = info, model, lock, fix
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
            raw = clean(text)
            text = self.fix(raw)
            log.info("%.2fs audio -> %.2fs: %s", len(wave) / 16000, time.monotonic() - started, text)
            remember(len(wave) / 16000, text, raw)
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
    parser.add_argument("--no-correct", action="store_true", help="turn the household-vocabulary correction off")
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
    fix = Corrector(enabled=not args.no_correct)
    fix.refresh()
    await server.run(partial(Handler, info, model, asyncio.Lock(), fix))


if __name__ == "__main__":
    asyncio.run(main())
