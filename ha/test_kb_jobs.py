"""Tests for the G9 voice jobs' Kitchen Brain access (kbauth, vocab_build, phrase-report, tts-warm,
kb-key.sh and the wrappers). Standard library only; a local fake Kitchen Brain stands in for the server.

Run: cd ha && python3 -m unittest test_kb_jobs -v

The fake enforces X-API-Key exactly like src/lib.rs `authorize`: with a key set, a missing or wrong
key is 401 with a JSON error body; with no key set (current production) nothing is checked.
"""
import contextlib
import importlib.util
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(HERE, "parakeet"))
import kbauth  # noqa: E402
import vocab_build  # noqa: E402


def load(name, filename):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, filename))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


phrase_report = load("phrase_report", "phrase-report.py")
tts_warm = load("tts_warm", "tts-warm.py")

ITEMS = ["Oat Milk", "Gochujang", "Paper Towels", "Greek Yogurt"] + [f"Item {i}" for i in range(30)]
LISTS = [{"id": 1, "name": "Costco", "main": True}, {"id": 2, "name": "Fred Meyer"}]
STOCK = [{"name": "Oat Milk", "usualListIds": [1]}, {"name": "Gochujang", "usualListIds": []}]
EVENTS = [{"name": "Oat Milk"}, {"name": "Oat Milk"}, {"name": "Greek Yogurt"}]


class FakeKB:
    """A Kitchen Brain stand-in on a free local port. `key=None` is the current production (key OFF)."""

    def __init__(self, key=None, items=None, lists=None, broken=None):
        self.key, self.hits, self.broken = key, [], broken or {}
        outer = self
        data = {"/api/v1/items": ITEMS if items is None else items, "/api/v1/lists": LISTS if lists is None else lists,
                "/api/v1/stock": STOCK, "/api/v1/events": EVENTS}

        class H(BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def _send(self, code, body):
                raw = body if isinstance(body, bytes) else json.dumps(body).encode()
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            def _handle(self, body):
                path = self.path.split("?")[0]
                outer.hits.append((self.command, path, self.headers.get("X-API-Key")))
                if outer.key is not None and self.headers.get("X-API-Key") != outer.key:
                    return self._send(401, {"error": "unauthorized"})
                if path in outer.broken:
                    return self._send(*outer.broken[path])
                if path.startswith("/api/v1/voice/"):
                    what = path.rsplit("/", 1)[1]
                    return self._send(200, {"speech": f"Reply for {what} {json.dumps(body, sort_keys=True)}"})
                if path in data:
                    return self._send(200, data[path])
                self._send(404, {"error": "no"})

            def do_GET(self):
                self._handle(None)

            def do_POST(self):
                n = int(self.headers.get("Content-Length") or 0)
                self._handle(json.loads(self.rfile.read(n) or b"null"))

        self.srv = HTTPServer(("127.0.0.1", 0), H)
        self.url = f"http://127.0.0.1:{self.srv.server_port}"
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()

    def close(self):
        self.srv.shutdown()
        self.srv.server_close()

    def keys_seen(self):
        return {k for _, _, k in self.hits}


@contextlib.contextmanager
def fake_kb(**kw):
    kb = FakeKB(**kw)
    try:
        yield kb
    finally:
        kb.close()


class KbauthClient(unittest.TestCase):
    def test_key_off_sends_nothing(self):
        with fake_kb() as kb:
            self.assertEqual(kbauth.get_json(kb.url + "/api/v1/items"), ITEMS)
            self.assertEqual(kb.keys_seen(), {None})

    def test_key_on_sends_header(self):
        with fake_kb(key="s3cret") as kb:
            self.assertEqual(kbauth.get_json(kb.url + "/api/v1/items", "s3cret"), ITEMS)
            self.assertEqual(kb.keys_seen(), {"s3cret"})

    def test_missing_key_is_auth_error_that_says_so(self):
        with fake_kb(key="s3cret") as kb:
            with self.assertRaises(kbauth.KBAuthError) as cm:
                kbauth.get_json(kb.url + "/api/v1/items", "")
        self.assertIn("none was sent", str(cm.exception))
        self.assertIn("BRAIN_API_KEY", str(cm.exception))

    def test_wrong_key_is_auth_error_and_never_echoed(self):
        with fake_kb(key="s3cret") as kb:
            with self.assertRaises(kbauth.KBAuthError) as cm:
                kbauth.get_json(kb.url + "/api/v1/items", "wr0ng-key-value")
        self.assertIn("refused the API key", str(cm.exception))
        self.assertNotIn("wr0ng-key-value", str(cm.exception))
        self.assertNotIn("s3cret", str(cm.exception))

    def test_other_failures_are_kb_errors_not_auth(self):
        with fake_kb(broken={"/api/v1/items": (500, {"error": "boom"})}) as kb:
            with self.assertRaises(kbauth.KBError) as cm:
                kbauth.get_json(kb.url + "/api/v1/items")
            self.assertNotIsInstance(cm.exception, kbauth.KBAuthError)
        with fake_kb(broken={"/api/v1/items": (200, b"<html>not json")}) as kb:
            with self.assertRaises(kbauth.KBError):
                kbauth.get_json(kb.url + "/api/v1/items")
        with self.assertRaises(kbauth.KBError) as cm:  # nothing listening
            kbauth.get_json("http://127.0.0.1:9/api/v1/items", timeout=2)
        self.assertIn("unreachable", str(cm.exception))

    def test_query_string_is_not_in_error_text(self):
        with fake_kb(key="k") as kb:
            with self.assertRaises(kbauth.KBAuthError) as cm:
                kbauth.get_json(kb.url + "/api/v1/events", "", params={"limit": "5000", "who": "private"})
        self.assertNotIn("private", str(cm.exception))

    def test_expect_list_rejects_an_error_object(self):
        with self.assertRaises(kbauth.KBError):
            kbauth.expect_list({"error": "unauthorized"}, "items", str)
        with self.assertRaises(kbauth.KBError):
            kbauth.expect_list([1, 2], "items", str)
        self.assertEqual(kbauth.expect_list(["a"], "items", str), ["a"])

    def test_stdin_protocol(self):
        tok, key, rest = kbauth.read_token_and_key(io.StringIO("tok123\nKBKEY=abc\n{\"t\": 1}\n{\"t\": 2}\n"))
        self.assertEqual((tok, key, rest), ("tok123", "abc", '{"t": 1}\n{"t": 2}\n'))
        tok, key, rest = kbauth.read_token_and_key(io.StringIO("tok123\n{\"t\": 1}\n"))  # key OFF: heard lines intact
        self.assertEqual((tok, key, rest), ("tok123", "", '{"t": 1}\n'))
        tok, key, rest = kbauth.read_token_and_key(io.StringIO("tok123\n"))
        self.assertEqual((tok, key, rest), ("tok123", "", ""))

    def test_empty_token_exits_ha_code(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as cm:
            kbauth.read_token_and_key(io.StringIO("\nKBKEY=abc\n"))
        self.assertEqual(cm.exception.code, kbauth.EXIT_HA)
        self.assertIn("ERROR", err.getvalue())


def run_vocab(kb, stdin_text, ha=None):
    """vocab_build.main() against the fake KB, HA's websocket part replaced. Returns (exit code, stdout, stderr)."""
    ha = ha or ({"sensor.x": {"conversation": True}}, [{"entity_id": "sensor.x", "name": "Kitchen Lights", "aliases": ["Cabinet Lights"]}],
                [{"name": "Library", "aliases": ["Study"]}], [])

    async def fake_ha(tok):
        return ha

    out, err = io.StringIO(), io.StringIO()
    code = 0
    with mock.patch.object(vocab_build, "KB", kb.url), mock.patch.object(vocab_build, "ha_names", fake_ha), \
            mock.patch.object(sys, "stdin", io.StringIO(stdin_text)), contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        try:
            import asyncio
            asyncio.run(vocab_build.main())
        except SystemExit as e:
            code = e.code
    return code, out.getvalue(), err.getvalue()


class VocabBuild(unittest.TestCase):
    def test_key_off_builds_vocabulary(self):
        with fake_kb() as kb:
            code, out, err = run_vocab(kb, "tok\n")
        self.assertEqual(code, 0, err)
        d = json.loads(out)
        for name in ("Oat Milk", "Costco", "Fred Meyer", "Kitchen Lights", "Cabinet Lights", "Library", "Study"):
            self.assertIn(name, d["phrases"])
        self.assertEqual(d["sources"]["kb_items"], len(ITEMS))

    def test_key_on_with_key_builds_vocabulary(self):
        with fake_kb(key="k3y") as kb:
            code, out, err = run_vocab(kb, "tok\nKBKEY=k3y\n")
            self.assertEqual(kb.keys_seen(), {"k3y"})
        self.assertEqual(code, 0, err)
        self.assertIn("Gochujang", json.loads(out)["phrases"])

    def test_key_on_without_key_fails_loudly_and_writes_nothing(self):
        with fake_kb(key="k3y") as kb:
            code, out, err = run_vocab(kb, "tok\n")
        self.assertEqual(code, kbauth.EXIT_AUTH)
        self.assertEqual(out, "")  # an empty or garbage vocab.json must never be produced
        self.assertIn("ERROR", err)
        self.assertIn("API key", err)

    def test_key_on_wrong_key_fails_loudly(self):
        with fake_kb(key="k3y") as kb:
            code, out, err = run_vocab(kb, "tok\nKBKEY=nope\n")
        self.assertEqual(code, kbauth.EXIT_AUTH)
        self.assertEqual(out, "")
        self.assertNotIn("nope", err)

    def test_error_object_is_not_taken_for_a_catalog(self):
        # the old code did phrases.update({"error": ...}) and "succeeded"
        with fake_kb(broken={"/api/v1/items": (200, {"error": "unauthorized"})}) as kb:
            code, out, err = run_vocab(kb, "tok\n")
        self.assertEqual(code, kbauth.EXIT_KB)
        self.assertEqual(out, "")

    def test_kb_down_and_empty_catalog_fail(self):
        class Dead:
            url = "http://127.0.0.1:9"
        code, out, _ = run_vocab(Dead, "tok\n")
        self.assertEqual((code, out), (kbauth.EXIT_KB, ""))
        with fake_kb(items=[]) as kb:
            code, out, _ = run_vocab(kb, "tok\n")
        self.assertEqual((code, out), (kbauth.EXIT_KB, ""))


class PhraseReport(unittest.TestCase):
    def test_kb_names_key_off_and_on(self):
        with fake_kb() as kb, mock.patch.object(phrase_report, "KB", kb.url):
            items, stores, problem = phrase_report.kb_names("")
        self.assertEqual((len(items), stores, problem), (len(ITEMS), ["Costco", "Fred Meyer"], ""))
        with fake_kb(key="k") as kb, mock.patch.object(phrase_report, "KB", kb.url):
            self.assertEqual(phrase_report.kb_names("k")[2], "")

    def test_kb_names_refused_key_is_fatal(self):
        with fake_kb(key="k") as kb, mock.patch.object(phrase_report, "KB", kb.url):
            with self.assertRaises(kbauth.KBAuthError):
                phrase_report.kb_names("")

    def test_kb_down_degrades_with_a_visible_problem(self):
        err = io.StringIO()
        with mock.patch.object(phrase_report, "KB", "http://127.0.0.1:9"), contextlib.redirect_stderr(err):
            items, stores, problem = phrase_report.kb_names("")
        self.assertEqual((items, stores), ([], []))
        self.assertIn("unreachable", problem)
        self.assertIn("ERROR", err.getvalue())

    def run_main(self, kb, stdin_text):
        heard = json.dumps({"t": "2999-01-01T00:00:00+0000", "text": "What is the weather"})  # far future: inside the window
        async def fake_classify(tok, sentences):
            return {s: None for s in sentences}
        out, err, code = io.StringIO(), io.StringIO(), 0
        with mock.patch.object(phrase_report, "KB", kb.url), mock.patch.object(phrase_report, "classify", fake_classify), \
                mock.patch.object(phrase_report, "suggest", lambda *a: ([], "")), \
                mock.patch.object(phrase_report, "write_patch", lambda *a: None), \
                mock.patch.object(sys, "argv", ["phrase-report.py", "--days", "100000"]), \
                mock.patch.object(sys, "stdin", io.StringIO(stdin_text.replace("HEARD", heard))), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                phrase_report.main()
            except SystemExit as e:
                code = e.code
        return code, out.getvalue(), err.getvalue()

    def test_report_with_and_without_key(self):
        with fake_kb() as kb:
            code, out, err = self.run_main(kb, "tok\nHEARD\n")
        self.assertEqual(code, 0, err)
        self.assertIn("What is the weather", out)
        with fake_kb(key="k") as kb:
            code, out, err = self.run_main(kb, "tok\nKBKEY=k\nHEARD\n")
        self.assertEqual(code, 0, err)
        self.assertIn("What is the weather", out)  # heard line after the key line is still read

    def test_refused_key_stops_with_no_report(self):
        with fake_kb(key="k") as kb:
            code, out, err = self.run_main(kb, "tok\nHEARD\n")
        self.assertEqual(code, kbauth.EXIT_AUTH)
        self.assertEqual(out, "")
        self.assertIn("ERROR", err)

    def test_kb_down_report_says_so(self):
        class Dead:
            url = "http://127.0.0.1:9"
        code, out, err = self.run_main(Dead, "tok\nHEARD\n")
        self.assertEqual(code, 0)
        self.assertIn("Kitchen Brain was not reachable", out)


class TtsWarm(unittest.TestCase):
    def run_kitchen(self, kb, key):
        with mock.patch.object(tts_warm, "KB", kb.url):
            return tts_warm.kitchen(key, 40)

    def test_key_off(self):
        with fake_kb() as kb:
            sentences, n, failed = self.run_kitchen(kb, "")
        self.assertEqual(failed, 0)
        self.assertGreaterEqual(n, 3)
        self.assertIn("Yes, we have oat milk.", sentences)
        self.assertTrue(any(s.startswith("Reply for check") for s in sentences))
        self.assertTrue(any(s.startswith("Reply for list") for s in sentences))

    def test_busiest_items_are_warmed_for_every_store_and_undo(self):
        with fake_kb() as kb:
            sentences, n, failed = self.run_kitchen(kb, "")
        # Oat Milk has the most events: every store, not just its usual Costco; Gochujang (in stock, no events) only the main one
        self.assertIn("Okay, added oat milk to the Fred Meyer list.", sentences)
        self.assertIn("Okay, took oat milk back off the Costco list.", sentences)
        self.assertIn("Okay, added gochujang to the Costco list.", sentences)
        self.assertIn("Okay, added greek yogurt to the Fred Meyer list.", sentences)  # an event-only item is "busiest" here (top=40)

    def test_key_on_sends_the_key_on_every_call(self):
        with fake_kb(key="k") as kb:
            sentences, n, failed = self.run_kitchen(kb, "k")
            self.assertEqual(kb.keys_seen(), {"k"})
        self.assertEqual(failed, 0)

    def test_key_on_without_key_is_fatal_not_a_silent_skip(self):
        with fake_kb(key="k") as kb:
            with self.assertRaises(kbauth.KBAuthError):
                self.run_kitchen(kb, "")
            self.assertEqual(len(kb.hits), 1)  # stopped at the first refusal

    def test_key_revoked_midway_is_still_fatal(self):
        # auth failure on the per-item voice reads must not be counted as an ordinary failed read
        with fake_kb(key="k") as kb:
            real = kbauth.post_json
            def deny(url, body, key="", timeout=10):
                raise kbauth.KBAuthError("refused")
            with mock.patch.object(kbauth, "post_json", deny), self.assertRaises(kbauth.KBAuthError):
                self.run_kitchen(kb, "k")

    def test_failed_reads_are_counted_and_reported(self):
        with fake_kb(broken={"/api/v1/voice/running-low": (500, {"error": "x"})}) as kb:
            sentences, n, failed = self.run_kitchen(kb, "")
        self.assertEqual(failed, 1)


SH = shutil.which("sh")


@unittest.skipUnless(SH, "needs a POSIX sh")
class Shell(unittest.TestCase):
    """kb-key.sh and the wrappers, with a stub `docker` that records what it was fed on stdin."""

    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.home = os.path.join(self.tmp, "home")
        os.makedirs(os.path.join(self.home, ".config", "ha-ops"))
        os.makedirs(os.path.join(self.home, "kitchen", "kitchen-brain"))
        os.makedirs(os.path.join(self.home, "parakeet-fix", "data"))
        self.bin = os.path.join(self.tmp, "bin")
        os.makedirs(self.bin)

    def write(self, rel, text):
        p = os.path.join(self.home, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w", newline="\n") as f:
            f.write(text)
        return p

    def env(self, **extra):
        e = {k: v for k, v in os.environ.items() if k not in ("KITCHEN_API_KEY", "BRAIN_API_KEY", "KB_API_KEY_FILE", "KB_ENV_FILE", "HA_TOKEN_FILE")}
        e.update(HOME=self.home, PATH=self.bin + os.pathsep + e["PATH"])
        e.update(extra)
        return e

    def sh(self, script, **extra):
        return subprocess.run([SH, "-c", script], capture_output=True, text=True, env=self.env(**extra), cwd=HERE)

    def stub(self, name, body):
        p = os.path.join(self.bin, name)
        with open(p, "w", newline="\n") as f:
            f.write("#!/bin/sh\n" + body)
        os.chmod(p, 0o755)

    def test_kb_key_sources_and_precedence(self):
        run = lambda **kw: self.sh('. ./kb-key.sh; kb_key', **kw).stdout.strip()
        self.assertEqual(run(), "")  # no key anywhere = key OFF
        self.write("kitchen/kitchen-brain/.env", "FOO=1\nBRAIN_API_KEY=fromenvfile\n")
        self.assertEqual(run(), "fromenvfile")
        self.write("kitchen/kitchen-brain/.env", 'BRAIN_API_KEY="quoted"\r\n')
        self.assertEqual(run(), "quoted")
        self.write("kitchen/kitchen-brain/.env", "BRAIN_API_KEY=\n")
        self.assertEqual(run(), "")  # present but empty = OFF, like the server
        keyfile = self.write("k.txt", "fromkeyfile\nsecond line\n")
        self.assertEqual(run(KB_API_KEY_FILE=keyfile), "fromkeyfile")
        self.assertEqual(run(KB_API_KEY_FILE=keyfile, BRAIN_API_KEY="fromenv"), "fromenv")
        self.assertEqual(run(KB_API_KEY_FILE=keyfile, BRAIN_API_KEY="fromenv", KITCHEN_API_KEY="fromkitchen"), "fromkitchen")

    def test_kb_key_from_ha_secrets(self):
        sec = self.write("secrets.yaml", "other: 1\nkitchen_brain_api_key: 'from-secrets'\n")
        self.assertEqual(self.sh('. ./kb-key.sh; kb_key', HA_SECRETS_FILE=sec).stdout.strip(), "from-secrets")
        self.write("kitchen/kitchen-brain/.env", "BRAIN_API_KEY=fromenvfile\n")
        self.assertEqual(self.sh('. ./kb-key.sh; kb_key', HA_SECRETS_FILE=sec).stdout.strip(), "from-secrets")  # HA's value wins over .env
        empty = self.write("secrets2.yaml", "kitchen_brain_api_key: \n")
        self.assertEqual(self.sh('. ./kb-key.sh; kb_key', HA_SECRETS_FILE=empty).stdout.strip(), "fromenvfile")

    def test_kb_key_unreadable_key_file_is_an_error(self):
        r = self.sh('. ./kb-key.sh; kb_key', KB_API_KEY_FILE=os.path.join(self.tmp, "nope"))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("ERROR", r.stderr)

    def test_kb_key_line(self):
        self.assertEqual(self.sh('. ./kb-key.sh; kb_key_line', BRAIN_API_KEY="abc").stdout, "KBKEY=abc\n")
        self.assertEqual(self.sh('. ./kb-key.sh; kb_key_line').stdout, "")

    def test_ha_token_missing_or_empty_exits_4(self):
        r = self.sh('. ./kb-key.sh; ha_token; echo not-reached')
        self.assertEqual(r.returncode, 4)
        self.assertNotIn("not-reached", r.stdout)
        self.assertIn("ERROR", r.stderr)
        self.write(".config/ha-ops/token", "\n")
        self.assertEqual(self.sh('. ./kb-key.sh; ha_token').returncode, 4)
        self.write(".config/ha-ops/token", "tok-value\n")
        self.assertEqual(self.sh('. ./kb-key.sh; ha_token').stdout, "tok-value\n")

    def vocab_setup(self, docker_exit, docker_out):
        """Wrappers run under a stub docker: `docker exec -i` records stdin and prints/exits as told."""
        self.write(".config/ha-ops/token", "tok-value\n")
        self.fed = os.path.join(self.tmp, "fed.txt")
        self.stub("docker", f'if [ "$1" = exec ]; then cat > "{self.fed}"; printf %s \'{docker_out}\'; exit {docker_exit}; fi\nexit 0\n')
        self.stub("python3", 'exec python "$@"\n')
        self.vocab = self.write("parakeet-fix/data/vocab.json", '{"phrases": ["previous"]}')

    GOOD = json.dumps({"sources": {}, "phrases": [f"name {i}" for i in range(30)]})

    def test_vocab_refresh_feeds_token_and_key_on_stdin_only(self):
        self.vocab_setup(0, self.GOOD)
        r = subprocess.run([SH, os.path.join(HERE, "parakeet", "vocab-refresh.sh")], capture_output=True, text=True,
                           env=self.env(BRAIN_API_KEY="the-key"))
        self.assertEqual(r.returncode, 0, r.stderr)
        with open(self.fed) as f:
            self.assertEqual(f.read(), "tok-value\nKBKEY=the-key\n")
        self.assertNotIn("the-key", r.stdout + r.stderr)
        with open(self.vocab) as f:
            self.assertEqual(len(json.load(f)["phrases"]), 30)

    def test_vocab_refresh_key_off_sends_only_the_token(self):
        self.vocab_setup(0, self.GOOD)
        r = subprocess.run([SH, os.path.join(HERE, "parakeet", "vocab-refresh.sh")], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, 0, r.stderr)
        with open(self.fed) as f:
            self.assertEqual(f.read(), "tok-value\n")

    def test_vocab_refresh_failure_keeps_old_file_and_exits_loud(self):
        self.vocab_setup(2, "")
        r = subprocess.run([SH, os.path.join(HERE, "parakeet", "vocab-refresh.sh")], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, 2)
        self.assertIn("ERROR", r.stderr)
        self.assertIn("keeping the previous vocab.json", r.stderr)
        with open(self.vocab) as f:
            self.assertEqual(json.load(f), {"phrases": ["previous"]})
        self.assertFalse(os.path.exists(self.vocab + ".part"))

    def test_vocab_refresh_too_few_names_keeps_old_file(self):
        self.vocab_setup(0, json.dumps({"phrases": ["a", "b"]}))
        r = subprocess.run([SH, os.path.join(HERE, "parakeet", "vocab-refresh.sh")], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, 3)
        with open(self.vocab) as f:
            self.assertEqual(json.load(f), {"phrases": ["previous"]})

    def test_vocab_refresh_without_ha_token_stops_before_touching_anything(self):
        self.vocab_setup(0, self.GOOD)
        os.remove(os.path.join(self.home, ".config", "ha-ops", "token"))
        r = subprocess.run([SH, os.path.join(HERE, "parakeet", "vocab-refresh.sh")], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, 4)
        self.assertFalse(os.path.exists(self.fed))

    def test_phrase_report_wrapper_failure_writes_no_report(self):
        self.write(".config/ha-ops/token", "tok-value\n")
        self.stub("docker", 'if [ "$1" = exec ] && [ "$2" = -i ]; then cat >/dev/null; echo partial; exit 2; fi\nexit 0\n')
        r = subprocess.run([SH, os.path.join(HERE, "phrase-report.sh")], capture_output=True, text=True, env=self.env(BRAIN_API_KEY="k"))
        self.assertEqual(r.returncode, 2)
        self.assertIn("ERROR", r.stderr)
        reports = os.path.join(self.home, "kitchen", "voice-reports")
        self.assertEqual([f for f in os.listdir(reports) if f.startswith("voice-")], [])

    def test_tts_warm_wrapper_failure_leaves_state_alone(self):
        self.write(".config/ha-ops/token", "tok-value\n")
        state = self.write("kitchen/voice-reports/tts-warm-state.json", '{"warm_end": 1}')
        self.stub("docker", 'if [ "$1" = exec ]; then cat >/dev/null; exit 2; fi\nexit 0\n')
        r = subprocess.run([SH, os.path.join(HERE, "tts-warm.sh")], capture_output=True, text=True, env=self.env(BRAIN_API_KEY="k"))
        self.assertEqual(r.returncode, 2)
        self.assertIn("ERROR", r.stderr)
        with open(state) as f:
            self.assertEqual(f.read(), '{"warm_end": 1}')


if __name__ == "__main__":
    unittest.main()
