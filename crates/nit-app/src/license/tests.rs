use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};

use super::*;

/// The keychain, in memory.
#[derive(Default)]
struct Memory(Mutex<HashMap<String, String>>);

impl Secrets for Memory {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(name).cloned())
    }
    fn set(&self, name: &str, value: Option<&str>) -> Result<(), String> {
        let mut m = self.0.lock().unwrap();
        match value {
            Some(v) => m.insert(name.into(), v.into()),
            None => m.remove(name),
        };
        Ok(())
    }
}

/// What the fake Dodo answers, and what it was asked.
#[derive(Default)]
struct Fake {
    activate: Mutex<(u16, Value)>,
    valid: Mutex<Option<bool>>,
    /// When set, what a validation is answered with in place of `valid`.
    refusal: Mutex<Option<(u16, Value)>>,
    asked: Mutex<Vec<(String, Value)>>,
    /// The time on Dodo's own clock, which every answer carries as its `Date`.
    time: AtomicI64,
    /// When set, a validation waits for `gate` before it is answered.
    hold: std::sync::atomic::AtomicBool,
    gate: tokio::sync::Notify,
}

type Shared = Arc<Fake>;

/// `ms` as an HTTP `Date`: "Thu, 01 Jan 1970 00:00:00 GMT" (the weekday is not read).
fn http_date(ms: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (days, secs) = (
        (ms / 1000).div_euclid(86_400),
        (ms / 1000).rem_euclid(86_400),
    );
    // The civil date of a day count (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "Thu, {day:02} {} {year} {:02}:{:02}:{:02} GMT",
        MONTHS[usize::try_from(month - 1).unwrap()],
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

type Answered = (StatusCode, [(&'static str, String); 1], Json<Value>);

fn answer(state: &Shared, path: &str, body: Value) -> Answered {
    state.asked.lock().unwrap().push((path.into(), body));
    let (status, value) = match path {
        "activate" => state.activate.lock().unwrap().clone(),
        "validate" => match (
            state.refusal.lock().unwrap().clone(),
            *state.valid.lock().unwrap(),
        ) {
            (Some(refusal), _) => refusal,
            (None, Some(v)) => (200, json!({"valid": v})),
            (None, None) => (500, json!({"message": "down"})),
        },
        _ => (200, json!({})),
    };
    let date = http_date(state.time.load(Ordering::SeqCst));
    (
        StatusCode::from_u16(status).unwrap(),
        [("date", date)],
        Json(value),
    )
}

/// A stand-in for Dodo's licence calls on a local port.
async fn fake_dodo() -> (String, Shared) {
    let state: Shared = Arc::default();
    state.time.store(T0, Ordering::SeqCst);
    *state.activate.lock().unwrap() = (201, activated("pdt_year"));
    *state.valid.lock().unwrap() = Some(true);
    let app = Router::new()
        .route(
            "/licenses/activate",
            post(|State(s): State<Shared>, Json(b): Json<Value>| async move {
                answer(&s, "activate", b)
            }),
        )
        .route(
            "/licenses/validate",
            post(|State(s): State<Shared>, Json(b): Json<Value>| async move {
                if s.hold.load(Ordering::SeqCst) {
                    s.gate.notified().await;
                }
                answer(&s, "validate", b)
            }),
        )
        .route(
            "/licenses/deactivate",
            post(|State(s): State<Shared>, Json(b): Json<Value>| async move {
                answer(&s, "deactivate", b)
            }),
        )
        .with_state(Arc::clone(&state));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (base, state)
}

/// Dodo's answer to an activation, as its API reference shows it.
fn activated(product: &str) -> Value {
    json!({
        "id": "lki_123",
        "business_id": "bus_1",
        "license_key_id": "lic_1",
        "name": "nit on macOS",
        "created_at": "2026-11-16T00:00:00Z",
        "product": {"product_id": product, "name": "nit Pro (1 year)"},
        "customer": {"customer_id": "cus_1", "email": "someone@example.com", "name": "Someone"}
    })
}

const T0: i64 = 1_800_000_000_000;

struct Rig {
    license: License,
    clock: Arc<AtomicI64>,
    store: Arc<Store>,
    _secrets: Arc<Memory>,
    dodo: Shared,
    _dir: tempfile::TempDir,
}

impl Rig {
    async fn new() -> Self {
        let (base, dodo) = fake_dodo().await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::at(&dir.path().join("nit.db"), "").unwrap());
        let secrets = Arc::new(Memory::default());
        Self::over(base, dodo, store, secrets, dir)
    }

    fn over(
        base: String,
        dodo: Shared,
        store: Arc<Store>,
        secrets: Arc<Memory>,
        dir: tempfile::TempDir,
    ) -> Self {
        let clock = Arc::new(AtomicI64::new(T0));
        let c = Arc::clone(&clock);
        let products = Products {
            base,
            year: "pdt_year".into(),
            lifetime: String::new(),
            shared: String::new(),
            released_at: None,
            local: false,
        };
        let license = License::with(
            Arc::clone(&store),
            Arc::clone(&secrets) as Arc<dyn Secrets>,
            products,
            Box::new(move || c.load(Ordering::SeqCst)),
        );
        Self {
            license,
            clock,
            store,
            _secrets: secrets,
            dodo,
            _dir: dir,
        }
    }

    /// `n` days pass, here and at Dodo.
    fn days(&self, n: i64) {
        self.clock.fetch_add(n * DAY, Ordering::SeqCst);
        self.dodo.time.fetch_add(n * DAY, Ordering::SeqCst);
    }
}

#[test]
fn an_http_date_is_read_as_its_moment() {
    let date = "Sun, 06 Nov 1994 08:49:37 GMT";
    assert_eq!(http_date_ms(date), Some(784_111_777_000));
    assert_eq!(http_date_ms(&http_date(T0)), Some(T0));
    assert_eq!(
        http_date_ms(&http_date(T0 + 400 * DAY)),
        Some(T0 + 400 * DAY)
    );
    for not in [
        "",
        "yesterday",
        "Sun, 06 Nov 1994 08:49:37 PST",
        "Sun, 06 Foo 1994 08:49:37 GMT",
    ] {
        assert_eq!(http_date_ms(not), None, "{not}");
    }
}

/// The time of Dodo's yes is Dodo's: a clock put a year ahead here for one check doesn't make a
/// trial look like a year's subscription, and doesn't stop the checks that follow.
#[tokio::test]
async fn a_clock_set_forward_does_not_date_dodos_answer_or_stop_the_next_check() {
    let mut r = Rig::new().await;
    r.license.dodo.products.released_at = Some(T0 - 30 * DAY);
    r.license.activate("K").await.unwrap();
    r.clock.fetch_add(400 * DAY, Ordering::SeqCst);
    assert_eq!(r.license.validate(true).await, Some(true));
    // The clock goes back, a day passes, and the trial is cancelled.
    r.clock.store(T0, Ordering::SeqCst);
    r.days(1);
    *r.dodo.valid.lock().unwrap() = Some(false);
    assert_eq!(
        r.license.validate(false).await,
        Some(false),
        "a check dated in the future doesn't count as today's"
    );
    assert_eq!(r.license.use_ai().unwrap_err(), Locked::KeyInvalid);
}

/// A clock that is wrong when Dodo answers is put right by the answer: once the clock is
/// right again, nit doesn't go on living in the time it once saw.
#[tokio::test]
async fn dodos_answer_resets_the_latest_time_seen() {
    let r = Rig::new().await;
    r.license.activate("K").await.unwrap();
    r.clock.fetch_add(400 * DAY, Ordering::SeqCst);
    let _ = r.license.edition();
    assert_eq!(r.license.now(), Some(T0 + 400 * DAY));
    r.clock.store(T0, Ordering::SeqCst);
    assert_eq!(r.license.now(), None, "not believed yet");
    assert_eq!(r.license.use_ai().unwrap_err(), Locked::ClockBack);
    assert_eq!(
        serde_json::to_value(r.license.edition()).unwrap(),
        json!({"edition": "community", "locked": "clock-back"})
    );
    // Check now (Settings' Check again) puts it right as soon as Dodo answers.
    assert_eq!(r.license.validate(true).await, Some(true));
    assert_eq!(r.license.now(), Some(T0));
    assert!(r.license.use_ai().is_ok());
}

#[tokio::test]
async fn without_a_key_ai_is_locked_and_nit_keeps_no_trial_of_its_own() {
    let r = Rig::new().await;
    assert_eq!(r.license.edition(), Edition::Community(Locked::NoKey));
    assert_eq!(r.license.use_ai().unwrap_err(), Locked::NoKey);
    // Asking starts nothing: the trial is Dodo's, and comes as a key.
    r.days(100);
    assert_eq!(r.license.use_ai().unwrap_err(), Locked::NoKey);
    assert_eq!(
        serde_json::to_value(&Locked::NoKey).unwrap()["locked"],
        "no-key"
    );
    assert!(r.dodo.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_build_of_your_own_is_pro_with_no_key_and_asks_dodo_nothing() {
    let rig = Rig::new().await;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::at(&dir.path().join("nit.db"), "").unwrap());
    let own = License::with(
        store,
        Arc::new(Memory::default()),
        Products {
            base: rig.license.dodo.products.base.clone(),
            year: "pdt_year".into(),
            lifetime: String::new(),
            shared: String::new(),
            released_at: None,
            local: true,
        },
        Box::new(|| T0),
    );
    assert_eq!(own.edition(), Edition::Pro(ProReason::Local));
    assert_eq!(own.use_ai(), Ok(Edition::Pro(ProReason::Local)));
    own.validate(true).await;
    assert_eq!(
        rig.dodo.asked.lock().unwrap().len(),
        0,
        "no key, so nothing to ask"
    );
    // The same build made to ask for a key is Community until it has one.
    assert_eq!(rig.license.edition(), Edition::Community(Locked::NoKey));
}

#[tokio::test]
async fn an_edited_record_is_tampered_and_falls_back() {
    // A key whose last check was edited to look fresh: Community until Dodo answers again.
    let r = Rig::new().await;
    r.license.activate("K").await.unwrap();
    r.days(30);
    let mut checked = r.store.setting(CHECKED_SETTING);
    let mut fresh: Value = serde_json::from_str(checked["value"].as_str().unwrap()).unwrap();
    fresh["goodAt"] = json!(T0 + 30 * DAY);
    checked["value"] = json!(fresh.to_string());
    r.store.set_setting(CHECKED_SETTING, &checked).unwrap();
    assert_eq!(read_store(&r.store, CHECKED_SETTING), Opened::Tampered);
    assert_eq!(r.license.use_ai().unwrap_err(), Locked::Unchecked);
    assert_eq!(
        serde_json::to_value(&Locked::Unchecked).unwrap()["locked"],
        "unchecked"
    );
    // A plain value, as nit wrote before records were signed, counts as tampered too.
    r.store
        .set_setting(CHECKED_SETTING, &json!({"goodAt": T0 + 30 * DAY}))
        .unwrap();
    assert_eq!(read_store(&r.store, CHECKED_SETTING), Opened::Tampered);
    // Dodo says valid: Pro again.
    assert_eq!(r.license.validate(false).await, Some(true));
    assert!(r.license.use_ai().is_ok());
}

#[tokio::test]
async fn a_mac_moved_onto_another_record_does_not_verify() {
    let r = Rig::new().await;
    r.license.activate("K").await.unwrap();
    // The record's own value, with the MAC it would have under another record's name.
    let value = r.store.setting(CHECKED_SETTING)["value"]
        .as_str()
        .unwrap()
        .to_owned();
    let other = seal("license.other", &value);
    assert_eq!(open("license.other", &other), Opened::Valid(value));
    r.store.set_setting(CHECKED_SETTING, &other).unwrap();
    assert_eq!(read_store(&r.store, CHECKED_SETTING), Opened::Tampered);
    assert_eq!(r.license.use_ai().unwrap_err(), Locked::Unchecked);
}

/// The latest time seen guards against a clock set back by more than a day: it is written when
/// it has moved by a minute, not on every look at the edition.
#[tokio::test]
async fn the_latest_time_seen_is_written_a_minute_apart_not_on_every_look() {
    let r = Rig::new().await;
    r.license.activate("K").await.unwrap();
    r.clock.fetch_add(DAY, Ordering::SeqCst);
    let _ = r.license.edition();
    let first = r.store.setting(CHECKED_SETTING);
    r.clock.fetch_add(30_000, Ordering::SeqCst);
    let _ = r.license.edition();
    assert_eq!(r.store.setting(CHECKED_SETTING), first, "half a minute on");
    r.clock.fetch_add(60_000, Ordering::SeqCst);
    let _ = r.license.edition();
    assert_eq!(r.license.checked().unwrap().seen_at, T0 + DAY + 90_000);
}

#[tokio::test]
async fn a_clock_set_back_more_than_a_day_is_not_believed() {
    let r = Rig::new().await;
    r.license.activate("K").await.unwrap();
    // No word from Dodo for 15 days: the 14 days are over.
    *r.dodo.valid.lock().unwrap() = None;
    r.days(15);
    assert!(matches!(
        r.license.use_ai().unwrap_err(),
        Locked::Offline { .. }
    ));
    // Back to inside the 14 days: not believed, and Community until Dodo answers, however long
    // the clock stays back.
    r.clock.store(T0 + 5 * DAY, Ordering::SeqCst);
    assert_eq!(r.license.use_ai().unwrap_err(), Locked::ClockBack);
    r.clock.fetch_add(5 * DAY, Ordering::SeqCst);
    assert_eq!(r.license.use_ai().unwrap_err(), Locked::ClockBack);
    // Within a day (a time zone, a small correction) the clock is believed.
    let r = Rig::new().await;
    r.license.activate("K").await.unwrap();
    r.days(10);
    let _ = r.license.edition();
    r.clock.fetch_sub(DAY / 2, Ordering::SeqCst);
    assert_eq!(r.license.now(), Some(T0 + 10 * DAY - DAY / 2));
    // A record of Dodo's answer without the latest time seen (one from before, or put back from
    // an older copy) vouches for nothing: Community until Dodo answers.
    let bare = json!({"goodAt": T0 + 10 * DAY, "invalid": false, "askedAt": T0 + 10 * DAY});
    write_store(&r.store, CHECKED_SETTING, &bare.to_string());
    assert_eq!(r.license.use_ai().unwrap_err(), Locked::Unchecked);
}

/// A clock that is behind Dodo's by the same amount all along counts the time as well as a right
/// one: Pro stays on while Dodo answers yes. Only a clock that went back since is not believed.
#[tokio::test]
async fn a_clock_behind_by_the_same_amount_all_along_stays_pro() {
    let r = Rig::new().await;
    r.clock.store(T0 - 3 * DAY, Ordering::SeqCst);
    r.license.activate("K").await.unwrap();
    assert!(r.license.use_ai().is_ok());
    r.days(1);
    assert_eq!(r.license.validate(false).await, Some(true));
    assert!(r.license.use_ai().is_ok());
    r.clock.fetch_add(60 * MINUTE, Ordering::SeqCst);
    r.dodo.time.fetch_add(60 * MINUTE, Ordering::SeqCst);
    assert!(r.license.use_ai().is_ok());
    assert_eq!(
        r.license.now(),
        Some(T0 + DAY + 60 * MINUTE),
        "on Dodo's clock"
    );
    r.clock.fetch_sub(2 * DAY, Ordering::SeqCst);
    assert_eq!(r.license.use_ai().unwrap_err(), Locked::ClockBack);
}

#[tokio::test]
async fn a_key_activates_with_a_plain_device_label_and_unlocks_pro() {
    let r = Rig::new().await;
    let a = r.license.activate("  KEY-1234  ").await.unwrap();
    assert_eq!(
        (a.key.as_str(), a.instance.as_str(), a.plan.as_str()),
        ("KEY-1234", "lki_123", "year")
    );
    let asked = r.dodo.asked.lock().unwrap().clone();
    assert_eq!(asked[0].0, "activate");
    // Only the key and a label naming the system's kind.
    assert_eq!(
        asked[0].1,
        json!({"license_key": "KEY-1234", "name": device_label()})
    );
    assert!(device_label().starts_with("nit on "));
    assert_eq!(
        r.license.edition(),
        Edition::Pro(ProReason::Key {
            plan: "year".into(),
            product: "nit Pro (1 year)".into(),
            checked_at: T0
        })
    );
    r.license.use_ai().unwrap();
}

#[tokio::test]
async fn activation_errors_say_what_happened_and_keep_nothing() {
    let r = Rig::new().await;
    for (status, body, want) in [
        (404, dodo_404(), ActivateError::NotFound),
        (403, json!({"message": "no"}), ActivateError::NotActive),
        (422, json!({"message": "no"}), ActivateError::LimitReached),
        (
            404,
            json!({"message": "Not Found"}),
            ActivateError::Refused(404, "Not Found".into()),
        ),
    ] {
        *r.dodo.activate.lock().unwrap() = (status, body);
        assert_eq!(r.license.activate("K").await.unwrap_err(), want);
    }
    *r.dodo.activate.lock().unwrap() = (500, json!({"message": "boom"}));
    assert_eq!(
        r.license.activate("K").await.unwrap_err(),
        ActivateError::Refused(500, "boom".into())
    );
    // A key for another product is given back at once.
    *r.dodo.activate.lock().unwrap() = (201, activated("pdt_other"));
    assert_eq!(
        r.license.activate("K").await.unwrap_err(),
        ActivateError::OtherProduct
    );
    assert_eq!(r.dodo.asked.lock().unwrap().last().unwrap().0, "deactivate");
    assert!(r.license.activation().is_none());
    assert_eq!(r.license.edition(), Edition::Community(Locked::NoKey));
}

/// An activation nit doesn't keep is freed at Dodo, so the key's devices aren't used up by this
/// one: the one a new activation replaced, and one the keychain wouldn't save.
#[tokio::test]
async fn an_activation_not_kept_is_given_back() {
    struct Refusing;
    impl Secrets for Refusing {
        fn get(&self, _: &str) -> Result<Option<String>, String> {
            Ok(None)
        }
        fn set(&self, _: &str, _: Option<&str>) -> Result<(), String> {
            Err("denied".into())
        }
    }
    let r = Rig::new().await;
    r.license.activate("K").await.unwrap();
    let freed = |r: &Rig| r.dodo.asked.lock().unwrap().last().unwrap().clone();
    // The same activation again frees nothing.
    r.license.activate("K").await.unwrap();
    assert_eq!(freed(&r).0, "activate");
    let mut again = activated("pdt_year");
    again["id"] = json!("lki_456");
    *r.dodo.activate.lock().unwrap() = (201, again);
    r.license.activate("K2").await.unwrap();
    assert_eq!(
        freed(&r),
        (
            "deactivate".to_owned(),
            json!({"license_key": "K", "license_key_instance_id": "lki_123"})
        )
    );
    assert_eq!(r.license.activation().unwrap().instance, "lki_456");
    let dir = tempfile::tempdir().unwrap();
    let refusing = License::with(
        Arc::new(Store::at(&dir.path().join("nit.db"), "").unwrap()),
        Arc::new(Refusing),
        r.license.dodo.products.clone(),
        Box::new(|| T0),
    );
    assert_eq!(
        refusing.activate("K3").await.unwrap_err(),
        ActivateError::Keychain("denied".into())
    );
    assert_eq!(
        freed(&r),
        (
            "deactivate".to_owned(),
            json!({"license_key": "K3", "license_key_instance_id": "lki_456"})
        )
    );
}

/// "Once a day" is once Dodo has answered: a check that got no answer (the laptop was offline
/// as nit started) is made again at the next look, not a day later.
#[tokio::test]
async fn a_check_dodo_did_not_answer_is_made_again_the_same_day() {
    let r = Rig::new().await;
    r.license.activate("K").await.unwrap();
    r.days(1);
    *r.dodo.valid.lock().unwrap() = None;
    assert_eq!(r.license.validate(false).await, None);
    *r.dodo.valid.lock().unwrap() = Some(true);
    assert_eq!(r.license.validate(false).await, Some(true));
    // Answered: not asked again today.
    assert_eq!(r.license.validate(false).await, None);
}

/// Dodo's 404, as test mode answers it (2026-11-18) for a key it doesn't know.
fn dodo_404() -> Value {
    json!({
        "code": "NOT_FOUND",
        "message": "The requested resource could not be found. This might be because the ID doesn't exist or the resource has been deleted. Please verify your request parameters and try again."
    })
}

/// A 404 is an invalid key when it is Dodo's own (its `code`, or without one a message naming a
/// licence key). A 404 that isn't Dodo's (a proxy's page, a gateway that lost its route, in JSON
/// or not, or another code) says nothing of the key.
#[tokio::test]
async fn a_404_is_an_invalid_key_only_when_it_is_dodos_own_answer() {
    let r = Rig::new().await;
    r.license.activate("K").await.unwrap();
    r.days(1);
    for not_dodos in [
        Value::Null,
        json!({"message": "Not Found"}),
        json!({"code": "ROUTE_MISSING", "message": "License key not found"}),
    ] {
        *r.dodo.refusal.lock().unwrap() = Some((404, not_dodos));
        assert_eq!(r.license.validate(false).await, None);
        assert!(r.license.use_ai().is_ok(), "still Pro: nothing was said");
    }
    for dodos in [dodo_404(), json!({"message": "License key not found"})] {
        let r = Rig::new().await;
        r.license.activate("K").await.unwrap();
        r.days(1);
        *r.dodo.refusal.lock().unwrap() = Some((404, dodos));
        assert_eq!(r.license.validate(false).await, Some(false));
        assert_eq!(r.license.use_ai().unwrap_err(), Locked::KeyInvalid);
    }
}

#[tokio::test]
async fn dodo_out_of_reach_is_not_an_invalid_key() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::at(&dir.path().join("nit.db"), "").unwrap());
    // Nothing listens here.
    let r = Rig::over(
        "http://127.0.0.1:9".into(),
        Arc::default(),
        store,
        Arc::default(),
        dir,
    );
    assert!(matches!(
        r.license.activate("K").await.unwrap_err(),
        ActivateError::Unreachable(_)
    ));
}

#[tokio::test]
async fn validation_once_a_day_offline_grace_and_an_explicit_no() {
    let r = Rig::new().await;
    r.license.activate("K").await.unwrap();
    // Asked at most once a day.
    assert_eq!(r.license.validate(false).await, None);
    r.days(1);
    assert_eq!(r.license.validate(false).await, Some(true));
    // Dodo down for 14 days: still Pro, from the last good answer.
    *r.dodo.valid.lock().unwrap() = None;
    for _ in 0..14 {
        r.days(1);
        assert_eq!(r.license.validate(false).await, None);
    }
    assert!(r.license.use_ai().is_ok());
    r.days(1);
    assert_eq!(r.license.validate(false).await, None);
    let locked = r.license.use_ai().unwrap_err();
    assert_eq!(
        locked,
        Locked::Offline {
            checked_at: T0 + DAY
        }
    );
    // Back online: Pro again.
    *r.dodo.valid.lock().unwrap() = Some(true);
    r.days(1);
    assert_eq!(r.license.validate(false).await, Some(true));
    assert!(r.license.use_ai().is_ok());
    // An explicit no: Community at once, not after the grace.
    *r.dodo.valid.lock().unwrap() = Some(false);
    assert_eq!(r.license.validate(true).await, Some(false));
    assert_eq!(r.license.use_ai().unwrap_err(), Locked::KeyInvalid);
    let asked = r.dodo.asked.lock().unwrap().clone();
    assert_eq!(
        asked.last().unwrap().1,
        json!({"license_key": "K", "license_key_instance_id": "lki_123"})
    );
}

#[tokio::test]
async fn deactivating_gives_the_device_back_and_forgets_the_key() {
    let r = Rig::new().await;
    r.license.activate("K").await.unwrap();
    r.license.deactivate().await.unwrap();
    assert_eq!(r.dodo.asked.lock().unwrap().last().unwrap().0, "deactivate");
    assert!(r.license.activation().is_none());
    assert_eq!(r.license.edition(), Edition::Community(Locked::NoKey));
    // Nothing to deactivate is fine.
    r.license.deactivate().await.unwrap();
}

#[test]
fn product_ids_pick_the_plan_and_none_configured_takes_any() {
    let p = Products {
        base: String::new(),
        year: "a".into(),
        lifetime: "l".into(),
        shared: "b".into(),
        released_at: None,
        local: false,
    };
    assert_eq!(p.plan("a"), Some("year"));
    assert_eq!(p.plan("l"), Some("lifetime"));
    assert_eq!(p.plan("b"), Some("shared"));
    assert_eq!(p.plan("c"), None);
    // No lifetime or shared product: an empty id never matches one.
    let only_year = Products {
        lifetime: String::new(),
        shared: String::new(),
        ..p.clone()
    };
    assert_eq!(only_year.plan(""), None);
    let none = Products {
        base: String::new(),
        year: String::new(),
        lifetime: String::new(),
        shared: String::new(),
        released_at: None,
        local: false,
    };
    assert_eq!(none.plan("c"), Some("unknown"));
}

#[test]
fn a_build_without_dodo_settings_uses_test_mode_and_takes_any_product() {
    // CI and local builds set none of NIT_DODO_MODE, NIT_DODO_PRODUCT_YEAR.
    if option_env!("NIT_DODO_MODE").is_none() {
        assert_eq!(Products::built().base, "https://test.dodopayments.com");
    }
    if option_env!("NIT_DODO_PRODUCT_YEAR").is_none() {
        assert_eq!(Products::built().plan("pdt_anything"), Some("unknown"));
    }
}

/// One keychain, as two nits each read it once: the server, and the CLI run beside it.
struct Same(Arc<Memory>);

impl Secrets for Same {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        self.0.get(name)
    }
    fn set(&self, name: &str, value: Option<&str>) -> Result<(), String> {
        self.0.set(name, value)
    }
}

#[tokio::test]
async fn a_key_activated_by_the_cli_is_seen_by_the_nit_already_running() {
    let (base, _dodo) = fake_dodo().await;
    let dir = tempfile::tempdir().unwrap();
    let keychain = Arc::new(Memory::default());
    let nit = || {
        let cached = Cached {
            inner: Box::new(Same(Arc::clone(&keychain))),
            seen: Mutex::default(),
        };
        let products = Products {
            base: base.clone(),
            year: "pdt_year".into(),
            lifetime: String::new(),
            shared: String::new(),
            released_at: None,
            local: false,
        };
        let store = Arc::new(Store::at(&dir.path().join("nit.db"), "").unwrap());
        License::with(store, Arc::new(cached), products, Box::new(|| T0))
    };
    let (server, cli) = (nit(), nit());
    // The server has looked, and remembers there is no key.
    assert_eq!(server.edition(), Edition::Community(Locked::NoKey));
    cli.activate("K").await.unwrap();
    assert!(
        server.use_ai().is_ok(),
        "nit license activate turns AI on in the running nit"
    );
    cli.deactivate().await.unwrap();
    assert_eq!(server.edition(), Edition::Community(Locked::NoKey));
}

/// The server's check is slow, and the CLI activates another key meanwhile: the answer about the
/// key that was there is dropped, not written over the new one's record.
#[tokio::test]
async fn an_answer_about_a_key_replaced_meanwhile_is_dropped() {
    let (base, dodo) = fake_dodo().await;
    let dir = tempfile::tempdir().unwrap();
    let keychain = Arc::new(Memory::default());
    let nit = || {
        let products = Products {
            base: base.clone(),
            year: "pdt_year".into(),
            lifetime: String::new(),
            shared: String::new(),
            released_at: None,
            local: false,
        };
        let store = Arc::new(Store::at(&dir.path().join("nit.db"), "").unwrap());
        let secrets = Cached {
            inner: Box::new(Same(Arc::clone(&keychain))),
            seen: Mutex::default(),
        };
        License::with(store, Arc::new(secrets), products, Box::new(|| T0))
    };
    let (server, cli) = (nit(), nit());
    server.activate("K").await.unwrap();
    let mut other = activated("pdt_year");
    other["id"] = json!("lki_456");
    *dodo.activate.lock().unwrap() = (201, other);
    *dodo.valid.lock().unwrap() = Some(false);
    dodo.hold.store(true, Ordering::SeqCst);
    let (answer, ()) = tokio::join!(server.validate(true), async {
        cli.activate("K2").await.unwrap();
        dodo.gate.notify_one();
    });
    assert_eq!(answer, None);
    assert_eq!(server.activation().unwrap().instance, "lki_456");
    assert!(server.use_ai().is_ok(), "the new key's record stands");
}

#[test]
fn secrets_are_read_once_and_written_through() {
    let dir = std::env::temp_dir().join(format!("nit-cached-{}", std::process::id()));
    let cached = Cached {
        inner: Box::new(Folder(dir.clone())),
        seen: Mutex::default(),
    };
    assert_eq!(cached.get("k"), Ok(None));
    // Changed behind its back: the first read stands, so the keychain isn't asked again.
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("k"), "outside").unwrap();
    assert_eq!(cached.get("k"), Ok(None));
    cached.set("k", Some("v")).unwrap();
    assert_eq!(cached.get("k"), Ok(Some("v".into())));
    assert_eq!(std::fs::read_to_string(dir.join("k")).unwrap(), "v");
    cached.set("k", None).unwrap();
    assert_eq!(cached.get("k"), Ok(None));
    assert!(!dir.join("k").exists());
    let _ = std::fs::remove_dir_all(dir);
}

/// A keychain that couldn't be read (a prompt denied, the keychain locked) is asked again next
/// time: only a key that isn't there is remembered as missing.
#[test]
fn a_keychain_that_could_not_be_read_is_asked_again() {
    struct Shut(AtomicI64);
    impl Secrets for Shut {
        fn get(&self, _: &str) -> Result<Option<String>, String> {
            if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
                Err("locked".into())
            } else {
                Ok(Some("v".into()))
            }
        }
        fn set(&self, _: &str, _: Option<&str>) -> Result<(), String> {
            Ok(())
        }
    }
    let cached = Cached {
        inner: Box::new(Shut(AtomicI64::new(0))),
        seen: Mutex::default(),
    };
    assert!(cached.get("k").is_err());
    assert_eq!(cached.get("k"), Ok(Some("v".into())));
}

/// A subscription that ran a year or more and then ended: the versions released while it ran
/// stay Pro, a later one doesn't, and it all comes back when Dodo says yes again.
#[tokio::test]
async fn a_subscription_that_ends_after_a_year_keeps_the_versions_released_until_then() {
    let mut r = Rig::new().await;
    r.license.activate("K").await.unwrap();
    // Valid for 400 days, then the subscription ends.
    r.days(400);
    assert_eq!(r.license.validate(true).await, Some(true));
    let ended_at = T0 + 400 * DAY;
    r.days(1);
    *r.dodo.valid.lock().unwrap() = Some(false);
    assert_eq!(r.license.validate(true).await, Some(false));

    // A build released while the subscription ran: kept.
    r.license.dodo.products.released_at = Some(T0 + 300 * DAY);
    assert!(matches!(
        r.license.edition(),
        Edition::Pro(ProReason::Kept { ended_at: at, .. }) if at == ended_at
    ));
    assert!(r.license.use_ai().is_ok());
    // Still kept long after, with no further word from Dodo.
    r.days(200);
    assert!(r.license.use_ai().is_ok());

    // A build released after it ended: not kept, and it says why.
    r.license.dodo.products.released_at = Some(ended_at + DAY);
    assert_eq!(
        r.license.use_ai().unwrap_err(),
        Locked::UpdatesEnded { ended_at }
    );
    // A build that doesn't say when it was released is never kept.
    r.license.dodo.products.released_at = None;
    assert_eq!(
        r.license.use_ai().unwrap_err(),
        Locked::UpdatesEnded { ended_at }
    );

    // The subscription is back: Pro by the key again, in any build.
    *r.dodo.valid.lock().unwrap() = Some(true);
    assert_eq!(r.license.validate(true).await, Some(true));
    assert!(matches!(
        r.license.edition(),
        Edition::Pro(ProReason::Key { .. })
    ));
}

/// Inside the first year nothing is kept: a purchase refunded or cancelled early is just a key
/// that is no longer valid, however old the build.
#[tokio::test]
async fn a_key_that_ends_inside_its_first_year_keeps_nothing() {
    let mut r = Rig::new().await;
    r.license.dodo.products.released_at = Some(T0 - 30 * DAY);
    r.license.activate("K").await.unwrap();
    r.days(364);
    assert_eq!(r.license.validate(true).await, Some(true));
    r.days(1);
    *r.dodo.valid.lock().unwrap() = Some(false);
    assert_eq!(r.license.validate(true).await, Some(false));
    assert_eq!(r.license.use_ai().unwrap_err(), Locked::KeyInvalid);
}

#[test]
fn a_key_shows_its_last_four_characters() {
    assert_eq!(last4("lic_abcdéf12"), "éf12");
    assert_eq!(last4("ab"), "ab");
}
