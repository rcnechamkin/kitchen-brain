"""Parakeet's transcript log (heard.jsonl): what the household said to the puck.

Privacy rules, in one place so they can be tested (WS1 2026-12-18):
  * the file is owner-only (0600), never world-readable;
  * lines older than KEEP_DAYS are dropped at startup AND at most once an hour while the
    server runs (it used to trim only at startup, so a long-running container kept
    everything until its next restart);
  * a line that cannot be parsed or has no timestamp is dropped, not kept forever;
  * the rewrite is atomic (temp file + rename), so a crash never truncates the log.
"""
import json
import os
import time

KEEP_DAYS = 90
TRIM_EVERY_S = 3600
_last_trim = 0.0


def _open_private(path: str, flags: int):
    fd = os.open(path, flags | os.O_CREAT, 0o600)
    try:
        os.fchmod(fd, 0o600)
    except (AttributeError, OSError):
        pass
    return os.fdopen(fd, "a" if flags & os.O_APPEND else "w", encoding="utf-8")


def append(path: str, row: dict) -> None:
    with _open_private(path, os.O_WRONLY | os.O_APPEND) as f:
        f.write(json.dumps(row) + "\n")


def _day(line: str):
    try:
        return str(json.loads(line)["t"])[:10]
    except (ValueError, KeyError, TypeError):
        return None


def trim(path: str, keep_days: int = KEEP_DAYS, now: float | None = None) -> int:
    """Drops lines older than keep_days (and unparseable ones). Returns how many were dropped."""
    try:
        with open(path, encoding="utf-8") as f:
            lines = f.readlines()
    except FileNotFoundError:
        return 0
    cutoff = time.strftime("%Y-%m-%d", time.localtime((time.time() if now is None else now) - keep_days * 86400))
    kept = [l for l in lines if (d := _day(l)) is not None and d >= cutoff]
    if len(kept) != len(lines):
        tmp = path + ".tmp"
        with _open_private(tmp, os.O_WRONLY | os.O_TRUNC) as f:
            f.writelines(kept)
        os.replace(tmp, path)
    elif os.path.exists(path):
        os.chmod(path, 0o600)
    return len(lines) - len(kept)


def maybe_trim(path: str, now_mono: float | None = None) -> None:
    """Hourly trim for a long-running server; cheap when it isn't time yet."""
    global _last_trim
    t = time.monotonic() if now_mono is None else now_mono
    if t - _last_trim >= TRIM_EVERY_S:
        _last_trim = t
        trim(path)
