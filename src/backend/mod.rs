//! Package sources: the distro's native package manager (pacman, apt, dnf,
//! yum, zypper, apk, xbps), the AUR on Arch, Flatpak and Snap.
//!
//! Every native manager lives in its own module and offers the same set of
//! functions; the `native!` macro dispatches to the one detected at startup.

mod apk;
mod appstream;
mod apt;
mod brew;
mod choco;
mod dnf;
mod flatpak;
mod json;
#[cfg(test)]
pub(crate) use json::Json;
mod npm;
mod pacman;
mod pip;
mod run;
mod snap;
mod trust;
pub mod vuln;
mod xbps;
mod yum;
mod zypper;

use std::collections::HashSet;

pub use appstream::{load as load_catalog, Catalog, CATEGORIES};
pub(crate) use run::{output, report};
pub use run::{shutdown, within, Job};
pub use trust::{auto_yes, verify_cmds, warnings as trust_warnings};

/// Max number of search results shown (AUR / apt can return thousands).
pub const MAX_RESULTS: usize = 500;

/// A list of commands, each one an argv.
pub type Cmds = Vec<Vec<String>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// The distro's own repositories (native package manager).
    Repo,
    Aur,
    Flatpak,
    Snap,
    /// Homebrew formulae.
    Brew,
    /// Global npm packages (command line tools written in JavaScript).
    Npm,
    /// Python apps from PyPI, through pipx (or pip when pipx is missing).
    Pip,
    /// Chocolatey (Windows).
    Choco,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Repo => "repo",
            Source::Aur => "aur",
            Source::Flatpak => "flatpak",
            Source::Snap => "snap",
            Source::Brew => "brew",
            Source::Npm => "npm",
            Source::Pip => "pip",
            Source::Choco => "choco",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Package {
    pub source: Source,
    /// Repository / remote / channel the package comes from.
    pub repo: String,
    /// Package name, or the flatpak application id.
    pub name: String,
    /// Human friendly name (same as `name` except for flatpak).
    pub display: String,
    pub version: String,
    pub description: String,
    pub installed: bool,
    /// Newer version available (updates view only).
    pub new_version: Option<String>,
}

impl Package {
    pub(crate) fn new(
        source: Source,
        repo: impl Into<String>,
        name: impl Into<String>,
        version: impl Into<String>,
        description: impl Into<String>,
        installed: bool,
    ) -> Self {
        let name = name.into();
        Package {
            source,
            repo: repo.into(),
            display: name.clone(),
            name,
            version: version.into(),
            description: description.into(),
            installed,
            new_version: None,
        }
    }

    /// An installed package with an update from `old` to `new`.
    pub(crate) fn update(source: Source, repo: &str, name: &str, old: &str, new: &str) -> Self {
        let mut p = Package::new(source, repo, name, old, "", true);
        p.new_version = Some(new.to_string());
        p
    }

    /// Short tag shown in lists: the source, or "cask" for Homebrew casks.
    pub fn tag(&self) -> &'static str {
        if self.source == Source::Brew && self.repo == "cask" {
            "cask"
        } else {
            self.source.label()
        }
    }

    pub fn key(&self) -> String {
        format!("{}:{}/{}", self.source.label(), self.repo, self.name)
    }

    /// The same app in another list: the repo differs between tabs (pacman's
    /// `extra` in Search is `local` in Installed, apt's Updates show the suite).
    pub fn same_app(&self, other: &Package) -> bool {
        self.tag() == other.tag() && self.name == other.name
    }
}

/// What an install brings along, shown in the install popup.
#[derive(Clone, Debug, Default)]
pub struct Deps {
    /// Packages installed along with the targets that aren't installed yet.
    /// Name and version filled in when the tool prints them.
    pub new: Vec<Package>,
    /// Optional dependencies that aren't installed: (name, description).
    pub optional: Vec<(String, String)>,
    /// The manager installs `optional` unless told not to (apt Recommends).
    pub optional_default: bool,
    pub note: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Native {
    Pacman,
    Apt,
    Dnf,
    Yum,
    Zypper,
    Apk,
    Xbps,
}

impl Native {
    pub fn name(self) -> &'static str {
        match self {
            Native::Pacman => "pacman",
            Native::Apt => "apt",
            Native::Dnf => "dnf",
            Native::Yum => "yum",
            Native::Zypper => "zypper",
            Native::Apk => "apk",
            Native::Xbps => "xbps",
        }
    }

    /// Find the system package manager. `PKG_MANAGER=apt` (etc.) overrides.
    fn detect() -> Option<Native> {
        const ALL: [(Native, &str); 7] = [
            (Native::Pacman, "pacman"),
            (Native::Apt, "apt-get"),
            (Native::Dnf, "dnf"),
            (Native::Yum, "yum"),
            (Native::Zypper, "zypper"),
            (Native::Apk, "apk"),
            (Native::Xbps, "xbps-install"),
        ];
        if let Ok(want) = std::env::var("PKG_MANAGER") {
            return ALL.iter().find(|(n, _)| n.name() == want).map(|(n, _)| *n);
        }
        ALL.iter().find(|(_, cmd)| which(cmd)).map(|(n, _)| *n)
    }
}

/// Call `$f` in the module of the detected native package manager.
macro_rules! native {
    ($n:expr, $f:ident($($arg:expr),*)) => {
        match $n {
            Native::Pacman => pacman::$f($($arg),*),
            Native::Apt => apt::$f($($arg),*),
            Native::Dnf => dnf::$f($($arg),*),
            Native::Yum => yum::$f($($arg),*),
            Native::Zypper => zypper::$f($($arg),*),
            Native::Apk => apk::$f($($arg),*),
            Native::Xbps => xbps::$f($($arg),*),
        }
    };
}

#[derive(Clone, Debug)]
pub struct Backends {
    pub native: Option<Native>,
    /// "yay" or "paru" (Arch only).
    pub aur_helper: Option<String>,
    pub flatpak: bool,
    pub snap: bool,
    /// Path of the `brew` command, when Homebrew is installed.
    pub brew: Option<String>,
    /// Homebrew casks (GUI apps) are only available on macOS.
    pub casks: bool,
    /// `npm` is installed.
    pub npm: bool,
    /// The tool used for PyPI apps: pipx, or pip as a fallback.
    pub pip: Option<pip::Tool>,
    /// `choco` (Chocolatey) is installed.
    pub choco: bool,
    /// `checkupdates` (pacman-contrib) checks a fresh copy of the sync
    /// databases without root. It needs `fakeroot`, which pacman-contrib
    /// only lists as optional. Without both we fall back to `pacman -Qu`.
    pub checkupdates: bool,
    /// Prefix for commands that need root: ["sudo"], ["doas"], or nothing
    /// when already root. On Windows: nothing when elevated (administrator),
    /// else ["gsudo"] when it is installed, else nothing.
    pub root_cmd: Vec<String>,
    /// Pretty distro name from /etc/os-release ("macOS 15.1", "Windows 11").
    pub distro: String,
    /// openSUSE Tumbleweed upgrades with `zypper dup`.
    pub tumbleweed: bool,
}

impl Backends {
    pub fn detect() -> Self {
        let native = Native::detect();
        let aur_helper = if native == Some(Native::Pacman) {
            ["yay", "paru"].into_iter().find(|h| which(h)).map(str::to_string)
        } else {
            None
        };
        let root_cmd = root_cmd();
        let brew = brew::find();
        let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let field = |k: &str| {
            os.lines()
                .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
                .map(|v| v.trim_matches('"').to_string())
        };
        Backends {
            native,
            aur_helper,
            flatpak: which("flatpak"),
            snap: which("snap"),
            casks: cfg!(target_os = "macos") && brew.is_some(),
            brew,
            npm: npm::find(),
            pip: pip::find(),
            choco: choco::find(),
            checkupdates: which("checkupdates") && which("fakeroot"),
            root_cmd,
            distro: if cfg!(target_os = "macos") {
                format!("macOS {}", output("sw_vers", ["-productVersion"]).trim()).trim().to_string()
            } else if cfg!(windows) {
                windows_name(&output("cmd", ["/C", "ver"]))
            } else {
                field("NAME").unwrap_or_else(|| "Linux".into())
            },
            tumbleweed: field("ID").is_some_and(|id| id.contains("tumbleweed")),
        }
    }

    /// Is there anything at all we can manage?
    pub fn any(&self) -> bool {
        self.native.is_some()
            || self.flatpak
            || self.snap
            || self.brew.is_some()
            || self.npm
            || self.pip.is_some()
            || self.choco
    }

    /// argv that runs as root: `sudo` + `args` + `rest`.
    pub(crate) fn sudo(&self, args: &[&str], rest: impl IntoIterator<Item = String>) -> Vec<String> {
        self.root_cmd.iter().cloned().chain(argv(args, rest)).collect()
    }
}

/// Backends for tests: the given manager, yay, flatpak + snap, via sudo.
#[cfg(test)]
pub(crate) fn test_backends(native: Native) -> Backends {
    Backends {
        native: Some(native),
        aur_helper: (native == Native::Pacman).then(|| "yay".to_string()),
        flatpak: true,
        snap: true,
        brew: None,
        casks: false,
        npm: false,
        pip: None,
        choco: false,
        checkupdates: true,
        root_cmd: vec!["sudo".to_string()],
        distro: "Test".into(),
        tumbleweed: false,
    }
}

// ---- helpers shared by the modules ----------------------------------------

pub fn which(cmd: &str) -> bool {
    find_program(cmd).is_some()
}

/// File names to look for on PATH. Windows runs `name` as `name.exe`,
/// `name.cmd`... (PATHEXT); a bare `npm` next to `npm.cmd` is a shell
/// script for Git Bash and can't be run, so it is only used when `name`
/// already has one of those extensions.
fn program_names(cmd: &str, windows: bool, pathext: &str) -> Vec<String> {
    if !windows {
        return vec![cmd.to_string()];
    }
    let exts: Vec<&str> = pathext.split(';').map(str::trim).filter(|e| e.starts_with('.')).collect();
    let lower = cmd.to_ascii_lowercase();
    if exts.iter().any(|e| lower.ends_with(&e.to_ascii_lowercase())) {
        vec![cmd.to_string()]
    } else {
        exts.iter().map(|e| format!("{cmd}{}", e.to_ascii_lowercase())).collect()
    }
}

/// Full path of `cmd` on PATH (with its PATHEXT extension on Windows).
fn find_program(cmd: &str) -> Option<std::path::PathBuf> {
    let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    let names = program_names(cmd, cfg!(windows), &pathext);
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|d| names.iter().map(|n| d.join(n)).find(|f| f.is_file()))
}

/// What to start for `cmd`: the command itself on Unix. On Windows its
/// full path, because `Command` only adds `.exe` by itself and npm, pipx
/// and others are `.cmd` shims there; Rust runs those through cmd.exe with
/// safe quoting of the arguments.
pub fn program(cmd: &str) -> std::ffi::OsString {
    if cfg!(windows) && !cmd.contains(['/', '\\']) {
        if let Some(p) = find_program(cmd) {
            return p.into_os_string();
        }
    }
    cmd.into()
}

/// Is the app running as root (Unix) or elevated, i.e. "as administrator"
/// (Windows)? Asked once.
pub(crate) fn elevated() -> bool {
    static ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ELEVATED.get_or_init(|| {
        if cfg!(windows) {
            // An elevated token carries the High (or System) mandatory level.
            let groups = output("whoami", ["/groups"]);
            groups.contains("S-1-16-12288") || groups.contains("S-1-16-16384")
        } else {
            output("id", ["-u"]).trim() == "0"
        }
    })
}

/// The prefix that runs a command as root / administrator.
fn root_cmd() -> Vec<String> {
    if elevated() {
        Vec::new()
    } else if cfg!(windows) {
        // gsudo elevates in the same console, so the output stays visible.
        ["gsudo"].into_iter().filter(|c| which(c)).map(str::to_string).collect()
    } else if !which("sudo") && which("doas") {
        vec!["doas".to_string()]
    } else {
        vec!["sudo".to_string()]
    }
}

/// "Windows 11 (10.0.22631)" from `ver`: "Microsoft Windows [Version
/// 10.0.22631.4460]". Windows 11 still says 10.0; its builds start at 22000.
fn windows_name(ver: &str) -> String {
    let Some(v) = ver.split("Version").nth(1) else { return "Windows".into() };
    let v = v.trim().trim_end_matches(']').trim();
    let parts: Vec<&str> = v.split('.').collect();
    let build: u32 = parts.get(2).and_then(|b| b.parse().ok()).unwrap_or(0);
    let name = match parts.first().copied() {
        Some("10") if build >= 22000 => "Windows 11",
        Some("10") => "Windows 10",
        _ => "Windows",
    };
    match parts.get(..3) {
        Some(p) => format!("{name} ({})", p.join(".")),
        None => name.to_string(),
    }
}

/// One line of outside text (from package managers, registries, the
/// network) that can't control the terminal: see [`strip_controls`].
/// Newlines and tabs become spaces.
pub fn clean(s: &str) -> String {
    strip_controls(s, false)
}

/// `s` without anything a terminal would act on: escape sequences (CSI,
/// OSC, DCS, … in their ESC and one-character C1 forms) as a whole, and
/// every other C0 / C1 control and DEL. Newlines and tabs stay when
/// `keep_lines` (command output, parsed line by line).
pub(crate) fn strip_controls(s: &str, keep_lines: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let c = match (c, chars.peek()) {
            // ESC [ is the 7-bit form of CSI (U+009B), ESC ] of OSC (U+009D)…
            ('\x1b', Some(&n @ '@'..='_')) => {
                chars.next();
                char::from_u32(n as u32 + 0x40).unwrap_or('\u{80}')
            }
            // Other escapes: ESC, intermediates, one final character (ESC ( B).
            ('\x1b', _) => {
                while chars.next_if(|n| (' '..='/').contains(n)).is_some() {}
                chars.next_if(|n| ('0'..='~').contains(n));
                continue;
            }
            _ => c,
        };
        match c {
            '\n' | '\t' if keep_lines => out.push(c),
            '\n' | '\t' => out.push(' '),
            // CSI: parameters and intermediates, then one final character.
            '\u{9b}' => {
                while chars.next_if(|n| (' '..='?').contains(n)).is_some() {}
                chars.next_if(|n| ('@'..='~').contains(n));
            }
            // DCS, SOS, OSC, PM, APC: a string up to BEL or ST (or the end of the line).
            '\u{90}' | '\u{98}' | '\u{9d}' | '\u{9e}' | '\u{9f}' => {
                while chars.next_if(|n| !matches!(n, '\x07' | '\x1b' | '\u{9c}' | '\n')).is_some() {}
                if chars.next_if_eq(&'\x1b').is_some() {
                    chars.next_if_eq(&'\\');
                } else {
                    chars.next_if(|n| matches!(n, '\x07' | '\u{9c}'));
                }
            }
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// `s` as a URL query value: all but letters, digits and `-._~` is
/// percent-encoded (a bare `+` means a space, so `c++` would not be found).
pub(crate) fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// `args`, then `--` and the query: a word like `-git` is searched for
/// instead of being read as an option.
pub(crate) fn query_args<S: Into<String>>(args: &[&str], query: impl IntoIterator<Item = S>) -> Vec<String> {
    args.iter()
        .map(|a| a.to_string())
        .chain(["--".to_string()])
        .chain(query.into_iter().map(Into::into))
        .collect()
}

/// Escape regex characters so searches like "c++" work with tools that
/// take regular expressions (pacman -Ss, apt-cache search).
pub(crate) fn regex_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if ".^$*+?()[]{}|\\".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub(crate) fn lines_set(s: &str) -> HashSet<String> {
    s.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
}

pub(crate) fn argv(parts: &[&str], rest: impl IntoIterator<Item = String>) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).chain(rest).collect()
}

pub(crate) fn names(pkgs: &[Package]) -> Vec<String> {
    pkgs.iter().map(|p| p.name.clone()).collect()
}

/// Parse "Key : value" output (pacman, apt, dnf, zypper, xbps, snap).
/// Indented lines continue the previous value. Keys in `skip` are dropped
/// together with their continuation lines.
pub(crate) fn parse_kv(out: &str, skip: &[&str]) -> Vec<(String, String)> {
    let mut v = Vec::new();
    let mut skipping = false;
    for line in out.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with(char::is_whitespace) {
            if skipping {
                continue;
            }
            let t = line.trim();
            let t = t.strip_prefix(':').map(str::trim).unwrap_or(t);
            v.push((String::new(), if t == "." { String::new() } else { t.to_string() }));
            continue;
        }
        match line.split_once(':') {
            Some((k, val)) => {
                let k = k.trim();
                skipping = skip.iter().any(|s| s.eq_ignore_ascii_case(k));
                if !skipping {
                    v.push((k.to_string(), val.trim().to_string()));
                }
            }
            None => {
                skipping = false;
                v.push((String::new(), line.trim().to_string()));
            }
        }
    }
    v
}

/// Keep one entry per name (the last one: usually the newest version).
pub(crate) fn dedupe(pkgs: Vec<Package>) -> Vec<Package> {
    let mut out: Vec<Package> = Vec::with_capacity(pkgs.len());
    let mut index = std::collections::HashMap::new();
    for p in pkgs {
        match index.get(&p.name) {
            Some(&i) => out[i] = p,
            None => {
                index.insert(p.name.clone(), out.len());
                out.push(p);
            }
        }
    }
    out
}

// ---- public API used by the app -------------------------------------------

/// Sources that can be searched on this machine.
pub fn search_sources(b: &Backends) -> Vec<Source> {
    let mut s = Vec::new();
    if b.native.is_some() {
        s.push(Source::Repo);
    }
    if b.aur_helper.is_some() {
        s.push(Source::Aur);
    }
    if b.flatpak {
        s.push(Source::Flatpak);
    }
    if b.snap {
        s.push(Source::Snap);
    }
    if b.brew.is_some() {
        s.push(Source::Brew);
    }
    if b.choco {
        s.push(Source::Choco);
    }
    if b.npm {
        s.push(Source::Npm);
    }
    if b.pip.is_some() {
        s.push(Source::Pip);
    }
    s
}

/// Search a single source (each source runs on its own thread so fast
/// ones can be shown before slow ones finish).
pub fn search_source(b: &Backends, source: Source, query: &str) -> Vec<Package> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    match source {
        Source::Repo => match b.native {
            Some(n) => native!(n, search(b, query)),
            None => Vec::new(),
        },
        Source::Aur => pacman::aur_search(b, query),
        Source::Flatpak => flatpak::search(query),
        Source::Snap => snap::search(query),
        Source::Brew => brew::search(b, query),
        Source::Npm => npm::search(b, query),
        Source::Pip => pip::search(b, query),
        Source::Choco => choco::search(b, query),
    }
}

/// Apps of `category` from one source, to browse without a search query:
/// repo and Flatpak apps from the catalogs, snaps from the store sections.
pub fn browse_source(b: &Backends, catalog: &Catalog, source: Source, category: &str) -> Vec<Package> {
    let installed: HashSet<String> = match source {
        // pacman installs "repo/name": keep what the enabled repos really have.
        Source::Repo if b.native == Some(Native::Pacman) => {
            return pacman::in_sync(catalog.browse(source, category, &HashSet::new()))
        }
        // Not `installed()`: the Installed tab lists only what the user asked for.
        Source::Repo => match b.native {
            Some(n) => native!(n, installed_names()),
            None => HashSet::new(),
        },
        Source::Flatpak => flatpak::installed().into_iter().map(|p| p.name).collect(),
        Source::Snap => return snap::browse(appstream::snap_sections(category)),
        _ => return Vec::new(),
    };
    catalog.browse(source, category, &installed)
}

/// Rank merged results (all are kept, so the filters see past the cap).
pub fn sort_results(pkgs: &mut [Package], query: &str) {
    let q = query.trim().to_lowercase();
    pkgs.sort_by_cached_key(|p| rank(p, &q));
}

/// Lower is better: exact name, then prefix, then substring; distro repo
/// before flatpak / snap before AUR; shorter names first.
fn rank(p: &Package, q: &str) -> (u8, u8, usize, String) {
    let tier = |n: &str| {
        if n == q {
            0
        } else if n.starts_with(q) {
            1
        } else if n.contains(q) {
            2
        } else {
            3
        }
    };
    let name = p.name.to_lowercase();
    let display = p.display.to_lowercase();
    let src = match p.source {
        Source::Repo => 0,
        Source::Flatpak => 1,
        Source::Snap => 2,
        Source::Brew | Source::Choco => 3,
        Source::Aur => 4,
        // Language package managers: mostly libraries, so after app sources.
        Source::Npm | Source::Pip => 5,
    };
    (tier(&name).min(tier(&display)), src, name.len(), name)
}

/// Apps the user installed (explicitly, where the manager knows).
pub fn installed(b: &Backends) -> Vec<Package> {
    let mut pkgs = match b.native {
        Some(n) => native!(n, installed(b)),
        None => Vec::new(),
    };
    if b.brew.is_some() {
        pkgs.extend(brew::installed(b));
    }
    if b.flatpak {
        pkgs.extend(flatpak::installed());
    }
    if b.snap {
        pkgs.extend(snap::installed());
    }
    if b.choco {
        pkgs.extend(choco::installed(b));
    }
    if b.npm {
        pkgs.extend(npm::installed(b));
    }
    if b.pip.is_some() {
        pkgs.extend(pip::installed(b));
    }
    pkgs.sort_by_cached_key(|p| p.display.to_lowercase());
    pkgs
}

/// Full package information as (key, value) pairs. An empty key marks a
/// continuation line of the previous value. Known vulnerabilities come first.
pub fn details(b: &Backends, p: &Package) -> Vec<(String, String)> {
    let mut info = match p.source {
        Source::Repo => match b.native {
            Some(n) => native!(n, details(b, p)),
            None => Vec::new(),
        },
        Source::Aur => {
            let mut info = pacman::details(b, p);
            // Fetched even when the helper fails, so the check is never silently missing.
            info.insert(
                0,
                trust::aur_checksums(&p.name).unwrap_or_else(|| {
                    ("Checksums".into(), "? couldn't download the PKGBUILD to check".into())
                }),
            );
            info
        }
        Source::Flatpak => flatpak::details(p),
        Source::Snap => snap::details(p),
        Source::Brew => brew::details(b, p),
        Source::Npm => npm::details(b, p),
        Source::Pip => pip::details(b, p),
        Source::Choco => choco::details(b, p),
    };
    let vulns = vuln::rows(b, p, &info);
    info.splice(0..0, vulns);
    info
}

fn of_source(pkgs: &[Package], s: Source) -> Vec<Package> {
    pkgs.iter().filter(|p| p.source == s).cloned().collect()
}

/// Commands for the npm, pip and choco packages in `pkgs`: `f` gets each of
/// those sources that has packages, with its packages.
fn each_extra(pkgs: &[Package], f: impl Fn(Source, &[Package]) -> Cmds) -> Cmds {
    [Source::Choco, Source::Npm, Source::Pip]
        .into_iter()
        .map(|s| (s, of_source(pkgs, s)))
        .filter(|(_, p)| !p.is_empty())
        .flat_map(|(s, p)| f(s, &p))
        .collect()
}

fn split(pkgs: &[Package]) -> (Vec<Package>, Vec<Package>, Vec<Package>) {
    let of = |f: fn(Source) -> bool| pkgs.iter().filter(|p| f(p.source)).cloned().collect::<Vec<_>>();
    (of(|s| matches!(s, Source::Repo | Source::Aur)), of(|s| s == Source::Flatpak), of(|s| s == Source::Snap))
}

/// Commands that install all `pkgs`, grouped so each tool runs once.
pub fn install_cmds(b: &Backends, pkgs: &[Package]) -> Result<Cmds, String> {
    let (native_pkgs, flat, snaps) = split(pkgs);
    if pkgs.iter().any(|p| p.source == Source::Aur) && b.aur_helper.is_none() {
        return Err("No AUR helper (yay/paru) found".into());
    }
    if pkgs.iter().any(|p| p.source == Source::Npm) {
        if let Some(e) = npm::install_error() {
            return Err(e);
        }
    }
    if pkgs.iter().any(|p| p.source == Source::Choco) {
        if let Some(e) = choco::admin_error(b) {
            return Err(e);
        }
    }
    if b.pip == Some(pip::Tool::Pip)
        && pkgs.iter().any(|p| p.source == Source::Pip)
        && pip::externally_managed()
    {
        return Err("This system's Python is managed by the distro, so pip can't install apps. \
                    Install pipx (e.g. the python-pipx or pipx package) and TuxAppInstaller will use it."
            .into());
    }
    let mut cmds = Vec::new();
    if let (Some(n), false) = (b.native, native_pkgs.is_empty()) {
        cmds.extend(native!(n, install(b, &native_pkgs)));
    }
    cmds.extend(flatpak::install(&flat));
    cmds.extend(snap::install(b, &snaps));
    let formulae = of_source(pkgs, Source::Brew);
    if !formulae.is_empty() {
        cmds.extend(brew::install(b, &formulae));
    }
    cmds.extend(each_extra(pkgs, |s, p| match s {
        Source::Npm => npm::install(b, p),
        Source::Pip => pip::install(b, p),
        Source::Choco => choco::install(b, p),
        _ => Vec::new(),
    }));
    Ok(cmds)
}

/// What installing `pkgs` brings along, worked out without root. Failed
/// lookups are reported to the surrounding `within`.
pub fn deps(b: &Backends, pkgs: &[Package]) -> Deps {
    let (native_pkgs, flat, snaps) = split(pkgs);
    let mut d = match b.native {
        _ if native_pkgs.is_empty() => Deps::default(),
        Some(Native::Pacman) => pacman::deps(&native_pkgs),
        Some(Native::Apt) => apt::deps(&native_pkgs),
        Some(Native::Apk) => apk::deps(&native_pkgs),
        Some(Native::Xbps) => xbps::deps(&native_pkgs),
        // shortcut: dnf/yum/zypper refuse dry runs without root or differ between versions; list them once tested.
        Some(n) => Deps {
            note: Some(format!("{} lists the dependencies when it runs", n.name())),
            ..Deps::default()
        },
        None => Deps::default(),
    };
    let formulae = of_source(pkgs, Source::Brew);
    if !formulae.is_empty() {
        d.new.extend(brew::deps(b, &formulae));
    }
    let pip = if b.pip == Some(pip::Tool::Pipx) {
        "pipx keeps dependencies inside the app's own environment"
    } else {
        "pip installs the app's Python dependencies with it"
    };
    let notes: Vec<String> = d
        .note
        .take()
        .into_iter()
        .chain(
            [
                (!flat.is_empty(), "Flatpak installs the runtimes the app needs too"),
                (!snaps.is_empty(), "snaps bundle their dependencies"),
                (pkgs.iter().any(|p| p.source == Source::Npm), "npm keeps dependencies inside the package"),
                (pkgs.iter().any(|p| p.source == Source::Pip), pip),
                (
                    pkgs.iter().any(|p| p.source == Source::Choco),
                    "Chocolatey installs dependency packages as needed",
                ),
            ]
            .into_iter()
            .filter(|(has, _)| *has)
            .map(|(_, n)| n.to_string()),
        )
        .collect();
    d.note = (!notes.is_empty()).then(|| notes.join("\n"));
    d
}

/// `install_cmds`, but with the optional dependencies in `deps` installed
/// too (`optional`) or left out. The same commands when `optional` is the
/// package manager's default.
pub fn install_cmds_with(
    b: &Backends,
    pkgs: &[Package],
    deps: &Deps,
    optional: bool,
) -> Result<Cmds, String> {
    let mut cmds = install_cmds(b, pkgs)?;
    if optional == deps.optional_default || deps.optional.is_empty() {
        return Ok(cmds);
    }
    // Optional dependencies only come from the native manager, whose install command comes first.
    match (b.native, optional) {
        (Some(Native::Pacman), true) => {
            let names = deps.optional.iter().map(|(n, _)| n.clone());
            let cmd = match &b.aur_helper {
                Some(h) if pkgs.iter().any(|p| p.source == Source::Aur) => {
                    argv(&[h, "-S", "--asdeps", "--needed"], names)
                }
                _ => b.sudo(&["pacman", "-S", "--asdeps", "--needed"], names),
            };
            cmds.insert(1.min(cmds.len()), cmd);
        }
        (Some(Native::Apt), false) => {
            if let Some(i) = cmds.first().and_then(|c| c.iter().position(|a| a == "install")) {
                cmds[0].insert(i + 1, "--no-install-recommends".into());
            }
        }
        _ => {}
    }
    Ok(cmds)
}

/// Commands that remove all `pkgs`.
pub fn remove_cmds(b: &Backends, pkgs: &[Package]) -> Cmds {
    let (native_pkgs, flat, snaps) = split(pkgs);
    let mut cmds = Vec::new();
    if let (Some(n), false) = (b.native, native_pkgs.is_empty()) {
        cmds.extend(native!(n, remove(b, &native_pkgs)));
    }
    if !flat.is_empty() {
        cmds.push(argv(&["flatpak", "uninstall"], names(&flat)));
    }
    if !snaps.is_empty() {
        cmds.push(b.sudo(&["snap", "remove"], names(&snaps)));
    }
    let formulae = of_source(pkgs, Source::Brew);
    if !formulae.is_empty() {
        cmds.extend(brew::remove(b, &formulae));
    }
    cmds.extend(each_extra(pkgs, |s, p| match s {
        Source::Npm => npm::remove(b, p),
        Source::Pip => pip::remove(b, p),
        Source::Choco => choco::remove(b, p),
        _ => Vec::new(),
    }));
    cmds
}

/// Packages from one source that have a newer version available.
pub fn updates_source(b: &Backends, source: Source) -> Vec<Package> {
    match source {
        Source::Repo => match b.native {
            Some(n) => native!(n, updates(b)),
            None => Vec::new(),
        },
        Source::Aur => pacman::aur_updates(b),
        Source::Flatpak => flatpak::updates(),
        Source::Snap => snap::updates(),
        Source::Brew => brew::updates(b),
        Source::Npm => npm::updates(b),
        Source::Pip => pip::updates(b),
        Source::Choco => choco::updates(b),
    }
}

/// Commands that update `pkgs`, plus an optional note for the user.
pub fn update_cmds(b: &Backends, pkgs: &[Package]) -> (Cmds, Option<String>) {
    let (native_pkgs, flat, snaps) = split(pkgs);
    let mut cmds = Vec::new();
    let mut note = None;
    if let (Some(n), false) = (b.native, native_pkgs.is_empty()) {
        if n == Native::Pacman && native_pkgs.iter().any(|p| p.source == Source::Repo) {
            note = Some(
                "Arch can't update repo packages one at a time (partial upgrades break \
                 things), so this runs a full system update: every repo and AUR update \
                 gets installed."
                    .to_string(),
            );
        }
        cmds.extend(native!(n, update(b, &native_pkgs)));
    }
    if !flat.is_empty() {
        cmds.push(argv(&["flatpak", "update"], names(&flat)));
    }
    if !snaps.is_empty() {
        cmds.push(b.sudo(&["snap", "refresh"], names(&snaps)));
    }
    let formulae = of_source(pkgs, Source::Brew);
    if !formulae.is_empty() {
        cmds.extend(brew::update(b, &formulae));
    }
    cmds.extend(each_extra(pkgs, |s, p| match s {
        Source::Npm => npm::update(b, p),
        Source::Pip => pip::update(b, p),
        Source::Choco => choco::update(b, p),
        _ => Vec::new(),
    }));
    (cmds, note)
}

/// Update everything: system packages, Flatpak apps and snaps.
pub fn full_update_cmds(b: &Backends) -> Cmds {
    let mut cmds = match b.native {
        Some(n) => native!(n, full_update(b)),
        None => Vec::new(),
    };
    if b.flatpak {
        cmds.push(argv(&["flatpak", "update"], []));
    }
    if b.snap {
        cmds.push(b.sudo(&["snap", "refresh"], []));
    }
    if b.brew.is_some() {
        cmds.extend(brew::full_update(b));
    }
    if b.choco {
        cmds.extend(choco::full_update(b));
    }
    if b.npm {
        cmds.extend(npm::full_update(b));
    }
    if b.pip.is_some() {
        cmds.extend(pip::full_update(b));
    }
    cmds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_encode_keeps_plus_signs() {
        assert_eq!(url_encode("c++utilities-git"), "c%2B%2Butilities-git");
        assert_eq!(url_encode("notepad++"), "notepad%2B%2B");
        assert_eq!(url_encode("lib32-gcc_libs.1~x"), "lib32-gcc_libs.1~x");
        assert_eq!(url_encode("a b&c=d#é"), "a%20b%26c%3Dd%23%C3%A9");
    }

    /// Read-only, on a real system (#22, #23):
    /// `cargo test -- --ignored live_dash_queries_and_plus_names --nocapture`
    #[test]
    #[ignore]
    fn live_dash_queries_and_plus_names() {
        let b = Backends::detect();
        for q in ["-git", "-dev", "-q vim", "--help", "c++"] {
            for s in search_sources(&b) {
                let (found, errors) = within(None, || search_source(&b, s, q));
                println!("{s:?} {q:?}: {} results", found.len());
                assert!(errors.is_empty(), "{s:?} {q:?}: {errors:?}");
            }
        }
        let dash = if b.native == Some(Native::Pacman) { "-git" } else { "-dev" };
        let (found, _) = within(None, || search_source(&b, Source::Repo, dash));
        assert!(found.iter().any(|p| p.name.contains(dash)), "{dash}: {} results", found.len());
        if b.native == Some(Native::Pacman) {
            for name in ["c++utilities-git", "notepad++"] {
                let aur = Package::new(Source::Aur, "aur", name, "", "", false);
                let (info, errors) = within(None, || details(&b, &aur));
                let sums = info.iter().find(|(k, _)| k == "Checksums");
                println!("{name}: {sums:?}");
                assert!(errors.is_empty(), "{name}: {errors:?}");
                assert!(sums.is_some_and(|(_, v)| !v.starts_with('?')), "{name}: {sums:?}");
            }
        }
    }

    /// A query is always searched for, never read as an option (`-git`, `-q vim`).
    #[test]
    fn search_queries_are_never_options() {
        let q = "-git -q";
        let after_dashes = [
            ("pacman", pacman::search_args(q)),
            ("yay / paru", pacman::aur_search_args(q)),
            ("apt-cache", apt::search_args(q)),
            ("snap", snap::search_args(q)),
            ("flatpak", flatpak::search_args(q)),
            ("zypper", zypper::search_args(q)),
            ("yum", yum::search_args(q)),
            ("apk", apk::search_args(q)),
            ("npm", npm::search_args(q).map(String::from).to_vec()),
            ("brew", brew::search_args("--formula", true, q).into_iter().map(String::from).collect()),
            ("brew", brew::search_args("--cask", false, q).into_iter().map(String::from).collect()),
        ];
        for (tool, args) in after_dashes {
            let end =
                args.iter().position(|a| a == "--").unwrap_or_else(|| panic!("{tool}: no -- in {args:?}"));
            assert_eq!(args[end + 1..].join(" "), q, "{tool}: the query follows --: {args:?}");
            assert!(args[..end].iter().all(|a| !a.contains("git")), "{tool}: {args:?}");
        }
        assert_eq!(pacman::search_args("c++ -bin"), ["-Ss", "--", "c\\+\\+", "-bin"]);
        // xbps-query: the pattern is the value of -s.
        assert_eq!(xbps::search_args(q), ["-Rs", q]);
        // choco: leading dashes are dropped instead.
        assert_eq!(choco::search_term("-git  --q vim"), "git q vim");
        assert_eq!(choco::search_term("--"), "");
    }

    #[test]
    fn clean_drops_terminal_controls() {
        let cases = [
            ("a\u{1b}[1;31mred\u{1b}[0m", "ared"),
            // OSC 52 (write the clipboard), ended by BEL or by ST.
            ("x\u{1b}]52;c;cm0gLXJmIH4K\u{7}y", "xy"),
            ("x\u{1b}]0;title\u{1b}\\y", "xy"),
            // The one-character C1 forms of CSI, OSC and ST.
            ("\u{9b}31mz", "z"),
            ("\u{9d}0;title\u{9c}z", "z"),
            ("\u{1b}Pq#0;2\u{1b}\\ok", "ok"),
            ("a\u{1b}(Bb\u{1b}7c\u{1b}cd\u{1b}", "abcd"),
            ("a\u{7}b\u{8}c\rd\u{7f}e\0f\u{85}g", "abcdefg"),
            ("line1\nline2\ttab", "line1 line2 tab"),
            ("café ✓ 日本 [1] ~", "café ✓ 日本 [1] ~"),
        ];
        for (dirty, want) in cases {
            assert_eq!(clean(dirty), want, "{dirty:?}");
        }
        // Command output keeps its lines; an unterminated OSC ends with its line.
        assert_eq!(strip_controls("a\tb\r\n\u{1b}]0;x\nc \u{1b}[32mok\u{1b}[0m", true), "a\tb\n\nc ok");
    }

    fn pkg(source: Source, name: &str) -> Package {
        Package::new(source, "r", name, "1", "", false)
    }

    #[test]
    fn ranking_prefers_exact_then_prefix_then_repo() {
        let mut v = vec![
            pkg(Source::Aur, "firefox"),
            pkg(Source::Repo, "firefox-esr"),
            pkg(Source::Repo, "librewolf-firefox"),
            pkg(Source::Repo, "firefox"),
            pkg(Source::Flatpak, "firefox"),
        ];
        sort_results(&mut v, "Firefox");
        let order: Vec<(Source, &str)> = v.iter().map(|p| (p.source, p.name.as_str())).collect();
        assert_eq!(
            order,
            [
                (Source::Repo, "firefox"),
                (Source::Flatpak, "firefox"),
                (Source::Aur, "firefox"),
                (Source::Repo, "firefox-esr"),
                (Source::Repo, "librewolf-firefox"),
            ]
        );
    }

    #[test]
    fn dedupe_keeps_last() {
        let mut a = pkg(Source::Repo, "x");
        a.version = "1".into();
        let mut b = pkg(Source::Repo, "x");
        b.version = "2".into();
        let d = dedupe(vec![a, pkg(Source::Repo, "y"), b]);
        assert_eq!(d.len(), 2);
        assert_eq!((d[0].name.as_str(), d[0].version.as_str()), ("x", "2"));
    }

    #[test]
    fn parse_kv_skips_keys_with_their_continuations() {
        let kv =
            parse_kv("Name : foo\nDescription : one\n    two\nURL : https://x\n", &["Name", "Description"]);
        assert_eq!(kv, vec![("URL".to_string(), "https://x".to_string())]);
    }

    #[test]
    fn regex_is_escaped() {
        assert_eq!(regex_escape("c++"), "c\\+\\+");
    }

    #[test]
    fn root_prefix() {
        let mut b = test_backends(Native::Apt);
        assert_eq!(
            b.sudo(&["apt", "install"], ["vim".to_string()]),
            argv(&["sudo", "apt", "install", "vim"], [])
        );
        b.root_cmd = vec!["doas".into()];
        assert_eq!(b.sudo(&["apk", "add"], [])[0], "doas");
        b.root_cmd.clear();
        assert_eq!(b.sudo(&["apt", "update"], []), argv(&["apt", "update"], []));
    }

    #[test]
    fn mixed_install_runs_each_tool_once() {
        let b = test_backends(Native::Apt);
        let mut flat = pkg(Source::Flatpak, "org.x.App");
        flat.repo = "flathub".into();
        let pkgs = [pkg(Source::Repo, "vim"), flat, pkg(Source::Repo, "git"), pkg(Source::Snap, "firefox")];
        let cmds = install_cmds(&b, &pkgs).unwrap();
        assert_eq!(
            cmds,
            vec![
                argv(&["sudo", "apt", "install", "vim", "git"], []),
                argv(&["flatpak", "install", "flathub", "org.x.App"], []),
                argv(&["sudo", "snap", "install", "firefox"], []),
            ]
        );
    }

    #[test]
    fn optional_deps_change_install_commands() {
        let opt = |optional_default| Deps {
            optional: vec![("libnotify".into(), "Notification integration".into())],
            optional_default,
            ..Deps::default()
        };
        // pacman: off by default; on adds a second command, through yay when a target is AUR.
        let b = test_backends(Native::Pacman);
        let mut repo = pkg(Source::Repo, "firefox");
        repo.repo = "extra".into();
        let default = install_cmds(&b, std::slice::from_ref(&repo)).unwrap();
        assert_eq!(install_cmds_with(&b, std::slice::from_ref(&repo), &opt(false), false).unwrap(), default);
        let on = install_cmds_with(&b, std::slice::from_ref(&repo), &opt(false), true).unwrap();
        assert_eq!(
            on,
            vec![
                argv(&["sudo", "pacman", "-S", "--needed", "extra/firefox"], []),
                argv(&["sudo", "pacman", "-S", "--asdeps", "--needed", "libnotify"], []),
            ]
        );
        assert_eq!(
            auto_yes(&on)[1],
            argv(&["sudo", "pacman", "--noconfirm", "-S", "--asdeps", "--needed", "libnotify"], [])
        );
        let with_aur = [repo, pkg(Source::Aur, "google-chrome")];
        assert_eq!(
            install_cmds_with(&b, &with_aur, &opt(false), true).unwrap()[1],
            argv(&["yay", "-S", "--asdeps", "--needed", "libnotify"], [])
        );
        // apt: on by default (Recommends); off adds --no-install-recommends.
        let b = test_backends(Native::Apt);
        let pkgs = [pkg(Source::Repo, "vlc"), pkg(Source::Flatpak, "org.x.App")];
        assert_eq!(install_cmds_with(&b, &pkgs, &opt(true), true).unwrap(), install_cmds(&b, &pkgs).unwrap());
        let off = install_cmds_with(&b, &pkgs, &opt(true), false).unwrap();
        assert_eq!(off[0], argv(&["sudo", "apt", "install", "--no-install-recommends", "vlc"], []));
        assert_eq!(
            off[1],
            argv(&["flatpak", "install", "r", "org.x.App"], []),
            "only the apt command changes"
        );
        // Nothing optional: nothing changes.
        assert_eq!(
            install_cmds_with(&b, &pkgs, &Deps::default(), false).unwrap(),
            install_cmds(&b, &pkgs).unwrap()
        );
    }

    #[test]
    fn deps_notes_for_bundling_sources() {
        // No native packages: nothing runs, only notes.
        let d = deps(
            &test_backends(Native::Apt),
            &[pkg(Source::Flatpak, "org.x.App"), pkg(Source::Npm, "cowsay")],
        );
        assert!(d.new.is_empty() && d.optional.is_empty());
        assert_eq!(
            d.note.as_deref(),
            Some(
                "Flatpak installs the runtimes the app needs too\nnpm keeps dependencies inside the package"
            )
        );
    }

    #[test]
    fn aur_without_helper_is_an_error() {
        let mut b = test_backends(Native::Pacman);
        b.aur_helper = None;
        assert!(install_cmds(&b, &[pkg(Source::Aur, "yay-bin")]).is_err());
    }

    #[test]
    fn partial_upgrade_note_only_on_arch() {
        let up = Package::update(Source::Repo, "r", "vim", "1", "2");
        let (_, note) = update_cmds(&test_backends(Native::Pacman), std::slice::from_ref(&up));
        assert!(note.is_some());
        let (cmds, note) = update_cmds(&test_backends(Native::Dnf), &[up]);
        assert!(note.is_none());
        assert_eq!(cmds, vec![argv(&["sudo", "dnf", "upgrade", "vim"], [])]);
    }

    #[test]
    fn full_update_covers_everything() {
        let cmds = full_update_cmds(&test_backends(Native::Apt));
        assert_eq!(
            cmds,
            vec![
                argv(&["sudo", "apt", "update"], []),
                argv(&["sudo", "apt", "upgrade"], []),
                argv(&["flatpak", "update"], []),
                argv(&["sudo", "snap", "refresh"], []),
            ]
        );
    }

    #[test]
    fn program_names_use_pathext_on_windows() {
        assert_eq!(program_names("npm", false, ".EXE;.CMD"), ["npm"]);
        assert_eq!(
            program_names("npm", true, ".COM;.EXE;.BAT;.CMD"),
            ["npm.com", "npm.exe", "npm.bat", "npm.cmd"]
        );
        assert_eq!(program_names("choco.exe", true, ".EXE;.CMD"), ["choco.exe"]);
        assert_eq!(program_names("Setup.EXE", true, ".exe"), ["Setup.EXE"]);
    }

    #[test]
    fn windows_version_names() {
        assert_eq!(
            windows_name("\r\nMicrosoft Windows [Version 10.0.22631.4460]\r\n"),
            "Windows 11 (10.0.22631)"
        );
        assert_eq!(windows_name("Microsoft Windows [Version 10.0.19045.5131]"), "Windows 10 (10.0.19045)");
        assert_eq!(windows_name(""), "Windows");
    }

    /// Real npm and pipx/pip on this machine, through the same calls the app
    /// makes. Read-only: it builds install commands but never runs them.
    /// `cargo test -- --ignored live_npm_pip --nocapture`
    #[test]
    #[ignore]
    fn live_npm_pip() {
        let b = Backends::detect();
        for (source, query, name) in [(Source::Npm, "cowsay", "cowsay"), (Source::Pip, "httpie", "httpie")] {
            let (found, errors) = within(None, || search_source(&b, source, query));
            assert!(errors.is_empty(), "{source:?} search: {errors:?}");
            let p = found.iter().find(|p| p.name.eq_ignore_ascii_case(name)).expect("found by search");
            println!("{source:?} search {query}: {} results, {} {}", found.len(), p.name, p.version);
            // Typing a partial name must not show errors (PyPI 404s, npm no-matches).
            let (_, errors) = within(None, || search_source(&b, source, "zzqqxx-no-such-package"));
            assert!(errors.is_empty(), "{source:?} search for a missing name: {errors:?}");
            let (info, errors) = within(None, || details(&b, p));
            assert!(errors.is_empty() && !info.is_empty(), "{source:?} details: {errors:?} {info:?}");
            println!("{source:?} details: {info:?}");
            let (updates, errors) = within(None, || updates_source(&b, source));
            assert!(errors.is_empty(), "{source:?} updates: {errors:?}");
            println!(
                "{source:?} updates: {:?}",
                updates.iter().map(|u| (&u.name, &u.version, &u.new_version)).collect::<Vec<_>>()
            );
            println!("{source:?} install: {:?}", install_cmds(&b, std::slice::from_ref(p)));
            println!("{source:?} remove: {:?}", remove_cmds(&b, std::slice::from_ref(p)));
        }
        let (all, errors) = within(None, || installed(&b));
        assert!(errors.is_empty(), "installed: {errors:?}");
        for s in [Source::Npm, Source::Pip] {
            let mine: Vec<_> =
                all.iter().filter(|p| p.source == s).map(|p| format!("{} {}", p.name, p.version)).collect();
            println!("{s:?} installed: {mine:?}");
        }
        println!("full update: {:?}", full_update_cmds(&b));
    }

    /// The update check of every source on this machine, as the Updates tab
    /// runs it. Read-only. `cargo test -- --ignored live_updates --nocapture`
    #[test]
    #[ignore]
    fn live_updates() {
        let b = Backends::detect();
        println!("native: {:?}, checkupdates: {}", b.native, b.checkupdates);
        for s in search_sources(&b) {
            let (ups, errors) = within(None, || updates_source(&b, s));
            let ups: Vec<String> =
                ups.iter().map(|u| format!("{} {} -> {:?}", u.name, u.version, u.new_version)).collect();
            println!("{s:?}: {} updates {ups:?}", ups.len());
            assert!(errors.is_empty(), "{s:?} updates: {errors:?}");
        }
    }

    /// Real dependency lookup through the detected package manager for the
    /// repo packages in LIVE_DEPS ("aur/name" for AUR ones). Read-only: it
    /// builds the install commands but never runs them.
    /// `LIVE_DEPS="firefox aur/yay" cargo test -- --ignored live_deps --nocapture`
    #[test]
    #[ignore]
    fn live_deps() {
        let b = Backends::detect();
        let want = std::env::var("LIVE_DEPS").unwrap_or_else(|_| "vlc".into());
        let pkgs: Vec<Package> = want
            .split_whitespace()
            .map(|n| match n.strip_prefix("aur/") {
                Some(n) => Package::new(Source::Aur, "aur", n, "", "", false),
                None => {
                    let (found, errors) = within(None, || search_source(&b, Source::Repo, n));
                    assert!(errors.is_empty(), "search {n}: {errors:?}");
                    found.into_iter().find(|p| p.name == n).unwrap_or_else(|| panic!("{n} not found"))
                }
            })
            .collect();
        let start = std::time::Instant::now();
        let (d, errors) = within(None, || deps(&b, &pkgs));
        println!("{want}: looked up in {:?}", start.elapsed());
        assert!(errors.is_empty(), "deps: {errors:?}");
        let new: Vec<String> = d.new.iter().map(|p| format!("{} {}", p.name, p.version)).collect();
        println!("new ({}): {new:?}", new.len());
        println!("optional ({}, on by default: {}): {:?}", d.optional.len(), d.optional_default, d.optional);
        println!("note: {:?}", d.note);
        println!("default: {:?}", install_cmds_with(&b, &pkgs, &d, d.optional_default));
        println!("switched: {:?}", install_cmds_with(&b, &pkgs, &d, !d.optional_default));
    }

    /// Prints every repo app category browse lists, with its installed flag
    /// ("browse<TAB>name<TAB>1"), to compare with the package database
    /// (`dpkg-query -W` on apt).
    /// `cargo test -- --ignored live_browse_installed_flags --nocapture`
    #[test]
    #[ignore]
    fn live_browse_installed_flags() {
        let b = Backends::detect();
        let (cat, errors) = within(None, || load_catalog(&b));
        assert!(errors.is_empty(), "{errors:?}");
        for (category, _, _) in CATEGORIES {
            let (pkgs, errors) = within(None, || browse_source(&b, &cat, Source::Repo, category));
            assert!(errors.is_empty(), "{category}: {errors:?}");
            for p in pkgs {
                println!("browse\t{}\t{}", p.name, u8::from(p.installed));
            }
        }
    }

    /// Browses every category on Arch and checks the results against pacman,
    /// read-only: the install command we build, run as `pacman -Sp`, and
    /// the installed flags against `pacman -Qq`. Then runs real searches
    /// through the apps-only and category filters.
    /// `cargo test -- --ignored live_browse_pacman --nocapture`
    #[test]
    #[ignore]
    fn live_browse_pacman() {
        let b = Backends::detect();
        if b.native != Some(Native::Pacman) {
            return eprintln!("skipped: not pacman");
        }
        let start = std::time::Instant::now();
        let (cat, errors) = within(None, || load_catalog(&b));
        assert!(errors.is_empty(), "{errors:?}");
        println!("catalog read in {:?}, missing: {:?}", start.elapsed(), cat.missing);
        let all_installed = lines_set(&output("pacman", ["-Qq"]));
        for (category, _, _) in CATEGORIES {
            let start = std::time::Instant::now();
            let (pkgs, errors) = within(None, || browse_source(&b, &cat, Source::Repo, category));
            assert!(errors.is_empty(), "{category}: {errors:?}");
            if pkgs.is_empty() {
                println!("{category:<12}    0 apps");
                continue;
            }
            let cmd = install_cmds(&b, &pkgs).unwrap().remove(0);
            let ids = &cmd[cmd.iter().position(|a| a == "--needed").unwrap() + 1..];
            let args =
                ["-Sp", "--print-format", "%r/%n"].iter().map(|s| s.to_string()).chain(ids.iter().cloned());
            let (out, errors) = within(None, || output("pacman", args));
            let resolved = lines_set(&out);
            let missing: Vec<&String> = ids.iter().filter(|id| !resolved.contains(*id)).collect();
            assert!(errors.is_empty() && missing.is_empty(), "{category}: {errors:?} {missing:?}");
            let flagged: Vec<&str> = pkgs.iter().filter(|p| p.installed).map(|p| p.name.as_str()).collect();
            let wrong: Vec<&str> = pkgs
                .iter()
                .filter(|p| p.installed != all_installed.contains(&p.name))
                .map(|p| p.name.as_str())
                .collect();
            assert!(wrong.is_empty(), "{category}: wrong installed flag {wrong:?}");
            println!(
                "{category:<12} {:>4} of {:>4} catalog apps in {:?}, `pacman -Sp` resolves all {} ids ({}…); installed: {flagged:?}",
                pkgs.len(),
                cat.browse(Source::Repo, category, &HashSet::new()).len(),
                start.elapsed(),
                ids.len(),
                ids.iter().take(3).cloned().collect::<Vec<_>>().join(" ")
            );
        }
        if b.flatpak {
            let (apps, errors) = within(None, || browse_source(&b, &cat, Source::Flatpak, "Games"));
            let sample: Vec<String> =
                apps.iter().take(3).map(|p| format!("{}/{} {}", p.repo, p.name, p.display)).collect();
            println!("flatpak Games: {} apps {sample:?} {errors:?}", apps.len());
        }
        for q in ["editor", "game", "python"] {
            let (found, errors) = within(None, || search_source(&b, Source::Repo, q));
            assert!(errors.is_empty(), "{errors:?}");
            let apps: Vec<&Package> = found.iter().filter(|p| cat.is_app(p)).collect();
            let dropped: Vec<&str> =
                found.iter().filter(|p| !cat.is_app(p)).take(8).map(|p| p.name.as_str()).collect();
            let per_category: Vec<String> = CATEGORIES
                .iter()
                .map(|c| (c.0, found.iter().filter(|p| cat.categories(p).contains(&c.0)).count()))
                .filter(|(_, n)| *n > 0)
                .map(|(c, n)| format!("{c} {n}"))
                .collect();
            println!(
                "search {q:?}: {} results, apps only {} (drops e.g. {dropped:?}), with categories: {}",
                found.len(),
                apps.len(),
                per_category.join(", ")
            );
        }
    }

    /// Really installs, updates and removes an npm package, running the
    /// commands we build (with auto-answer on). Only for throwaway
    /// containers: needs LIVE_INSTALL=1.
    /// `LIVE_INSTALL=1 cargo test -- --ignored live_npm_install --nocapture`
    #[test]
    #[ignore]
    fn live_npm_install() {
        if std::env::var("LIVE_INSTALL").as_deref() != Ok("1") {
            eprintln!("skipped: set LIVE_INSTALL=1 (it installs packages)");
            return;
        }
        let run = |cmds: Cmds| {
            for c in auto_yes(&cmds) {
                println!("$ {}", c.join(" "));
                let st = std::process::Command::new(&c[0]).args(&c[1..]).status().unwrap();
                assert!(st.success(), "{c:?} failed: {st}");
            }
        };
        let npm_names = |b: &Backends| -> Vec<String> {
            let (all, errors) = within(None, || installed(b));
            assert!(errors.is_empty(), "installed: {errors:?}");
            all.into_iter()
                .filter(|p| p.source == Source::Npm)
                .map(|p| format!("{} {}", p.name, p.version))
                .collect()
        };
        let b = Backends::detect();
        assert!(b.npm, "npm not found");
        let before = npm_names(&b);
        println!("before: {before:?}");
        let cowsay = Package::new(Source::Npm, "npm", "cowsay", "", "", false);
        if let Some(e) = npm::install_error() {
            // Distro prefix without root: refused, and the distro's own
            // modules (npm itself…) are not offered for removal.
            println!("install refused: {e}");
            assert_eq!(install_cmds(&b, std::slice::from_ref(&cowsay)), Err(e));
            assert!(!before.iter().any(|p| p.starts_with("npm ")), "{before:?}");
            return;
        }

        // An old version, so there is an update to find.
        let mut old = Package::new(Source::Npm, "npm", "cowsay@1.5.0", "", "", false);
        run(install_cmds(&b, std::slice::from_ref(&old)).unwrap());
        old.name = "cowsay".into();
        let after = npm_names(&b);
        println!("after install: {after:?}");
        assert!(after.contains(&"cowsay 1.5.0".to_string()));

        let (ups, errors) = within(None, || updates_source(&b, Source::Npm));
        assert!(errors.is_empty(), "updates: {errors:?}");
        let up = ups.iter().find(|p| p.name == "cowsay").expect("cowsay update found");
        println!("update: {} {} -> {:?}", up.name, up.version, up.new_version);
        run(update_cmds(&b, std::slice::from_ref(up)).0);
        let after = npm_names(&b);
        println!("after update: {after:?}");
        assert!(after.iter().any(|p| p.starts_with("cowsay ") && p != "cowsay 1.5.0"));

        let (ups, _) = within(None, || updates_source(&b, Source::Npm));
        assert!(!ups.iter().any(|p| p.name == "cowsay"), "still outdated: {ups:?}");
        run(remove_cmds(&b, &[old]));
        let after = npm_names(&b);
        println!("after remove: {after:?}");
        assert!(!after.iter().any(|p| p.starts_with("cowsay ")));
    }
}
