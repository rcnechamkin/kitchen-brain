# Vendored from Kern (kern-jobs)

`job_view.json` is a byte-for-byte copy of the canonical kern-jobs job view.

| | |
|---|---|
| Repo | github.com/rcnechamkin/Kern-Ecosystem |
| Branch | `sprint/s3b-jobs` (head `1b5c282099de6e26b93cef286f08974e5e31433a` when copied, 2026-12-19) |
| Path | `services/kern-jobs/tests/contract/job_view.json` |
| Last commit touching the file | `403e402498053dc2eeb939cb0d9553dcd08aee61` ("kern-jobs review fixes (WIP) ... contract") |
| Git blob | `6937ee6775bc6f1f1b9cdbcfaed4ccffcbe81f89` |
| SHA-256 | `b766c50bb9417fa6041976f1b3a0eb62902170761ecca105b76c88dedb3176bc` |

`tests/jobs_contract.rs` pins the file with a tripwire hash. To update: copy the file from the new kern-jobs commit, update
this table and the hash in the test, and read the diff of `services/kern-jobs/src/api.rs` (`view`, `create`) for
anything KB's client (`src/jobs.rs`) must handle.

## Not in the fixture: the error contract (read from `services/kern-jobs/src/api.rs` and `tests/s3b.rs` at the same head)

* `POST /v1/jobs` with a kind whose assigned model is not approved: **422** `{"error": "...", "code": "no_approved_model", "kind": "<kind>"}`
  (`tests/s3b.rs` lines 70 and 74 assert status and `code`). KB asks once and keeps its deterministic reading.
* `POST /v1/jobs` with a full queue: **503** `{"error": "queue is full"}`. 400 bad body / kind / owner / priority / deadline, 409 requestId reuse.
* 401 wrong or missing bearer token (everything except `/v1/health`).
* `GET /v1/jobs/{id}`: `state` is one of `queued running suspended done failed cancelled`; `suspended` is a running job frozen for
  household activity; a `queued` job carries `waiting` (reason) and `waitingDetail`; a `failed` job carries `errorCode`.
