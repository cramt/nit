//! The page: its HTML, its files, and the script that sets the saved settings before first paint.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header;
use axum::response::IntoResponse;
use serde_json::{json, Value};

use super::api::{fail, ApiResult};
use super::state::Shared;
use nit_app::conf::{self, ConfigFile};
use nit_app::store::Store;

/// The page, built by Vite and embedded in the binary.
#[derive(rust_embed::Embed)]
#[folder = "../../dist/ui"]
#[exclude = "*.map"]
struct Page;

/// The saved theme, layout and settings, set before first paint so the page never flashes.
#[must_use]
pub fn boot_script(store: &Store) -> String {
    let config = ConfigFile::shared().get().config.clone();
    let inline = |v: &Value| v.to_string().replace('<', "\\u003c");
    format!(
        "window.nitTheme={};window.nitLayout={};window.nitPrefs={};window.nitApp={};{}",
        inline(&conf::theme(store.setting("theme"), &config)),
        inline(&conf::layout(store.setting("layout"), &config)),
        // Straight from the struct, so the fields keep the page's order.
        serde_json::to_string(&conf::prefs(&config))
            .unwrap_or_else(|_| "null".into())
            .replace('<', "\\u003c"),
        json!(crate::daemon::app_scheme()),
        THEME_BOOT
    )
}

/// `theme-boot.js`, beside this file: runs inline in the page before first paint, picks the colour scheme
/// and applies the chrome colours saved for the selected theme, so a reload never flashes the
/// default. Plain ES2020, not bundled.
const THEME_BOOT: &str = include_str!("theme-boot.js");

pub(super) async fn boot_js(State(s): State<Shared>) -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript")],
        boot_script(&s.store),
    )
}

/// The page and its assets. `/` gets the boot script before first paint.
pub(super) async fn page(State(s): State<Shared>, req: Request<Body>) -> ApiResult {
    let path = req.uri().path();
    if path == "/" {
        return index(&s.store);
    }
    asset(path)
}

/// The page's HTML, with the saved settings set before first paint.
///
/// # Errors
/// When the binary was built without the page.
pub fn index(store: &Store) -> ApiResult {
    html("index.html", store)
}

/// The menu bar panel's page (`menubar.rs`), with the saved theme set before first paint.
///
/// # Errors
/// When the binary was built without the page.
pub fn panel(store: &Store) -> ApiResult {
    html("menubar.html", store)
}

fn html(name: &str, store: &Store) -> ApiResult {
    let html = Page::get(name).ok_or_else(|| fail(404, "not found"))?;
    let html = String::from_utf8_lossy(&html.data).replace(
        "</head>",
        &format!("<script>{}</script></head>", boot_script(store)),
    );
    Ok(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response())
}

/// One of the page's files: scripts, styles, the icon.
///
/// # Errors
/// 404 when there is no such file.
pub fn asset(path: &str) -> ApiResult {
    let name = path.trim_start_matches('/');
    let file = Page::get(name)
        .filter(|_| !path.contains(".."))
        .ok_or_else(|| fail(404, "not found"))?;
    let kind = mime_guess::from_path(name)
        .first_or_octet_stream()
        .to_string();
    let mut response = ([(header::CONTENT_TYPE, kind)], file.data.into_owned()).into_response();
    // Vite's assets carry a content hash: the browser can keep them for good.
    if path.starts_with("/assets/") {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("public, max-age=31536000, immutable"),
        );
    }
    Ok(response)
}
