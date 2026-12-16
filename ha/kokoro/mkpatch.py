"""Regenerate app/main.py from upstream main.py.orig (nordwestt/kokoro-wyoming 3fe86d9) + local patch.
Local patch: --threads (ORT intra-op threads), --sentence-gap-ms (silence between streamed sentences;
upstream trims each sentence so they run together), --first-clause-chars (split a long first sentence
at its first comma so audio starts sooner; 0 = off), and one reused espeak backend
(phonemizer.phonemize leaks a fresh espeak library copy per call, ~5 MB per sentence)."""
import sys

src = open(sys.argv[1]).read()
def sub(old, new, count=1):
    global src
    assert src.count(old) == count, (old[:60], src.count(old))
    src = src.replace(old, new)

sub('''    _LOGGER.info("Loading model: %s", args.model)
    kokoro_instance = Kokoro(args.model, args.voices)
''', '''    _LOGGER.info("Loading model: %s (threads=%d)", args.model, args.threads)
    # Local patch: explicit ONNX Runtime CPU thread count (0 = ORT default).
    import onnxruntime as rt
    so = rt.SessionOptions()
    if args.threads > 0:
        so.intra_op_num_threads = args.threads
    so.inter_op_num_threads = 1
    so.graph_optimization_level = rt.GraphOptimizationLevel.ORT_ENABLE_ALL
    sess = rt.InferenceSession(args.model, sess_options=so,
                               providers=["CPUExecutionProvider"])
    kokoro_instance = Kokoro.from_session(sess, args.voices)
    global _SENTENCE_GAP_MS, _FIRST_CLAUSE_CHARS
    _SENTENCE_GAP_MS, _FIRST_CLAUSE_CHARS = args.sentence_gap_ms, args.first_clause_chars
''')
sub('''    parser.add_argument(
        "--list-voices",''', '''    parser.add_argument("--threads", type=int, default=0,
                        help="ONNX Runtime intra-op threads (default: 0 = ORT default)")
    parser.add_argument("--sentence-gap-ms", type=int, default=0,
                        help="Silence between streamed sentences (default: 0 = upstream)")
    parser.add_argument("--first-clause-chars", type=int, default=0,
                        help="Split a first sentence longer than this at its first comma (0 = off)")
    parser.add_argument(
        "--list-voices",''')
sub('''_MAX_CACHE_ENTRIES = 128
''', '''_MAX_CACHE_ENTRIES = 128

# Local patch settings (set in main()).
_SENTENCE_GAP_MS = 0
_FIRST_CLAUSE_CHARS = 0
_CLAUSE_MIN = 12  # never split off a head or tail shorter than this
''')
sub('''    async def _stream_sentence(self, sentence: str) -> None:
        """Synthesize one sentence of a text stream and push its audio."""
        text = clean_text(sentence)
        if not text:
            return
''', '''    async def _stream_sentence(self, sentence: str) -> None:
        """Local patch: a pause between sentences, and an early first clause."""
        text = clean_text(sentence)
        if not text:
            return
        sr = kokoro_onnx.config.SAMPLE_RATE
        if self._stream_sentences > 0 and _SENTENCE_GAP_MS > 0:
            await self.write_event(AudioChunk(
                audio=bytes(2 * (sr * _SENTENCE_GAP_MS // 1000)), rate=sr, width=2, channels=1).event())
        if (self._stream_sentences == 0 and _FIRST_CLAUSE_CHARS > 0
                and len(text) > _FIRST_CLAUSE_CHARS):
            m = re.search(r",\\s+", text[_CLAUSE_MIN:])
            if m and len(text) - (_CLAUSE_MIN + m.end()) >= _CLAUSE_MIN:
                await self._stream_piece(text[:_CLAUSE_MIN + m.start() + 1])
                await self._stream_piece(text[_CLAUSE_MIN + m.end():])
                self._stream_sentences += 1
                return
        await self._stream_piece(text)
        self._stream_sentences += 1

    async def _stream_piece(self, text: str) -> None:
        """Synthesize one sentence (or clause) of a text stream and push its audio."""
''')
# the two counter increments now live in _stream_sentence
sub('''                rate=sr, width=2, channels=1).event())
            self._stream_sentences += 1
            return
''', '''                rate=sr, width=2, channels=1).event())
            return
''')
sub('''            self._cache.put(text, voice_name, self.default_speed, np.concatenate(parts), sr)
        self._stream_sentences += 1
''', '''            self._cache.put(text, voice_name, self.default_speed, np.concatenate(parts), sr)
''')
open(sys.argv[2], "w").write(src)

# --- espeak leak fix (applied to the regenerated file) ---------------------------------
src = open(sys.argv[2]).read()
sub('''_LOGGER = log.getChild(__name__)
''', '''_LOGGER = log.getChild(__name__)

# Local patch: phonemizer.phonemize() builds a new espeak backend (a fresh copy of the
# espeak-ng library and its data) on every call and never frees it: about 5 MB per
# sentence. Reuse one backend per (language, options); output is identical.
import phonemizer as _phonemizer
import importlib as _importlib
_phonemize_mod = _importlib.import_module("phonemizer.phonemize")  # the module, not the function
_original_phonemize = _phonemizer.phonemize
from phonemizer.backend import EspeakBackend as _EspeakBackend
from phonemizer.separator import default_separator as _default_separator
_ESPEAK_BACKENDS = {}


def _phonemize_reusing_backend(text, language="en-us", preserve_punctuation=False,
                               with_stress=False, **kwargs):
    if kwargs:  # anything kokoro-onnx 0.4.5 does not pass: use the original
        return _original_phonemize(text, language, preserve_punctuation=preserve_punctuation,
                                        with_stress=with_stress, **kwargs)
    key = (language, preserve_punctuation, with_stress)
    backend = _ESPEAK_BACKENDS.get(key)
    if backend is None:
        backend = _ESPEAK_BACKENDS[key] = _EspeakBackend(
            language, preserve_punctuation=preserve_punctuation, with_stress=with_stress)
    return _phonemize_mod._phonemize(backend, text, _default_separator, False, 1, False, False)


_phonemizer.phonemize = _phonemize_reusing_backend
''')
open(sys.argv[2], "w").write(src)
