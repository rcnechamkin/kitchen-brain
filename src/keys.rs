//! Scoped service and person keys (WS1, task 4). Optional: with none configured the
//! API behaves exactly as before (one household key `BRAIN_API_KEY`, or open).
//!
//! Spec (env `BRAIN_SCOPED_KEYS`, or a file named by `BRAIN_SCOPED_KEYS_FILE`; entries
//! separated by `;` or newlines): `name=scope=key`
//!   * `read`   only GET/HEAD and the read-only voice questions (list, check, running-low);
//!   * `write`  everything the household key can do (a service such as Kern or Home
//!     Assistant; the X-Who it sends is believed, Kern names the person);
//!   * `person` like `write`, but X-Who is forced to the key's name, so a phone cannot
//!     claim to be someone else.
//!
//! The household key (`BRAIN_API_KEY`) stays the master key and is still what the Kroger
//! connect form asks for, so scoped keys need it set.

use axum::http::Method;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Read,
    Write,
    Person,
}

#[derive(Clone)]
pub struct KeyEntry {
    pub name: String,
    pub scope: Scope,
    key: String,
}

impl std::fmt::Debug for KeyEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "KeyEntry({} {:?} [redacted])", self.name, self.scope)
    }
}

#[derive(Clone, Debug, Default)]
pub struct KeyRing {
    entries: Vec<KeyEntry>,
}

pub const MIN_KEY_LEN: usize = 16;

impl KeyRing {
    pub fn parse(spec: &str) -> Result<Self, String> {
        let mut entries: Vec<KeyEntry> = vec![];
        for raw in spec.split([';', '\n']).map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let mut p = raw.splitn(3, '=');
            let (Some(name), Some(scope), Some(key)) = (p.next(), p.next(), p.next()) else {
                return Err("scoped key entries look like name=scope=key".into());
            };
            let name = name.trim();
            if name.is_empty() || name.len() > 30 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                return Err(format!("scoped key name {name:?} must be 1-30 letters, digits, - or _"));
            }
            let scope = match scope.trim() {
                "read" => Scope::Read,
                "write" => Scope::Write,
                "person" => Scope::Person,
                other => return Err(format!("scoped key {name}: scope {other:?} must be read, write or person")),
            };
            let key = key.trim().to_string();
            if key.len() < MIN_KEY_LEN {
                return Err(format!("scoped key {name} is shorter than {MIN_KEY_LEN} characters"));
            }
            if entries.iter().any(|e| e.name == name) {
                return Err(format!("scoped key name {name} used twice"));
            }
            if entries.iter().any(|e| e.key == key) {
                return Err(format!("scoped key {name} repeats another key"));
            }
            entries.push(KeyEntry { name: name.into(), scope, key });
        }
        Ok(KeyRing { entries })
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn names(&self) -> Vec<(&str, Scope)> {
        self.entries.iter().map(|e| (e.name.as_str(), e.scope)).collect()
    }

    /// The entry holding exactly `given`; every entry is compared, in time that
    /// doesn't depend on where the bytes differ.
    pub fn find(&self, given: &[u8]) -> Option<&KeyEntry> {
        let mut found = None;
        for e in &self.entries {
            if crate::same_key(given, e.key.as_bytes()) {
                found = Some(e);
            }
        }
        found
    }
}

/// GETs a `read` key may NOT make: the export is the whole database (every list, item and the full event history,
/// with who did what), far more than "look at the lists". It needs a household, `write` or `person` key.
const READ_KEY_NEVER: &[&str] = &["/api/v1/export"];

/// May a `read` key make this request? GET/HEAD (except the export), plus the voice questions that
/// are POSTs only because they carry a body.
pub fn is_read_request(method: &Method, path: &str) -> bool {
    if READ_KEY_NEVER.contains(&path) {
        return false;
    }
    matches!(*method, Method::GET | Method::HEAD)
        || (*method == Method::POST && matches!(path, "/api/v1/voice/list" | "/api/v1/voice/check" | "/api/v1/voice/running-low"))
}
