# Corrector evaluation set (synthetic)

Everything here is invented: no household transcript, name list or audio. The vocabulary
(`vocab_synth.json`) is a generic US grocery catalog plus a few device and area names; the
confusions (`confusions.tsv`) are the kinds of mistake a speech recognizer makes on such words
(split words, voiced/unvoiced swaps, vowel drift, spelled-as-heard), written by hand and
checked against the patterns the household log shows in aggregate, never copied from it.

Files
- `vocab_synth.json`   the vocabulary the corrector knows (`{"phrases": [...]}`), same shape as vocab.json
- `confusions.tsv`     `heard<TAB>canonical`: a heard word or phrase and the vocabulary name it should become
- `keep.tsv`           `group<TAB>text`: sentences that must come through unchanged
                       (`known` names said correctly, `unknown` real items NOT in the vocabulary that
                       sound like one that is, `other` ordinary speech)
- `../eval_corrector.py` frames each confusion in several request shapes, runs `correct()` and scores it

Scoring (per case)
- fixed         changed to the expected text (letter case ignored: HA and Kitchen Brain match case-blind)
- missed        a confusion left alone (hurts recall)
- wrong         a confusion changed to something else (a wrong rewrite: the worst kind)
- kept          a keep-sentence left alone
- false rewrite a keep-sentence changed (a wrong rewrite too)

precision = fixed / (fixed + wrong + false rewrites); recall = fixed / confusion cases.
A change is acceptable only if it does not add wrong rewrites or false rewrites.
Run: `python3 eval_corrector.py` (from ha/parakeet). `--show` lists every miss and error.
