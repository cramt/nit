//! The name nit's pages are at, and the hosts file for a system that doesn't know it.
//!
//! Browsers that resolve names themselves (Chrome, Edge, Firefox) take any `*.localhost` for
//! this machine. The rest (Safari, GNOME Web) ask the system, and not every system knows the
//! name. There nit stays at plain `localhost` until `nit hosts` writes the name into the hosts
//! file, which needs an administrator.

use std::net::{IpAddr, ToSocketAddrs};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use nit_app::sync::lock;
use nit_app::term::{self, color as c, explained};

/// nit's own name. Under `localhost`, so a page there counts as a secure one over plain http;
/// and no other server on the machine has it, so none gets the cookie that signs a browser in.
pub const NAME: &str = "nit.localhost";
/// Where nit is when the system doesn't know [`NAME`]: every browser reaches it, and every
/// other server on the machine at this name gets nit's cookie too.
pub const SHARED: &str = "localhost";
const FILE: &str = "/etc/hosts";
/// Ends each line nit wrote, so they are found again.
const MARK: &str = "# added by nit hosts";
/// How long an answer from the system's resolver stands before it is asked again: `nit hosts`
/// changes the answer while a server runs.
const ASK_AGAIN: Duration = Duration::from_secs(60);

static KNOWN: Mutex<Option<(bool, Instant)>> = Mutex::new(None);

/// The host nit's pages are at: its own name when this system takes it for this machine, else
/// `localhost`. Asked once, then, until the name resolves, again once a minute, on a thread of
/// its own: a resolver with no answer can take seconds. Once it has resolved it stays: one
/// failed lookup must not move nit to `localhost`, where its cookie goes to every local server.
pub fn host() -> &'static str {
    let mut known = lock(&KNOWN);
    let resolves = match *known {
        None => {
            let now = resolves_here();
            *known = Some((now, Instant::now()));
            now
        }
        Some((was, at)) => {
            if ask_again(was, at.elapsed()) {
                *known = Some((was, Instant::now()));
                std::thread::spawn(|| {
                    let now = resolves_here();
                    *lock(&KNOWN) = Some((now, Instant::now()));
                });
            }
            was
        }
    };
    chosen(resolves)
}

fn ask_again(resolved: bool, since: Duration) -> bool {
    !resolved && since > ASK_AGAIN
}

fn chosen(resolves: bool) -> &'static str {
    if resolves {
        NAME
    } else {
        SHARED
    }
}

/// Whether the system's own resolver, the one Safari asks, takes nit's name for this machine.
fn resolves_here() -> bool {
    (NAME, 0)
        .to_socket_addrs()
        .is_ok_and(|found| this_machine(&found.map(|a| a.ip()).collect::<Vec<_>>()))
}

/// An answer, and nothing in it that is somewhere else (a DNS server that answers every name).
fn this_machine(found: &[IpAddr]) -> bool {
    !found.is_empty() && found.iter().all(IpAddr::is_loopback)
}

/// The hosts file with nit's lines taken out and, to `add`, put back at its end. Every other
/// byte stays as it is.
fn edited(hosts: &[u8], add: bool) -> Vec<u8> {
    let mut out: Vec<u8> = hosts
        .split_inclusive(|b| *b == b'\n')
        .filter(|line| !line.trim_ascii_end().ends_with(MARK.as_bytes()))
        .flatten()
        .copied()
        .collect();
    if add {
        if out.last().is_some_and(|b| *b != b'\n') {
            out.push(b'\n');
        }
        for ip in ["127.0.0.1", "::1"] {
            out.extend(format!("{ip} {NAME} {MARK}\n").bytes());
        }
    }
    out
}

/// Puts nit's lines in `file`, or takes them out. Says whether the file changed.
// Written in place, not beside and renamed: the file keeps its owner, mode and
// security label, and it is a few hundred bytes. A crash in that write could cut it short.
fn change(file: &Path, add: bool) -> std::io::Result<bool> {
    let before = std::fs::read(file)?;
    let after = edited(&before, add);
    if after == before {
        return Ok(false);
    }
    std::fs::write(file, after)?;
    Ok(true)
}

/// `nit hosts` and `nit hosts --remove`. Touches nothing of nit's own: it runs as an
/// administrator, and a file made here would be one nit can't write later.
///
/// # Errors
/// Explained: the hosts file can't be read, or written without `sudo`.
pub fn run(remove: bool) -> anyhow::Result<()> {
    let file = Path::new(FILE);
    let ours = std::fs::read(file).is_ok_and(|hosts| edited(&hosts, false) != hosts);
    if !remove && !ours && resolves_here() {
        term::print(&format!(
            "\n  {} This system already takes {NAME} for this machine: nothing to add.\n",
            c::green("✓")
        ));
        return Ok(());
    }
    let changed = change(file, !remove).map_err(|e| {
        let nit =
            std::env::current_exe().map_or_else(|_| "nit".into(), |p| p.display().to_string());
        let flag = if remove { " --remove" } else { "" };
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            explained(
                format!("{FILE} can only be changed by an administrator"),
                None,
                format!("Run: sudo {nit} hosts{flag}"),
            )
        } else {
            explained(
                format!("{FILE} couldn't be changed"),
                Some(e.to_string()),
                format!("The line to add by hand: 127.0.0.1 {NAME}"),
            )
        }
    })?;
    // The system's resolver can take a moment to read the file again.
    let known = || {
        (0..5).any(|n| {
            std::thread::sleep(Duration::from_millis(200 * n));
            resolves_here()
        })
    };
    let done = match (remove, changed) {
        (false, _) if !known() => {
            return Err(explained(
                format!("{NAME} is in {FILE}, and this system still doesn't resolve it"),
                None,
                "nit stays at localhost. Something else decides names here: a VPN or a resolver of its own.",
            ));
        }
        (false, true) => format!("Added {NAME} to {FILE}. nit's pages move there within a minute."),
        (false, false) => format!("{NAME} is already in {FILE}."),
        (true, true) => format!("Took {NAME} out of {FILE}."),
        (true, false) => format!("{FILE} has no line of nit's."),
    };
    term::print(&format!("\n  {} {done}\n", c::green("✓")));
    Ok(())
}

/// For `nit uninstall`: nit's lines go too when it may write the file. When it may not, they
/// are named, for nothing is left that could take them out.
pub fn forget() {
    let file = Path::new(FILE);
    if !std::fs::read(file).is_ok_and(|hosts| edited(&hosts, false) != hosts) {
        return;
    }
    if change(file, false).is_ok() {
        term::print(&format!("  {} Took {NAME} out of {FILE}", c::green("✓")));
    } else {
        term::print(&format!(
            "  {} {FILE} keeps nit's two lines (they end in \"{MARK}\"): an administrator can delete them",
            c::yellow("!")
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nit_is_at_its_own_name_only_where_the_system_knows_it() {
        // Cookies ignore ports: one set at `localhost` goes to every server there.
        assert_eq!(chosen(true), "nit.localhost");
        assert_eq!(chosen(false), "localhost");
        // Asked again only while it hasn't resolved: once it has, it is never taken back.
        assert!(ask_again(false, ASK_AGAIN * 2));
        assert!(!ask_again(false, ASK_AGAIN / 2));
        assert!(!ask_again(true, ASK_AGAIN * 2));
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert!(this_machine(&[ip("127.0.0.1"), ip("::1")]));
        assert!(!this_machine(&[]), "no answer");
        assert!(
            !this_machine(&[ip("127.0.0.1"), ip("203.0.113.7")]),
            "a resolver that sends the name somewhere else"
        );
    }

    #[test]
    fn nits_lines_go_in_once_and_come_out_leaving_every_other_byte() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hosts");
        // No newline at the end, a line that isn't text, and Windows line ends: all kept.
        let theirs = b"127.0.0.1\tlocalhost\r\n# caf\xe9\n10.0.0.2 build.internal".to_vec();
        std::fs::write(&file, &theirs).unwrap();

        assert!(change(&file, true).unwrap());
        let with = std::fs::read(&file).unwrap();
        let mut expected = theirs.clone();
        expected.extend(
            b"\n127.0.0.1 nit.localhost # added by nit hosts\n::1 nit.localhost # added by nit hosts\n",
        );
        assert_eq!(with, expected);
        assert!(
            !change(&file, true).unwrap(),
            "a second time changes nothing"
        );

        assert!(change(&file, false).unwrap());
        let mut without = theirs;
        without.push(b'\n');
        assert_eq!(std::fs::read(&file).unwrap(), without);
        assert!(!change(&file, false).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn a_hosts_file_nit_may_not_write_is_left_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hosts");
        std::fs::write(&file, "127.0.0.1 localhost\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
        let refused = change(&file, true).unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(std::fs::read(&file).unwrap(), b"127.0.0.1 localhost\n");
    }
}
