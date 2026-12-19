//! KB's kern-jobs client against kern-jobs' own canonical job view and error contract
//! (tests/contract/kern-jobs/job_view.json, vendored; SOURCE.md names the commit). No database, no network.
//!
//! What it pins:
//!  * the vendored file is the one that was reviewed (tripwire hash, like the Kern <-> KB contract);
//!  * every key KB reads from a job still exists in the canonical view with a type KB can use;
//!  * EVERY state, wait reason and error code the contract lists has an explicit, bounded meaning for KB: finished
//!    with an answer, still pending (counted against our own wait), or stop now. Nothing falls through to "wait for
//!    ever", and only `done` with a result object is ever a success;
//!  * the POST body is exactly the four keys KB may send (no owner, no priority).

#[path = "common/contract.rs"]
mod contract;

use contract::hash_of;
use kitchen_brain::jobs::{classify, request_body, JobError, Step};
use serde_json::{json, Value};
use std::time::Duration;
use uuid::Uuid;

const FIXTURE: &str = include_str!("contract/kern-jobs/job_view.json");
/// FNV tripwire of the vendored file (see SOURCE.md for the commit and the SHA-256). Change both with the file.
const FIXTURE_HASH: &str = "aa6843a4b24e8d74";

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the vendored job view is JSON")
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().expect("an array").iter().map(|x| x.as_str().expect("a string").to_string()).collect()
}

#[test]
fn the_vendored_job_view_is_the_reviewed_copy() {
    assert_eq!(hash_of(FIXTURE), FIXTURE_HASH, "tests/contract/kern-jobs/job_view.json changed: re-read SOURCE.md and update the pin on purpose");
}

#[test]
fn every_key_kb_reads_exists_in_the_canonical_view_with_a_usable_type() {
    let f = fixture();
    let types = &f["types"];
    // The keys src/jobs.rs reads from GET /v1/jobs/{id}, and the types it can accept.
    for (key, allowed) in [("state", "string"), ("result", "object|null"), ("error", "string|null"), ("errorCode", "string|null"), ("waiting", "string|null")] {
        assert_eq!(types[key], allowed, "kern-jobs changed the type of `{key}`: the KB client must be re-read");
    }
    // The example is a real view: it has every declared key and nothing else.
    let ex = f["example"].as_object().expect("example object");
    let mut declared: Vec<&String> = types.as_object().unwrap().keys().collect();
    let mut shown: Vec<&String> = ex.keys().collect();
    declared.sort();
    shown.sort();
    assert_eq!(declared, shown, "the example and the declared types disagree");
}

/// A view of a job in `state`, built the way kern-jobs serializes it (every key present), from the canonical example.
fn view(state: &str, waiting: Option<&str>, error_code: Option<&str>, result: Option<Value>) -> Value {
    let mut v = fixture()["example"].clone();
    v["state"] = json!(state);
    v["waiting"] = waiting.map_or(Value::Null, |w| json!(w));
    v["errorCode"] = error_code.map_or(Value::Null, |c| json!(c));
    v["error"] = if error_code.is_some() { json!("it went wrong") } else { Value::Null };
    v["result"] = result.unwrap_or(Value::Null);
    v
}

#[test]
fn every_state_the_contract_lists_has_a_meaning_and_only_done_with_a_result_succeeds() {
    let f = fixture();
    let answer = json!({ "merchant": "Fred Meyer", "lines": [] });
    for state in strings(&f["values"]["state"]) {
        let step = classify(&view(&state, None, None, Some(answer.clone())));
        match state.as_str() {
            "done" => assert_eq!(step, Step::Done(answer.clone())),
            "queued" | "running" => assert_eq!(step, Step::Pending(None), "{state}"),
            // A job frozen for a voice turn is pending, and says why.
            "suspended" => assert_eq!(step, Step::Pending(Some("voice".into()))),
            "failed" | "cancelled" => assert!(matches!(step, Step::Stop(_)), "{state}: {step:?}"),
            other => panic!("kern-jobs added the state {other:?}: decide what KB does with it, then list it here"),
        }
    }
    // `done` without a result object is not an answer.
    for bad in [Value::Null, json!("text"), json!([1])] {
        assert!(matches!(classify(&view("done", None, None, Some(bad))), Step::Stop(JobError::Failed(_))));
    }
    // Anything outside the contract stops the wait instead of being waited on.
    assert!(matches!(classify(&json!({ "state": "mystery" })), Step::Stop(JobError::Failed(_))));
    assert!(matches!(classify(&json!({})), Step::Stop(JobError::Failed(_))));
}

#[test]
fn every_wait_reason_the_contract_lists_is_pending_or_a_clear_stop() {
    let f = fixture();
    for why in strings(&f["values"]["waiting"]) {
        let step = classify(&view("queued", Some(why.as_str()), None, None));
        match why.as_str() {
            // The registry no longer approves a model for receipts (or its file failed verification): this job will
            // never run, so we stop now instead of waiting out the clock.
            "no_approved_model" => assert_eq!(step, Step::Stop(JobError::NoApprovedModel)),
            "model_unhealthy" => assert!(matches!(step, Step::Stop(JobError::Failed(_))), "{step:?}"),
            // Behind other work: not a hold.
            "queue" => assert_eq!(step, Step::Pending(None)),
            // Voice / quiet period, window, backoff, memory, model verifying, draining: kern-jobs holds it on purpose,
            // it counts against our own wait and is reported as a hold, never as success.
            "voice" | "window" | "backoff" | "memory" | "model_verifying" | "draining" => assert_eq!(step, Step::Pending(Some(why.clone()))),
            other => panic!("kern-jobs added the wait reason {other:?}: decide what KB does with it, then list it here"),
        }
    }
}

#[test]
fn every_error_code_the_contract_lists_ends_the_wait_without_a_result() {
    let f = fixture();
    for code in strings(&f["values"]["errorCode"]) {
        for state in ["failed", "cancelled"] {
            let step = classify(&view(state, None, Some(code.as_str()), None));
            if code == "no_approved_model" {
                assert_eq!(step, Step::Stop(JobError::NoApprovedModel));
            } else {
                match step {
                    Step::Stop(JobError::Failed(why)) => assert!(why.starts_with(&code), "the log keeps kern-jobs' code: {why}"),
                    other => panic!("{state}/{code}: {other:?}"),
                }
            }
        }
    }
    // A failed job from a runner that predates error codes still stops.
    let old = json!({ "state": "failed", "result": null, "error": "model crashed" });
    assert_eq!(classify(&old), Step::Stop(JobError::Failed("model crashed".into())));
}

#[test]
fn the_canonical_example_itself_is_understood() {
    // The fixture's own example is a failed sim_task job: it must classify as a stop carrying its code.
    let ex = fixture()["example"].clone();
    assert_eq!(classify(&ex), Step::Stop(JobError::Failed("sim_failure: sim_task failed at step 2 (failAtStep)".into())));
}

#[test]
fn the_post_body_is_exactly_what_kb_may_send() {
    let id = Uuid::new_v4();
    let b = request_body("FRED MEYER\nTOTAL 4.25\n", id, Duration::from_secs(90));
    let mut keys: Vec<&str> = b.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["deadlineSecs", "input", "kind", "requestId"], "KB never sets owner, priority or limits: only Kern core sets an owner");
    assert_eq!(b["kind"], "receipt_extract");
    assert_eq!(b["requestId"], json!(id));
    assert_eq!(b["deadlineSecs"], 90);
    assert_eq!(request_body("x", id, Duration::from_secs(5))["deadlineSecs"], 60, "kern-jobs refuses deadlines under a minute");
}
