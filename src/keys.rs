//! Scoped service and person keys (WS1, task 4). Optional: with none configured the
//! API behaves exactly as before (one household key `BRAIN_API_KEY`, or open).
//!
//! Spec (env `BRAIN_SCOPED_KEYS`, or a file named by `BRAIN_SCOPED_KEYS_FILE`; entries
//! separated by `;` or newlines): `name=scope=key`
//!   * `read`   only the allow-listed GETs (lists, items, stock, recipes, events without who; see `is_read_request` and
//!     docs/read-keys.md) and the read-only voice questions (list, check, running-low);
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

/// What a `read` key is for: looking at the household's lists, stock and recipes. Two consumers use it today: Kern's
/// read calls (`services/kern-core/src/kitchen.rs`: GET /inventory, /stock, /lists/{id}, /recipes/makeable) and the
/// Home Assistant jobs under `ha/` (vocab build, phrase report, TTS warm-up: GET /items, /lists, /stock, /events,
/// /voice/sentences.yaml), plus the three read-only voice questions. Everything else is denied to a read key: the
/// export, receipts and photo scans (store, prices, OCR line text), price history, product facts, the Kroger account,
/// the household diet and who is shopping. The table is in `docs/read-keys.md`; a test per denied path is in
/// `tests/keys.rs`. It is an allow-list: a new GET route is closed to read keys until it is added here.
const READ_KEY_GET: &[&str] = &[
    "/api/v1/lists",
    "/api/v1/items",
    "/api/v1/stock",
    "/api/v1/inventory",
    "/api/v1/recipes",
    "/api/v1/recipes/makeable",
    "/api/v1/events",
    "/api/v1/aisles",
    "/api/v1/categories",
    "/api/v1/stats",
    "/api/v1/rhythm",
    "/api/v1/sets",
    "/api/v1/tonight",
    "/api/v1/replenish",
    "/api/v1/kern",
    "/api/v1/voice/sentences.yaml",
];

/// GET routes with one id after the prefix (`/api/v1/lists/{id}`, `/api/v1/recipes/{id}`).
const READ_KEY_GET_ONE: &[&str] = &["/api/v1/lists/", "/api/v1/recipes/"];

/// May a `read` key make this request? An allow-listed GET/HEAD, plus the voice questions that are POSTs only
/// because they carry a body.
pub fn is_read_request(method: &Method, path: &str) -> bool {
    match *method {
        Method::GET | Method::HEAD => {
            READ_KEY_GET.contains(&path) || READ_KEY_GET_ONE.iter().any(|p| path.strip_prefix(p).is_some_and(|rest| !rest.is_empty() && !rest.contains('/')))
        }
        Method::POST => matches!(path, "/api/v1/voice/list" | "/api/v1/voice/check" | "/api/v1/voice/running-low"),
        _ => false,
    }
}

/// Set on a request made with a `read` key: responses that name who did what (events, a list's added-by / checked-by)
/// leave the names out.
#[derive(Clone, Copy, Debug)]
pub struct HideWho;
