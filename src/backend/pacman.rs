//! Arch Linux: pacman, plus the AUR through yay / paru.

use super::*;
use std::collections::HashMap;

/// Parse `pacman -Ss` / `yay -Ssa` style output:
/// ```text
/// extra/firefox 161.0.1-1 [installed]
///     Fast, Private & Safe Web Browser
/// ```
fn parse_ss(out: &str, source: Source, installed: &HashSet<String>) -> Vec<Package> {
    let mut pkgs: Vec<Package> = Vec::new();
    for line in out.lines() {
        if line.starts_with(char::is_whitespace) {
            if let Some(p) = pkgs.last_mut() {
                if !p.description.is_empty() {
                    p.description.push(' ');
                }
                p.description.push_str(line.trim());
            }
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some((repo, name)) = parts.next().and_then(|id| id.split_once('/')) else {
            continue;
        };
        let version = parts.next().unwrap_or_default();
        pkgs.push(Package::new(source, repo, name, version, "", installed.contains(name)));
    }
    pkgs
}

/// Every installed package name, dependencies too (category browse marks these).
pub fn installed_names() -> HashSet<String> {
    lines_set(&output("pacman", ["-Qq"]))
}

pub fn search(_b: &Backends, q: &str) -> Vec<Package> {
    parse_ss(&output("pacman", search_args(q)), Source::Repo, &installed_names())
}

pub(super) fn search_args(q: &str) -> Vec<String> {
    query_args(&["-Ss"], q.split_whitespace().map(regex_escape))
}

pub fn aur_search(b: &Backends, q: &str) -> Vec<Package> {
    match &b.aur_helper {
        Some(h) => parse_ss(&output(h, aur_search_args(q)), Source::Aur, &installed_names()),
        None => Vec::new(),
    }
}

/// yay and paru both take `--`.
pub(super) fn aur_search_args(q: &str) -> Vec<String> {
    query_args(&["-Ssa"], q.split_whitespace())
}

/// `pacman -Sl` ("extra vim 9.2.1453-1 [installed]"): every package in the
/// enabled repos -> (repo, version, installed). The first repo wins, as in pacman.
fn parse_sl(out: &str) -> HashMap<String, (String, String, bool)> {
    let mut sync = HashMap::new();
    for l in out.lines() {
        let mut f = l.split_whitespace();
        if let (Some(repo), Some(name), Some(version)) = (f.next(), f.next(), f.next()) {
            let installed = f.next().is_some_and(|m| m.starts_with("[installed"));
            sync.entry(name.to_string()).or_insert((repo.to_string(), version.to_string(), installed));
        }
    }
    sync
}

/// Catalog apps as pacman knows them: only those in an enabled repo (the
/// catalog also lists multilib, and apps dropped since it was built), with
/// the repo, version and installed state (dependencies too) of the sync databases.
pub fn in_sync(pkgs: Vec<Package>) -> Vec<Package> {
    keep_synced(pkgs, &parse_sl(&output("pacman", ["-Sl"])))
}

fn keep_synced(pkgs: Vec<Package>, sync: &HashMap<String, (String, String, bool)>) -> Vec<Package> {
    pkgs.into_iter()
        .filter_map(|mut p| {
            let (repo, version, installed) = sync.get(&p.name)?;
            (p.repo, p.version, p.installed) = (repo.clone(), version.clone(), *installed);
            Some(p)
        })
        .collect()
}

/// Explicitly installed packages; foreign ones are labelled AUR.
pub fn installed(_b: &Backends) -> Vec<Package> {
    let foreign = lines_set(&output("pacman", ["-Qqm"]));
    parse_qi(&output("pacman", ["-Qie"]), &foreign)
}

/// Parse `pacman -Qi` blocks (Name / Version / Description).
fn parse_qi(out: &str, foreign: &HashSet<String>) -> Vec<Package> {
    let mut pkgs = Vec::new();
    let mut cur: Option<Package> = None;
    for line in out.lines().chain(std::iter::once("")) {
        if line.trim().is_empty() {
            pkgs.extend(cur.take());
            continue;
        }
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.trim();
        match k.trim() {
            "Name" => {
                let aur = foreign.contains(v);
                cur = Some(Package::new(
                    if aur { Source::Aur } else { Source::Repo },
                    if aur { "aur" } else { "local" },
                    v,
                    "",
                    "",
                    true,
                ));
            }
            "Version" => cur.iter_mut().for_each(|p| p.version = v.to_string()),
            "Description" => cur.iter_mut().for_each(|p| p.description = v.to_string()),
            _ => {}
        }
    }
    pkgs
}

/// Details for repo and AUR packages.
pub fn details(b: &Backends, p: &Package) -> Vec<(String, String)> {
    let out = if p.installed {
        output("pacman", ["-Qi", &p.name])
    } else if p.source == Source::Aur {
        match &b.aur_helper {
            Some(h) => output(h, ["-Sia", &p.name]),
            None => String::new(),
        }
    } else {
        output("pacman", ["-Si", &format!("{}/{}", p.repo, p.name)])
    };
    parse_kv(&out, &["Name", "Description"])
}

/// Repo + AUR go through the AUR helper together (or pacman when there is
/// no AUR package).
pub fn install(b: &Backends, pkgs: &[Package]) -> Cmds {
    let ids: Vec<String> = pkgs
        .iter()
        .map(|p| match p.source {
            Source::Aur => format!("aur/{}", p.name),
            _ => format!("{}/{}", p.repo, p.name),
        })
        .collect();
    let any_aur = pkgs.iter().any(|p| p.source == Source::Aur);
    match &b.aur_helper {
        Some(h) if any_aur => vec![argv(&[h, "-S", "--needed"], ids)],
        _ => vec![b.sudo(&["pacman", "-S", "--needed"], ids)],
    }
}

/// What installing `pkgs` brings along. Repo packages: everything
/// `pacman -Sp` would install, plus their optional dependencies. AUR
/// packages: their direct dependencies from the AUR (the helper resolves
/// the rest while building).
pub fn deps(pkgs: &[Package]) -> Deps {
    let repo: Vec<String> =
        pkgs.iter().filter(|p| p.source == Source::Repo).map(|p| format!("{}/{}", p.repo, p.name)).collect();
    let aur: Vec<&str> = pkgs.iter().filter(|p| p.source == Source::Aur).map(|p| p.name.as_str()).collect();
    let mut d = Deps::default();
    let mut optional = Vec::new();
    if !repo.is_empty() {
        let print = ["-Sp", "--noconfirm", "--print-format", "%r %n %v"].map(String::from);
        d.new = parse_print(&output("pacman", print.into_iter().chain(repo.iter().cloned())));
        optional = parse_optdeps(&output("pacman", std::iter::once("-Si".to_string()).chain(repo)));
    }
    if !aur.is_empty() {
        let info = aur_info(&aur);
        match parse_aur_deps(&info) {
            Some((depends, opt)) => {
                if !depends.is_empty() {
                    let missing =
                        output("pacman", std::iter::once("-T").chain(depends.iter().map(String::as_str)));
                    // Keep the entries pacman -Sp printed with their versions.
                    let mut seen: HashSet<String> = d.new.iter().map(|p| p.name.clone()).collect();
                    let extra: Vec<Package> = missing
                        .lines()
                        .map(dep_name)
                        .filter(|n| seen.insert(n.to_string()))
                        .map(|n| Package::new(Source::Repo, "", n, "", "", false))
                        .collect();
                    d.new.extend(extra);
                }
                optional.extend(opt.iter().map(|o| split_optdep(o)));
            }
            None if !info.is_empty() => report("aur.archlinux.org: unexpected answer".into()),
            None => {}
        }
        d.note = Some("AUR: only direct dependencies and build tools are listed".into());
    }
    let targets: HashSet<&str> = pkgs.iter().map(|p| p.name.as_str()).collect();
    d.new.retain(|p| !targets.contains(p.name.as_str()));
    if !optional.is_empty() {
        // Only real repo packages: for a group ("firefox-i18n") or a virtual name
        // ("hunspell-dictionary") pacman --noconfirm would install all, or pick one.
        let missing = lines_set(&output(
            "pacman",
            std::iter::once("-T").chain(optional.iter().map(|(n, _)| n.as_str())),
        ));
        let known = lines_set(&output("pacman", ["-Slq"]));
        let mut seen: HashSet<String> =
            d.new.iter().map(|p| p.name.clone()).chain(targets.iter().map(|t| t.to_string())).collect();
        optional.retain(|(n, _)| missing.contains(n) && known.contains(n) && seen.insert(n.clone()));
    }
    d.optional = optional;
    d
}

/// `pacman -Sp --print-format '%r %n %v'`: "extra alsa-lib 1.2.16.1-1".
fn parse_print(out: &str) -> Vec<Package> {
    out.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (repo, name, version) = (f.next()?, f.next()?, f.next()?);
            Some(Package::new(Source::Repo, repo, name, version, "", false))
        })
        .collect()
}

/// The "Optional Deps" of `pacman -Si` blocks as (dependency, description).
fn parse_optdeps(out: &str) -> Vec<(String, String)> {
    let mut inside = false;
    let mut v = Vec::new();
    for (k, val) in parse_kv(out, &[]) {
        if !k.is_empty() {
            inside = k == "Optional Deps";
        }
        if inside && val != "None" {
            v.push(split_optdep(&val));
        }
    }
    v
}

/// "networkmanager: Location detection" -> ("networkmanager", "Location detection").
fn split_optdep(s: &str) -> (String, String) {
    let (name, desc) = s.split_once(": ").unwrap_or((s, ""));
    (name.trim().to_string(), desc.trim().to_string())
}

/// "pacman>6.1" -> "pacman".
fn dep_name(dep: &str) -> &str {
    dep.split(['<', '>', '=']).next().unwrap_or(dep).trim()
}

/// AUR RPC info for `names`, as JSON.
fn aur_info(names: &[&str]) -> String {
    let args: Vec<String> = names.iter().map(|n| format!("arg[]={}", url_encode(n))).collect();
    let url = format!("https://aur.archlinux.org/rpc/v5/info?{}", args.join("&"));
    output("curl", ["-fsSL", "--max-time", "20", &url])
}

/// Runtime and build dependencies, and optional ones, from an AUR RPC info answer.
fn parse_aur_deps(json: &str) -> Option<(Vec<String>, Vec<String>)> {
    let results = json::Json::parse(json)?;
    let results = results.get("results")?.array()?;
    let list = |r: &json::Json, key: &str| -> Vec<String> {
        r.get(key)
            .and_then(|a| a.array())
            .unwrap_or_default()
            .iter()
            .filter_map(|s| s.text())
            .map(String::from)
            .collect()
    };
    let mut depends = Vec::new();
    let mut optional = Vec::new();
    for r in results {
        depends.extend(list(r, "Depends"));
        depends.extend(list(r, "MakeDepends"));
        optional.extend(list(r, "OptDepends"));
    }
    Some((depends, optional))
}

pub fn remove(b: &Backends, pkgs: &[Package]) -> Cmds {
    vec![b.sudo(&["pacman", "-Rns"], names(pkgs))]
}

/// Parse "name old -> new" lines (checkupdates, pacman -Qu, yay/paru -Qua).
fn parse_updates(out: &str, source: Source) -> Vec<Package> {
    let repo = if source == Source::Aur { "aur" } else { "local" };
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() >= 4 && f[2] == "->").then(|| Package::update(source, repo, f[0], f[1], f[3]))
        })
        .collect()
}

pub fn updates(b: &Backends) -> Vec<Package> {
    if b.checkupdates {
        parse_updates(&output("checkupdates", ["--nocolor"]), Source::Repo)
    } else {
        parse_updates(&output("pacman", ["-Qu"]), Source::Repo)
    }
}

pub fn aur_updates(b: &Backends) -> Vec<Package> {
    match &b.aur_helper {
        Some(h) => parse_updates(&output(h, ["-Qua"]), Source::Aur),
        None => Vec::new(),
    }
}

/// Any repo package means a full system upgrade (no partial upgrades on
/// Arch); AUR-only updates can be done one by one.
pub fn update(b: &Backends, pkgs: &[Package]) -> Cmds {
    if pkgs.iter().any(|p| p.source == Source::Repo) {
        return full_update(b);
    }
    let aur: Vec<String> = pkgs.iter().map(|p| format!("aur/{}", p.name)).collect();
    match &b.aur_helper {
        Some(h) if !aur.is_empty() => vec![argv(&[h, "-S"], aur)],
        _ => Vec::new(),
    }
}

pub fn full_update(b: &Backends) -> Cmds {
    match &b.aur_helper {
        // The helper's -Syu also covers every AUR update.
        Some(h) => vec![argv(&[h, "-Syu"], [])],
        None => vec![b.sudo(&["pacman", "-Syu"], [])],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_output() {
        let out = "extra/firefox 161.0.1-1 [installed]\n    Fast, Private & Safe Web Browser\n\
                   extra/firefox-esr 140.5.0-1\n    Standalone web browser\n";
        let installed = HashSet::from(["firefox".to_string()]);
        let p = parse_ss(out, Source::Repo, &installed);
        assert_eq!(p.len(), 2);
        assert_eq!(
            (p[0].repo.as_str(), p[0].name.as_str(), p[0].version.as_str()),
            ("extra", "firefox", "161.0.1-1")
        );
        assert_eq!(p[0].description, "Fast, Private & Safe Web Browser");
        assert!(p[0].installed && !p[1].installed);
    }

    #[test]
    fn aur_search_output() {
        let out = "aur/firefox-bin 162.0-1 (+120 3.21) [Out-of-date]\n    Standalone web browser\n";
        let p = parse_ss(out, Source::Aur, &HashSet::new());
        assert_eq!(
            (p[0].source, p[0].name.as_str(), p[0].version.as_str()),
            (Source::Aur, "firefox-bin", "162.0-1")
        );
    }

    #[test]
    fn browsed_apps_follow_the_sync_dbs() {
        // `pacman -Sl` on Arch (multilib not enabled).
        let sync = parse_sl(
            "core acl 2.4.0-1 [installed]\nextra 0ad 0.28.0-4\nextra neovim 0.13.0-1 [installed]\n\
             extra vim 9.2.1453-1 [installed]\n",
        );
        let app = |repo: &str, name: &str| Package::new(Source::Repo, repo, name, "", "", false);
        let kept =
            keep_synced(vec![app("extra", "0ad"), app("multilib", "steam"), app("extra", "neovim")], &sync);
        let got: Vec<(&str, &str, &str, bool)> = kept
            .iter()
            .map(|p| (p.repo.as_str(), p.name.as_str(), p.version.as_str(), p.installed))
            .collect();
        assert_eq!(got, [("extra", "0ad", "0.28.0-4", false), ("extra", "neovim", "0.13.0-1", true)]);
    }

    #[test]
    fn installed_output() {
        let out = "Name            : 7zip\nVersion         : 26.06-1\nDescription     : File archiver\n\
                   Architecture    : x86_64\n\nName            : yay-bin\nVersion         : 13.1.0-1\n\
                   Description     : AUR helper\n";
        let foreign = HashSet::from(["yay-bin".to_string()]);
        let p = parse_qi(out, &foreign);
        assert_eq!(p.len(), 2);
        assert_eq!(
            (p[0].name.as_str(), p[0].version.as_str(), p[0].source),
            ("7zip", "26.06-1", Source::Repo)
        );
        assert_eq!(p[0].description, "File archiver");
        assert_eq!((p[1].source, p[1].repo.as_str()), (Source::Aur, "aur"));
    }

    #[test]
    fn update_output() {
        let out =
            "brave-bin 1:1.100.62-1 -> 1:1.101.63-1\nelectron45-bin 45.6.2-1 -> 45.7.0-1\n:: junk line\n";
        let p = parse_updates(out, Source::Repo);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].version, "1:1.100.62-1");
        assert_eq!(p[0].new_version.as_deref(), Some("1:1.101.63-1"));
    }

    #[test]
    fn repo_updates_force_full_upgrade() {
        let b = test_backends(Native::Pacman);
        let repo = Package::update(Source::Repo, "local", "glibc", "1", "2");
        let aur = Package::update(Source::Aur, "aur", "yay-bin", "1", "2");
        assert_eq!(update(&b, &[repo, aur.clone()]), vec![vec!["yay".to_string(), "-Syu".to_string()]]);
        assert_eq!(update(&b, &[aur]), vec![argv(&["yay", "-S", "aur/yay-bin"], [])]);
    }

    #[test]
    fn print_output() {
        // pacman 7.1 `-Sp --noconfirm --print-format '%r %n %v' extra/firefox`, as a normal user.
        let out = "extra alsa-topology-conf 1.2.5.1-4\nextra alsa-ucm-conf 1.2.16.1-1\n\
                   extra gnu-free-fonts 20120503-9\nextra firefox 162.0-1\n";
        let p = parse_print(out);
        assert_eq!(p.len(), 4);
        assert_eq!(
            (p[2].repo.as_str(), p[2].name.as_str(), p[2].version.as_str()),
            ("extra", "gnu-free-fonts", "20120503-9")
        );
        assert!(!p[0].installed);
    }

    #[test]
    fn optional_deps_from_si() {
        // pacman 7.1 `-Si extra/firefox extra/neovim` (shortened).
        let out = "Repository      : extra\nName            : firefox\n\
                   Depends On      : alsa-lib  at-spi2-core  bash  ttf-font\n\
                   Optional Deps   : firefox-i18n: Localizations\n\
                   \x20                 hunspell-dictionary: Spell checking\n\
                   \x20                 networkmanager: Location detection via available WiFi networks\n\
                   Conflicts With  : None\n\nRepository      : extra\nName            : neovim\n\
                   Optional Deps   : python-pynvim: for Python plugin support (see :help python)\n\
                   Conflicts With  : None\n\nName            : bash\nOptional Deps   : None\n";
        let o = parse_optdeps(out);
        assert_eq!(o.len(), 4);
        assert_eq!(o[0], ("firefox-i18n".into(), "Localizations".into()));
        assert_eq!(o[2], ("networkmanager".into(), "Location detection via available WiFi networks".into()));
        assert_eq!(o[3], ("python-pynvim".into(), "for Python plugin support (see :help python)".into()));
        assert_eq!(dep_name("java-environment>=17"), "java-environment");
        assert_eq!(dep_name("pacman>6.1"), "pacman");
    }

    #[test]
    fn aur_rpc_deps() {
        // aur.archlinux.org/rpc/v5/info?arg[]=yay&arg[]=google-chrome (shortened).
        let json = r#"{"resultcount":2,"results":[{"Depends":["pacman>6.1","git"],"MakeDepends":["go>=1.26"],"Name":"yay","OptDepends":["sudo","doas"]},{"Depends":["alsa-lib","gtk3"],"Name":"google-chrome","OptDepends":["pipewire","kdialog: for file dialogs in KDE"]}],"type":"multiinfo","version":5}"#;
        let (depends, optional) = parse_aur_deps(json).unwrap();
        assert_eq!(depends, ["pacman>6.1", "git", "go>=1.26", "alsa-lib", "gtk3"]);
        assert_eq!(optional.len(), 4);
        assert_eq!(optional[3], "kdialog: for file dialogs in KDE");
        assert!(parse_aur_deps("<html>busy</html>").is_none());
    }

    #[test]
    fn install_uses_helper_only_with_aur() {
        let b = test_backends(Native::Pacman);
        let repo = Package::new(Source::Repo, "extra", "firefox", "", "", false);
        let aur = Package::new(Source::Aur, "aur", "yay-bin", "", "", false);
        assert_eq!(
            install(&b, std::slice::from_ref(&repo)),
            vec![argv(&["sudo", "pacman", "-S", "--needed", "extra/firefox"], [])]
        );
        assert_eq!(
            install(&b, &[repo, aur]),
            vec![argv(&["yay", "-S", "--needed", "extra/firefox", "aur/yay-bin"], [])]
        );
    }
}
