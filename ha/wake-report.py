#!/usr/bin/env python3
"""Tally the puck's wakes from Parakeet's log, to tune the Hey Jimmy cutoff.

    python3 wake-report.py ~/avrana/services/home-assistant/parakeet-data/heard.jsonl [days]

Each line in the log is one wake (the puck only sends audio after its wake word).
A wake that heard nothing, or a single word, was most likely a false wake; those
are listed so you can see what set it off. Misses (you said Hey Jimmy and nothing
happened) never reach the log, so count those yourself.
"""
import json
import sys
from collections import defaultdict
from datetime import datetime, timedelta

path = sys.argv[1]
days = int(sys.argv[2]) if len(sys.argv) > 2 else 14
since = (datetime.now() - timedelta(days=days)).strftime("%Y-%m-%d")

per_day = defaultdict(lambda: [0, 0])
suspect = []
with open(path, encoding="utf-8") as f:
    for line in f:
        try:
            row = json.loads(line)
        except ValueError:
            continue
        day = row["t"][:10]
        if day < since:
            continue
        per_day[day][0] += 1
        if len(row["text"].split()) <= 1:
            per_day[day][1] += 1
            suspect.append(row)

print(f"{'day':<12}{'wakes':>6}{'likely false':>14}")
for day in sorted(per_day):
    wakes, false = per_day[day]
    print(f"{day:<12}{wakes:>6}{false:>14}")
total = sum(w for w, _ in per_day.values())
false = sum(x for _, x in per_day.values())
print(f"{'total':<12}{total:>6}{false:>14}")
if suspect:
    print("\nLikely false wakes (time, seconds of audio, what it heard):")
    for row in suspect[-30:]:
        print(f"  {row['t'][:19]}  {row['audio_s']:>5}s  {row['text'] or '(nothing)'}")
