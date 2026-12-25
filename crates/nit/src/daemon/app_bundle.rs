//! nit as a Mac app: to open nit from Spotlight or the Dock, and for its notifications. macOS
//! shows a notification under the name and icon of the app that posted it, and only an app (a
//! signed bundle `LaunchServices` knows) may post one: a program on its own is turned away. So nit
//! keeps a small `nit.app` in your own Applications folder, a copy of this nit with nit's name and
//! icon, and its menu bar process runs from there (`menubar.rs`). Rust's copy clones the file on
//! APFS, so it takes almost no room. It is made again whenever nit is updated, and a nit built from
//! source has one of its own ("nit (dev)", in your caches folder), so trying a build never touches
//! the app of the nit you use.
//!
//! Opened with no server running, it starts nit and opens the Launchpad; `nit://start`, which a
//! page whose server stopped links to, only starts it; a link to a pull request
//! (`nit://github.com/acme/shop/pull/7`) starts nit and opens its review.

use std::path::{Path, PathBuf};

use serde_json::json;

use crate::app::VERSION;

/// The bundle's identifier and name: what macOS lists under Notifications.
#[must_use]
pub fn identity() -> (&'static str, &'static str) {
    if cfg!(debug_assertions) {
        ("com.sidwebworks.nit.dev", "nit (dev)")
    } else {
        ("com.sidwebworks.nit", "nit")
    }
}

/// The scheme the app opens at. A build of your own answers to one of its own.
#[must_use]
pub fn scheme() -> &'static str {
    if cfg!(debug_assertions) {
        "nit-dev"
    } else {
        "nit"
    }
}

/// nit's own icon, as macOS shows it beside a notification and in System Settings.
const ICON: &[u8] = include_bytes!("../nit.icns");
/// The settings a copy started by macOS (a click on a notification, with no server running)
/// needs to reach the right nit: the binary to start, and the folders this one was told to use.
const LAUNCH: &str = "launch.json";
/// Which nit the bundle was made from: it is made again when that changes.
const MADE_FROM: &str = "build.txt";
const KEPT_ENV: [&str; 5] = [
    "NIT_DATA_DIR",
    "NIT_PORT",
    "NIT_KEYCHAIN_DIR",
    "XDG_CONFIG_HOME",
    "NIT_RELEASES_URL",
];

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The bundle's Info.plist: nit's name and icon, in the menu bar only (no Dock icon). An app is
/// held to App Transport Security, which refuses plain HTTP: the menu bar panel's page comes from
/// nit's own server over it, at either of the names nit serves on (`app::hosts`).
#[must_use]
pub fn info_plist(id: &str, name: &str, version: &str) -> String {
    let insecure = "<dict><key>NSExceptionAllowsInsecureHTTPLoads</key><true/></dict>";
    let hosts = format!(
        "<key>{}</key>{insecure}<key>{}</key>{insecure}",
        crate::app::hosts::NAME,
        crate::app::hosts::SHARED
    );
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>{}</string>
  <key>CFBundleName</key><string>{}</string>
  <key>CFBundleDisplayName</key><string>{}</string>
  <key>CFBundleExecutable</key><string>nit</string>
  <key>CFBundleIconFile</key><string>nit</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>{}</string>
  <key>CFBundleVersion</key><string>{}</string>
  <key>LSUIElement</key><true/>
  <key>CFBundleURLTypes</key>
  <array><dict>
    <key>CFBundleURLName</key><string>{}</string>
    <key>CFBundleURLSchemes</key><array><string>{}</string></array>
  </dict></array>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAppTransportSecurity</key><dict><key>NSExceptionDomains</key><dict>{}</dict></dict>
</dict>
</plist>
"#,
        xml(id),
        xml(name),
        xml(name),
        xml(version),
        xml(version),
        xml(id),
        scheme(),
        hosts
    )
}

/// What a copy started by macOS reads (`LAUNCH`): the nit to start, and the variables from
/// `env` that keep it apart from another nit.
#[must_use]
pub fn launch(exe: &Path, env: impl Fn(&str) -> Option<String>) -> serde_json::Value {
    let kept: serde_json::Map<String, serde_json::Value> = KEPT_ENV
        .iter()
        .filter_map(|k| env(k).map(|v| ((*k).to_owned(), json!(v))))
        .collect();
    json!({ "exe": exe, "env": kept })
}

/// Where the bundle of a nit built from source is, and where every nit's once was.
/// Not a temporary folder: macOS turns away an app in one.
fn cached(home: &Path) -> PathBuf {
    let (id, _) = identity();
    home.join("Library/Caches").join(id).join("nit.app")
}

/// Where the bundle is: your Applications folder, unless another app has the name there.
fn place(home: &Path, release: bool) -> PathBuf {
    let app = home.join("Applications/nit.app");
    if !release || (app.exists() && !ours(&app)) {
        return cached(home);
    }
    app
}

fn home() -> PathBuf {
    place(&nit_app::store::home(), !cfg!(debug_assertions))
}

/// Whether the app there is one nit made.
fn ours(app: &Path) -> bool {
    app.join("Contents/Resources").join(LAUNCH).exists()
}

/// Whether the app is there.
#[must_use]
pub fn installed() -> bool {
    inside(&home()).exists()
}

fn inside(app: &Path) -> PathBuf {
    app.join("Contents/MacOS/nit")
}

/// `LaunchServices`'s own tool: `-f` tells it of an app, `-u` that one is gone.
fn register(flag: &str, app: &Path) {
    let _ = std::process::Command::new(
        "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister",
    )
    .arg(flag)
    .arg(app)
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .status();
}

/// Takes the app away, wherever nit put it: `nit uninstall`.
pub fn remove() {
    for app in [home(), cached(&nit_app::store::home())] {
        if ours(&app) {
            register("-u", &app);
            let _ = std::fs::remove_dir_all(&app);
        }
    }
}

/// The program inside the bundle, made (or made again) when it isn't this nit's: written beside,
/// signed so its Info.plist is its own, told to `LaunchServices`, then put in place.
///
/// # Errors
/// When it can't be written or signed; the menu bar process then runs as a plain program, with
/// its icon but without notifications.
pub fn ensure(exe: &Path, build: &str) -> anyhow::Result<PathBuf> {
    let app = home();
    // The one from before nit's app had a place of its own, or an older nit's since.
    let old = cached(&nit_app::store::home());
    if old != app && ours(&old) {
        register("-u", &old);
        let _ = std::fs::remove_dir_all(&old);
    }
    let inside = inside(&app);
    let made = app.join("Contents/Resources").join(MADE_FROM);
    if inside.exists() && std::fs::read_to_string(&made).is_ok_and(|b| b == build) {
        return Ok(inside);
    }
    let (id, name) = identity();
    let next = app.with_extension("app.new");
    let _ = std::fs::remove_dir_all(&next);
    std::fs::create_dir_all(next.join("Contents/MacOS"))?;
    std::fs::create_dir_all(next.join("Contents/Resources"))?;
    std::fs::write(
        next.join("Contents/Info.plist"),
        info_plist(id, name, VERSION),
    )?;
    std::fs::write(next.join("Contents/Resources/nit.icns"), ICON)?;
    std::fs::write(
        next.join("Contents/Resources").join(LAUNCH),
        launch(exe, |k| std::env::var(k).ok()).to_string(),
    )?;
    std::fs::copy(exe, next.join("Contents/MacOS/nit"))?;
    // Before signing: a file added after breaks the app's seal, and macOS then trusts it with
    // nothing it remembers, notifications or the keychain.
    std::fs::write(next.join("Contents/Resources").join(MADE_FROM), build)?;
    let signed = std::process::Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-"])
        .arg(&next)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    anyhow::ensure!(signed.success(), "codesign couldn't sign nit.app");
    let _ = std::fs::remove_dir_all(&app);
    std::fs::rename(&next, &app)?;
    // LaunchServices learns of it now, not at its next look: macOS asks it whose a notification is.
    register("-f", &app);
    Ok(inside)
}

/// What `launch` wrote, read by a copy macOS started: the nit to start and its variables.
#[must_use]
pub fn read_launch(inside: &Path) -> Option<(PathBuf, Vec<(String, String)>)> {
    let file = inside.parent()?.parent()?.join("Resources").join(LAUNCH);
    let launch: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    let exe = PathBuf::from(launch["exe"].as_str()?);
    let env = launch["env"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
        .collect();
    Some((exe, env))
}

/// Whether this process is the copy inside nit.app.
#[must_use]
pub fn inside_bundle(exe: &Path) -> bool {
    exe.to_string_lossy().contains(".app/Contents/MacOS/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_is_named_nit_shows_nits_icon_and_stays_out_of_the_dock() {
        let plist = info_plist("com.sidwebworks.nit", "nit", "1.7.0");
        for wanted in [
            "<key>CFBundleIdentifier</key><string>com.sidwebworks.nit</string>",
            "<key>CFBundleName</key><string>nit</string>",
            "<key>CFBundleExecutable</key><string>nit</string>",
            "<key>CFBundleIconFile</key><string>nit</string>",
            "<key>CFBundleShortVersionString</key><string>1.7.0</string>",
            "<key>LSUIElement</key><true/>",
            "<key>CFBundleURLSchemes</key><array><string>nit-dev</string></array>",
        ] {
            assert!(plist.contains(wanted), "{wanted}");
        }
        assert!(info_plist("x", "a&b<c>", "1").contains("<string>a&amp;b&lt;c&gt;</string>"));
        // The panel's page loads over plain HTTP from whichever name nit serves on: without this,
        // App Transport Security refuses it and the icon opens nothing.
        for host in [crate::app::hosts::NAME, crate::app::hosts::SHARED] {
            assert!(
                plist.contains(&format!(
                    "<key>{host}</key><dict><key>NSExceptionAllowsInsecureHTTPLoads</key><true/></dict>"
                )),
                "{host}"
            );
        }
        // macOS reads it as a property list: one it can't parse loses every key above.
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), &plist).unwrap();
        let lint = std::process::Command::new("/usr/bin/plutil")
            .arg("-lint")
            .arg(file.path())
            .output()
            .unwrap();
        assert!(lint.status.success(), "{lint:?}");
        // A build of your own is another app, so trying one never touches your nit's settings.
        assert_eq!(identity().0, "com.sidwebworks.nit.dev");
    }

    #[test]
    fn the_app_is_in_your_applications_and_never_over_another_of_the_name() {
        let home = tempfile::tempdir().unwrap();
        let app = home.path().join("Applications/nit.app");
        assert_eq!(place(home.path(), true), app);
        // A build of your own keeps out of it.
        assert_eq!(place(home.path(), false), cached(home.path()));
        std::fs::create_dir_all(app.join("Contents/Resources")).unwrap();
        assert_eq!(place(home.path(), true), cached(home.path()));
        // One nit made is made again.
        std::fs::write(app.join("Contents/Resources").join(LAUNCH), "{}").unwrap();
        assert_eq!(place(home.path(), true), app);
    }

    #[test]
    fn a_copy_started_by_a_click_finds_the_nit_it_was_made_from() {
        let dir = tempfile::tempdir().unwrap();
        let inside = dir.path().join("nit.app/Contents/MacOS/nit");
        std::fs::create_dir_all(dir.path().join("nit.app/Contents/Resources")).unwrap();
        let env = |k: &str| match k {
            "NIT_DATA_DIR" => Some("/scratch/data".to_owned()),
            "HOME" => Some("/Users/me".to_owned()),
            _ => None,
        };
        std::fs::write(
            dir.path().join("nit.app/Contents/Resources").join(LAUNCH),
            launch(Path::new("/opt/homebrew/bin/nit"), env).to_string(),
        )
        .unwrap();
        let (exe, env) = read_launch(&inside).unwrap();
        assert_eq!(exe, Path::new("/opt/homebrew/bin/nit"));
        // Only what keeps one nit apart from another, nothing else of the environment.
        assert_eq!(
            env,
            [("NIT_DATA_DIR".to_owned(), "/scratch/data".to_owned())]
        );
        assert!(inside_bundle(&inside));
        assert!(!inside_bundle(Path::new("/opt/homebrew/bin/nit")));
    }
}
