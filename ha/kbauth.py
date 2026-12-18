"""Kitchen Brain access for the G9's voice jobs (vocab_build, phrase-report, tts-warm).

Standard library only, so the jobs and their tests need nothing installed. Copied next to
each job into the home-assistant container (the shell wrappers `docker cp` it).

The API key (BRAIN_API_KEY on the server) is optional: with no key set on the server
nothing is sent and nothing changes. With a key set, a job that has no key or the wrong one
must stop with a clear message and a non-zero exit, never carry on with an empty answer
(an empty vocabulary or an empty phrase list looks like success and quietly makes the
puck worse).

Key delivery: the shell wrappers resolve the key (ha/kb-key.sh) and send it on stdin as a
`KBKEY=<key>` line, never as an argument or environment variable (those show up in `ps`).
"""
import json
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

EXIT_AUTH = 2        # Kitchen Brain refused (or wanted) the API key
EXIT_KB = 3          # Kitchen Brain unreachable or answered with something unusable
EXIT_HA = 4          # Home Assistant refused the token
KEY_PREFIX = "KBKEY="


class KBError(Exception):
    """Kitchen Brain is unreachable or answered with something we can't use."""


class KBAuthError(KBError):
    """HTTP 401/403: the key is missing or wrong."""


def log(msg):
    """One clear line on stderr (cron mails it / the wrapper logs it)."""
    print(f"{time.strftime('%Y-%m-%dT%H:%M:%S%z')} ERROR {msg}", file=sys.stderr, flush=True)


def die(err):
    """Report a KBError loudly and exit non-zero (2 for auth, 3 otherwise)."""
    log(str(err))
    sys.exit(EXIT_AUTH if isinstance(err, KBAuthError) else EXIT_KB)


def split_key_line(line):
    """'KBKEY=abc' -> 'abc'; anything else -> None (the line belongs to the caller)."""
    if line.startswith(KEY_PREFIX):
        return line[len(KEY_PREFIX):].strip()
    return None


def read_token_and_key(stream):
    """stdin: line 1 = HA token, optional line 2 = `KBKEY=<key>`. Returns (token, key, rest).

    `rest` is whatever follows (phrase-report's heard.jsonl lines)."""
    tok = stream.readline().strip()
    if not tok:
        log("no Home Assistant token on stdin (is ~/.config/ha-ops/token empty?)")
        sys.exit(EXIT_HA)
    first = stream.readline()
    key = split_key_line(first)
    rest = stream.read()
    if key is None:
        rest = first + rest
        key = ""
    return tok, key, rest


def headers(key):
    return {"X-API-Key": key} if key else {}


def _request(method, url, key, body, timeout):
    data = None
    h = {"Accept": "application/json", **headers(key)}
    if body is not None:
        data = json.dumps(body).encode()
        h["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=h, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            raw = r.read()
    except urllib.error.HTTPError as e:
        if e.code in (401, 403):
            if key:
                raise KBAuthError(f"Kitchen Brain refused the API key (HTTP {e.code}) at {_where(url)}: "
                                  "the key sent does not match the server's BRAIN_API_KEY") from None
            raise KBAuthError(f"Kitchen Brain wants an API key (HTTP {e.code}) at {_where(url)} and none was sent: "
                              "set BRAIN_API_KEY in ~/kitchen/kitchen-brain/.env or KITCHEN_API_KEY for the job") from None
        raise KBError(f"Kitchen Brain answered HTTP {e.code} at {_where(url)}") from None
    except (urllib.error.URLError, OSError, TimeoutError) as e:
        raise KBError(f"Kitchen Brain unreachable at {_where(url)}: {getattr(e, 'reason', e)}") from None
    try:
        return json.loads(raw)
    except ValueError:
        raise KBError(f"Kitchen Brain sent something that is not JSON at {_where(url)}") from None


def _where(url):
    p = urllib.parse.urlsplit(url)
    return f"{p.scheme}://{p.netloc}{p.path}"  # never the query string


def get_json(url, key="", timeout=10, params=None):
    if params:
        url += ("&" if "?" in url else "?") + urllib.parse.urlencode(params)
    return _request("GET", url, key, None, timeout)


def post_json(url, body, key="", timeout=10):
    return _request("POST", url, key, body, timeout)


def expect_list(value, what, of=None):
    """A reply of the wrong shape (an error object where a list belongs) is an error, not an empty list."""
    if not isinstance(value, list) or (of is not None and not all(isinstance(x, of) for x in value)):
        raise KBError(f"Kitchen Brain's {what} reply is not the expected list")
    return value
