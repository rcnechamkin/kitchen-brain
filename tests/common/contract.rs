//! The Kern <-> Kitchen Brain contract: loading `kern-kb.v1.json` and checking JSON against its shapes.
//! This file is identical in both repos (kitchen-brain tests/common/contract.rs and
//! Kern services/kern-core/tests/common/contract.rs); change both together.
//!
//! Shape language: a string, array or object.
//!   strings: string int bool uuid datetime requestid any null  const:X  enum:a|b|c  ?T (T or null)  $Name
//!   array [S]: every element matches S; [] means empty only
//!   object: every key must be present (`key?` = optional) and no other keys are allowed.
#![allow(dead_code)]

use serde_json::Value;

pub struct Contract {
    pub doc: Value,
}

/// FNV-1a 64 over the file with CR removed: a tripwire for "the two copies drifted", not security.
pub fn hash_of(text: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.bytes().filter(|b| *b != b'\r') {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

impl Contract {
    pub fn load(text: &str) -> Contract {
        let doc: Value = serde_json::from_str(text).expect("contract is JSON");
        assert_eq!(doc["contract"], "kern-kb");
        Contract { doc }
    }

    pub fn cases(&self) -> &Vec<Value> {
        self.doc["cases"].as_array().unwrap()
    }

    pub fn case(&self, id: &str) -> &Value {
        self.cases().iter().find(|c| c["id"] == id).unwrap_or_else(|| panic!("no contract case {id}"))
    }

    /// Violations of `shape` (a shape value or a `$Name`) by `actual`; empty = matches.
    pub fn check(&self, shape: &Value, actual: &Value) -> Vec<String> {
        let mut errs = vec![];
        self.walk(shape, actual, "", &mut errs);
        errs
    }

    pub fn check_named(&self, name: &str, actual: &Value) -> Vec<String> {
        self.check(&Value::String(format!("${name}")), actual)
    }

    pub fn assert_named(&self, name: &str, actual: &Value) {
        let errs = self.check_named(name, actual);
        assert!(errs.is_empty(), "does not match contract shape {name}: {errs:?}\n{actual}");
    }

    fn walk(&self, shape: &Value, actual: &Value, at: &str, errs: &mut Vec<String>) {
        match shape {
            Value::String(s) => self.atom(s, actual, at, errs),
            Value::Array(a) => match actual.as_array() {
                None => errs.push(format!("{at}: expected an array")),
                Some(items) => match a.first() {
                    None if !items.is_empty() => errs.push(format!("{at}: expected an empty array")),
                    None => {}
                    Some(each) => items.iter().enumerate().for_each(|(i, x)| self.walk(each, x, &format!("{at}[{i}]"), errs)),
                },
            },
            Value::Object(want) => match actual.as_object() {
                None => errs.push(format!("{at}: expected an object")),
                Some(have) => {
                    for (k, s) in want {
                        let (key, optional) = k.strip_suffix('?').map(|k| (k, true)).unwrap_or((k.as_str(), false));
                        match have.get(key) {
                            Some(v) => self.walk(s, v, &format!("{at}/{key}"), errs),
                            None if optional => {}
                            None => errs.push(format!("{at}/{key}: missing")),
                        }
                    }
                    for k in have.keys() {
                        if !want.contains_key(k) && !want.contains_key(&format!("{k}?")) {
                            errs.push(format!("{at}/{k}: not in the contract"));
                        }
                    }
                }
            },
            other => errs.push(format!("{at}: bad shape {other}")),
        }
    }

    fn atom(&self, s: &str, actual: &Value, at: &str, errs: &mut Vec<String>) {
        if let Some(inner) = s.strip_prefix('?') {
            if !actual.is_null() {
                self.atom(inner, actual, at, errs);
            }
            return;
        }
        if let Some(name) = s.strip_prefix('$') {
            let shape = self.doc["shapes"].get(name).unwrap_or_else(|| panic!("contract has no shape {name}"));
            return self.walk(shape, actual, at, errs);
        }
        let ok = if let Some(c) = s.strip_prefix("const:") {
            actual.as_str() == Some(c)
        } else if let Some(options) = s.strip_prefix("enum:") {
            actual.as_str().is_some_and(|v| options.split('|').any(|o| o == v))
        } else {
            match s {
                "any" => true,
                "null" => actual.is_null(),
                "string" => actual.is_string(),
                "int" => actual.is_i64() || actual.is_u64(),
                "bool" => actual.is_boolean(),
                "uuid" => actual.as_str().is_some_and(|v| v.len() == 36 && v.chars().all(|c| c == '-' || c.is_ascii_hexdigit())),
                "datetime" => actual.as_str().is_some_and(|v| v.len() >= 20 && v.contains('T')),
                "requestid" => {
                    actual.as_str().is_some_and(|v| (8..=100).contains(&v.len()) && v.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c)))
                }
                other => panic!("contract: unknown shape word {other}"),
            }
        };
        if !ok {
            errs.push(format!("{at}: expected {s}, got {actual}"));
        }
    }

    /// `expect` entries: JSON pointer -> exact value.
    pub fn check_expect(&self, case: &Value, actual: &Value) -> Vec<String> {
        let mut errs = vec![];
        if let Some(map) = case["expect"].as_object() {
            for (ptr, want) in map {
                let got = actual.pointer(ptr).unwrap_or(&Value::Null);
                if got != want {
                    errs.push(format!("{ptr}: expected {want}, got {got}"));
                }
            }
        }
        errs
    }
}
