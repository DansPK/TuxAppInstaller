# TuxAppInstaller

[![CI](https://github.com/DansPK/TuxAppInstaller/actions/workflows/ci.yml/badge.svg)](https://github.com/DansPK/TuxAppInstaller/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A minimal terminal UI to **search, install, update and remove apps** on Linux,
macOS and Windows, with one interface for every major package manager.

Run it with `tuxappins` (or the full name `tuxappinstaller`).

```
 tuxappins   Search  Installed  Updates (2)                 Arch Linux · pacman   all · repo · aur · flatpak
╭ Search packages ──────────────────────────────────────────────────────────────────────────────────────╮
│› firefox                                                                                               │
╰────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭ Results (175) ───────────────────────────╮╭ Details ───────────────────────────────────────────────────╮
│› ✓ repo    firefox  Fast, Private & Safe ││firefox                                                     │
│    aur     firefox-bin  Standalone web br││extra/firefox  161.0.1-1  ✓ installed                       │
│    flatpak Firefox  Fast, Private & Safe ││                                                            │
│    repo    firefox-esr  Standalone web br││Fast, Private & Safe Web Browser                            │
╰──────────────────────────────────────────╯╰────────────────────────────────────────────────────────────╯
 space mark  i install  r remove  c clear marks  / search  tab installed  f filters  ? help  q quit
```

## Features

- **Search as you type** across your distro's repositories, the AUR, Flatpak, Snap, Homebrew,
  Chocolatey, npm and PyPI (through pipx),
  merged into one ranked list. Fast sources show up first; slower ones join as they arrive.
- **App details**: description, version, size, dependencies, homepage and more.
- **Install and remove**, one app or many at once: mark them with `space`, then install
  them all with a single confirmation.
- **Updates tab**: shows every app with a newer version (`current → new`). Update
  the ones you pick, or the whole system at once. The update count appears in the top bar.
- **Installed tab**: browse and filter what you have installed.
- **Categories and filters**: pick a category (Games, Graphics, Internet, Office,
  Development, Multimedia, Education, Science, System, Utilities) with an empty search box
  to list its apps without typing, or use it to narrow any list. Show several sources at
  once (for example repo + flatpak), only installed or not installed apps, or apps only
  (no libraries, `-dev`/`-doc` packages, fonts or plugins). Press `f`, or `ctrl-o` from the
  search box; the active filters show in the top bar.
- **Safe by design**: every action asks first and shows the exact command, then runs it
  in your terminal so you see the output and type your own password.
- **See what comes along**: the install popup lists the packages an install adds and
  the optional dependencies that aren't installed yet, with their descriptions. Press
  `o` to install the optional ones too, or to leave them out where the package manager
  installs them by default (apt Recommends); the command shown changes to match.
- **No repeated yes/no questions**: after you confirm in TuxAppInstaller, the package manager's
  own prompts are answered for you (`--noconfirm`, `-y`…), and TuxAppInstaller returns by itself
  when the command succeeds. Press `a` in the confirm popup to switch this off.
- **Tamper checks**: the confirm popup tells you whether your package manager verifies
  signatures and checksums, and warns about settings that turn this off (for example
  `SigLevel = Never`, `[trusted=yes]` or `gpgcheck=0`). For AUR packages it downloads the
  PKGBUILD and shows whether its source files are pinned by checksums. Press `v` to
  check installed files against the checksums recorded by the package manager.
- **Known vulnerabilities**: the details pane lists the known security vulnerabilities
  of the exact version, with the version that fixes each one. A red `!` in the Installed
  and Updates lists marks apps that a newer version (or the update) fixes, and the
  confirm popup names them, and the dependencies an install adds, before you install or
  update. Uses
  [OSV.dev](https://osv.dev) and the [Arch security tracker](https://security.archlinux.org);
  see [Vulnerability checks](#vulnerability-checks) for what is sent where.
- **Robust**: slow or stuck commands time out, searches for an old query are cancelled
  as you type, failures are shown instead of silently returning nothing, and nothing
  keeps running after you quit.
- Minimal look that uses your terminal's own colors.

## Supported package managers

The system package manager is detected automatically.

| Package manager      | Distros                                        |
| -------------------- | ---------------------------------------------- |
| `pacman` + `yay`/`paru` | Arch, Manjaro, EndeavourOS, CachyOS, Athena… (AUR through yay or paru) |
| `apt`                | Debian, Ubuntu, Linux Mint, Pop!_OS, Kali…     |
| `dnf` (dnf4 and dnf5)| Fedora, RHEL 8+, Rocky, AlmaLinux, CentOS Stream |
| `yum`                | RHEL / CentOS 7                                |
| `zypper`             | openSUSE Tumbleweed and Leap, SLE              |
| `apk`                | Alpine Linux                                   |
| `xbps`               | Void Linux                                     |
| `flatpak`            | any distro with Flatpak installed              |
| `snap`               | any distro with snapd installed                |
| `choco`              | **Windows** ([Chocolatey](https://chocolatey.org)). Needs an administrator terminal, or [gsudo](https://github.com/gerardog/gsudo) installed |
| `npm`                | any OS with Node.js: global packages (`npm install -g`). Uses `sudo` only when the global folder isn't writable by you |
| `pipx` / `pip`       | any OS with Python: apps from PyPI, each in its own environment with pipx. Falls back to `pip install --user` when pipx is missing (not on distros that protect the system Python, such as Arch and Debian: install pipx there) |
| `brew`               | **macOS** (formulae and casks, i.e. apps like Firefox or VS Code) and any Linux distro with [Homebrew](https://brew.sh) (formulae). Runs as your user, never with sudo |

To force a specific manager, set `PKG_MANAGER`, e.g. `PKG_MANAGER=apt tuxappins`.

## Installation

### Prebuilt binary (any distro, no Rust needed)

Download the archive for your CPU (`x86_64` or `aarch64`) from the
[Releases](https://github.com/DansPK/TuxAppInstaller/releases) page. The binary
is static, so it runs on any distro:

Download the matching `.sha256` file too, and check that the archive wasn't
corrupted or tampered with before installing:

```sh
sha256sum -c tux-app-installer-*-x86_64-unknown-linux-musl.sha256   # must say OK
tar xf tux-app-installer-*-x86_64-unknown-linux-musl.tar.gz
install -Dm755 tuxappins ~/.local/bin/tuxappins
ln -sf tuxappins ~/.local/bin/tuxappinstaller
```

### macOS

Install [Homebrew](https://brew.sh) first; TuxAppInstaller uses it to install apps. Then download
the archive for your Mac from [Releases](https://github.com/DansPK/TuxAppInstaller/releases)
(`aarch64-apple-darwin` for Apple Silicon M1/M2/M3/M4, `x86_64-apple-darwin` for Intel),
plus its `.sha256` file:

```sh
cd ~/Downloads
shasum -a 256 -c tux-app-installer-*-apple-darwin.sha256   # must say OK
tar xf tux-app-installer-*-apple-darwin.tar.gz
mkdir -p ~/.local/bin
install -m755 tuxappins ~/.local/bin/tuxappins
ln -sf tuxappins ~/.local/bin/tuxappinstaller
```

If you downloaded the archive with a browser, macOS may block the binary because it
isn't signed by Apple. Allow it with
`xattr -d com.apple.quarantine ~/.local/bin/tuxappins`.
Building from source (below) works on macOS too (`brew install rust`).

### Windows

Install [Chocolatey](https://chocolatey.org/install) first. Download the
`x86_64-pc-windows-msvc` `.zip` from [Releases](https://github.com/DansPK/TuxAppInstaller/releases)
plus its `.sha256` file, and check it in PowerShell:

```powershell
(Get-FileHash .\tux-app-installer-*-x86_64-pc-windows-msvc.zip -Algorithm SHA256).Hash
Get-Content .\tux-app-installer-*-x86_64-pc-windows-msvc.sha256   # the hashes must match
```

Unzip it and put `tuxappins.exe` in a folder on your `PATH` (copy it as
`tuxappinstaller.exe` too for the full name). Run it in Windows Terminal (the classic
console works too, with simpler symbols). Chocolatey needs
administrator rights: open the terminal "as administrator", or install
[gsudo](https://github.com/gerardog/gsudo) (`choco install gsudo`) and TuxAppInstaller will
use it to ask for elevation only when installing. npm and pipx work on Windows too.

### From source (any distro, macOS or Windows)

You need [Rust](https://www.rust-lang.org/tools/install) 1.88 or newer.

```sh
git clone https://github.com/DansPK/TuxAppInstaller.git
cd TuxAppInstaller
./install.sh
```

This builds the app and installs `tuxappins` and `tuxappinstaller` to
`~/.local/bin` (no root needed). Remove it with `./install.sh uninstall`.

### Arch Linux package

```sh
git clone https://github.com/DansPK/TuxAppInstaller.git
cd TuxAppInstaller/packaging
makepkg -si
```

This installs to `/usr/bin`. Remove it with `sudo pacman -R tux-app-installer`.

## Usage

```sh
tuxappins            # open the app
tuxappins firefox    # open it and search for "firefox" right away
tuxappins --ask      # let the package manager ask its own yes/no questions
tuxappins --help
```

Start typing to search. `✓` marks installed apps and `●` marks apps you've selected. A red
`!` marks apps with a known vulnerability that a newer version fixes. In a narrow terminal
the top bar keeps the tabs whole and leaves out, in turn, the distro, the package manager
and the sources that aren't selected.

### Keys

| Key | Action |
| --- | --- |
| type | search (results update as you type) |
| `←` `→` `home` `end` | move the cursor in the search box |
| `ctrl-u` / `ctrl-w` | delete to the start / delete the previous word |
| `enter` | jump to the results list |
| `↑` `↓` / `j` `k` | move |
| `space` | mark / unmark an app (marks stay while you search for more) |
| `i` | install marked apps (or the selected one) |
| `r` | remove marked apps (or the selected one) |
| `u` | (Updates tab) update the marked apps in the list, or the selected one when none of them has an update |
| `U` | update everything |
| `c` | clear all marks |
| `v` | verify the files of marked (or the selected) installed apps |
| `a` | (confirm popup) turn auto-answering of prompts on or off |
| `o` | (install popup) install the optional dependencies too, or not |
| `tab` / `shift-tab` | switch between Search, Installed and Updates |
| `f` / `ctrl-o` | filters: sources (several at once), installed / not installed, apps only, category. `f` used to cycle the source; `ctrl-f` still does |
| `1`–`9` | show one source (`1` = all, then the sources in the order of the top bar) |
| `ctrl-f` | cycle the source filter (all / repo / aur / flatpak / snap / brew / choco / npm / pip) |
| `/` | back to the search box |
| `pgup` / `pgdn` | scroll the details pane |
| `R` | refresh / re-check for updates |
| `?` | help (`↑` `↓` `pgup` `pgdn` scroll it when it doesn't fit, any other key closes it) |
| `q` / `esc` / `ctrl-c` | quit |

## How it works

TuxAppInstaller is a front end: it runs your package manager's own commands and reads their
output. Searching, browsing and checking for updates never need root. Installing,
removing and updating show you the exact command (for example `sudo apt install …`,
`sudo dnf upgrade …`, `yay -S …`, `flatpak install …`) and run it in your terminal
once you confirm.

Notes for some distros:

- **Arch**: updates are checked with `checkupdates` (from `pacman-contrib`, which also
  needs `fakeroot`) when both are installed, so the check is fresh and safe without root. Arch doesn't support updating
  single repo packages (partial upgrades), so updating any repo package runs a full
  `yay -Syu` / `sudo pacman -Syu`. AUR, Flatpak, Snap and Homebrew apps can be updated one by one.
- **Debian / Ubuntu**: the update list comes from the package lists of your last
  `apt update`. "Update everything" (`U`) runs `apt update` first.
- **openSUSE Tumbleweed**: "update everything" uses `zypper dup`, as recommended for
  rolling releases.
- **Tamper checks**: your package manager already refuses packages whose signature or
  checksum is wrong. TuxAppInstaller reads its config (`/etc/pacman.conf`, apt sources and
  `apt.conf.d`, dnf/yum/zypper repo files, Flatpak remotes) and warns in the confirm
  popup when a setting lets unsigned packages in. AUR packages are built from
  user-submitted PKGBUILDs: TuxAppInstaller fetches the PKGBUILD and reports whether each
  downloaded file has a checksum (`✓`), is a git source (normal for `-git` packages),
  is not checked (`SKIP`, `⚠`) or has no checksums at all (`✗`). Note that
  auto-answering also skips the AUR helper's PKGBUILD review; use `tuxappins --ask` if you
  review PKGBUILDs before building.
- **Untrusted text**: names, descriptions and errors come from package managers,
  registries and the network, where anyone can publish. TuxAppInstaller draws them
  without terminal control characters and escape sequences, so a package description
  can't set your window title, write to your clipboard or redraw the screen.
- **Dependencies** are worked out without root, in the background while the install
  popup is open: `pacman -Sp` (everything pacman would install) and the optional
  dependencies from `pacman -Si` that `pacman -T` reports missing; for AUR packages
  their direct dependencies from the AUR's web API; `apt-get install -s` with and
  without `--no-install-recommends` (the difference is the Recommends apt installs
  by default); `apk add -s`, `xbps-install -n` and `brew deps`. Optional dependencies
  on adds `pacman -S --asdeps --needed …` (through yay/paru when an AUR package is
  involved); off adds `--no-install-recommends` to apt. npm, pipx, Flatpak, Snap and
  Chocolatey handle dependencies themselves, and the popup says so.
- **Verify** (`v`) runs `pacman -Qkk`, `dpkg --verify`, `rpm -V`, `xbps-pkgdb` or
  `apk audit` and lists every file that no longer matches its package.
- **Homebrew**: found on your `PATH` or in `/home/linuxbrew/.linuxbrew`. Brew checks the
  sha256 of every download itself. "Update everything" runs `brew update` and `brew upgrade`.
- **Chocolatey**: the details pane shows each package's moderation status (approved,
  exempted or not approved) and whether choco checks download checksums. TuxAppInstaller warns
  when `checksumFiles` is off, `allowEmptyChecksums` is on, or a source uses plain
  `http://`. "Update everything" runs `choco upgrade all`.
- **npm**: updates use `npm install -g name@latest`, because `npm update -g` stays
  inside the saved version range and misses major versions. npm checks the integrity
  hash of every download.
  Distro npm (Arch, Debian, Fedora…) keeps global packages in `/usr`, where the
  system package manager also installs npm itself and some modules. TuxAppInstaller hides the
  modules your package manager owns, so they can't be removed through npm, and won't
  `sudo npm install -g` into `/usr`: run `npm config set prefix ~/.local` (with
  `~/.local/bin` on your `PATH`) to install global packages as your own user.
- **PyPI (pipx / pip)**: PyPI has no search API any more, so search finds a project
  only by its exact name (`httpie`, `black`…). pipx installs each app in its own
  environment and never needs root.
- **Categories** come from the AppStream catalogs already on disk, read once in the
  background: `/usr/share/swcatalog/xml` (Arch: `archlinux-appstream-data`, Fedora:
  `appstream-data`), `/var/lib/swcatalog/yaml` (Debian / Ubuntu: `appstream`, refreshed by
  `apt update`), the older `app-info` folders, and each Flatpak remote's `appstream.xml`.
  Browsing a category lists those apps plus the matching Snap Store sections
  (`snap find --section=games`…). On Arch it keeps the ones in your enabled repos
  (`pacman -Sl`), so an app from a disabled `multilib` doesn't show up. Freedesktop categories map to the ten main ones
  (AudioVideo → Multimedia, Network → Internet…). Apps only keeps what the catalogs list
  as apps and, for anything else, hides names like `lib*`, `*-dev`, `*-doc`, `python3-*`,
  `fonts-*` or `*-plugins`; npm and PyPI results are always kept.
- If `sudo` isn't installed but `doas` is, `doas` is used. When run as root, no prefix
  is added. On Windows, `gsudo` is used when TuxAppInstaller isn't already elevated.

### Vulnerability checks

TuxAppInstaller looks up known vulnerabilities for the version you have (or would install).
It does this for the app you select (details pane), for the Installed and Updates
lists once they have loaded (one batched request), and for the apps in the install /
update popup. Search results are not checked as you type. Results are kept for the session.

What goes where:

- **api.osv.dev** gets the **names and versions** of the packages being checked (npm,
  PyPI, and repo packages on the distros below), over HTTPS. On Debian, Ubuntu and
  Alpine that is the source package name (`glibc` for `libc6`). Nothing else is sent.
- **Arch**: TuxAppInstaller downloads the public list
  `https://security.archlinux.org/issues/all.json` once per run and matches it locally.
  Nothing about your packages is sent.
- `NO_VULN_CHECK=1 tuxappins` turns all of this off; the details pane then says
  `off (NO_VULN_CHECK=1)`.

| Source | Database | Checked |
| --- | --- | --- |
| Arch repo packages (pacman) | Arch security tracker | ✓ |
| Debian, Ubuntu (apt) | OSV (`Debian:12`, `Ubuntu:24.04:LTS`…) | ✓, by source package |
| Alpine (apk) | OSV (`Alpine:v3.20`…) | ✓, by origin package |
| Rocky Linux, AlmaLinux (dnf) | OSV (`Rocky Linux:9`, `AlmaLinux:9`) | ✓ |
| openSUSE Leap and Tumbleweed (zypper) | OSV (`openSUSE:Leap 15.6`, `openSUSE:Tumbleweed`) | ✓ |
| npm | OSV (`npm`) | ✓ |
| PyPI (pipx / pip) | OSV (`PyPI`) | ✓ |
| Fedora, RHEL, CentOS, SLE, Void, other distros | none in OSV that TuxAppInstaller can map | `? not checked` |
| AUR, Flatpak, Snap, Homebrew, Chocolatey | none | `? not checked` |

The details pane shows `✓ no known vulnerabilities`, `⚠ N known vulnerabilities,
M fixed in <version>`, or (muted) `N known vulnerabilities, no fix released yet`,
followed by each one. Debian's and Ubuntu's feeds list many CVEs that no release
fixes yet: on a test Ubuntu 26.04 system, 9 of 21 manually installed packages had one,
but only 3 had one that a newer version fixes. So only the fixable ones get the red `!`
and appear first. A lookup that fails says `? couldn't check: …`, never `✓`, and is tried
again the next time the list loads (`R`) or the popup opens; answers are kept for the session.

## Known limitations

- **npm with your distro's npm** (Arch, Debian, Fedora…): its global folder is `/usr`,
  so TuxAppInstaller won't install there unless you run it as root. Run
  `npm config set prefix ~/.local` (with `~/.local/bin` on your `PATH`) once to
  install global packages as your own user. Modules your system package manager
  installed (npm itself, node-gyp…) are hidden from the npm list: manage them with
  that package manager.
- **PyPI search finds exact names only**: PyPI has no search API any more, so
  `httpie` finds HTTPie but `http` doesn't.
- **pip without pipx**: distros that protect the system Python (Arch, Debian…) refuse
  `pip install --user`. Install pipx (`python-pipx` on Arch, `pipx` on Debian/Ubuntu).
- **npm and PyPI packages aren't signed or reviewed**: anyone can publish them. The
  confirm popup says so.
- **Chocolatey needs administrator rights**: start `tuxappins` in a terminal opened "as
  administrator", or install [gsudo](https://github.com/gerardog/gsudo).
- **Windows installs aren't tested automatically**: installing, updating and removing
  with Chocolatey, npm and pipx was tried by hand on Windows 10 and 11, from an
  administrator terminal and through gsudo. CI reads real choco output on Windows
  (search, info, installed, outdated, settings), but doesn't install anything.
- **pipx after an administrator terminal (Windows)**: pipx run as administrator, by
  TuxAppInstaller in an administrator terminal or by hand, makes its folders
  readable by administrators only. pipx then fails in a normal terminal with
  `PermissionError: [Errno 13] Permission denied`. Use one kind of terminal for pipx (a
  normal one with gsudo is enough for Chocolatey), or delete `%LOCALAPPDATA%\pipx` and
  `%LOCALAPPDATA%\pip\cache` and install the pipx apps again.
- **Dependency list**: not shown yet for dnf, yum and zypper (they list it themselves
  when they run). AUR packages show their direct dependencies only. Optional
  dependencies that are a group or a virtual name (pacman's `firefox-i18n`,
  `hunspell-dictionary`) aren't offered, so TuxAppInstaller never picks a provider for you.
  The apk, xbps and Homebrew lookups haven't been tried on real installs yet.
- **Vulnerability checks don't cover everything**: no database is used for the AUR,
  Flatpak, Snap, Homebrew, Chocolatey or Fedora / RHEL / SLE, and Linux Mint, Pop!_OS and
  other derivatives aren't mapped to their base release. Rocky Linux and openSUSE
  advisories name source packages, so their sub-packages (`openssl-libs`) aren't matched.
  On openSUSE, installed packages and search results have no version, so only the
  details pane and the Updates tab are checked. Vulnerabilities aren't ranked by severity.
- **Categories need AppStream data**: AUR, npm, PyPI, Homebrew and Chocolatey packages
  have none, and most command line tools aren't in the catalogs, so they're hidden while a
  category is chosen (the list title says so). Snaps get a category only when browsing.
  Without the distro's catalog, the filter popup names the package to install (for example
  `archlinux-appstream-data`). Categories on openSUSE, Alpine and Void are untested.
- **Building from source needs Rust 1.88 or newer.**

## Development

```sh
cargo build --release     # build
cargo test                # parser and command tests for every package manager
cargo clippy --all-targets -- -D warnings
cargo fmt
```

CI runs all of these on every push, and also checks that the code still builds with the
minimum supported Rust version (1.88, required by ratatui; it also has the safe argument quoting for
Windows `.cmd` programs like npm). CI also builds and tests on Windows. Pushing a tag like `v0.2.0` builds static
binaries and attaches them to a GitHub release. CI also audits the Rust dependencies with
`cargo audit` when `Cargo.lock` or `Cargo.toml` changes, and weekly.

The code is organized as:

- `src/main.rs`: app state, keys and the event loop
- `src/ui.rs`: drawing (built with [ratatui](https://ratatui.rs))
- `src/backend/`: one module per package manager (`pacman.rs`, `apt.rs`, `dnf.rs`,
  `yum.rs`, `zypper.rs`, `apk.rs`, `xbps.rs`, `flatpak.rs`, `snap.rs`, `brew.rs`,
  `choco.rs`, `npm.rs`, `pip.rs`)
- `src/backend/json.rs`: a small JSON reader for the tools that print JSON
- `src/backend/appstream.rs`: app categories and "apps only", from the AppStream catalogs on disk
- `src/backend/trust.rs`: auto-answering prompts, signature/checksum checks and verify
- `src/backend/vuln.rs`: known vulnerabilities (OSV.dev, Arch security tracker)
- `src/backend/run.rs`: runs commands with a timeout and cancellation, and collects errors

Adding a package manager means writing one module with the same small set of
functions (`search`, `installed`, `details`, `install`, `remove`, `updates`, `update`,
`full_update`) and adding it to the `Native` list in `src/backend/mod.rs`. Keep the
parsing in small pure functions and add tests with real output from that tool.

## Contributing

Issues and pull requests are welcome, especially reports from distros and package
manager versions that haven't been tried yet.

## License

[MIT](LICENSE) © 2026 DansPK
