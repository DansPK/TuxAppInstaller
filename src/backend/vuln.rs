//! Known security vulnerabilities, matched against the exact version: the
//! Arch security tracker for Arch repo packages, OSV.dev (api.osv.dev) for
//! Debian, Ubuntu, Alpine, Rocky Linux, AlmaLinux, openSUSE, npm and PyPI.
//! OSV gets package names and versions; `NO_VULN_CHECK=1` turns it all off.

use super::json::Json;
use super::*;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, OnceLock};

const OSV: &str = "https://api.osv.dev/v1";
const ARCH_TRACKER: &str = "https://security.archlinux.org/issues/all.json";
/// Debian / Ubuntu notices that bundle CVEs the same feed also lists one by one.
const NOTICES: [&str; 4] = ["USN-", "DSA-", "DLA-", "DTSA-"];
const OFF: &str = "off (NO_VULN_CHECK=1)";
const NO_ANSWER: &str = "? couldn't check: no answer from api.osv.dev (offline?)";
/// Vulnerabilities listed one by one in the details pane.
const MAX_ROWS: usize = 12;

/// What the check found for one package version.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// Known vulnerabilities in this version.
    pub count: usize,
    /// How many of them a newer version fixes (for an update: the update).
    pub fixed: usize,
    /// The version that fixes them, when it is one version. For an update:
    /// the update's version, also when it fixes none.
    pub fixed_in: Option<String>,
}

/// `Err` is the text to show instead: "? not checked: …", "? couldn't
/// check: …" or "off (NO_VULN_CHECK=1)". Never a ✓.
pub type Check = Result<Found, String>;

/// Cache key: the package, its version and the version an update brings.
pub fn key(p: &Package) -> String {
    format!("{}@{}>{}", p.key(), p.version, p.new_version.as_deref().unwrap_or(""))
}

/// A lookup that couldn't check (offline, timeout…): worth trying again,
/// unlike an answer or "not checked".
pub fn failed(c: &Check) -> bool {
    matches!(c, Err(e) if e.starts_with("? couldn't check"))
}

/// "2 known vulnerabilities, fixed in 3.0.13".
pub fn describe(f: &Found) -> String {
    let n = match f.count {
        1 => "1 known vulnerability".to_string(),
        n => format!("{n} known vulnerabilities"),
    };
    let at = f.fixed_in.as_deref().unwrap_or("a newer version");
    match f.fixed {
        0 if f.fixed_in.is_some() => format!("{n}, not fixed in {at}"),
        0 => format!("{n}, no fix released yet"),
        x if x == f.count => format!("{n}, fixed in {at}"),
        x => format!("{n}, {x} fixed in {at}"),
    }
}

/// The details pane's "Vulnerabilities" value: ✓ / ⚠ when a newer version
/// fixes something / plain (shown muted) when nothing is fixed yet.
fn summary(f: &Found) -> String {
    match (f.count, f.fixed) {
        (0, _) => "✓ no known vulnerabilities".into(),
        (_, 0) => describe(f),
        _ => format!("⚠ {}", describe(f)),
    }
}

fn off() -> bool {
    std::env::var_os("NO_VULN_CHECK").is_some_and(|v| v != "0")
}

enum Db {
    Arch,
    /// An OSV ecosystem: "npm", "PyPI", "Ubuntu:24.04:LTS"…
    Osv(String),
}

fn db(b: &Backends, p: &Package) -> Result<Db, String> {
    let none = |what: &str| Err(format!("? not checked: no vulnerability database for {what}"));
    match p.source {
        Source::Repo if b.native == Some(Native::Pacman) => Ok(Db::Arch),
        Source::Repo => distro_ecosystem().map(Db::Osv).map_or_else(|| none(&b.distro), Ok),
        Source::Npm => Ok(Db::Osv("npm".into())),
        Source::Pip => Ok(Db::Osv("PyPI".into())),
        Source::Aur => none("the AUR"),
        Source::Flatpak => none("Flatpak"),
        Source::Snap => none("Snap"),
        Source::Brew => none("Homebrew"),
        Source::Choco => none("Chocolatey"),
    }
}

fn distro_ecosystem() -> Option<String> {
    static ECO: OnceLock<Option<String>> = OnceLock::new();
    ECO.get_or_init(|| ecosystem(&std::fs::read_to_string("/etc/os-release").unwrap_or_default())).clone()
}

/// OSV's name for this distro release, from /etc/os-release. Fedora isn't
/// in OSV; SLE's names are per module, so it isn't mapped.
fn ecosystem(os_release: &str) -> Option<String> {
    let field = |k: &str| {
        os_release
            .lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .map(|v| v.trim().trim_matches('"'))
    };
    let ver = field("VERSION_ID").filter(|v| !v.is_empty())?;
    let major = ver.split('.').next().unwrap_or(ver);
    Some(match field("ID")? {
        "debian" => format!("Debian:{major}"),
        "ubuntu" if field("VERSION").unwrap_or_default().contains("LTS") => format!("Ubuntu:{ver}:LTS"),
        "ubuntu" => format!("Ubuntu:{ver}"),
        "alpine" => format!("Alpine:v{}", ver.split('.').take(2).collect::<Vec<_>>().join(".")),
        "rocky" => format!("Rocky Linux:{major}"),
        "almalinux" => format!("AlmaLinux:{major}"),
        "opensuse-leap" => format!("openSUSE:Leap {ver}"),
        "opensuse-tumbleweed" => "openSUSE:Tumbleweed".into(),
        _ => return None,
    })
}

// ---- batch check (lists and the confirm popup) -------------------------------

/// Check many packages at once: one download of the Arch tracker, one OSV
/// request per 500 packages (PyPI ones one by one). Results are in the
/// order of `pkgs`.
pub fn check(b: &Backends, pkgs: &[Package]) -> Vec<Check> {
    if off() {
        return vec![Err(OFF.into()); pkgs.len()];
    }
    let dbs: Vec<Result<Db, String>> = pkgs.iter().map(|p| db(b, p)).collect();
    let mut out: Vec<Check> =
        dbs.iter().map(|d| d.as_ref().map(|_| Found::default()).map_err(Clone::clone)).collect();
    if dbs.iter().any(Result::is_ok) && !which("curl") {
        return dbs.iter().zip(out).map(|(d, o)| d.as_ref().map_or(o, |_| Err(no_curl()))).collect();
    }

    if dbs.iter().any(|d| matches!(d, Ok(Db::Arch))) {
        let avgs = arch_tracker();
        for (i, p) in pkgs.iter().enumerate().filter(|(i, _)| matches!(dbs[*i], Ok(Db::Arch))) {
            out[i] = match &avgs {
                Some(a) => Ok(found(&arch_vulns(a, p), p)),
                None => Err(no_tracker()),
            };
        }
    }

    let osv: Vec<(usize, &str)> = dbs
        .iter()
        .enumerate()
        .filter_map(|(i, d)| match d {
            Ok(Db::Osv(e)) => Some((i, e.as_str())),
            _ => None,
        })
        .collect();
    if osv.is_empty() {
        return out;
    }
    let repo: Vec<&Package> =
        osv.iter().map(|(i, _)| &pkgs[*i]).filter(|p| p.source == Source::Repo).collect();
    let names = distro_ecosystem().map(|e| source_names(&e, &repo)).unwrap_or_default();
    let mut queries = Vec::new();
    let mut asked = Vec::new();
    for &(i, eco) in &osv {
        if eco == "PyPI" {
            // Its GHSA and PYSEC records of one vulnerability only name each
            // other in full records, so it is looked up one by one.
            out[i] = lookup(b, &pkgs[i]).map(|v| found(&v, &pkgs[i]));
            continue;
        }
        let (name, version, target) = osv_target(eco, &pkgs[i], &names);
        if version.is_empty() {
            out[i] = Err("? couldn't check: version unknown".into());
            continue;
        }
        queries.push(query_json(eco, &name, &version));
        queries.push(query_json(eco, &name, &target));
        asked.push(i);
    }
    let ids = if queries.is_empty() { Some(Vec::new()) } else { batch(&queries) };
    for (n, &i) in asked.iter().enumerate() {
        out[i] = match &ids {
            Some(ids) => {
                let (now, then) = (&ids[2 * n], &ids[2 * n + 1]);
                let fixed = now.iter().filter(|id| !then.contains(id)).count();
                Ok(Found { count: now.len(), fixed, fixed_in: pkgs[i].new_version.clone() })
            }
            None => Err(NO_ANSWER.into()),
        };
    }
    out
}

fn no_curl() -> String {
    "? couldn't check: curl is not installed".into()
}

fn no_tracker() -> String {
    "? couldn't check: couldn't download the Arch security tracker list".into()
}

// ---- details pane -------------------------------------------------------------

/// One known vulnerability, for the details pane.
#[derive(Debug, PartialEq)]
struct Vuln {
    id: String,
    /// The version that fixes it; None when no release (or not the update) does.
    fix: Option<String>,
    about: String,
}

/// The "Vulnerabilities" row and one row per vulnerability, for the
/// details pane. `info` are the package's other details (for its version).
pub fn rows(b: &Backends, p: &Package, info: &[(String, String)]) -> Vec<(String, String)> {
    let row = |v: String| ("Vulnerabilities".to_string(), v);
    let mut p = p.clone();
    if p.version.is_empty() {
        // apt and zypper search results have no version; their details do.
        let v = info.iter().find(|(k, _)| k == "Version").map(|(_, v)| v.clone());
        p.version = v.unwrap_or_default();
    }
    let vulns = match lookup(b, &p) {
        Ok(v) => v,
        Err(e) => return vec![row(e)],
    };
    let update = p.new_version.is_some();
    let mut rows = vec![row(summary(&found(&vulns, &p)))];
    for v in vulns.iter().take(MAX_ROWS) {
        let about = if v.about.is_empty() { String::new() } else { format!(": {}", v.about) };
        rows.push((
            String::new(),
            match &v.fix {
                Some(f) => format!("⚠ {} fixed in {f}{about}", v.id),
                None if update => format!("· {} not fixed by this update{about}", v.id),
                None => format!("· {} no fix yet{about}", v.id),
            },
        ));
    }
    if vulns.len() > MAX_ROWS {
        rows.push((String::new(), format!("· … and {} more", vulns.len() - MAX_ROWS)));
    }
    rows
}

fn lookup(b: &Backends, p: &Package) -> Result<Vec<Vuln>, String> {
    if off() {
        return Err(OFF.into());
    }
    let db = db(b, p)?;
    if !which("curl") {
        return Err(no_curl());
    }
    match db {
        Db::Arch => Ok(arch_vulns(&arch_tracker().ok_or_else(no_tracker)?, p)),
        Db::Osv(eco) => {
            let names = if p.source == Source::Repo { source_names(&eco, &[p]) } else { HashMap::new() };
            let (name, version, target) = osv_target(&eco, p, &names);
            if version.is_empty() {
                return Err("? couldn't check: version unknown".into());
            }
            let full = post("query", &query_json(&eco, &name, &version)).ok_or(NO_ANSWER)?;
            let still = batch(&[query_json(&eco, &name, &target)]).ok_or(NO_ANSWER)?;
            let update = p.new_version.as_deref();
            Ok(osv_vulns(
                &full,
                &eco,
                &name,
                &version,
                still.first().map(Vec::as_slice).unwrap_or_default(),
                update,
            ))
        }
    }
}

/// Totals for the vulnerabilities of `p`.
fn found(vulns: &[Vuln], p: &Package) -> Found {
    let fixes: Vec<&String> = vulns.iter().filter_map(|v| v.fix.as_ref()).collect();
    let one = fixes.first().filter(|f| fixes.iter().all(|g| g == *f)).map(|f| f.to_string());
    Found { count: vulns.len(), fixed: fixes.len(), fixed_in: p.new_version.clone().or(one) }
}

/// The vulnerabilities in a full `/v1/query` answer. `still` are the IDs
/// that also affect the newest version (or the update): no fix for those.
fn osv_vulns(
    json: &Json,
    eco: &str,
    name: &str,
    version: &str,
    still: &[String],
    update: Option<&str>,
) -> Vec<Vuln> {
    let mut seen = HashSet::new();
    let mut vulns = Vec::new();
    for v in json.get("vulns").and_then(Json::array).unwrap_or_default() {
        let Some(id) = v.get("id").and_then(Json::text) else { continue };
        if NOTICES.iter().any(|n| id.starts_with(n)) || seen.contains(id) {
            continue;
        }
        // GHSA and PYSEC records of one PyPI vulnerability name each other.
        seen.extend(
            v.get("aliases")
                .and_then(Json::array)
                .unwrap_or_default()
                .iter()
                .filter_map(Json::text)
                .map(String::from),
        );
        seen.insert(id.to_string());
        let fix = (!still.iter().any(|s| s == id)).then(|| {
            first_fix(v, eco, name, version)
                .or(update.map(String::from))
                .unwrap_or_else(|| "a newer version".into())
        });
        vulns.push(Vuln { id: id.to_string(), fix, about: about(v) });
    }
    vulns.sort_by_key(|v| v.fix.is_none());
    vulns
}

/// The lowest "fixed" version above `version` in the record's ranges for
/// this package. shortcut: alpm's vercmp stands in for every ecosystem's
/// ordering; it only picks the version shown, not whether a fix exists.
fn first_fix(v: &Json, eco: &str, name: &str, version: &str) -> Option<String> {
    let affected = v.get("affected").and_then(Json::array).unwrap_or_default();
    affected
        .iter()
        .filter(|a| {
            let pkg = a.get("package");
            pkg.and_then(|p| p.get("ecosystem")).and_then(Json::text) == Some(eco)
                && pkg.and_then(|p| p.get("name")).and_then(Json::text) == Some(name)
        })
        .flat_map(|a| a.get("ranges").and_then(Json::array).unwrap_or_default())
        .flat_map(|r| r.get("events").and_then(Json::array).unwrap_or_default())
        .filter_map(|e| e.get("fixed").and_then(Json::text))
        .filter(|f| vercmp(f, version) == Ordering::Greater)
        .min_by(|a, b| vercmp(a, b))
        .map(String::from)
}

/// A short description: the summary, or the first sentence of the details.
fn about(v: &Json) -> String {
    let text = v.get("summary").and_then(Json::text).or_else(|| v.get("details").and_then(Json::text));
    let text = text.unwrap_or_default();
    let first = text.lines().next().unwrap_or_default();
    let first = first.split(". ").next().unwrap_or(first);
    // Ubuntu's placeholder and OpenSSL's heading say nothing.
    let first = first.trim().trim_start_matches("Issue summary:").trim().replace("[Unknown description]", "");
    if first.chars().count() > 72 {
        format!("{}…", first.chars().take(71).collect::<String>())
    } else {
        first
    }
}

// ---- OSV requests ---------------------------------------------------------------

/// A version newer than any real one, to find the vulnerabilities that no
/// release fixes yet.
fn newest(eco: &str) -> &'static str {
    match eco {
        "npm" => "99999.0.0",
        "PyPI" => "99999",
        e if e.starts_with("Alpine") => "99999",
        // dpkg and rpm: epoch 99999.
        _ => "99999:99999",
    }
}

/// (name, version, target) to ask OSV about: the source package for
/// Debian, Ubuntu and Alpine; target is the update's version, else
/// [`newest`].
fn osv_target(eco: &str, p: &Package, names: &HashMap<String, (String, String)>) -> (String, String, String) {
    let deb = eco.starts_with("Debian") || eco.starts_with("Ubuntu");
    let (name, version) = match names.get(&p.name) {
        Some((n, v)) if deb => (n.clone(), v.clone()),
        Some((n, _)) => (n.clone(), p.version.clone()),
        None => (p.name.clone(), p.version.clone()),
    };
    let target = match &p.new_version {
        // shortcut: assumes the new source version is the binary one minus a
        // binNMU suffix; true unless a binary is versioned apart from its source.
        Some(new) if deb => strip_binnmu(new).to_string(),
        Some(new) => new.clone(),
        None => newest(eco).to_string(),
    };
    let version = match &p.new_version {
        Some(new) => with_epoch(&version, new),
        None => version,
    };
    (name, version, target)
}

/// "2.36-9+deb12u4+b1" -> "2.36-9+deb12u4": a binNMU rebuilds the binary
/// without changing the source.
fn strip_binnmu(v: &str) -> &str {
    match v.rsplit_once("+b") {
        Some((head, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => v,
    }
}

/// shortcut: `rpm -qa` versions (the current one in dnf's update list) have
/// no epoch while dnf's new ones do; borrow the new one's, as epochs almost
/// never change.
fn with_epoch(old: &str, new: &str) -> String {
    match new.split_once(':') {
        Some((e, _)) if !old.contains(':') && !e.is_empty() && e.bytes().all(|b| b.is_ascii_digit()) => {
            format!("{e}:{old}")
        }
        _ => old.to_string(),
    }
}

/// Debian, Ubuntu and Alpine advisories name the source package: binary
/// name -> (source name, source version).
fn source_names(eco: &str, pkgs: &[&Package]) -> HashMap<String, (String, String)> {
    let names = |installed: Option<bool>| -> Vec<String> {
        pkgs.iter().filter(|p| installed.map_or(true, |i| p.installed == i)).map(|p| p.name.clone()).collect()
    };
    let mut map = HashMap::new();
    if eco.starts_with("Debian") || eco.starts_with("Ubuntu") {
        let installed = names(Some(true));
        if !installed.is_empty() {
            let fmt = "-f=${Package}\t${source:Package}\t${source:Version}\n".to_string();
            map.extend(parse_dpkg_sources(&output("dpkg-query", argv(&["-W", &fmt], installed))));
        }
        let other = names(Some(false));
        if !other.is_empty() {
            map.extend(parse_apt_show(&output("apt-cache", argv(&["show", "--no-all-versions"], other))));
        }
    } else if eco.starts_with("Alpine") {
        let all = names(None);
        if !all.is_empty() {
            map.extend(parse_apk_origins(&output("apk", argv(&["list"], all))));
        }
    }
    map
}

/// `dpkg-query -W -f '${Package}\t${source:Package}\t${source:Version}\n'`.
fn parse_dpkg_sources(out: &str) -> HashMap<String, (String, String)> {
    out.lines()
        .filter_map(|l| {
            let mut f = l.split('\t').map(str::trim);
            let (name, src, ver) = (f.next()?, f.next()?, f.next()?);
            (!name.is_empty() && !src.is_empty() && !ver.is_empty())
                .then(|| (name.to_string(), (src.to_string(), ver.to_string())))
        })
        .collect()
}

/// `apt-cache show --no-all-versions`: "Source: dotnet10 (10.0.115-…)" when
/// the source version differs, "Source: glibc", or no Source at all.
fn parse_apt_show(out: &str) -> HashMap<String, (String, String)> {
    let mut map = HashMap::new();
    for block in out.split("\n\n") {
        let field = |k: &str| block.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(':')).map(str::trim);
        let (Some(name), Some(ver)) = (field("Package"), field("Version")) else { continue };
        let (src, src_ver) = match field("Source") {
            Some(s) => match s.split_once(' ') {
                Some((s, v)) => (s, v.trim().trim_start_matches('(').trim_end_matches(')')),
                None => (s, ver),
            },
            None => (name, ver),
        };
        map.entry(name.to_string()).or_insert((src.to_string(), src_ver.to_string()));
    }
    map
}

/// `apk list`: "libcrypto3-3.3.2-r0 x86_64 {openssl} (Apache-2.0) [installed]".
fn parse_apk_origins(out: &str) -> HashMap<String, (String, String)> {
    out.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (name, ver) = super::apk::split_pkgver(f.next()?);
            let origin = f.nth(1)?.strip_prefix('{')?.strip_suffix('}')?;
            Some((name, (origin.to_string(), ver)))
        })
        .collect()
}

fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn query_json(eco: &str, name: &str, version: &str) -> String {
    format!(
        r#"{{"package":{{"name":{},"ecosystem":{}}},"version":{}}}"#,
        json_string(name),
        json_string(eco),
        json_string(version)
    )
}

/// POST `body` to the OSV API. The body goes through a file, not the
/// command line, which is short on Windows.
fn post(path: &str, body: &str) -> Option<Json> {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, AtomicOrdering::SeqCst);
    let file = std::env::temp_dir().join(format!("osv-query-{}-{n}.json", std::process::id()));
    post_via(&file, path, body)
}

/// [`post`] through `file`. The name is predictable and /tmp is shared:
/// `create_new` refuses a path that exists (a planted symlink too), so
/// nothing but a new file of our own is ever written or removed.
fn post_via(file: &std::path::Path, path: &str, body: &str) -> Option<Json> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(file).ok()?;
    let written = f.write_all(body.as_bytes()).is_ok();
    drop(f);
    let (data, url) = (format!("@{}", file.display()), format!("{OSV}/{path}"));
    let out = if written {
        output(
            "curl",
            [
                "-fsS",
                "--max-time",
                "20",
                "-H",
                "Content-Type: application/json",
                "--data-binary",
                &data,
                &url,
            ],
        )
    } else {
        String::new()
    };
    let _ = std::fs::remove_file(file);
    Json::parse(&out)
}

/// The IDs affecting each query, in order (at most 1000 queries per request).
fn batch(queries: &[String]) -> Option<Vec<Vec<String>>> {
    let mut all = Vec::new();
    for chunk in queries.chunks(1000) {
        let json = post("querybatch", &format!(r#"{{"queries":[{}]}}"#, chunk.join(",")))?;
        all.extend(parse_batch(&json, chunk.len())?);
    }
    Some(all)
}

/// shortcut: counts only the first page of IDs; OSV pages a query past
/// ~1000 vulnerabilities (old kernels), and those get flagged anyway.
fn parse_batch(json: &Json, n: usize) -> Option<Vec<Vec<String>>> {
    let results = json.get("results")?.array()?;
    let ids = |r: &Json| -> Vec<String> {
        let vulns = r.get("vulns").and_then(Json::array).unwrap_or_default();
        let ids = vulns.iter().filter_map(|v| v.get("id")?.text());
        ids.filter(|id| !NOTICES.iter().any(|n| id.starts_with(n))).map(String::from).collect()
    };
    (results.len() == n).then(|| results.iter().map(ids).collect())
}

// ---- Arch security tracker ------------------------------------------------------

/// One AVG (Arch Vulnerability Group) of the tracker.
#[derive(Debug)]
struct Avg {
    id: String,
    packages: Vec<String>,
    status: String,
    severity: String,
    kind: String,
    fixed: Option<String>,
    issues: Vec<String>,
}

/// The tracker's list, downloaded once per run (retried while it fails).
fn arch_tracker() -> Option<Arc<Vec<Avg>>> {
    static CACHE: Mutex<Option<Arc<Vec<Avg>>>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.is_none() {
        *cache = parse_arch(&output("curl", ["-fsSL", "--max-time", "20", ARCH_TRACKER])).map(Arc::new);
    }
    cache.clone()
}

fn parse_arch(text: &str) -> Option<Vec<Avg>> {
    let strs = |j: Option<&Json>| -> Vec<String> {
        j.and_then(Json::array).unwrap_or_default().iter().filter_map(Json::text).map(String::from).collect()
    };
    let list = Json::parse(text)?;
    let avgs = list.array()?.iter().filter_map(|e| {
        let s = |k: &str| e.get(k).and_then(Json::text).map(String::from);
        Some(Avg {
            id: s("name")?,
            packages: strs(e.get("packages")),
            status: s("status").unwrap_or_default(),
            severity: s("severity").unwrap_or_default(),
            kind: s("type").unwrap_or_default(),
            fixed: s("fixed"),
            issues: strs(e.get("issues")),
        })
    });
    Some(avgs.collect())
}

/// Groups that affect `p`: not "Not affected", and no fix yet or `p` older
/// than the fix. For an update, only fixes the update reaches count.
fn arch_vulns(avgs: &[Avg], p: &Package) -> Vec<Vuln> {
    let mut vulns: Vec<Vuln> =
        avgs.iter()
            .filter(|a| a.status != "Not affected" && a.packages.contains(&p.name))
            .filter(|a| a.fixed.as_deref().map_or(true, |f| vercmp(&p.version, f) == Ordering::Less))
            .map(|a| {
                let fix = a.fixed.clone().filter(|f| {
                    p.new_version.as_deref().map_or(true, |new| vercmp(new, f) != Ordering::Less)
                });
                let cves = match a.issues.as_slice() {
                    [] => String::new(),
                    [one] => one.clone(),
                    [first, rest @ ..] => format!("{first} +{} more", rest.len()),
                };
                let what = [&a.severity, &a.kind].into_iter().filter(|s| !s.eq_ignore_ascii_case("unknown"));
                let what = what.map(String::as_str).collect::<Vec<_>>().join(" ");
                let about = match (what.is_empty(), cves.is_empty()) {
                    (true, _) => cves,
                    (false, true) => what,
                    (false, false) => format!("{what} ({cves})"),
                };
                Vuln { id: a.id.clone(), fix, about }
            })
            .collect();
    vulns.sort_by_key(|v| v.fix.is_none());
    vulns
}

/// alpm's version order (pacman's `vercmp`): `[epoch:]version[-release]`;
/// the release only counts when both have one.
pub(crate) fn vercmp(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let (e1, v1, r1) = parse_evr(a);
    let (e2, v2, r2) = parse_evr(b);
    rpmvercmp(e1, e2).then_with(|| rpmvercmp(v1, v2)).then_with(|| match (r1, r2) {
        (Some(x), Some(y)) => rpmvercmp(x, y),
        _ => Ordering::Equal,
    })
}

fn parse_evr(s: &str) -> (&str, &str, Option<&str>) {
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    let (epoch, rest) = match s[digits..].strip_prefix(':') {
        Some(rest) => (if digits == 0 { "0" } else { &s[..digits] }, rest),
        None => ("0", s),
    };
    match rest.rsplit_once('-') {
        Some((v, r)) => (epoch, v, Some(r)),
        None => (epoch, rest, None),
    }
}

/// A port of alpm's `rpmvercmp`: compare digit and letter segments in turn;
/// numbers by value, letters as text, letters older than numbers.
fn rpmvercmp(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j, mut p1, mut p2) = (0, 0, 0, 0);
    while i < a.len() && j < b.len() {
        while i < a.len() && !a[i].is_ascii_alphanumeric() {
            i += 1;
        }
        while j < b.len() && !b[j].is_ascii_alphanumeric() {
            j += 1;
        }
        if i >= a.len() || j >= b.len() {
            break;
        }
        // Different separator lengths decide it.
        if i - p1 != j - p2 {
            return (i - p1).cmp(&(j - p2));
        }
        let num = a[i].is_ascii_digit();
        let same = |c: u8| if num { c.is_ascii_digit() } else { c.is_ascii_alphabetic() };
        p1 = i + a[i..].iter().take_while(|&&c| same(c)).count();
        p2 = j + b[j..].iter().take_while(|&&c| same(c)).count();
        if j == p2 {
            // b has the other kind of segment here: a number beats letters.
            return if num { Ordering::Greater } else { Ordering::Less };
        }
        let (mut s1, mut s2) = (&a[i..p1], &b[j..p2]);
        if num {
            while s1.first() == Some(&b'0') {
                s1 = &s1[1..];
            }
            while s2.first() == Some(&b'0') {
                s2 = &s2[1..];
            }
            if s1.len() != s2.len() {
                return s1.len().cmp(&s2.len());
            }
        }
        if s1 != s2 {
            return s1.cmp(s2);
        }
        (i, j) = (p1, p2);
    }
    if i >= a.len() && j >= b.len() {
        return Ordering::Equal;
    }
    // A leftover letter segment never beats nothing: "1.0a" < "1.0" < "1.0.1".
    if (i >= a.len() && !b.get(j).is_some_and(u8::is_ascii_alphabetic))
        || a.get(i).is_some_and(u8::is_ascii_alphabetic)
    {
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vercmp_matches_pacman() {
        // From pacman's test/util/vercmptest.sh.
        let cases = [
            ("1.5.0", "1.5.0", 0),
            ("1.5.1", "1.5.0", 1),
            ("1.5.1", "1.5", 1),
            ("1.5.0-1", "1.5.0-1", 0),
            ("1.5.0-1", "1.5.0-2", -1),
            ("1.5.0-1", "1.5.1-1", -1),
            ("1.5.0-2", "1.5.1-1", -1),
            ("1.5-1", "1.5.1-1", -1),
            ("1.5-2", "1.5.1-1", -1),
            ("1.5-2", "1.5.1-2", -1),
            ("1.5", "1.5-1", 0),
            ("1.5-1", "1.5", 0),
            ("1.1-1", "1.1", 0),
            ("1.0-1", "1.1", -1),
            ("1.1-1", "1.0", 1),
            ("1.5b-1", "1.5-1", -1),
            ("1.5b", "1.5", -1),
            ("1.5b-1", "1.5", -1),
            ("1.5b", "1.5.1", -1),
            ("1.0a", "1.0alpha", -1),
            ("1.0alpha", "1.0b", -1),
            ("1.0b", "1.0beta", -1),
            ("1.0beta", "1.0rc", -1),
            ("1.0rc", "1.0", -1),
            ("1.5.a", "1.5", 1),
            ("1.5.b", "1.5.a", 1),
            ("1.5.1", "1.5.b", 1),
            ("1.5.b-1", "1.5.b", 0),
            ("1.5-1", "1.5.b", -1),
            ("2.0", "2_0", 0),
            ("2.0_a", "2_0.a", 0),
            ("2.0a", "2.0.a", -1),
            ("2___a", "2_a", 1),
            ("0:1.0", "0:1.0", 0),
            ("0:1.0", "0:1.1", -1),
            ("1:1.0", "0:1.0", 1),
            ("1:1.0", "0:1.1", 1),
            ("1:1.0", "2:1.1", -1),
            ("1:1.0", "0:1.0-1", 1),
            ("1:1.0-1", "0:1.1-1", 1),
            ("0:1.0", "1.0", 0),
            ("0:1.1", "1.0", 1),
            ("0:1.1", "1.1", 0),
            ("1.0", "0:1.1", -1),
            ("1:1.0", "1.0", 1),
            ("1:1.1", "1.1", 1),
            ("1.1", "1:1.1", -1),
            // Real tracker pairs.
            ("9.0.1224-1", "9.0.1225-1", -1),
            ("2:9.1.0-1", "9.0.1225-1", 1),
            ("3.5.5-1", "3.5.10-1", -1),
        ];
        for (a, b, want) in cases {
            assert_eq!(vercmp(a, b), want.cmp(&0), "vercmp({a}, {b})");
            assert_eq!(vercmp(b, a), 0.cmp(&want), "vercmp({b}, {a})");
        }
    }

    #[test]
    fn ecosystems_from_os_release() {
        let ubuntu = "PRETTY_NAME=\"Ubuntu 26.04.1 LTS\"\nNAME=\"Ubuntu\"\nVERSION_ID=\"26.04\"\n\
                      VERSION=\"26.04.1 LTS (Resolute Raccoon)\"\nVERSION_CODENAME=resolute\nID=ubuntu\n\
                      ID_LIKE=debian\n";
        assert_eq!(ecosystem(ubuntu).as_deref(), Some("Ubuntu:26.04:LTS"));
        let interim = "VERSION_ID=\"25.10\"\nVERSION=\"25.10 (Questing Quokka)\"\nID=ubuntu\n";
        assert_eq!(ecosystem(interim).as_deref(), Some("Ubuntu:25.10"));
        let debian = "PRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nVERSION_ID=\"12\"\nID=debian\n";
        assert_eq!(ecosystem(debian).as_deref(), Some("Debian:12"));
        assert_eq!(ecosystem("ID=alpine\nVERSION_ID=3.20.3\n").as_deref(), Some("Alpine:v3.20"));
        assert_eq!(ecosystem("ID=\"rocky\"\nVERSION_ID=\"9.4\"\n").as_deref(), Some("Rocky Linux:9"));
        assert_eq!(ecosystem("ID=\"almalinux\"\nVERSION_ID=\"9.5\"\n").as_deref(), Some("AlmaLinux:9"));
        assert_eq!(
            ecosystem("ID=\"opensuse-leap\"\nVERSION_ID=\"15.6\"\n").as_deref(),
            Some("openSUSE:Leap 15.6")
        );
        let tw = "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\nVERSION_ID=\"20241211\"\n";
        assert_eq!(ecosystem(tw).as_deref(), Some("openSUSE:Tumbleweed"));
        // Not in OSV: Fedora; Debian testing has no VERSION_ID.
        assert_eq!(ecosystem("ID=fedora\nVERSION_ID=41\n"), None);
        assert_eq!(ecosystem("PRETTY_NAME=\"Debian GNU/Linux trixie/sid\"\nID=debian\n"), None);
    }

    #[test]
    fn debian_source_packages() {
        // Real dpkg-query and apt-cache output (Ubuntu 26.04).
        let dpkg = "alacritty\trust-alacritty\t0.16.1-2ubuntu1\n\
                    coreutils\tcoreutils-from\t0.0.0~ubuntu25\n\
                    libc6\tglibc\t2.43-2ubuntu2.7\n\
                    openssl\topenssl\t3.5.5-1ubuntu3.7\n";
        let m = parse_dpkg_sources(dpkg);
        assert_eq!(m["libc6"], ("glibc".into(), "2.43-2ubuntu2.7".into()));
        assert_eq!(m["openssl"], ("openssl".into(), "3.5.5-1ubuntu3.7".into()));

        let show = "Package: libc6-dev\nArchitecture: amd64\nSource: glibc\nVersion: 2.43-2ubuntu2.7\n\n\
                    Package: nginx\nVersion: 1.28.3-2ubuntu1.14\nPackage-Type: deb\n\n\
                    Package: aspnetcore-runtime-10.0\nSource: dotnet10 (10.0.115-10.0.15-0ubuntu1~26.04.1)\n\
                    Version: 10.0.15-0ubuntu1~26.04.1\n";
        let m = parse_apt_show(show);
        assert_eq!(m["libc6-dev"], ("glibc".into(), "2.43-2ubuntu2.7".into()));
        assert_eq!(m["nginx"], ("nginx".into(), "1.28.3-2ubuntu1.14".into()));
        assert_eq!(
            m["aspnetcore-runtime-10.0"],
            ("dotnet10".into(), "10.0.115-10.0.15-0ubuntu1~26.04.1".into())
        );

        // The target of an update: the new binary version as a source version.
        let up =
            Package::update(Source::Repo, "resolute-updates", "libc6", "2.43-2ubuntu2.7", "2.43-2ubuntu2.8");
        let names = parse_dpkg_sources(dpkg);
        assert_eq!(
            osv_target("Ubuntu:26.04:LTS", &up, &names),
            ("glibc".into(), "2.43-2ubuntu2.7".into(), "2.43-2ubuntu2.8".into())
        );
        assert_eq!(strip_binnmu("2.36-9+deb12u4+b1"), "2.36-9+deb12u4");
        assert_eq!(strip_binnmu("1.0+bzr12"), "1.0+bzr12");
        // Not an update: compared with a version no release reaches.
        let npm = Package::new(Source::Npm, "npm", "minimist", "1.2.5", "", true);
        assert_eq!(osv_target("npm", &npm, &names).2, "99999.0.0");
    }

    #[test]
    fn rpm_epoch_and_apk_origins() {
        assert_eq!(with_epoch("3.0.7-27.el9", "1:3.0.7-28.el9"), "1:3.0.7-27.el9");
        assert_eq!(with_epoch("1:3.0.7-27.el9", "1:3.0.7-28.el9"), "1:3.0.7-27.el9");
        assert_eq!(with_epoch("1.2", "1.3"), "1.2");
        let m = parse_apk_origins(
            "libcrypto3-3.3.2-r0 x86_64 {openssl} (Apache-2.0) [installed]\n\
             curl-8.11.0-r2 x86_64 {curl} (curl) [upgradable from: curl-8.10.1-r0]\n",
        );
        assert_eq!(m["libcrypto3"], ("openssl".into(), "3.3.2-r0".into()));
        assert_eq!(m["curl"].0, "curl");
    }

    #[test]
    fn batch_answer() {
        // Real /v1/querybatch answer: minimist 1.2.5, minimist at the newest version, sudo.
        let json = Json::parse(
            r#"{"results":[{"vulns":[{"id":"GHSA-xvch-5gv4-984h","modified":"2026-03-13T22:11:59.523514Z"}]},{},
            {"vulns":[{"id":"UBUNTU-CVE-2026-149763","modified":"2026-12-11T13:03:29.379042Z"},
            {"id":"USN-9466-1","modified":"2026-12-09T05:05:11Z"}]}]}"#,
        )
        .unwrap();
        let ids = parse_batch(&json, 3).unwrap();
        assert_eq!(ids[0], ["GHSA-xvch-5gv4-984h"]);
        assert!(ids[1].is_empty());
        assert_eq!(ids[2], ["UBUNTU-CVE-2026-149763"], "USN notices repeat the CVE records");
        assert_eq!(parse_batch(&json, 2), None, "one answer per query");
        assert_eq!(
            query_json("Ubuntu:26.04:LTS", "a\"b", "1.0"),
            r#"{"package":{"name":"a\"b","ecosystem":"Ubuntu:26.04:LTS"},"version":"1.0"}"#
        );
    }

    #[test]
    fn post_never_writes_through_an_existing_path() {
        let file = std::env::temp_dir().join(format!("osv-test-post-{}", std::process::id()));
        std::fs::write(&file, "keep").unwrap();
        assert!(post_via(&file, "query", "{}").is_none(), "an existing file is refused");
        #[cfg(unix)]
        {
            let link = file.with_extension("link");
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert!(post_via(&link, "query", "{}").is_none(), "a symlink is refused");
            let _ = std::fs::remove_file(&link);
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn full_records() {
        // Real /v1/query answer for minimist 1.2.5 (npm), trimmed, plus a
        // PYSEC alias of it and an unfixed record.
        let json = Json::parse(
            r#"{"vulns":[
            {"id":"GHSA-xvch-5gv4-984h","summary":"Prototype Pollution in minimist","aliases":["CVE-2021-44906","PYSEC-1"],
             "affected":[{"package":{"name":"minimist","ecosystem":"npm"},"ranges":[{"type":"SEMVER","events":[{"introduced":"1.0.0"},{"fixed":"1.2.6"}]}]},
                         {"package":{"name":"minimist","ecosystem":"npm"},"ranges":[{"type":"SEMVER","events":[{"introduced":"0"},{"fixed":"0.2.4"}]}]}]},
            {"id":"PYSEC-1","summary":"same one","affected":[]},
            {"id":"UBUNTU-CVE-2026-149763","details":"Issue summary: sudo can be made to crash. More text.\nNext line.","affected":[]},
            {"id":"UBUNTU-CVE-2026-111480","details":"[Unknown description]","affected":[]}]}"#,
        )
        .unwrap();
        let still = ["UBUNTU-CVE-2026-149763".to_string(), "UBUNTU-CVE-2026-111480".to_string()];
        let v = osv_vulns(&json, "npm", "minimist", "1.2.5", &still, None);
        assert_eq!(v.len(), 3, "{v:?}");
        assert_eq!(v[2].about, "");
        assert_eq!(
            v[0],
            Vuln {
                id: "GHSA-xvch-5gv4-984h".into(),
                fix: Some("1.2.6".into()),
                about: "Prototype Pollution in minimist".into()
            }
        );
        assert_eq!((v[1].fix.as_deref(), v[1].about.as_str()), (None, "sudo can be made to crash"));
        let p = Package::new(Source::Npm, "npm", "minimist", "1.2.5", "", true);
        let f = found(&v, &p);
        assert_eq!(f, Found { count: 3, fixed: 1, fixed_in: Some("1.2.6".into()) });
        assert_eq!(summary(&f), "⚠ 3 known vulnerabilities, 1 fixed in 1.2.6");
    }

    #[test]
    fn arch_tracker_entries() {
        // Real entries of security.archlinux.org/issues/all.json.
        let json = r#"[
          {"name":"AVG-2843","packages":["vim"],"status":"Unknown","severity":"Unknown","type":"unknown",
           "affected":"9.0.1224-1","fixed":"9.0.1225-1","ticket":null,"issues":["CVE-2023-0433","CVE-2023-0288"],"advisories":[]},
          {"name":"AVG-2901","packages":["pam"],"status":"Vulnerable","severity":"High","type":"arbitrary filesystem access",
           "affected":"1.7.0-2","fixed":null,"ticket":null,"issues":["CVE-2025-6020"],"advisories":[]},
          {"name":"AVG-1","packages":["vim","gvim"],"status":"Not affected","severity":"Low","type":"x",
           "affected":"1-1","fixed":null,"ticket":null,"issues":[],"advisories":[]}
        ]"#;
        let avgs = parse_arch(json).unwrap();
        assert_eq!(avgs.len(), 3);
        let vim = |v: &str| Package::new(Source::Repo, "extra", "vim", v, "", true);
        let v = arch_vulns(&avgs, &vim("9.0.1224-1"));
        assert_eq!(v.len(), 1, "Not affected entries are skipped");
        assert_eq!(v[0].fix.as_deref(), Some("9.0.1225-1"));
        assert_eq!(v[0].about, "CVE-2023-0433 +1 more", "the tracker's 'Unknown' is left out");
        assert!(arch_vulns(&avgs, &vim("9.0.1225-1")).is_empty());
        assert!(arch_vulns(&avgs, &vim("2:8.0-1")).is_empty(), "epoch makes it newer");

        let pam = Package::new(Source::Repo, "core", "pam", "1.7.1-1", "", true);
        let v = arch_vulns(&avgs, &pam);
        assert_eq!(
            (v[0].fix.as_deref(), v[0].about.as_str()),
            (None, "High arbitrary filesystem access (CVE-2025-6020)")
        );
        assert_eq!(summary(&found(&v, &pam)), "1 known vulnerability, no fix released yet");

        // An update to the fixed version fixes it; one short of it doesn't.
        let up = Package::update(Source::Repo, "extra", "vim", "9.0.1200-1", "9.0.1225-1");
        let f = found(&arch_vulns(&avgs, &up), &up);
        assert_eq!(describe(&f), "1 known vulnerability, fixed in 9.0.1225-1");
        let short = Package::update(Source::Repo, "extra", "vim", "9.0.1200-1", "9.0.1210-1");
        assert_eq!(
            describe(&found(&arch_vulns(&avgs, &short), &short)),
            "1 known vulnerability, not fixed in 9.0.1210-1"
        );
    }

    #[test]
    fn unchecked_sources_never_say_ok() {
        let b = test_backends(Native::Pacman);
        for s in [Source::Aur, Source::Flatpak, Source::Snap, Source::Brew, Source::Choco] {
            let p = Package::new(s, "r", "x", "1", "", true);
            let e = db(&b, &p).err().unwrap();
            assert!(e.starts_with("? not checked: no vulnerability database for "), "{e}");
            assert_eq!(rows(&b, &p, &[]), vec![("Vulnerabilities".to_string(), e)]);
        }
        assert_eq!(summary(&Found::default()), "✓ no known vulnerabilities");
    }

    /// Real lookups against api.osv.dev and the Arch tracker (network).
    /// `cargo test -- --ignored live_vuln --nocapture`
    #[test]
    #[ignore]
    fn live_vuln() {
        let b = test_backends(Native::Pacman);
        let pkgs = [
            Package::new(Source::Npm, "npm", "minimist", "1.2.5", "", true),
            Package::new(Source::Pip, "pypi", "requests", "2.19.0", "", true),
            Package::update(Source::Npm, "npm", "lodash", "4.17.15", "4.17.21"),
            Package::new(Source::Repo, "core", "pam", "1.7.0-2", "", true),
            Package::new(Source::Flatpak, "flathub", "org.x.App", "1", "", true),
        ];
        let (found, errors) = within(None, || check(&b, &pkgs));
        println!("batch: {found:?} {errors:?}");
        assert!(matches!(&found[0], Ok(f) if f.count >= 1 && f.fixed >= 1), "{found:?}");
        assert!(matches!(&found[2], Ok(f) if f.fixed >= 1 && f.fixed_in.as_deref() == Some("4.17.21")));
        assert!(matches!(&found[3], Ok(f) if f.count >= 1));
        assert!(found[4].as_ref().is_err_and(|e| e.starts_with("? not checked")));
        for (p, f) in pkgs[..4].iter().zip(&found) {
            let (rows, _) = within(None, || rows(&b, p, &[]));
            println!("{} {}: {rows:#?}", p.name, p.version);
            // The list and the details pane agree on the count.
            let f = f.as_ref().unwrap();
            assert!(rows[0].1.contains(&format!("{} known", f.count)), "{f:?} {rows:?}");
        }
    }

    /// Every installed Arch package against the real tracker, and our
    /// vercmp against pacman's `vercmp` on each (installed, fixed) pair.
    /// `cargo test -- --ignored live_arch_tracker --nocapture` (Arch only)
    #[test]
    #[ignore]
    fn live_arch_tracker() {
        let b = Backends::detect();
        assert_eq!(b.native, Some(Native::Pacman), "needs Arch");
        let pkgs: Vec<Package> = output("pacman", ["-Q"])
            .lines()
            .filter_map(|l| l.split_once(' '))
            .map(|(n, v)| Package::new(Source::Repo, "local", n, v, "", true))
            .collect();
        let (found, errors) = within(None, || check(&b, &pkgs));
        assert!(errors.is_empty(), "{errors:?}");
        let (mut flagged, mut fixable) = (0, 0);
        for (p, f) in pkgs.iter().zip(&found) {
            let f = f.as_ref().unwrap();
            if f.count > 0 {
                (flagged, fixable) = (flagged + 1, fixable + usize::from(f.fixed > 0));
                println!("  {} {}: {}", p.name, p.version, describe(f));
            }
        }
        let avgs = arch_tracker().unwrap();
        let mut pairs = 0;
        for p in &pkgs {
            for fixed in avgs.iter().filter(|a| a.packages.contains(&p.name)).filter_map(|a| a.fixed.as_ref())
            {
                let theirs: i32 = output("vercmp", [p.version.as_str(), fixed]).trim().parse().unwrap();
                assert_eq!(vercmp(&p.version, fixed), theirs.cmp(&0), "{} {} vs {fixed}", p.name, p.version);
                pairs += 1;
            }
        }
        println!(
            "{} installed, {flagged} with known vulnerabilities, {fixable} fixed in a newer version; \
             {} tracker groups; vercmp agrees with pacman's on all {pairs} (installed, fixed) pairs",
            pkgs.len(),
            avgs.len()
        );
    }

    /// This machine's installed apps and updates, checked as the Installed
    /// and Updates tabs do, plus the details of a few.
    /// `cargo test -- --ignored live_vuln_installed --nocapture`
    #[test]
    #[ignore]
    fn live_vuln_installed() {
        let b = Backends::detect();
        let (mut pkgs, _) = within(None, || installed(&b));
        let (ups, _) = within(None, || updates_source(&b, Source::Repo));
        pkgs.extend(ups);
        let start = std::time::Instant::now();
        let (found, errors) = within(None, || check(&b, &pkgs));
        println!("{} packages checked in {:?}, errors {errors:?}", pkgs.len(), start.elapsed());
        let mut affected = 0;
        let mut actionable = 0;
        for (p, f) in pkgs.iter().zip(&found) {
            match f {
                Ok(f) if f.count > 0 => {
                    affected += 1;
                    actionable += usize::from(f.fixed > 0);
                    println!("  {} {} -> {:?}: {}", p.name, p.version, p.new_version, describe(f));
                }
                Ok(_) => {}
                Err(e) => println!("  {} {}: {e}", p.name, p.version),
            }
        }
        println!(
            "{affected} of {} with known vulnerabilities, {actionable} fixed in a newer version",
            pkgs.len()
        );
        // As search results: apt's have no version (the details pane finds it).
        for name in ["openssl", "curl", "sudo", "nginx"] {
            let (found, _) = within(None, || search_source(&b, Source::Repo, name));
            if let Some(p) = found.iter().find(|p| p.name == name) {
                let (info, _) = within(None, || details(&b, p));
                let rows: Vec<_> =
                    info.iter().take_while(|(k, _)| k.is_empty() || k == "Vulnerabilities").collect();
                println!("{name}: {rows:#?}");
            }
        }
    }
}
