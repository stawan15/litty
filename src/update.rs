//! Self-update: a quiet check for a newer release, a signed download, and a swap when the app quits.
//! Network access goes through `curl` (no HTTP/TLS code in litty); releases are verified with an
//! ed25519 signature made by the release workflow, so a tampered download is refused.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const CHECK_EVERY: u64 = 3600;
/// Public halves of the keys that sign releases (`examples/sign.rs`): the current key and the
/// previous key, so updates signed before a key rotation still verify.
const PUBLIC_KEYS: [[u8; 32]; 2] = [[0x0b, 0xeb, 0xc3, 0x2a, 0xd0, 0xf1, 0x99, 0x1d, 0xe2, 0x03, 0x39, 0xd5, 0xf2, 0xc6, 0x9e, 0xf2, 0x8b, 0x27, 0xd0, 0xb1, 0x0c, 0x19, 0x4d, 0x16, 0xc7, 0xed, 0x3b, 0xf6, 0x75, 0x97, 0xef, 0xd0], [0x56, 0x66, 0x97, 0xd5, 0x5c, 0xa8, 0x11, 0x4c, 0x5d, 0x3f, 0x69, 0x4f, 0x47, 0xb8, 0x11, 0x38, 0xa9, 0xb2, 0x11, 0xf7, 0x36, 0x5b, 0xa5, 0x64, 0x96, 0xf2, 0x3d, 0xa0, 0xcd, 0x1d, 0x93, 0xb7]];

/// What the background threads report to the app.
pub enum Event {
    /// A newer release exists (version without the leading "v").
    Found(String),
    /// The new version was downloaded, verified and unpacked, ready to be swapped in on quit.
    Staged(String, PathBuf),
    /// The new version's system package (.deb or .rpm) was installed; it runs from the next launch.
    Installed(String),
    /// An explicit check found nothing newer.
    Current,
    Failed(String),
}

#[derive(Clone, PartialEq, Default)]
pub enum State {
    #[default]
    None,
    Available(String),
    Downloading(String),
    Staged(String, PathBuf),
    Installed(String),
    Failed(String),
}

/// GitLab is the primary release host; GitHub is the mirror/fallback when GitLab is unreachable or
/// rate-limited. `LITTY_UPDATE_BASE` overrides both for custom mirrors (the release permalink and
/// asset URLs are derived from this URL).
const DEFAULT_BASE: &str = "https://gitlab.com/sutipojr/litty";
const FALLBACK_BASE: &str = "https://github.com/stawan15/litty";

fn update_bases(override_base: Option<String>) -> Vec<String> {
    match override_base {
        Some(base) => vec![base],
        None => vec![DEFAULT_BASE.into(), FALLBACK_BASE.into()],
    }
}

fn bases() -> Vec<String> {
    update_bases(std::env::var("LITTY_UPDATE_BASE").ok())
}

fn latest_url(base: &str) -> String {
    format!("{}/-/releases/permalink/latest", base.trim_end_matches('/'))
}

fn release_tag(url: &str) -> Option<String> {
    let tag = url.trim_end_matches('/').rsplit('/').next()?.trim_start_matches('v');
    parse_version(tag).map(|_| tag.to_string())
}

/// Base URL for a release's files: GitLab's Generic Package Registry, or GitHub release assets.
fn asset_base(base: &str, version: &str) -> Option<String> {
    let base = base.trim_end_matches('/');
    let (scheme, rest) = base.split_once("://")?;
    let (host, path) = rest.split_once('/')?;
    if host == "github.com" || host == "www.github.com" {
        return Some(format!("{scheme}://{host}/{}/releases/download/v{version}", path.trim_matches('/')));
    }
    let project = path.trim_matches('/').replace('/', "%2F");
    Some(format!("{scheme}://{host}/api/v4/projects/{project}/packages/generic/litty/{version}"))
}

fn cache_dir() -> Option<PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(cache.join("litty"))
}

pub fn enabled() -> bool {
    std::env::var_os("LITTY_NO_UPDATE_CHECK").is_none()
}

/// "1.2.3" → (1, 2, 3); anything after a '-' or '+' is ignored.
fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let core = v.trim_start_matches('v').split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u64>().ok());
    Some((it.next()??, it.next()??, it.next()??))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((parse_version(candidate), parse_version(current)), (Some(a), Some(b)) if a > b)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// State file: "last_check_epoch latest_version skipped_version" (versions may be empty as "-").
fn read_state() -> (u64, String, String) {
    let text = cache_dir().and_then(|d| std::fs::read_to_string(d.join("update-check")).ok()).unwrap_or_default();
    let mut it = text.split_whitespace();
    let ts = it.next().and_then(|t| t.parse().ok()).unwrap_or(0);
    let clean = |s: Option<&str>| s.filter(|s| *s != "-").unwrap_or("").to_string();
    (ts, clean(it.next()), clean(it.next()))
}

fn write_state(ts: u64, latest: &str, skipped: &str) {
    let Some(dir) = cache_dir() else { return };
    let dash = |s: &str| if s.is_empty() { "-".to_string() } else { s.to_string() };
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("update-check"), format!("{ts} {} {}\n", dash(latest), dash(skipped)));
}

/// Never offer `version` again.
pub fn skip(version: &str) {
    let (ts, latest, _) = read_state();
    write_state(ts, &latest, version);
}

/// The newest release tag, from the redirect of a latest-release permalink. No retries here: a
/// rate-limited GitLab should fail over to GitHub immediately rather than wait out Retry-After.
fn fetch_latest_from(base: &str) -> Option<String> {
    let out = Command::new("curl")
        .args(["-fsSLI", "--connect-timeout", "5", "--max-time", "10", "-o", "/dev/null", "-w", "%{url_effective}"])
        .arg(latest_url(base))
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    release_tag(&String::from_utf8(out.stdout).ok()?)
}

fn fetch_latest_with(bases: &[String]) -> Option<String> {
    bases.iter().find_map(|base| fetch_latest_from(base))
}

fn fetch_latest() -> Option<String> {
    fetch_latest_with(&bases())
}

/// Report a newer release, asking the network at most once an hour. `force` (the user asked) always
/// asks, also offers a skipped version, and reports when litty is current or update servers can't be
/// reached.
pub fn check(force: bool, report: impl FnOnce(Event)) {
    let (ts, mut latest, skipped) = read_state();
    if force || now().saturating_sub(ts) >= CHECK_EVERY {
        match fetch_latest() {
            Some(tag) => {
                latest = tag;
                write_state(now(), &latest, &skipped);
            }
            None if force => return report(Event::Failed("can't reach GitLab or GitHub".into())),
            None => return,
        }
    }
    if is_newer(&latest, VERSION) && (force || latest != skipped) {
        report(Event::Found(latest));
    } else if force {
        report(Event::Current);
    }
}

fn exe() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|p| p.canonicalize().ok())
}

/// The enclosing `litty.app` when running from a macOS app bundle.
fn app_bundle() -> Option<PathBuf> {
    let app = exe()?.ancestors().nth(3)?.to_path_buf();
    app.extension().is_some_and(|e| e == "app").then_some(app)
}

/// The system package format ("deb" or "rpm") that owns this installation, when litty can upgrade
/// it through pkexec (which asks for the password in a desktop dialog).
fn package(exe: &Path) -> Option<&'static str> {
    if !exe.starts_with("/usr/") || !Path::new("/usr/bin/pkexec").exists() {
        return None;
    }
    if Path::new("/var/lib/dpkg/info/litty.list").exists() {
        Some("deb")
    } else if Command::new("rpm").arg("-qf").arg(exe).output().is_ok_and(|o| o.status.success()) {
        Some("rpm")
    } else {
        None
    }
}

/// Whether an update is a system package that `stage` installs right away.
pub fn installs_now() -> bool {
    exe().as_deref().and_then(package).is_some()
}

fn writable_dir(dir: &Path) -> bool {
    let probe = dir.join(".litty-write-test");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

/// If a package manager owns this installation, the command that updates it; None when litty can
/// replace itself.
pub fn managed_by() -> Option<String> {
    let exe = exe()?;
    let path = exe.to_string_lossy();
    if cfg!(target_os = "macos") {
        let caskroom = ["/opt/homebrew/Caskroom/litty", "/usr/local/Caskroom/litty"].iter().any(|p| Path::new(p).exists());
        if caskroom {
            return Some("brew upgrade --cask litty".into());
        }
        let app = app_bundle()?;
        return (!writable_dir(app.parent()?)).then(|| "download the new dmg from GitLab".into());
    }
    if path.contains("/Cellar/") || path.contains("/homebrew/") {
        Some("brew upgrade litty".into())
    } else if path.starts_with("/nix/store") {
        Some("nix profile upgrade litty".into())
    } else if path.contains("/.cargo/bin/") {
        Some("cargo install litty-term".into())
    } else if package(&exe).is_some() {
        None
    } else if path.starts_with("/usr/") {
        Some("update litty with your package manager".into())
    } else {
        (!writable_dir(exe.parent()?)).then(|| "download the new release from GitLab".into())
    }
}

fn download(url: &str, to: &Path) -> Result<(), String> {
    // Download into a sibling `.part` file so a failed/partial transfer never looks like a complete
    // asset; curl retries transient HTTP/network failures with a short backoff before we give up.
    let mut part = to.as_os_str().to_os_string();
    part.push(".part");
    let part = PathBuf::from(part);
    let _ = std::fs::remove_file(&part);
    let status = Command::new("curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "15",
            "--max-time",
            "600",
            "--retry",
            "3",
            "--retry-delay",
            "1",
            "--retry-connrefused",
            "--retry-all-errors",
            "--retry-max-time",
            "60",
            "-o",
        ])
        .arg(&part)
        .arg(url)
        .stderr(Stdio::null())
        .status();
    let result = match status {
        Ok(s) if s.success() => std::fs::rename(&part, to).map_err(|e| e.to_string()),
        Ok(s) => Err(format!("download failed: {url} (curl exit {})", s.code().unwrap_or(-1))),
        Err(e) => Err(format!("download failed: {url} ({e})")),
    };
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// Check `file` against `file.sig` (raw ed25519 signature) with the built-in public keys.
pub fn verify(file: &Path, sig: &Path) -> Result<(), String> {
    let data = std::fs::read(file).map_err(|e| e.to_string())?;
    let sig = std::fs::read(sig).map_err(|e| e.to_string())?;
    let sig = ed25519_compact::Signature::from_slice(&sig).map_err(|_| "bad signature file".to_string())?;
    for key in PUBLIC_KEYS {
        if ed25519_compact::PublicKey::new(key).verify(&data, &sig).is_ok() {
            return Ok(());
        }
    }
    Err("signature check failed".to_string())
}

fn run(cmd: &mut Command) -> Result<(), String> {
    match cmd.stdout(Stdio::null()).stderr(Stdio::null()).status() {
        Ok(s) if s.success() => Ok(()),
        _ => Err(format!("{:?} failed", cmd.get_program())),
    }
}

/// Download, verify and unpack release `version` for `apply` to swap in on quit. A system package is
/// installed right away instead.
pub fn stage(version: &str) -> Result<Event, String> {
    let dir = cache_dir().ok_or("no cache directory")?.join("staged-update");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let releases: Vec<String> = bases().iter().filter_map(|base| asset_base(base, version)).collect();
    if releases.is_empty() {
        return Err("bad update base URL".into());
    }
    let fetch = |name: &str| -> Result<PathBuf, String> {
        let path = dir.join(name);
        let sig = dir.join(format!("{name}.sig"));
        let mut last_err = "no update source".to_string();
        for release in &releases {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(&sig);
            let attempt = download(&format!("{release}/{name}"), &path)
                .and_then(|()| download(&format!("{release}/{name}.sig"), &sig))
                .and_then(|()| verify(&path, &sig));
            match attempt {
                Ok(()) => return Ok(path),
                Err(e) => last_err = e,
            }
        }
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&sig);
        Err(last_err)
    };
    if cfg!(target_os = "macos") {
        let dmg = fetch(&format!("litty-{version}-macos-universal.dmg"))?;
        let mnt = dir.join("mnt");
        std::fs::create_dir_all(&mnt).map_err(|e| e.to_string())?;
        run(Command::new("hdiutil").args(["attach", "-nobrowse", "-readonly", "-quiet", "-mountpoint"]).arg(&mnt).arg(&dmg))?;
        let copied = run(Command::new("ditto").arg(mnt.join("litty.app")).arg(dir.join("litty.app")));
        let _ = run(Command::new("hdiutil").args(["detach", "-quiet"]).arg(&mnt));
        copied?;
        Ok(Event::Staged(version.into(), dir.join("litty.app")))
    } else if let Some(kind) = exe().as_deref().and_then(package) {
        let arch = std::env::consts::ARCH;
        let (file, install) = if kind == "deb" {
            (format!("litty_{version}-1_{}.deb", if arch == "aarch64" { "arm64" } else { "amd64" }), ["dpkg", "-i"])
        } else {
            (format!("litty-{version}-1.{arch}.rpm"), ["rpm", "-U"])
        };
        let file = fetch(&file)?;
        run(Command::new("pkexec").args(install).arg(&file)).map_err(|_| "install cancelled".to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        Ok(Event::Installed(version.into()))
    } else {
        let arch = if std::env::consts::ARCH == "aarch64" { "aarch64" } else { "x86_64" };
        let name = format!("litty-{version}-{arch}-unknown-linux-gnu");
        let tar = fetch(&format!("{name}.tar.gz"))?;
        run(Command::new("tar").arg("-xzf").arg(&tar).arg("-C").arg(&dir))?;
        Ok(Event::Staged(version.into(), dir.join(&name).join("litty")))
    }
}

const UPDATE_APP: &str = ".litty-update.app";
const OLD_APP: &str = ".litty-old.app";
const UPDATE_ORIGIN: &str = ".litty-update-origin";

/// Clean up leftovers from an interrupted update and, on macOS, restore a bundle left half-swapped
/// by the legacy two-rename fallback. Called once at startup before any update check.
pub fn recover() {
    #[cfg(target_os = "macos")]
    if let Some(app) = app_bundle()
        && let Some(parent) = app.parent()
    {
        recover_bundle(parent, &app);
    }
    #[cfg(not(target_os = "macos"))]
    if let Some(exe) = exe() {
        let _ = std::fs::remove_file(exe.with_extension("new"));
    }
    if let Some(dir) = cache_dir().map(|d| d.join("staged-update")) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(target_os = "macos")]
fn valid_bundle_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains('/') && !name.contains('\0')
}

/// Recover a macOS app bundle left in a scratch path and remove stale update scratch paths.
/// `app` is the path the current process was launched from.
#[cfg(target_os = "macos")]
fn recover_bundle(parent: &Path, app: &Path) {
    let old = parent.join(OLD_APP);
    let new = parent.join(UPDATE_APP);
    let marker = parent.join(UPDATE_ORIGIN);
    let is_scratch = |p: &Path| matches!(p.file_name().and_then(|n| n.to_str()), Some(n) if n == OLD_APP || n == UPDATE_APP);
    let recorded = std::fs::read_to_string(&marker).ok().map(|s| s.trim().to_string()).filter(|n| valid_bundle_name(n));
    // Only a process launched from a scratch path needs the marker to find the real bundle name;
    // a normal launch already knows its own path and must not trust a stale marker.
    let origin = if is_scratch(app) {
        recorded.map_or_else(|| parent.join("litty.app"), |name| parent.join(name))
    } else {
        app.to_path_buf()
    };
    // The legacy fallback renamed app → .litty-old.app before moving the new bundle in. If it was
    // interrupted, put the old bundle back under its real name.
    if !origin.exists() && old.exists() && origin != old {
        let _ = std::fs::rename(&old, &origin);
    }
    if origin.exists() {
        for path in [&old, &new] {
            if path.exists() && path.as_path() != origin.as_path() && path.as_path() != app {
                let _ = std::fs::remove_dir_all(path);
            }
        }
        let _ = std::fs::remove_file(&marker);
    }
}

/// Atomically exchange two paths on macOS (APFS/HFS+ `RENAME_SWAP`), leaving no moment where the
/// app bundle is missing.
#[cfg(target_os = "macos")]
fn swap_paths(a: &Path, b: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let cstr = |p: &Path| {
        std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "path contains NUL"))
    };
    let (a, b) = (cstr(a)?, cstr(b)?);
    // SAFETY: both are valid NUL-terminated paths on the same filesystem.
    if unsafe { nix::libc::renamex_np(a.as_ptr(), b.as_ptr(), nix::libc::RENAME_SWAP) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "macos"))]
fn swap_paths(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "RENAME_SWAP is macOS-only"))
}

/// Swap the staged release in place of the running installation (called as the app exits).
pub fn apply(staged: &Path) -> Result<(), String> {
    let err = |e: std::io::Error| e.to_string();
    if cfg!(target_os = "macos") {
        let app = app_bundle().ok_or("not running from an app bundle")?;
        let parent = app.parent().ok_or("no parent directory")?;
        let (new, old, marker) = (parent.join(UPDATE_APP), parent.join(OLD_APP), parent.join(UPDATE_ORIGIN));
        let _ = std::fs::remove_dir_all(&new);
        let _ = std::fs::remove_dir_all(&old);
        let _ = std::fs::remove_file(&marker);
        run(Command::new("ditto").arg(staged).arg(&new))?;
        match swap_paths(&new, &app) {
            Ok(()) => {
                // `new` now holds the previous bundle; remove it now that the swap is complete.
                let _ = std::fs::remove_dir_all(&new);
            }
            Err(e) if matches!(e.raw_os_error(), Some(nix::libc::ENOTSUP) | Some(nix::libc::EINVAL) | Some(nix::libc::ENOSYS)) => {
                // Filesystem without RENAME_SWAP: fall back to the recoverable two-rename swap.
                let name = app.file_name().and_then(|n| n.to_str()).ok_or("bad app bundle name")?;
                if let Err(e) = std::fs::write(&marker, name) {
                    let _ = std::fs::remove_dir_all(&new);
                    return Err(e.to_string());
                }
                if let Err(e) = std::fs::rename(&app, &old) {
                    let _ = std::fs::remove_dir_all(&new);
                    let _ = std::fs::remove_file(&marker);
                    return Err(e.to_string());
                }
                if let Err(e) = std::fs::rename(&new, &app) {
                    if std::fs::rename(&old, &app).is_ok() {
                        let _ = std::fs::remove_dir_all(&new);
                        let _ = std::fs::remove_file(&marker);
                    }
                    return Err(e.to_string());
                }
                let _ = std::fs::remove_dir_all(&old);
                let _ = std::fs::remove_file(&marker);
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&new);
                return Err(e.to_string());
            }
        }
    } else {
        let exe = exe().ok_or("unknown executable path")?;
        let tmp = exe.with_extension("new");
        std::fs::copy(staged, &tmp).map_err(err)?;
        std::fs::rename(&tmp, &exe).map_err(err)?;
    }
    if let Some(dir) = staged.ancestors().find(|p| p.file_name().is_some_and(|n| n == "staged-update")) {
        let _ = std::fs::remove_dir_all(dir);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("v1.0.0", "0.99.99"));
        assert!(!is_newer("0.2.1", "0.2.1"));
        assert!(!is_newer("0.2.0", "0.2.1"));
        assert!(!is_newer("garbage", "0.2.1"));
        assert!(is_newer("0.3.0-beta", "0.2.1"));
    }

    #[test]
    fn release_urls_use_gitlab_with_github_fallback() {
        let base = "https://gitlab.com/sutipojr/litty";
        let github = "https://github.com/stawan15/litty";
        assert_eq!(latest_url(base), "https://gitlab.com/sutipojr/litty/-/releases/permalink/latest");
        assert_eq!(release_tag("https://gitlab.com/sutipojr/litty/-/releases/v0.8.8"), Some("0.8.8".into()));
        assert_eq!(release_tag("https://github.com/stawan15/litty/releases/tag/v0.8.19"), Some("0.8.19".into()));
        assert_eq!(release_tag("https://example.test/x/latest/"), None);
        assert_eq!(
            asset_base(base, "0.8.8").as_deref(),
            Some("https://gitlab.com/api/v4/projects/sutipojr%2Flitty/packages/generic/litty/0.8.8")
        );
        assert_eq!(
            asset_base(github, "0.8.19").as_deref(),
            Some("https://github.com/stawan15/litty/releases/download/v0.8.19")
        );
        assert_eq!(asset_base("not a url", "1"), None);
        assert_eq!(update_bases(None), vec![DEFAULT_BASE.to_string(), FALLBACK_BASE.to_string()]);
        assert_eq!(update_bases(Some("https://mirror.test/litty".into())), vec!["https://mirror.test/litty".to_string()]);
    }

    #[test]
    fn latest_check_falls_back_after_rate_limit() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let limited = TcpListener::bind("127.0.0.1:0").unwrap();
        let limited_addr = limited.local_addr().unwrap();
        let limited_server = std::thread::spawn(move || {
            let (mut stream, _) = limited.accept().unwrap();
            let mut request = [0u8; 512];
            let _ = stream.read(&mut request);
            stream
                .write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 3600\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .unwrap();
        });

        let github = TcpListener::bind("127.0.0.1:0").unwrap();
        let github_addr = github.local_addr().unwrap();
        let github_server = std::thread::spawn(move || {
            for redirect in [true, false] {
                let (mut stream, _) = github.accept().unwrap();
                let mut request = [0u8; 512];
                let _ = stream.read(&mut request);
                let response = if redirect {
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://{github_addr}/sutipojr/litty/releases/tag/v9.9.9\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                };
                stream.write_all(response.as_bytes()).unwrap();
            }
        });

        let bases = vec![format!("http://{limited_addr}/sutipojr/litty"), format!("http://{github_addr}/sutipojr/litty")];
        assert_eq!(fetch_latest_with(&bases), Some("9.9.9".into()));
        limited_server.join().unwrap();
        github_server.join().unwrap();
    }

    #[test]
    fn signatures_are_checked() {
        let dir = std::env::temp_dir().join(format!("litty-sig-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, sig) = (dir.join("f"), dir.join("f.sig"));
        std::fs::write(&file, b"hello").unwrap();
        std::fs::write(&sig, [0u8; 64]).unwrap();
        assert!(verify(&file, &sig).is_err(), "an all-zero signature must not verify");
        std::fs::write(&sig, [0u8; 10]).unwrap();
        assert!(verify(&file, &sig).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn recovers_bundle_and_cleans_update_scratch() {
        let dir = std::env::temp_dir().join(format!("litty-recover-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Interrupted legacy fallback: original Litty.app was moved to .litty-old.app.
        let parent = dir.join("Applications");
        std::fs::create_dir_all(&parent).unwrap();
        let origin = parent.join("Litty.app");
        let old = parent.join(OLD_APP);
        let scratch = parent.join(UPDATE_APP);
        let marker = parent.join(UPDATE_ORIGIN);
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::write(&marker, "Litty.app").unwrap();
        recover_bundle(&parent, &old);
        assert!(origin.is_dir(), "old bundle should be restored under its real name");
        assert!(!old.exists());
        assert!(!scratch.exists());
        assert!(!marker.exists());

        // Normal launch after a completed swap: stale scratch dirs are removed, app stays.
        let app = parent.join("litty.app");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::write(&marker, "another-app.app").unwrap();
        recover_bundle(&parent, &app);
        assert!(app.is_dir());
        assert!(!old.exists());
        assert!(!scratch.exists());
        assert!(!marker.exists());
        assert!(!parent.join("another-app.app").exists(), "stale marker must not rename scratch bundles");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_retries_transient_failure_and_parses_part() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let dir = std::env::temp_dir().join(format!("litty-download-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("asset.bin");
        let server = std::thread::spawn(move || {
            for (status, body) in [("502 Bad Gateway", "temporary"), ("200 OK", "ok-content")] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0u8; 512];
                let _ = stream.read(&mut request);
                let response = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                stream.write_all(response.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
        });
        download(&format!("http://{addr}/asset.bin"), &to).unwrap();
        server.join().unwrap();
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "ok-content");
        let mut part = to.as_os_str().to_os_string();
        part.push(".part");
        assert!(!PathBuf::from(part).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn swap_paths_exchanges_both_directories() {
        let dir = std::env::temp_dir().join(format!("litty-swap-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (a, b) = (dir.join("a.app"), dir.join("b.app"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("name"), "a").unwrap();
        std::fs::write(b.join("name"), "b").unwrap();
        swap_paths(&a, &b).unwrap();
        assert_eq!(std::fs::read_to_string(a.join("name")).unwrap(), "b");
        assert_eq!(std::fs::read_to_string(b.join("name")).unwrap(), "a");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
