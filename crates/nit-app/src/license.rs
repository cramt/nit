//! Community or Pro. Community is everything but AI; Pro adds the AI features, unlocked by a
//! licence key from Dodo Payments. [`License::edition`] is the one decision; the AI jobs layer
//! asks it (through [`License::use_ai`]) and nothing else does.
//!
//! - **Trial:** Dodo's, not nit's. The subscription has a free trial; checkout issues the key at
//!   once, so to nit a trial is a key like any other. nit keeps no trial of its own.
//! - **Key:** activated, validated and deactivated with Dodo's three public licence calls (no
//!   secret key in nit). The key and its activation id live in the keychain. Validation runs at
//!   most once a day. Offline is not invalid: Pro keeps working for 14 days after the last good
//!   answer. An explicit `valid: false` makes nit Community at once, with one exception:
//! - **Kept versions:** a key that was valid on this device for a year or more keeps Pro in
//!   every version released before Dodo last said yes ([`ProReason::Kept`]). A version released
//!   after that is Community until the subscription is back. The year is measured from this
//!   device's activation, so a purchase refunded inside its first year keeps nothing, and a
//!   device activated late has its own year to run.
//! - **Clock:** the time of a yes from Dodo, and of an activation, is Dodo's own (its answer's
//!   `Date`): the year and the releases a key keeps are counted on its clock, so a clock set
//!   forward here adds nothing. This machine's clock only counts the time since Dodo's answer:
//!   the time now is Dodo's time then plus what this clock has moved since. Both readings are
//!   kept in the signed record of Dodo's last answer, so neither can be dropped or put back
//!   alone. A clock that is off by the same amount all along (a wrong time zone, a bad battery)
//!   counts the 14 days as well as a right one; one that went back more than a day since is not
//!   believed, and nit is Community until Dodo answers, so setting the clock back doesn't
//!   stretch the 14 days. A check dated after now is asked again.
//! - **Signed records:** the key's record in the keychain and the records in nit's store carry
//!   an HMAC-SHA256 made with a key compiled into nit, over the record's name and value, so one
//!   record's MAC can't be moved onto another. A record that doesn't verify counts as tampered:
//!   the key's last check counts as never made, so nit is Community until Dodo answers again.
//!   This stops editing the records by hand, not patching the binary.
//! - **Privacy:** these calls send the key, the activation id and a generic device label, nothing
//!   about the machine, the user or the repository. They are the only calls nit makes unasked.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::keychain;
use crate::store::Store;
use crate::types::now_ms;

const DAY: i64 = 24 * 60 * 60 * 1000;
const MINUTE: i64 = 60 * 1000;
/// How long Pro keeps working without a good answer from Dodo.
pub const GRACE_DAYS: i64 = 14;
/// How long a key must have been valid on this device before a subscription that ends leaves
/// the versions released until then unlocked.
pub const KEEP_AFTER_DAYS: i64 = 365;

/// Where Dodo's licence calls go and which products' keys unlock Pro, fixed when nit is built
/// and compiled in: nothing at run time changes them.
///
/// - `NIT_DODO_MODE=live` builds against Dodo's live mode; anything else, test mode.
///   `NIT_DODO_URL` builds against another address instead (a stand-in server, for trying it).
/// - `NIT_DODO_PRODUCT_YEAR` is the product id of the yearly subscription,
///   `NIT_DODO_PRODUCT_LIFETIME` (optional) that of the one bought once, whose key Dodo never
///   ends, and `NIT_DODO_PRODUCT_SHARED` (optional) that of a product whose one key many people
///   share (a company's, with no activation limit). A build with none of them takes a key for
///   any of the business's products.
/// - `NIT_RELEASED_AT` is when this version was released, in seconds since 1970 (the release
///   pipeline sets it to the tag's commit time). A build without it has no release date, and so
///   is never one a subscription that ended still unlocks.
const BASE: &str = match (option_env!("NIT_DODO_URL"), option_env!("NIT_DODO_MODE")) {
    // A stand-in server, for trying activation end to end with a build made for it.
    (Some(url), _) => url,
    (None, Some(mode)) if same(mode, "live") => "https://live.dodopayments.com",
    _ => "https://test.dodopayments.com",
};
/// Where Buy in Settings goes: set when nit is built (`NIT_BUY_URL`), else nit's page.
pub const BUY: &str = match option_env!("NIT_BUY_URL") {
    Some(url) => url,
    None => "https://nit.sidwebworks.com/",
};

/// `a == b`, where a constant needs it.
const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

const PRODUCT_YEAR: &str = match option_env!("NIT_DODO_PRODUCT_YEAR") {
    Some(id) => id,
    None => "",
};
const PRODUCT_LIFETIME: &str = match option_env!("NIT_DODO_PRODUCT_LIFETIME") {
    Some(id) => id,
    None => "",
};
const PRODUCT_SHARED: &str = match option_env!("NIT_DODO_PRODUCT_SHARED") {
    Some(id) => id,
    None => "",
};
const RELEASED_AT: Option<&str> = option_env!("NIT_RELEASED_AT");
/// A published release: only the release pipeline builds against Dodo's live mode.
const LIVE: bool = match option_env!("NIT_DODO_MODE") {
    Some(mode) => same(mode, "live"),
    None => false,
};
/// Built against a stand-in for Dodo, to try the licence end to end.
const STAND_IN: bool = option_env!("NIT_DODO_URL").is_some();
/// Built to ask for a key as a release does (`NIT_REQUIRE_KEY=1` when it was built): what
/// `mise install:local` installs unless it is given `--pro`.
const KEYED: bool = match option_env!("NIT_REQUIRE_KEY") {
    Some(v) => !same(v, "") && !same(v, "0"),
    None => false,
};

/// Dodo's address, the product id of the yearly subscription, and when this version was
/// released. A subscription's key is valid while the subscription is; Dodo says so on each check.
#[derive(Debug, Clone)]
pub struct Products {
    pub base: String,
    pub year: String,
    /// The product bought once, whose key never ends; empty when there is none.
    pub lifetime: String,
    /// The product whose key is shared by many people; empty when there is none.
    pub shared: String,
    /// When this version was released (ms), if the build says.
    pub released_at: Option<i64>,
    /// A build of your own, not a published release: its AI needs no key, for now. Build or run
    /// it with `NIT_REQUIRE_KEY=1` and it asks for one as a release does, to try the licence in it.
    pub local: bool,
}

impl Products {
    /// The ones this nit was built with.
    #[must_use]
    pub fn built() -> Self {
        Self {
            base: BASE.to_owned(),
            year: PRODUCT_YEAR.to_owned(),
            lifetime: PRODUCT_LIFETIME.to_owned(),
            shared: PRODUCT_SHARED.to_owned(),
            released_at: RELEASED_AT
                .and_then(|seconds| seconds.trim().parse::<i64>().ok())
                .map(|seconds| seconds * 1000),
            local: !LIVE
                && !STAND_IN
                && !KEYED
                && std::env::var_os("NIT_REQUIRE_KEY").is_none_or(|v| v.is_empty() || v == "0"),
        }
    }

    /// Which key a product id is: `year`, `lifetime`, `shared`, or `None` when it isn't nit
    /// Pro's. With no product id built in, every product counts (`unknown`).
    fn plan(&self, product_id: &str) -> Option<&'static str> {
        if self.year.is_empty() && self.lifetime.is_empty() && self.shared.is_empty() {
            return Some("unknown");
        }
        if product_id == self.year {
            Some("year")
        } else if !self.lifetime.is_empty() && product_id == self.lifetime {
            Some("lifetime")
        } else if !self.shared.is_empty() && product_id == self.shared {
            Some("shared")
        } else {
            None
        }
    }
}

/// Why nit is Pro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "kebab-case")]
pub enum ProReason {
    #[serde(rename_all = "camelCase")]
    Key {
        plan: String,
        product: String,
        /// When Dodo last said the key is valid; Pro lasts 14 days past it without another.
        checked_at: i64,
    },
    /// The subscription ended after a year or more: this version, released before it ended,
    /// stays unlocked. Later versions need the subscription again.
    #[serde(rename_all = "camelCase")]
    Kept {
        plan: String,
        product: String,
        /// When Dodo last said the key was valid: the versions released until then are kept.
        ended_at: i64,
    },
    /// A build of your own, not a published release: no key is asked for ([`Products::local`]).
    Local,
}

/// Why the AI features are locked: what the page and the command line say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "locked", rename_all = "kebab-case")]
pub enum Locked {
    /// No key on this device: a key, from the subscription or its free trial, turns AI on.
    NoKey,
    /// Dodo said the key isn't valid: expired, revoked or deactivated elsewhere.
    KeyInvalid,
    /// The subscription ended after a year or more, and this version came out after it did: the
    /// versions from before stay unlocked, this one needs the subscription again.
    #[serde(rename_all = "camelCase")]
    UpdatesEnded { ended_at: i64 },
    /// No good answer from Dodo for 14 days.
    #[serde(rename_all = "camelCase")]
    Offline { checked_at: i64 },
    /// The record of Dodo's last answer is missing or doesn't verify: nit asks Dodo again.
    Unchecked,
    /// This machine's clock is more than a day behind the latest time nit has seen: not believed
    /// until Dodo answers again.
    ClockBack,
}

impl std::fmt::Display for Locked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoKey => {
                "AI features are part of nit Pro. Start the free trial to get a licence key, then enter it in Settings."
            }
            Self::KeyInvalid => {
                "AI features are part of nit Pro, and your licence key is no longer valid (the subscription may have ended or be on hold). Renew it, or enter a valid key, to use them."
            }
            Self::UpdatesEnded { .. } => {
                "AI features are part of nit Pro, and your subscription ended before this version of nit came out. Renew it to use them here; the versions from before it ended keep them."
            }
            Self::Offline { .. } => {
                "nit couldn't check your licence key for 14 days. Connect to the internet and AI features come back."
            }
            Self::Unchecked => {
                "nit needs to check your licence key with Dodo Payments before AI features come back. It asks as soon as it can reach the internet."
            }
            Self::ClockBack => {
                "This computer's clock went back since nit last checked your key. Set the clock right, or check again online."
            }
        })
    }
}

/// Community or Pro, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "edition", rename_all = "lowercase")]
pub enum Edition {
    Pro(ProReason),
    Community(Locked),
}

/// A key activated on this device: what the keychain keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Activation {
    pub key: String,
    /// Dodo's id for this device's activation (`lki_…`).
    pub instance: String,
    pub product_id: String,
    pub product: String,
    pub plan: String,
    pub activated_at: i64,
}

/// A key's last four characters: all of it nit ever shows.
#[must_use]
pub fn last4(key: &str) -> String {
    let n = key.chars().count();
    key.chars().skip(n.saturating_sub(4)).collect()
}

/// What nit last heard from Dodo about the key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Checked {
    /// The last answer that said valid.
    good_at: i64,
    /// The last answer said not valid.
    invalid: bool,
    /// The last time nit asked and Dodo answered, on this machine's clock: one answer a day.
    asked_at: i64,
    /// The latest time nit has seen, on Dodo's clock: its last answer's, moved on by what this
    /// machine's clock counted since. A record without it doesn't read, so counts as never made.
    seen_at: i64,
    /// This machine's clock when it read `seen_at`.
    local_at: i64,
}

/// The decision itself, from what is known: a key that is valid (or was, within 14 days, or
/// for long enough to keep this version); otherwise Community and why. `now` is `None` when the
/// clock isn't believed.
#[must_use]
fn decide(
    now: Option<i64>,
    key: Option<&Activation>,
    checked: Option<Checked>,
    released_at: Option<i64>,
) -> Edition {
    let Some(key) = key else {
        return Edition::Community(Locked::NoKey);
    };
    // No (verifiable) word from Dodo about this key: Community until it answers.
    let Some(checked) = checked else {
        return Edition::Community(Locked::Unchecked);
    };
    if checked.invalid {
        // A key that was valid here for a year or more keeps what was released while it was:
        // measured from this device's activation to Dodo's last yes, so a purchase refunded or
        // cancelled inside its first year keeps nothing.
        let ended_at = checked.good_at;
        let kept = ended_at - key.activated_at >= KEEP_AFTER_DAYS * DAY;
        return match released_at {
            Some(released) if kept && released <= ended_at => Edition::Pro(ProReason::Kept {
                plan: key.plan.clone(),
                product: key.product.clone(),
                ended_at,
            }),
            _ if kept => Edition::Community(Locked::UpdatesEnded { ended_at }),
            _ => Edition::Community(Locked::KeyInvalid),
        };
    }
    match now {
        None => Edition::Community(Locked::ClockBack),
        Some(now) if now - checked.good_at <= GRACE_DAYS * DAY => Edition::Pro(ProReason::Key {
            plan: key.plan.clone(),
            product: key.product.clone(),
            checked_at: checked.good_at,
        }),
        Some(_) => Edition::Community(Locked::Offline {
            checked_at: checked.good_at,
        }),
    }
}

/// Where the key is kept outside nit's store: the system keychain, or a
/// stand-in in tests.
pub trait Secrets: Send + Sync {
    /// The secret, `None` when there is none.
    ///
    /// # Errors
    /// When it is there but can't be read (a prompt denied, the keychain locked).
    fn get(&self, name: &str) -> Result<Option<String>, String>;
    /// # Errors
    /// When the secret can't be saved or removed.
    fn set(&self, name: &str, value: Option<&str>) -> Result<(), String>;
    /// Another nit changed `name`: whatever was remembered of it is read again next time.
    fn forget(&self, _name: &str) {}
}

/// The system keychain.
pub struct Keychain;

impl Secrets for Keychain {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        keychain::read(name).map_err(|e| e.to_string())
    }
    fn set(&self, name: &str, value: Option<&str>) -> Result<(), String> {
        keychain::set(name, value).map_err(|e| e.to_string())
    }
    fn forget(&self, _name: &str) {
        keychain::forget();
    }
}

/// A folder standing in for the keychain, one file per record, for tests that look at the files.
/// (The keychain itself stands in a folder for tests and test daemons: `keychain::get`.)
#[cfg(test)]
struct Folder(std::path::PathBuf);

#[cfg(test)]
impl Secrets for Folder {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        match std::fs::read_to_string(self.0.join(name)) {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    fn set(&self, name: &str, value: Option<&str>) -> Result<(), String> {
        let file = self.0.join(name);
        match value {
            Some(v) => std::fs::create_dir_all(&self.0)
                .and_then(|()| std::fs::write(&file, v))
                .map_err(|e| e.to_string()),
            None => match std::fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            },
        }
    }
}

/// Another `Secrets`, read once per name and then from memory; writes go through. A keychain read
/// can block on a system prompt, so after the daemon's first look nothing waits on one again. A
/// read that failed is not remembered: the next look asks again.
struct Cached {
    inner: Box<dyn Secrets>,
    seen: Mutex<std::collections::HashMap<String, Option<String>>>,
}

impl Secrets for Cached {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        if let Some(v) = crate::sync::lock(&self.seen).get(name) {
            return Ok(v.clone());
        }
        let v = self.inner.get(name)?;
        crate::sync::lock(&self.seen).insert(name.to_owned(), v.clone());
        Ok(v)
    }
    fn set(&self, name: &str, value: Option<&str>) -> Result<(), String> {
        self.inner.set(name, value)?;
        crate::sync::lock(&self.seen).insert(name.to_owned(), value.map(str::to_owned));
        Ok(())
    }
    fn forget(&self, name: &str) {
        self.inner.forget(name);
        crate::sync::lock(&self.seen).remove(name);
    }
}

/// The keychain (a folder for tests and test daemons: `keychain::get`), cached.
fn secrets() -> Arc<dyn Secrets> {
    Arc::new(Cached {
        inner: Box::new(Keychain),
        seen: Mutex::default(),
    })
}

const KEY_SECRET: &str = keychain::LICENSE;
const CHECKED_SETTING: &str = "license.checked";
/// A mark in the shared store, made anew each time a nit saves or removes the key. Each nit
/// reads the keychain once and remembers it; another that finds the mark changed (the server,
/// after `nit license activate` in a terminal) reads the keychain again.
const CHANGED_SETTING: &str = "license.changed";

/// The key nit signs its licence records with: set when nit is built (`NIT_LICENSE_SEAL`), else
/// this one. It only has to differ from nothing a person would type into a record by hand.
const SEAL: &[u8] = match option_env!("NIT_LICENSE_SEAL") {
    Some(seal) => seal.as_bytes(),
    None => b"nit licence records, signed so a hand edit shows: 7f3c9a51e2b84d06",
};

/// A record's MAC: HMAC-SHA256 over its name and value, so it holds for that record alone.
fn mac(name: &str, value: &str) -> hmac::Hmac<sha2::Sha256> {
    use hmac::Mac;
    let mut mac = <hmac::Hmac<sha2::Sha256> as Mac>::new_from_slice(SEAL)
        // HMAC takes a key of any length; this is only for the type's sake.
        .unwrap_or_else(|_| {
            <hmac::Hmac<sha2::Sha256> as Mac>::new(
                &hmac::digest::generic_array::GenericArray::default(),
            )
        });
    mac.update(name.as_bytes());
    mac.update(&[0]);
    mac.update(value.as_bytes());
    mac
}

/// `value` as it is stored: `{"value": …, "mac": …}`.
fn seal(name: &str, value: &str) -> Value {
    use hmac::Mac;
    let code = mac(name, value).finalize().into_bytes();
    json!({"value": value, "mac": crate::id::hex(&code)})
}

/// A stored record, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Opened {
    Missing,
    Valid(String),
    /// Present, but its MAC is missing or wrong: edited, moved, or from before signing.
    Tampered,
}

fn open(name: &str, stored: &Value) -> Opened {
    use hmac::Mac;
    if stored.is_null() {
        return Opened::Missing;
    }
    let (Some(value), Some(hex)) = (stored["value"].as_str(), stored["mac"].as_str()) else {
        return Opened::Tampered;
    };
    let bytes: Option<Vec<u8>> = (0..hex.len())
        .step_by(2)
        .map(|i| {
            hex.get(i..i + 2)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        })
        .collect();
    match bytes {
        Some(bytes) if mac(name, value).verify_slice(&bytes).is_ok() => {
            Opened::Valid(value.to_owned())
        }
        _ => Opened::Tampered,
    }
}

/// A record in nit's store, checked.
fn read_store(store: &Store, name: &str) -> Opened {
    open(name, &store.setting(name))
}

fn write_store(store: &Store, name: &str, value: &str) {
    // Not kept only means it is written again next time.
    let _ = store.set_setting(name, &seal(name, value));
}

/// A record in the keychain, checked. One that can't be read now is missing for now.
fn read_secret(secrets: &dyn Secrets, name: &str) -> Opened {
    match secrets.get(name) {
        Ok(None) | Err(_) => Opened::Missing,
        Ok(Some(text)) => {
            serde_json::from_str::<Value>(&text).map_or(Opened::Tampered, |v| open(name, &v))
        }
    }
}

fn write_secret(secrets: &dyn Secrets, name: &str, value: Option<&str>) -> Result<(), String> {
    match value {
        Some(value) => secrets.set(name, Some(&seal(name, value).to_string())),
        None => secrets.set(name, None),
    }
}

/// Why a key couldn't be activated, as the person reads it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ActivateError {
    #[error("There's no such licence key. Check it was copied whole.")]
    NotFound,
    #[error("This licence key isn't active. It may have expired or been refunded.")]
    NotActive,
    #[error("This licence key is already on as many devices as it allows. Deactivate it on one of them first (nit license deactivate there).")]
    LimitReached,
    #[error("This licence key is for another product, not nit Pro.")]
    OtherProduct,
    #[error("Couldn't reach Dodo Payments to activate the key: {0}")]
    Unreachable(String),
    #[error("Dodo Payments answered {0}: {1}")]
    Refused(u16, String),
    #[error("Couldn't save the key in your keychain: {0}")]
    Keychain(String),
}

/// Dodo's three public licence calls. They need no API key, so nit calls them directly, as
/// Dodo's docs suggest for desktop software and CLIs. Only the fields nit uses are read.
struct Dodo {
    http: reqwest::Client,
    products: Products,
}

impl Dodo {
    fn new(products: Products) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self { http, products }
    }

    /// Dodo's status and JSON answer and the time on its own clock (the answer's `Date`), or
    /// why it couldn't be reached.
    async fn post(&self, path: &str, body: &Value) -> Result<(u16, Value, Option<i64>), String> {
        let response = self
            .http
            .post(format!("{}{path}", self.products.base))
            .json(body)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        let at = response
            .headers()
            .get(reqwest::header::DATE)
            .and_then(|date| date.to_str().ok())
            .and_then(http_date_ms);
        let value = response.json::<Value>().await.unwrap_or(Value::Null);
        Ok((status, value, at))
    }
}

/// The moment an HTTP `Date` names ("Sun, 06 Nov 1994 08:49:37 GMT"), in milliseconds since
/// 1970: the time on the clock of whoever answered.
fn http_date_ms(text: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut parts = text.split_whitespace().skip(1);
    let day: i64 = parts.next()?.parse().ok()?;
    let named = parts.next()?;
    let month = i64::try_from(MONTHS.iter().position(|m| *m == named)?).ok()? + 1;
    let year: i64 = parts.next()?.parse().ok()?;
    let mut clock = parts.next()?.split(':').map(str::parse::<i64>);
    let (hour, minute, second) = (
        clock.next()?.ok()?,
        clock.next()?.ok()?,
        clock.next()?.ok()?,
    );
    if parts.next() != Some("GMT") || !(1..=31).contains(&day) {
        return None;
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100
        + day_of_year
        - 719_468;
    Some((((days * 24 + hour) * 60 + minute) * 60 + second) * 1000)
}

/// The message in an answer Dodo gave with an error status.
fn message(body: &Value) -> String {
    body["message"]
        .as_str()
        .or_else(|| body["error"].as_str())
        .unwrap_or("unexpected answer")
        .to_owned()
}

/// Dodo's own answer that it doesn't know a key or activation. Dodo's errors carry a `code`
/// (`{"code":"NOT_FOUND","message":"The requested resource could not be found. …"}` from test
/// mode, 2026-11-18); a body without one counts only when its message says a licence key wasn't
/// found.
fn dodo_not_found(body: &Value) -> bool {
    if let Some(code) = body["code"].as_str() {
        return code == "NOT_FOUND";
    }
    let said = body["message"].as_str().unwrap_or_default().to_lowercase();
    said.contains("license key") && said.contains("not found")
}

/// The device label Dodo shows beside an activation: the system's kind, nothing that names the
/// machine or its user.
#[must_use]
pub fn device_label() -> String {
    let os = match std::env::consts::OS {
        "macos" => "macOS",
        "linux" => "Linux",
        "windows" => "Windows",
        other => other,
    };
    format!("nit on {os}")
}

/// nit's licence: the edition and the key.
pub struct License {
    store: Arc<Store>,
    secrets: Arc<dyn Secrets>,
    dodo: Dodo,
    clock: Box<dyn Fn() -> i64 + Send + Sync>,
    /// One activation, validation or deactivation at a time.
    busy: tokio::sync::Mutex<()>,
    seen: Mutex<()>,
    /// The mark ([`CHANGED_SETTING`]) as it was when the key was last read from the keychain.
    key_read_at: Mutex<Option<Value>>,
}

impl License {
    /// The real one: the keychain, the store's shared settings, Dodo where it is configured.
    #[must_use]
    pub fn new(store: Arc<Store>) -> Self {
        Self::with(store, secrets(), Products::built(), Box::new(now_ms))
    }

    #[must_use]
    pub fn with(
        store: Arc<Store>,
        secrets: Arc<dyn Secrets>,
        products: Products,
        clock: Box<dyn Fn() -> i64 + Send + Sync>,
    ) -> Self {
        Self {
            store,
            secrets,
            dodo: Dodo::new(products),
            clock,
            busy: tokio::sync::Mutex::new(()),
            seen: Mutex::new(()),
            key_read_at: Mutex::new(None),
        }
    }

    /// Now, on Dodo's clock: the latest time seen and what this machine's clock has moved since.
    /// `None` when that clock went back more than a day since: not believed until Dodo answers.
    /// The latest time seen moves forward only. Without a record of Dodo's answer there is
    /// nothing to stretch, and the clock stands.
    fn now(&self) -> Option<i64> {
        let _one = crate::sync::lock(&self.seen);
        let real = (self.clock)();
        let Some(mut checked) = self.checked() else {
            return Some(real);
        };
        let moved = real - checked.local_at;
        if moved < -DAY {
            return None;
        }
        let now = checked.seen_at + moved;
        // Written when it has moved by a minute: the edition is asked many times a second,
        // and a day is what this record is measured in.
        if moved > MINUTE {
            checked.seen_at = now;
            checked.local_at = real;
            self.set_checked(checked);
        }
        Some(now)
    }

    /// Changes the record of Dodo's last answer (a new one when there is none that verifies),
    /// one change at a time with [`Self::now`]'s. A time Dodo's answer carries is the time now,
    /// whatever this machine's clock says or once said: the latest time seen starts again from it
    /// and this clock's reading then, so a clock that went back is believed again.
    fn update_checked(&self, change: impl FnOnce(&mut Checked)) {
        let _one = crate::sync::lock(&self.seen);
        let mut checked = self.checked().unwrap_or_default();
        change(&mut checked);
        self.set_checked(checked);
    }

    /// What Dodo last said, when its record verifies.
    fn checked(&self) -> Option<Checked> {
        match read_store(&self.store, CHECKED_SETTING) {
            Opened::Valid(v) => serde_json::from_str(&v).ok(),
            _ => None,
        }
    }

    fn set_checked(&self, checked: Checked) {
        if let Ok(v) = serde_json::to_string(&checked) {
            write_store(&self.store, CHECKED_SETTING, &v);
        }
    }

    /// This nit saved or removed the key: every other nit's remembered copy is out of date.
    fn key_changed(&self) {
        let mark = json!(crate::id::new_id());
        // Not kept only means another nit running now goes on with the key it remembers.
        let _ = self.store.set_setting(CHANGED_SETTING, &mark);
        *crate::sync::lock(&self.key_read_at) = Some(mark);
    }

    /// The key activated on this device, if any, when its record verifies.
    #[must_use]
    pub fn activation(&self) -> Option<Activation> {
        // Another nit saved or removed the key since this one read it: read it again.
        let mark = self.store.setting(CHANGED_SETTING);
        let mut read_at = crate::sync::lock(&self.key_read_at);
        if read_at.as_ref().is_some_and(|known| *known != mark) {
            self.secrets.forget(KEY_SECRET);
        }
        *read_at = Some(mark);
        drop(read_at);
        match read_secret(&*self.secrets, KEY_SECRET) {
            Opened::Valid(v) => serde_json::from_str(&v).ok(),
            _ => None,
        }
    }

    /// Community or Pro, and why.
    #[must_use]
    pub fn edition(&self) -> Edition {
        if self.dodo.products.local {
            return Edition::Pro(ProReason::Local);
        }
        decide(
            self.now(),
            self.activation().as_ref(),
            self.checked(),
            self.dodo.products.released_at,
        )
    }

    /// A key activated just now and vouched for, without Dodo: for tests elsewhere in nit that
    /// need Pro on.
    #[cfg(any(test, feature = "testing"))]
    #[allow(
        clippy::unwrap_used,
        clippy::missing_panics_doc,
        reason = "only tests call it, and a failure here is the test's"
    )]
    pub fn grant_for_tests(&self) {
        let now = (self.clock)();
        let key = Activation {
            key: "TEST-KEY".into(),
            instance: "lki_test".into(),
            product_id: "pdt_test".into(),
            product: "nit Pro".into(),
            plan: "year".into(),
            activated_at: now,
        };
        write_secret(
            &*self.secrets,
            KEY_SECRET,
            Some(&serde_json::to_string(&key).unwrap()),
        )
        .unwrap();
        self.set_checked(Checked {
            good_at: now,
            invalid: false,
            asked_at: now,
            seen_at: now,
            local_at: now,
        });
    }

    /// What the AI jobs layer asks before a job: Pro, or why it's locked.
    ///
    /// # Errors
    /// When nit is Community.
    pub fn use_ai(&self) -> Result<Edition, Locked> {
        match self.edition() {
            Edition::Pro(why) => Ok(Edition::Pro(why)),
            Edition::Community(locked) => Err(locked),
        }
    }

    /// Activates `key` on this device and keeps it in the keychain.
    ///
    /// # Errors
    /// Explained: no such key, not active, on all the devices it allows, another product, or Dodo out of
    /// reach.
    pub async fn activate(&self, key: &str) -> Result<Activation, ActivateError> {
        let _one = self.busy.lock().await;
        let key = key.trim();
        let before = self.activation();
        let (status, body, at) = self
            .dodo
            .post(
                "/licenses/activate",
                &json!({"license_key": key, "name": device_label()}),
            )
            .await
            .map_err(ActivateError::Unreachable)?;
        match status {
            200 | 201 => {}
            403 => return Err(ActivateError::NotActive),
            404 if dodo_not_found(&body) => return Err(ActivateError::NotFound),
            422 => return Err(ActivateError::LimitReached),
            _ => return Err(ActivateError::Refused(status, message(&body))),
        }
        let instance = body["id"].as_str().unwrap_or_default().to_owned();
        let product_id = body["product"]["product_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let Some(plan) = self.dodo.products.plan(&product_id) else {
            // Not nit Pro's: the activation just made is given back.
            self.give_back(key, &instance).await;
            return Err(ActivateError::OtherProduct);
        };
        // The year a key must be valid for is counted on Dodo's clock, from its own answer.
        let real = (self.clock)();
        let now = at.or_else(|| self.now()).unwrap_or(real);
        let activation = Activation {
            key: key.to_owned(),
            instance,
            product_id,
            product: body["product"]["name"]
                .as_str()
                .unwrap_or("nit Pro")
                .to_owned(),
            plan: plan.to_owned(),
            activated_at: now,
        };
        let saved = serde_json::to_string(&activation)
            .map_err(|e| e.to_string())
            .and_then(|saved| write_secret(&*self.secrets, KEY_SECRET, Some(&saved)));
        if let Err(e) = saved {
            self.give_back(key, &activation.instance).await;
            return Err(ActivateError::Keychain(e));
        }
        self.key_changed();
        self.update_checked(|checked| {
            *checked = Checked {
                good_at: now,
                invalid: false,
                asked_at: real,
                // An answer that doesn't say when keeps the latest time seen.
                seen_at: at.unwrap_or(checked.seen_at),
                local_at: at.map_or(checked.local_at, |_| real),
            };
        });
        // The activation this device had before is no longer kept here: it would hold one of
        // the key's devices.
        if let Some(before) = before.filter(|b| b.instance != activation.instance) {
            self.give_back(&before.key, &before.instance).await;
        }
        Ok(activation)
    }

    /// Asks Dodo whether the key is still valid, at most once a day (`force` asks now). `None`
    /// when there is no key, it isn't time yet, or Dodo couldn't be reached; otherwise its answer.
    pub async fn validate(&self, force: bool) -> Option<bool> {
        let _one = self.busy.lock().await;
        let key = self.activation()?;
        // Once a day by this machine's clock as it reads now. An ask dated after now (the
        // clock went back since) is not today's: asking again is how the clock is put right.
        let real = (self.clock)();
        let asked_at = self.checked().unwrap_or_default().asked_at;
        if !force && (0..DAY).contains(&(real - asked_at)) {
            return None;
        }
        let (status, body, at) = self
            .dodo
            .post(
                "/licenses/validate",
                &json!({"license_key": key.key, "license_key_instance_id": key.instance}),
            )
            .await
            .ok()?;
        // Another nit (the CLI beside the server) activated or deactivated a key meanwhile: this
        // answer is about an activation no longer kept here.
        if self.activation().map(|a| a.instance) != Some(key.instance) {
            return None;
        }
        let valid = match (status, body["valid"].as_bool()) {
            (200, Some(valid)) => valid,
            // Dodo answers an unknown key with 200 `{"valid":false}`; should a 404 come, it is as
            // good as invalid when Dodo is who says so. A 404 from anything in the way (a CDN's
            // page, JSON or not) says nothing.
            (404, _) if dodo_not_found(&body) => false,
            // Anything else (a server error, a page in the way) is not an answer.
            _ => return None,
        };
        // The time of a yes is Dodo's own: a clock set forward here can't date it later than it
        // was. An answer that doesn't say when it was given is not one.
        if valid && at.is_none() {
            return None;
        }
        let answered = (self.clock)();
        self.update_checked(|checked| {
            if let Some(at) = at {
                if valid {
                    checked.good_at = at;
                }
                checked.seen_at = at;
                checked.local_at = answered;
            }
            checked.invalid = !valid;
            // Asked, as of an answer: a check Dodo didn't answer is made again at the next look,
            // not a day later.
            checked.asked_at = real;
        });
        Some(valid)
    }

    /// Frees an activation nit won't keep (a key for another product, one it couldn't save, the
    /// one a new activation replaced); a failure only leaves it to the customer to free.
    async fn give_back(&self, key: &str, instance: &str) {
        let _ = self
            .dodo
            .post(
                "/licenses/deactivate",
                &json!({"license_key": key, "license_key_instance_id": instance}),
            )
            .await;
    }

    /// Deactivates the key on this device, at Dodo and in the keychain. Nothing to do without one.
    ///
    /// # Errors
    /// When Dodo can't be reached or refuses, or the keychain won't let go of the key; the key
    /// stays active then.
    pub async fn deactivate(&self) -> Result<(), String> {
        let _one = self.busy.lock().await;
        let Some(key) = self.activation() else {
            return Ok(());
        };
        let (status, body, _) = self
            .dodo
            .post(
                "/licenses/deactivate",
                &json!({"license_key": key.key, "license_key_instance_id": key.instance}),
            )
            .await
            .map_err(|e| format!("Couldn't reach Dodo Payments: {e}"))?;
        // Already gone at Dodo (its own 404) is as good as done.
        let gone = status == 404 && dodo_not_found(&body);
        if !(200..300).contains(&status) && !gone {
            return Err(format!(
                "Dodo Payments answered {status}: {}",
                message(&body)
            ));
        }
        write_secret(&*self.secrets, KEY_SECRET, None)?;
        self.key_changed();
        self.set_checked(Checked::default());
        Ok(())
    }
}

#[cfg(test)]
mod tests;
