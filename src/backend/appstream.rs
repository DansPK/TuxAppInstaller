//! App categories, and whether a package is an app at all, from the
//! AppStream catalogs already on disk: the distro's (XML on Arch, Fedora and
//! openSUSE; DEP-11 YAML on Debian and Ubuntu) and each Flatpak remote's.
//! They are read once, in the background. Snaps have no catalog on disk:
//! browsing a category lists the matching Snap Store sections instead.

use super::*;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Our categories: the name, the freedesktop categories that map to it, and
/// the Snap Store sections listed when browsing it.
pub const CATEGORIES: [(&str, &[&str], &[&str]); 10] = [
    ("Games", &["Game"], &["games"]),
    ("Graphics", &["Graphics"], &["art-and-design", "photo-and-video"]),
    ("Internet", &["Network", "WebBrowser", "Email", "Chat"], &["social", "news-and-weather"]),
    ("Office", &["Office"], &["productivity", "finance"]),
    ("Development", &["Development", "IDE"], &["development"]),
    (
        "Multimedia",
        &["AudioVideo", "Audio", "Video"],
        &["music-and-audio", "photo-and-video", "entertainment"],
    ),
    ("Education", &["Education"], &["education", "books-and-reference"]),
    ("Science", &["Science"], &["science"]),
    ("System", &["System", "Settings", "Monitor"], &["security", "server-and-cloud", "devices-and-iot"]),
    ("Utilities", &["Utility"], &["utilities"]),
];

fn main_category(freedesktop: &str) -> Option<&'static str> {
    CATEGORIES.iter().find(|c| c.1.contains(&freedesktop)).map(|c| c.0)
}

pub fn snap_sections(category: &str) -> &'static [&'static str] {
    CATEGORIES.iter().find(|c| c.0 == category).map_or(&[], |c| c.2)
}

/// Package names of libraries, language modules, fonts, docs, debug
/// symbols, translations and plugins, which aren't apps (Arch, Debian,
/// Fedora, openSUSE and Alpine naming).
pub fn library_name(name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "py3-", "perl-", "ruby-", "golang-", "node-", "nodejs-", "r-cran-", "r-bioc-", "haskell-", "ghc-",
        "rust-", "php-", "lua-", "ocaml-", "fonts-", "ttf-", "otf-", "texlive-", "gir1.2-",
    ];
    const PARTS: &[&str] = &[
        "dev",
        "devel",
        "doc",
        "docs",
        "dbg",
        "dbgsym",
        "debuginfo",
        "debugsource",
        "headers",
        "common",
        "data",
        "l10n",
        "i18n",
        "lang",
        "plugin",
        "plugins",
        "fonts",
        "static",
        "libs",
    ];
    let n = name.to_ascii_lowercase();
    let mut parts = n.split('-');
    let head = parts.next().unwrap_or_default();
    // python-*, python3-*, python311-*, but not python3 itself.
    let python =
        n.contains('-') && head.strip_prefix("python").is_some_and(|v| v.chars().all(|c| c.is_ascii_digit()));
    (n.starts_with("lib") && !n.starts_with("libre"))
        || python
        || PREFIXES.iter().any(|p| n.starts_with(p))
        || parts.any(|p| PARTS.contains(&p))
}

/// One app from a catalog.
#[derive(Default, Debug, PartialEq)]
struct Component {
    /// Distro package name, or Flatpak app id.
    pkg: String,
    name: String,
    summary: String,
    categories: Vec<&'static str>,
}

impl Component {
    fn add_category(&mut self, freedesktop: &str) {
        if let Some(c) = main_category(freedesktop.trim()) {
            if !self.categories.contains(&c) {
                self.categories.push(c);
            }
        }
    }
}

/// Category data from every catalog found.
#[derive(Default)]
pub struct Catalog {
    /// One entry per package, installable as is, with its categories.
    apps: Vec<(Package, Vec<&'static str>)>,
    /// "repo/gimp", "flatpak/org.gimp.GIMP" -> position in `apps`.
    index: HashMap<String, usize>,
    /// What to install for category data, when the distro's is missing.
    pub missing: Option<String>,
}

fn key(source: Source, name: &str) -> String {
    format!("{}/{}", source.label(), name)
}

impl Catalog {
    fn add(&mut self, source: Source, repo: &str, comps: Vec<Component>) {
        for c in comps {
            let k = key(source, &c.pkg);
            if let Some(&i) = self.index.get(&k) {
                // Packages with several apps (or listed in several catalogs).
                let cats = &mut self.apps[i].1;
                for x in c.categories {
                    if !cats.contains(&x) {
                        cats.push(x);
                    }
                }
                continue;
            }
            let mut p = Package::new(source, repo, c.pkg, "", c.summary, false);
            if source == Source::Flatpak && !c.name.is_empty() {
                p.display = c.name;
            }
            self.index.insert(k, self.apps.len());
            self.apps.push((p, c.categories));
        }
    }

    fn entry(&self, p: &Package) -> Option<&(Package, Vec<&'static str>)> {
        self.index.get(&key(p.source, &p.name)).map(|&i| &self.apps[i])
    }

    /// Categories of `p`; empty when no catalog knows it.
    pub fn categories(&self, p: &Package) -> &[&'static str] {
        self.entry(p).map(|e| e.1.as_slice()).unwrap_or(&[])
    }

    /// Is `p` an app? The catalogs' list wins; elsewhere the name decides.
    /// npm and PyPI packages are installed for their commands: always kept.
    pub fn is_app(&self, p: &Package) -> bool {
        matches!(p.source, Source::Npm | Source::Pip) || self.entry(p).is_some() || !library_name(&p.name)
    }

    /// Apps of `category` from `source`, marked installed when in `installed`.
    pub fn browse(&self, source: Source, category: &str, installed: &HashSet<String>) -> Vec<Package> {
        self.apps
            .iter()
            .filter(|(p, cats)| p.source == source && cats.contains(&category))
            .map(|(p, _)| Package { installed: installed.contains(&p.name), ..p.clone() })
            .collect()
    }
}

/// Read every catalog on disk. Missing ones are fine.
pub fn load(b: &Backends) -> Catalog {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    load_from(Path::new("/"), home.as_deref(), b)
}

fn load_from(root: &Path, home: Option<&Path>, b: &Backends) -> Catalog {
    let mut cat = Catalog::default();
    let mut seen = HashSet::new();
    let dirs = [
        "usr/share/swcatalog/xml",
        "usr/share/app-info/xmls",
        // openSUSE: repo metadata linked by libzypp-plugin-appdata.
        "var/cache/swcatalog/xml",
        "var/cache/app-info/xmls",
        "var/lib/swcatalog/yaml",
        "var/lib/app-info/yaml",
    ];
    for path in dirs.iter().flat_map(|d| entries(&root.join(d))) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // Ubuntu links the same files into both YAML folders.
        let real = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen.insert(real) {
            continue;
        }
        if name.ends_with(".yml") || name.ends_with(".yml.gz") {
            cat.add(Source::Repo, "apt", parse_dep11(&read(&path)));
        } else if name.ends_with(".xml") || name.ends_with(".xml.gz") {
            // Arch: extra.xml.gz lists the "extra" repo, which pacman installs from.
            let repo = name.split('.').next().unwrap_or_default();
            cat.add(Source::Repo, repo, parse_xml(&read(&path), false));
        }
    }
    if b.flatpak {
        let roots = [
            Some(root.join("var/lib/flatpak/appstream")),
            home.map(|h| h.join(".local/share/flatpak/appstream")),
        ];
        for remote in roots.iter().flatten().flat_map(|r| entries(r)) {
            let active = remote.join(std::env::consts::ARCH).join("active");
            let file =
                ["appstream.xml", "appstream.xml.gz"].iter().map(|f| active.join(f)).find(|f| f.is_file());
            if let (Some(file), Some(name)) = (file, remote.file_name()) {
                cat.add(Source::Flatpak, &name.to_string_lossy(), parse_xml(&read(&file), true));
            }
        }
    }
    if let (Some(n), false) = (b.native, cat.apps.iter().any(|(p, _)| p.source == Source::Repo)) {
        let pkg = match n {
            Native::Pacman => "archlinux-appstream-data",
            Native::Apt => "appstream",
            Native::Dnf | Native::Yum => "appstream-data",
            Native::Zypper => "libzypp-plugin-appdata",
            Native::Apk | Native::Xbps => "your distro's AppStream data",
        };
        cat.missing = Some(format!("No category data for {} packages: install {pkg}", n.name()));
    } else if cat.apps.is_empty() {
        cat.missing = Some("No category data on this system (it comes from Linux AppStream catalogs)".into());
    }
    cat
}

/// Paths in `dir`, sorted; none when it doesn't exist.
fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> =
        std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}

/// A catalog file's text; `.gz` through `gzip -dc`.
fn read(path: &Path) -> String {
    if path.extension() == Some(OsStr::new("gz")) {
        output("gzip", [OsStr::new("-dc"), path.as_os_str()])
    } else {
        std::fs::read_to_string(path).unwrap_or_default()
    }
}

fn is_app_type(t: &str) -> bool {
    matches!(t, "desktop-application" | "desktop" | "console-application")
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Text of the first `<tag>` without attributes (so not a translation).
fn tag(s: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    s.find(&open)
        .and_then(|i| s[i + open.len()..].split('<').next())
        .map(|t| unescape(t.trim()))
        .unwrap_or_default()
}

/// The app id in "app/org.gimp.GIMP/x86_64/stable" of the flatpak bundle,
/// else `<id>` (older catalogs add ".desktop").
fn flatpak_id(body: &str) -> String {
    let bundle = body
        .split("<bundle type=\"flatpak\"")
        .nth(1)
        .and_then(|b| b.split_once('>'))
        .and_then(|(_, r)| r.split('<').next())
        .and_then(|r| r.trim().strip_prefix("app/"))
        .and_then(|r| r.split('/').next());
    match bundle {
        Some(id) => id.to_string(),
        None => tag(body, "id").trim_end_matches(".desktop").to_string(),
    }
}

/// AppStream collection XML: distro catalogs (packages by `<pkgname>`) and
/// Flatpak remotes (apps by their bundle id). Only app components count.
fn parse_xml(xml: &str, flatpak: bool) -> Vec<Component> {
    let mut out = Vec::new();
    for chunk in xml.split("<component").skip(1) {
        let Some((attrs, body)) = chunk.split_once('>') else { continue };
        let kind = attrs.split("type=\"").nth(1).and_then(|t| t.split('"').next()).unwrap_or_default();
        // The root "<components" has no space after "<component".
        if !attrs.starts_with(' ') || !is_app_type(kind) {
            continue;
        }
        let body = body.split("</component>").next().unwrap_or(body);
        let pkg = if flatpak { flatpak_id(body) } else { tag(body, "pkgname") };
        if pkg.is_empty() {
            continue;
        }
        let mut c =
            Component { pkg, name: tag(body, "name"), summary: tag(body, "summary"), ..Default::default() };
        for cat in body.split("<category>").skip(1) {
            c.add_category(cat.split('<').next().unwrap_or_default());
        }
        out.push(c);
    }
    out
}

/// Debian / Ubuntu DEP-11 YAML: one document per component, with `Type`,
/// `Package`, `Name: {C: …}`, `Summary: {C: …}` and a `Categories` list at
/// the top level.
fn parse_dep11(yaml: &str) -> Vec<Component> {
    let mut out = Vec::new();
    for doc in yaml.split("\n---\n") {
        let (mut c, mut app, mut key) = (Component::default(), false, "");
        for line in doc.lines() {
            if let Some(item) = line.strip_prefix("- ") {
                if key == "Categories" {
                    c.add_category(item);
                }
            } else if let Some(v) = line.strip_prefix("  C: ") {
                let field = match key {
                    "Name" => &mut c.name,
                    "Summary" => &mut c.summary,
                    _ => continue,
                };
                if field.is_empty() {
                    *field = yaml_str(v);
                }
            } else if let Some((k, v)) = line.split_once(':').filter(|_| !line.starts_with(' ')) {
                key = k;
                match k {
                    "Type" => app = is_app_type(v.trim()),
                    "Package" => c.pkg = v.trim().to_string(),
                    _ => {}
                }
            }
        }
        if app && !c.pkg.is_empty() {
            out.push(c);
        }
    }
    out
}

/// A plain or quoted YAML scalar; block scalars (`>-`, `|`) give "".
fn yaml_str(v: &str) -> String {
    let v = v.trim();
    if let Some(s) = v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        s.replace("''", "'")
    } else if let Some(s) = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        s.replace("\\\"", "\"")
    } else if v.starts_with(['>', '|']) {
        String::new()
    } else {
        v.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Excerpt of Arch's extra.xml.gz (archlinux-appstream-data 20261017).
    const ARCH: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<components version="1.0" origin="archlinux-arch-extra" time="2026-10-17T10:07:46Z">
<component type="desktop-application">
  <id>org.gimp.GIMP</id>
  <name>GNU Image Manipulation Program</name>
  <name xml:lang="de">GNU Bildbearbeitungsprogramm</name>
  <summary>High-end image creation and manipulation</summary>
  <developer>
    <name>The GIMP team</name>
  </developer>
  <developer_name>The GIMP team</developer_name>
  <pkgname>gimp</pkgname>
  <categories>
    <category>Graphics</category>
    <category>2DGraphics</category>
    <category>RasterGraphics</category>
  </categories>
  <content_rating type="oars-1.1"/>
</component>
<component type="desktop-application">
  <id>de.feschber.LanMouse</id>
  <name>Lan Mouse</name>
  <summary>Mouse &amp; Keyboard sharing via LAN</summary>
  <description>
    <p>Software KVM Switch / mouse &amp; keyboard sharing software for Local Area Networks</p>
  </description>
  <pkgname>lan-mouse</pkgname>
  <launchable type="desktop-id">de.feschber.LanMouse.desktop</launchable>
  <icon type="cached" width="48" height="48">lan-mouse_de.feschber.LanMouse.jxl</icon>
  <categories>
    <category>Utility</category>
  </categories>
</component>
<component type="addon">
  <id>org.gimp.GIMP.data_extras</id>
  <extends>org.gimp.GIMP</extends>
  <name>Extra files for GIMP</name>
  <pkgname>gimp-data-extras</pkgname>
</component>
<component type="desktop-application">
  <id>firejail-ui.desktop</id>
  <name>Firejail Configuration Wizard</name>
  <summary>Firejail configuration wizard</summary>
  <pkgname>firetools</pkgname>
  <categories>
    <category>Utility</category>
    <category>Security</category>
  </categories>
</component>
<component type="desktop-application">
  <id>firetools.desktop</id>
  <name>Firetools</name>
  <summary>Firejail Tools and Stats</summary>
  <pkgname>firetools</pkgname>
  <categories>
    <category>System</category>
    <category>Security</category>
  </categories>
</component>
</components>
"#;

    /// Excerpt of Flathub's appstream.xml.gz (x86_64).
    const FLATHUB: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<components version="0.8" origin="flatpak">
  <component type="desktop-application">
    <id>org.gimp.GIMP</id>
    <name>GNU Image Manipulation Program</name>
    <summary>High-end image creation and manipulation</summary>
    <categories>
      <category>Graphics</category>
      <category>2DGraphics</category>
      <category>RasterGraphics</category>
    </categories>
    <bundle type="flatpak" runtime="org.gnome.Platform/x86_64/51" sdk="org.gnome.Sdk/x86_64/51">app/org.gimp.GIMP/x86_64/stable</bundle>
  </component>
  <component type="desktop">
    <id>com.belmoussaoui.snowglobe.desktop</id>
    <name>Snowglobe</name>
    <summary>Virtualization viewer using QEMU over DBus</summary>
    <categories>
      <category>Utility</category>
    </categories>
  </component>
  <component type="runtime">
    <id>org.freedesktop.Platform</id>
    <name>Freedesktop Platform</name>
    <summary>Runtime platform for applications</summary>
    <bundle type="flatpak" runtime="org.freedesktop.Platform/x86_64/25.08" sdk="org.freedesktop.Sdk/x86_64/25.08">runtime/org.freedesktop.Platform/x86_64/25.08</bundle>
  </component>
</components>
"#;

    /// Excerpt of Ubuntu's resolute universe DEP-11 Components-amd64.yml.gz.
    const DEP11: &str = "---
File: DEP-11
Version: '1.0'
Origin: ubuntu-resolute-universe
MediaBaseUrl: https://appstream.ubuntu.com/media/resolute
Time: 20260422T144445
---
Type: desktop-application
ID: hivelytracker.desktop
Package: hivelytracker
Name:
  C: Hively Tracker
Summary:
  C: Tracker program for AHX/HVL
Description:
  C: >-
    <p>This is a music tracker program based upon the AHX. The original dates back to Amiga.</p>
Categories:
- AudioVideo
- AudioVideoEditing
Keywords:
  C:
  - tracker
  - amiga
---
Type: font
ID: com.woowahan.font.BaedalMinjok
Package: fonts-woowa-bm
Name:
  C: Baedal-Minjok fonts
---
Type: desktop-application
ID: io.github.freedoom.Phase1
Package: freedoom
ProjectLicense: BSD-3-Clause
Name:
  C: 'Freedoom: Phase 1'
Summary:
  C: First-person shooter based on the Doom engine
Developer:
  name:
    C: Freedoom Project
Categories:
- Game
- ActionGame
Screenshots:
- default: true
  caption:
---
Type: console-application
ID: au.org.zap.trader
Package: trader
Name:
  C: Star Traders
Summary:
  C: Play Star Traders, a simple game of interstellar trading
Categories:
- Game
- StrategyGame
";

    fn comp(pkg: &str, name: &str, summary: &str, categories: &[&'static str]) -> Component {
        Component {
            pkg: pkg.into(),
            name: name.into(),
            summary: summary.into(),
            categories: categories.to_vec(),
        }
    }

    #[test]
    fn arch_xml() {
        let c = parse_xml(ARCH, false);
        assert_eq!(c.len(), 4, "the addon is not an app");
        assert_eq!(
            c[0],
            comp(
                "gimp",
                "GNU Image Manipulation Program",
                "High-end image creation and manipulation",
                &["Graphics"]
            )
        );
        assert_eq!(c[1].summary, "Mouse & Keyboard sharing via LAN");
        assert_eq!(c[2].categories, ["Utilities"]);
    }

    #[test]
    fn flathub_xml() {
        let c = parse_xml(FLATHUB, true);
        assert_eq!(c.len(), 2, "runtimes are not apps");
        assert_eq!((c[0].pkg.as_str(), c[0].categories.as_slice()), ("org.gimp.GIMP", &["Graphics"][..]));
        assert_eq!((c[1].pkg.as_str(), c[1].name.as_str()), ("com.belmoussaoui.snowglobe", "Snowglobe"));
    }

    #[test]
    fn dep11_yaml() {
        let c = parse_dep11(DEP11);
        assert_eq!(c.len(), 3, "the header and the font are skipped");
        assert_eq!(
            c[0],
            comp("hivelytracker", "Hively Tracker", "Tracker program for AHX/HVL", &["Multimedia"])
        );
        assert_eq!(
            c[1],
            comp(
                "freedoom",
                "Freedoom: Phase 1",
                "First-person shooter based on the Doom engine",
                &["Games"]
            )
        );
        assert_eq!(c[2].pkg, "trader");
        assert_eq!(yaml_str("'It''s'"), "It's");
    }

    #[test]
    fn catalog_merges_and_browses() {
        let mut cat = Catalog::default();
        cat.add(Source::Repo, "extra", parse_xml(ARCH, false));
        cat.add(Source::Flatpak, "flathub", parse_xml(FLATHUB, true));
        let firetools = Package::new(Source::Repo, "local", "firetools", "1", "", true);
        assert_eq!(cat.categories(&firetools), ["Utilities", "System"], "two apps in one package");
        let installed = HashSet::from(["gimp".to_string()]);
        let gimp = cat.browse(Source::Repo, "Graphics", &installed);
        assert_eq!(gimp.len(), 1);
        assert_eq!(
            (gimp[0].repo.as_str(), gimp[0].name.as_str(), gimp[0].installed),
            ("extra", "gimp", true)
        );
        let flat = cat.browse(Source::Flatpak, "Graphics", &HashSet::new());
        assert_eq!(
            (flat[0].repo.as_str(), flat[0].display.as_str()),
            ("flathub", "GNU Image Manipulation Program")
        );
        assert!(cat.browse(Source::Repo, "Games", &installed).is_empty());
        // Unknown packages: no categories, and the name rules decide.
        let lib = Package::new(Source::Repo, "extra", "libfoo", "", "", false);
        assert!(cat.categories(&lib).is_empty() && !cat.is_app(&lib));
        assert!(cat.is_app(&Package::new(Source::Npm, "npm", "node-gyp", "", "", false)));
    }

    #[test]
    fn library_names() {
        for n in [
            "libfoo",
            "lib32-glibc",
            "python-requests",
            "python3-requests",
            "python311-requests",
            "perl-json",
            "r-cran-ggplot2",
            "glibc-devel",
            "libc6-dev",
            "foo-dbgsym",
            "gimp-data",
            "gimp-lang",
            "kde-l10n-de",
            "firefox-i18n-de",
            "gstreamer1.0-plugins-good",
            "noto-fonts",
            "ttf-dejavu",
            "fonts-noto",
            "texlive-basic",
            "linux-headers",
            "vim-doc",
        ] {
            assert!(library_name(n), "{n} is not an app");
        }
        for n in [
            "firefox",
            "gimp",
            "libreoffice-fresh",
            "python3",
            "font-manager",
            "htop",
            "obs-studio",
            "golang",
        ] {
            assert!(!library_name(n), "{n} is an app");
        }
    }

    #[test]
    fn categories_map() {
        assert_eq!(main_category("Game"), Some("Games"));
        assert_eq!(main_category("WebBrowser"), Some("Internet"));
        assert_eq!(main_category("Settings"), Some("System"));
        assert_eq!(main_category("2DGraphics"), None);
        assert_eq!(snap_sections("Games"), ["games"]);
        assert!(CATEGORIES.iter().all(|c| !c.1.is_empty() && !c.2.is_empty()));
    }

    #[test]
    fn loads_files_from_disk() {
        let root = std::env::temp_dir().join(format!("appstream-test-{}", std::process::id()));
        let flat = root
            .join("home/.local/share/flatpak/appstream/flathub")
            .join(std::env::consts::ARCH)
            .join("active");
        let xml = root.join("usr/share/swcatalog/xml");
        let yaml = root.join("var/lib/swcatalog/yaml");
        for d in [&flat, &xml, &yaml] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(flat.join("appstream.xml"), FLATHUB).unwrap();
        std::fs::write(xml.join("extra.xml"), ARCH).unwrap();
        std::fs::write(yaml.join("Components-amd64.yml"), DEP11).unwrap();
        let b = test_backends(Native::Pacman);
        let cat = load_from(&root, Some(&root.join("home")), &b);
        let empty = load_from(&root.join("none"), None, &b);
        let _ = std::fs::remove_dir_all(&root);

        let repo = |n: &str| Package::new(Source::Repo, "local", n, "", "", true);
        assert_eq!(cat.browse(Source::Repo, "Graphics", &HashSet::new())[0].repo, "extra");
        assert_eq!(cat.browse(Source::Repo, "Games", &HashSet::new()).len(), 2);
        assert_eq!(cat.categories(&repo("freedoom")), ["Games"]);
        assert_eq!(cat.browse(Source::Flatpak, "Utilities", &HashSet::new())[0].repo, "flathub");
        assert!(cat.missing.is_none());
        assert_eq!(
            empty.missing.as_deref(),
            Some("No category data for pacman packages: install archlinux-appstream-data")
        );
    }

    /// Reads this system's catalogs (or a copy under LIVE_CATALOG_ROOT, with
    /// Flatpak's under its home/) and prints what each category lists.
    /// `cargo test -- --ignored live_catalog --nocapture`
    #[test]
    #[ignore]
    fn live_catalog() {
        let start = std::time::Instant::now();
        let (cat, errors) = match std::env::var_os("LIVE_CATALOG_ROOT").map(PathBuf::from) {
            Some(root) => {
                within(None, || load_from(&root, Some(&root.join("home")), &test_backends(Native::Pacman)))
            }
            None => within(None, || load(&Backends::detect())),
        };
        assert!(errors.is_empty(), "{errors:?}");
        println!("{} packages in {:?}, missing: {:?}", cat.apps.len(), start.elapsed(), cat.missing);
        for (name, _, _) in CATEGORIES {
            for source in [Source::Repo, Source::Flatpak] {
                let apps = cat.browse(source, name, &HashSet::new());
                let some: Vec<String> =
                    apps.iter().take(4).map(|p| format!("{}/{}", p.repo, p.display)).collect();
                println!("{name:<12} {:<8} {:>5}  {}", source.label(), apps.len(), some.join(", "));
            }
        }
        let libs = cat.apps.iter().filter(|(p, _)| library_name(&p.name)).map(|(p, _)| p.name.as_str());
        println!("apps the name rules alone would hide: {:?}", libs.collect::<Vec<_>>());
    }
}
