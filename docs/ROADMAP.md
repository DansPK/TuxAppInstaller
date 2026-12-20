# TuxAppInstaller roadmap

Status: **plan only, nothing implemented yet.** Written 2026-12-21, after the v0.5.3 release.

> **Disclaimer:** this roadmap is a plan, not a promise. Features, their order, version
> numbers and dates are subject to change as work goes on, as users report what they
> need, and as package managers change. Nothing here is guaranteed to ship in the version
> shown, or at all.

| Version | Theme |
| --- | --- |
| [0.5.4](#054-refresh-and-correct-security-checks) | Refresh for Installed and Updates; foundations and security-check correctness (#37–#43, #49, #51) |
| [0.6.0](#060-transactions-performance-structure-and-coverage) | Batch results and history, performance, refactor, distro test matrix, security overview, WinGet/Scoop (#44–#48, #50, #52) |
| [0.6.1](#061-popular-software-by-category) | Popular software by category: a curated catalog |
| [0.6.2](#062-popular-software-installed-with-curl) | Popular software that installs with `curl … \| sh`: curated install scripts |
| [0.6.3](#063-mouse-support) | Mouse support: click, scroll, tabs and popups |
| [0.7.0](#070-your-setup-anywhere) | Your setup, anywhere: export/restore apps across distros, safer updates, cleanup, command-line mode, settings file |
| [0.7.1](#071-install-generator-tab) | Install generator tab: pick apps, save them as a TOML list or a standalone install script for other systems |
| [0.7.2](#072-appimage-nix-fuzzing-diagnostics-no_color) | AppImage and Nix sources, parser fuzzing, `--diagnose`, `NO_COLOR` |
| [0.8.0](#080-firmware-updates) | Firmware updates through fwupd |
| [1.0.0](#100-stable-release-and-publishing) | Stable release: published to package managers |
| [Ongoing](#ongoing-polish) | Polish in every release |

How every release is worked:

- **One PR per issue**, or per small group of related issues, with `Fixes #N` in the description so the issue closes when the PR merges.
- **A GitHub milestone for each version** to track its issues.
- **CI must pass** (Linux, MSRV, macOS, Windows, cargo audit) before merging.
- **The issues came from a static code review**, so every fix starts by reproducing the problem or writing a failing test.
- **Release steps:**
  1. Bump `Cargo.toml`, `Cargo.lock`, `packaging/PKGBUILD` and `.github/ISSUE_TEMPLATE/bug_report.yml`.
  2. Merge.
  3. Push the `vX.Y.Z` tag.
  4. Write release notes.

**Polish continues in every release** alongside the planned work; see [Ongoing polish](#ongoing-polish).

Sizes: **S** is a day or less, **M** a few days, **L** a week or more.

---

## 0.5.4: refresh and correct security checks

### Feature: refresh for the Installed and Updates tabs

**How it works today**

- `R` reloads the current list, but only from what is already on disk. The package lists used by some managers can be days old:

  | Manager | Where its update list comes from |
  | --- | --- |
  | apt | the last `apt update` |
  | zypper | `--no-refresh` |
  | brew | the last `brew update` |
  | pacman without `checkupdates` | `pacman -Qu` |

- Vulnerability results are kept for the whole session.
- Repository trust warnings are read once, at startup.
- `R` is shown in the footer only on the Updates tab.

**Plan: two levels of refresh**

| Key | Name | What it does | Root |
| --- | --- | --- | --- |
| `R` | Refresh | Reloads the list, checks vulnerabilities again for the listed apps (instead of reusing session results), re-reads the trust config, clears the details cache | No |
| `ctrl-r` | Sync | Downloads fresh package lists, then does a Refresh | Only where the manager needs it |

What Sync runs for each manager:

| Manager | Sync command | Notes |
| --- | --- | --- |
| apt | `sudo apt update` | through the confirm popup |
| zypper | `sudo zypper refresh` | through the confirm popup |
| dnf / yum | `dnf makecache` / `yum makecache` | runs as your user, in the background |
| brew | `brew update` | runs as your user, in the background |
| pacman | nothing extra with `checkupdates` | without it, suggest `pacman-contrib`; **never** `pacman -Sy` (it leads to partial upgrades) |
| apk / xbps | `sudo apk update` / `sudo xbps-install -S` | through the confirm popup |
| Flatpak, Snap, AUR, npm, pipx, Chocolatey | none | they ask online every time, so Refresh is enough |

- **Root commands** use the usual confirm popup, which shows the exact command and lets you type your own password. Commands without root run in the background with a "syncing…" status.
- **The list title shows freshness**, for example `Updates (12) · checked 14:02`. On apt it also shows how old the package lists are (from the age of `/var/lib/apt/lists`).
- **The footer** in both tabs shows `R refresh` and `ctrl-r sync`. The help screen and the README keys table are updated to match.
- **Tests:**
  - the Sync command for each manager
  - both keys in both tabs
  - Refresh drops cached vulnerability results
  - Refresh re-reads the trust warnings

This also covers part of #40 (refreshing old results) and #41 (re-checking trust on demand).

### Phase 1: foundations

| # | Fix | Size |
| --- | --- | --- |
| [#42](https://github.com/DansPK/TuxAppInstaller/issues/42) | `run.rs` returns a structured result: exit status, timeout, cancelled, stdout/stderr, truncated. Output limits; process and pipe cleanup stays bounded after the main process exits; each manager decides which nonzero exit codes are expected. Keep the Windows cancellation fix from #31 | M |
| [#43](https://github.com/DansPK/TuxAppInstaller/issues/43) | A stable package identity (remote, architecture, branch/channel, user/system scope) used for marks, details, installed status, updates and commands. Keep the cross-tab matching from #24/#28. Fixtures with several Flatpak remotes, branches and installations | M |

### Phase 2: correct security checks

| # | Fix | Size |
| --- | --- | --- |
| [#38](https://github.com/DansPK/TuxAppInstaller/issues/38) | Verify reports which packages were checked, skipped or unsupported; uses wording that fits each manager (integrity, not authenticity or malware); reports command errors separately from changed files | S |
| [#41](https://github.com/DansPK/TuxAppInstaller/issues/41) | Trust config shows four states: checked, warning, unreadable, not covered. Shows what is covered, including included files where supported. Refresh re-reads it | S–M |
| [#40](https://github.com/DansPK/TuxAppInstaller/issues/40) | A malformed advisory response counts as "couldn't check", never "clean". Handles paging and duplicate advisory IDs, or says the results are truncated. Results get a timestamp and an expiry. Coverage documented for each source | M |
| [#39](https://github.com/DansPK/TuxAppInstaller/issues/39) | Version comparison that follows each ecosystem's rules (SemVer, Debian epochs and revisions, Python, Arch). Shows which advisories an update fixes, which remain and which it adds. Never suggests a fix version that hasn't been checked | M |
| [#37](https://github.com/DansPK/TuxAppInstaller/issues/37) | Checks the versions that will actually be installed. Each check is pending, done, found problems, unsupported or failed. Confirming without a completed check needs an explicit OK, with an optional strict mode. Checks run again if the versions change; the UI stays responsive | L |

### Phase 3: releases and docs

| # | Fix | Size |
| --- | --- | --- |
| [#49](https://github.com/DansPK/TuxAppInstaller/issues/49) | Pin third-party actions to full commit SHAs, with the update steps documented. Give each job only the permissions it needs. Build provenance attestations and an SBOM. `SECURITY.md` with a private way to report vulnerabilities. All of it must work with the SHA-256 git repo | M |
| [#51](https://github.com/DansPK/TuxAppInstaller/issues/51) | `CONTRIBUTING.md`: setup, fmt/clippy/test, PR expectations, how a package manager module works, test-fixture conventions, testing without changing your system, good first tasks, release steps | S |

---

## 0.6.0: transactions, performance, structure and coverage

| # | Fix | Size |
| --- | --- | --- |
| [#44](https://github.com/DansPK/TuxAppInstaller/issues/44) | Results for each command in a batch (done, failed, not run), then reload what is actually installed. A local history with timestamps, commands with private details removed, and outcomes. No promise of rollback | M–L |
| [#46](https://github.com/DansPK/TuxAppInstaller/issues/46) | Compare the hand-written JSON reader with serde_json: binary size, speed, malformed and Unicode input. Write down the decision; if switching, move one module at a time | M |
| [#47](https://github.com/DansPK/TuxAppInstaller/issues/47) | A limit on background work, with cancellation, de-duplication and priority for the app on screen. Limits on cache sizes. Benchmarks (responsiveness, time to first result, memory, binary size) and a test with a slow backend | M–L |
| [#45](https://github.com/DansPK/TuxAppInstaller/issues/45) | A small backend interface (identity, capabilities, search, installed, details, updates, planning commands). Split `main.rs` into state, events and running commands. Move one backend first; no big-bang rewrite | L |
| [#48](https://github.com/DansPK/TuxAppInstaller/issues/48) | Container tests in CI: Arch, Debian/Ubuntu, Fedora, Alpine, openSUSE, Void. Read-only tests by default; tests that install things run separately. Publish a table of the distro and manager versions tested | L |
| [#50](https://github.com/DansPK/TuxAppInstaller/issues/50) | A security overview: packages scanned, findings, unknowns, when they were checked, fixes available. Local JSON export. Needs #37, #39 and #40 first | L |
| [#52](https://github.com/DansPK/TuxAppInstaller/issues/52) | WinGet and Scoop: first write down their output formats, package identity and admin-rights behavior, then add them one at a time with read-only Windows CI tests. Works best after #45 | L |

Suggested order: #45 first (it makes #52 and the 0.6.1 catalog easier), then #44, #47 and #46, then #48, #50 and #52.

---

## 0.6.1: popular software by category

### Goal

When the search box is empty, show a hand-picked list of the most popular apps in each
category: one key to install a browser, an editor or a chat app, without knowing package
names.

This is not the same as the existing category filter. That filter reads the distro's
AppStream catalog, which lists *everything*. This feature is a short list chosen by us.

### Categories (first draft)

| Category | Examples |
| --- | --- |
| Browsers | Firefox, Chromium, Brave, Google Chrome, Vivaldi |
| Communication | Discord, Signal, Telegram, Slack, Thunderbird, Element |
| Development | VS Code, Neovim, JetBrains Toolbox, Git, Docker, Podman |
| Terminal tools | htop/btop, ripgrep, fd, bat, fzf, tmux, zsh |
| Multimedia | VLC, mpv, Spotify, OBS Studio, Audacity, Kdenlive |
| Graphics | GIMP, Inkscape, Krita, Blender, darktable |
| Office | LibreOffice, OnlyOffice, Obsidian, Okular, Zotero |
| Gaming | Steam, Lutris, Heroic, Bottles, RetroArch |
| Security and privacy | KeePassXC, Bitwarden, ProtonVPN, Wireshark, VeraCrypt |
| System utilities | GParted, Timeshift, BleachBit, Flatseal, Syncthing |
| Cloud and containers | kubectl, Helm, Terraform, AWS CLI, rclone |
| AI tools | Ollama, LM Studio, Claude Code (installed by script, so in 0.6.2) |

### Design

- **The catalog is a TOML file in the repo** (`catalog/popular.toml`), built into the binary with `include_str!`.
  - Nothing is fetched at run time.
  - Changes are reviewed in PRs and ship with releases.
- **Each entry has:**
  - a display name, category, description and homepage
  - its package name for each source: pacman, AUR, apt, dnf, zypper, apk, xbps, Flatpak ID, Snap, brew formula or cask, choco, and later winget and scoop
- **Choosing the source:**
  - Prefer the distro's repo, then Flatpak, then the others.
  - A setting changes the order (for example "Flatpak first").
  - The details pane shows every source an app is available from, so you can pick another.
- **UI:**
  - A **Popular** view on the Search tab when the search box is empty, with a category picker.
  - Installed apps show `✓`, and marking and installing work as they do today.
- **Design the schema to allow a `script` source** for 0.6.2 from the start.
- **Uses the package identity from #43** to match a catalog entry to the right package in each source.

### Tests and checks

- Unit tests:
  - every entry has at least one source
  - names and IDs are in a valid format
  - there are no duplicates
- A CI job (building on #48) checks that the catalog's names really exist in the Arch, Debian, Fedora and Flathub containers, so renamed or removed packages are caught.
- A curation guide in `CONTRIBUTING.md` explains how to propose an app, what counts as popular, and that every app must be available from at least one trusted source.

---

## 0.6.2: popular software installed with curl

### Goal

Many popular tools aren't in distro repos and are installed with a one-line script
(`curl -fsSL https://… | sh`). Offer a short, hand-picked list of these, with the same
safety as everything else: show first, ask, then run in your terminal.

### Candidate list

| Tool | Category |
| --- | --- |
| rustup (Rust) | Development |
| nvm, fnm, Volta | Development (Node.js versions) |
| Bun, Deno | Development |
| uv | Development (Python) |
| pnpm | Development |
| SDKMAN! | Development (Java) |
| mise | Development (tool versions) |
| Homebrew | System (on Linux) |
| Nix (installer) | System |
| Oh My Zsh, Starship | Terminal |
| Docker (get.docker.com) | Containers |
| k3s | Containers |
| Tailscale | Networking |
| Ollama | AI tools |
| Claude Code | AI tools |

Every URL, platform and uninstall step is checked against the project's official
documentation during curation. The list stays short; we add a tool only when it's popular
and its maintainers publish the script officially.

### Design

- **Each entry in the 0.6.1 catalog gets a `script` source:**
  - the official script URL (HTTPS only, on the project's own domain)
  - the platforms it supports (Linux, macOS, Windows PowerShell `irm … | iex` where offered)
  - the command to check it's installed and print its version (for example `rustup --version`)
  - its update command (`rustup update`, `bun upgrade`, `deno upgrade`, `uv self update`…)
  - its uninstall command (`rustup self uninstall`…), or uninstall steps when it has none
- **Shown as a new source tag, `script`,** with its own color and a source filter key.
- **Installing:**
  1. Download the script to a temporary file. It never pipes straight into `sh`.
  2. Show its URL, size and sha256 in the confirm popup, with a key to **read the whole script** in a pager first.
  3. Run it in your terminal like any other command, as your user. A script that needs root asks for it itself.
- **Trust, shown honestly:**
  - The popup says plainly that scripts aren't signed or reviewed by a package manager.
  - Only HTTPS and the domains in the catalog are allowed, and redirects to other domains are refused.
  - A known checksum is checked where the project publishes one (rustup-init, for example).
  - Vulnerability status shows as `? not checked`.
- **Installed and Updates tabs:**
  - Detect script-installed tools with their version command.
  - Updates use each tool's own update command.
  - Nothing is detected that the catalog doesn't list.
- **`NO_SCRIPTS=1`** hides the source completely.

### Tests and checks

- Unit tests: catalog entries are valid (HTTPS, an allowed domain, a version command, an uninstall entry).
- Tests for the download, sha256 and domain checks, including a redirect to another domain being refused.
- A weekly CI job checks that every script URL still answers with 200 on its own domain, and opens an issue if not.
- README: a "Script installs" section listing what is offered and what is and isn't checked.

---

## 0.6.3: mouse support

### Goal

Use the app with the mouse as well as the keyboard. Every mouse action has a key that
does the same thing, so nothing works only with the mouse.

### Design

| Mouse action | Effect |
| --- | --- |
| Click a list row | select it (the details pane follows) |
| Double-click a list row | mark / unmark it (same as `space`) |
| Scroll wheel over the list | move through the results |
| Scroll wheel over the details pane or help | scroll it |
| Click a tab (Search, Installed, Updates) | switch to it |
| Click the search box | focus it and put the cursor where you clicked |
| Click a source in the top bar | show only that source (same as `1`–`9`) |
| Click a footer hint (`i install`, `r remove`…) | run that key |
| Click a choice in a popup (`y yes`, `n no`, `a`, `o`) | the same as pressing that key |
| Click a filter row in the filter popup | toggle it |

- **Mouse capture:** turned on with crossterm's `EnableMouseCapture`, and always turned off again when leaving: on quit, on a panic, and while a command runs in the terminal (`run_external`), so the command's own output can be selected and scrolled normally.
- **Copying text from the app:** holding `shift` while dragging still selects text in most terminals; the help screen says so.
- **Turning it off:** a `--no-mouse` flag and `NO_MOUSE=1`, and a `mouse = false` setting once the 0.7.0 settings file exists.
- **Hit testing:** every drawn area (tabs, list rows, panes, popup buttons, footer hints) records its screen rectangle while drawing, so clicks are matched against what is actually on screen, including in narrow terminals where the top bar drops items.
- **The dangerous actions stay deliberate.** A click can open the confirm popup, but running a command still needs a click on `y yes` (or pressing `y`) inside it, just like the keyboard.

### Tests and checks

- Unit tests that feed mouse events into `on_key`/`on_mouse`: click to select, double-click to mark, scroll, tab clicks, popup buttons, clicks outside any area doing nothing.
- A test that mouse capture is turned off around `run_external` and on exit.
- Manual checks in Windows Terminal, the classic Windows console, GNOME Terminal, Konsole, Alacritty, kitty, macOS Terminal and iTerm2, and inside tmux.

---

## 0.7.0: your setup, anywhere

The theme: make the app useful beyond searching and installing, for **setting up a
machine, keeping it safe and keeping it tidy**.

### Headline: export and restore your apps

- **`tuxappins export > my-apps.toml`** saves the apps you installed on purpose, from every source: repo, AUR, Flatpak, Snap, brew, npm, pipx and scripts (0.6.2). Dependencies aren't included.
- **`tuxappins import my-apps.toml`** shows the whole list in the usual confirm popup, grouped by source, and installs it. It also works from the TUI: an "Import a list" action.
- **Restoring on a different system:** the 0.6.1 catalog maps each app to its package name in every source, so a profile made on Arch can be restored on Fedora, Debian or macOS (`firefox` → `firefox` / `org.mozilla.firefox` / cask `firefox`). The source order from the settings file decides where each app comes from.
- **Nothing is skipped silently.** Apps that can't be mapped, or aren't available on this system, are listed with the reason, before anything is installed.
- **The file is readable and can be edited by hand,** so it can live in a dotfiles repo:

  ```toml
  [[app]]
  name = "Firefox"
  catalog = "firefox"              # catalog entry, when there is one
  installed_from = "repo:firefox"  # where it came from on the exporting machine

  [[app]]
  name = "ripgrep"
  installed_from = "repo:ripgrep"
  ```

- **Afterwards,** the result for each app is shown with the per-command results from #44, and recorded in the history.

Built on: #43 package identity, the 0.6.1 catalog, #44 batch results and history.

### Safer updates

- **Snapshot before a full update** when Timeshift, Snapper or a btrfs root is found. It's offered in the confirm popup, with the snapshot name shown in the history (#44). Nothing is done when no snapshot tool is present.
- **Arch news:** before `-Syu`, fetch the Arch Linux news feed and show any items since the last update that need manual steps. The update still runs only after you confirm.
- **Changelogs** in the details pane and the update popup, where the manager provides them (`apt changelog`, the AUR/GitHub release page, `brew` release notes). Otherwise a link.

### Cleanup and disk space

- **A Cleanup screen** listing what can be freed, with sizes, each item going through the usual confirm popup:

  | Manager | What can be cleaned |
  | --- | --- |
  | pacman | orphans (`pacman -Qdtq`), package cache (`paccache -rk2` when present) |
  | apt | `apt autoremove`, `apt clean` |
  | dnf | `dnf autoremove`, `dnf clean packages` |
  | Flatpak | unused runtimes (`flatpak uninstall --unused`) |
  | brew | `brew autoremove`, `brew cleanup` |
  | AUR helpers | their build caches |

- **Largest packages:** an Installed-tab sort by installed size.
- **Installed twice:** a warning when the same app is installed from two sources (for example Firefox from the repo and from Flatpak), using the #43 identity and the catalog.

### Command-line mode

- **Scriptable commands without the TUI:** `tuxappins search|info|install|remove|update|list|export|import`, with `--json` output and clear exit codes. Install, remove and update still show the commands and ask unless `--yes` is given.
- **`tuxappins check`** prints the number of updates (and security fixes) and exits. Useful for status bars, cron, or a systemd user timer with a desktop notification; an example timer is shipped in `packaging/`.

Built on: #45 backend interface, #42 structured results.

### Settings file

`~/.config/tuxappins/config.toml` (`%APPDATA%\tuxappins\config.toml` on Windows):

- source order (for 0.6.1 popular apps and 0.7.0 import)
- hidden sources, and `NO_SCRIPTS` / `NO_VULN_CHECK` / `NO_MOUSE` as settings
- strict security mode from #37
- auto-answer prompts on or off (`--ask`)
- theme and key bindings

Environment variables and flags still win over the file. A missing or invalid file never stops the app from starting: it shows a warning and uses the defaults.

### Why is this installed?

- The details pane shows **what the package needs and what needs it** (pacman "Required By", `apt rdepends --installed`, `rpm -q --whatrequires`, `brew uses --installed`).
- **Before a remove,** the popup lists the installed packages that depend on it.

### Smaller items if there's room

- Flatpak permissions in the details pane (files, network, devices), with a link to Flatseal.
- Translations of the interface.

### Suggested order

1. Settings file and command-line mode (export and import need both).
2. Export / import.
3. Safer updates.
4. Cleanup and disk space.
5. Why is this installed?

---

## 0.7.1: install generator tab

### Goal

Build a list of tools and apps by picking them in a new **Generator** tab, **whether or not they are
installed here**, and save it as a TOML file. Use the file on other systems: open it in
TuxAppInstaller to install everything at once, or turn it into a plain install script that
runs where TuxAppInstaller isn't installed.

Examples: "my dev setup", "a new laptop for a family member", "the tools every machine
in the lab needs".

How this differs from 0.7.0 export: **export** saves what is installed on this machine.
An **install list** is anything you choose in the Generator tab, from every source, the
popular catalog (0.6.1) and script installs (0.6.2), installed here or not. Both use the same file format, so
`import` reads either.

### The Install generator tab

A new, fourth tab: **Search · Installed · Updates · Generator**. `tab` / `shift-tab` reach it like the others (and a click, from 0.6.3).

```
 tuxappins   Search  Installed  Updates (2)  Generator
╭ Add apps ─────────────────────────╮╭ My dev setup (5 apps) ─────────────────────────╮
│› rip                              ││  catalog   Firefox            linux macos win  │
│                                   ││  catalog   ripgrep            linux macos win  │
│› repo     ripgrep                 ││  flatpak   GIMP               linux            │
│  npm      ripgrep-js              ││  script    rustup             linux macos win  │
│  catalog  ripgrep  (all systems)  ││  catalog   Visual Studio Code linux macos      │
╰───────────────────────────────────╯╰────────────────────────────────────────────────╯
 enter add  d remove  n name  o output  p preview  s save  l open list  ? help
```

Layout:

- **Left: add apps.** A search over every source plus the popular catalog (0.6.1) and script installs (0.6.2), also showing apps **not installed here**. A category picker when the box is empty. `enter` (or `space`) adds the selected app to the list.
  - **Prefer `catalog` entries** for lists meant for other systems: the result shows which systems the entry covers.
  - **A source-specific result** (`repo ripgrep`, `flatpak GIMP`) is added as that exact source.
- **Right: the list being built.** Its name, its apps, and for each app the systems it will work on. `d` removes an app; `↑`/`↓` with `shift` reorder.
- **A banner on apps that won't work everywhere,** for example "GIMP: Flatpak only, skipped on macOS and Windows". `only = […]` can be set per app here, to limit it to some systems on purpose.

Actions:

| Key | Action |
| --- | --- |
| `enter` / `space` | add the selected app to the list |
| `d` | remove the selected app from the list |
| `n` | name and describe the list |
| `o` | output: TOML list (default), shell script (`.sh`, Linux and macOS), PowerShell script (`.ps1`, Windows); several at once |
| `p` | preview the exact file(s) that will be written, scrollable |
| `s` | save. The default folder is `~/.config/tuxappins/lists/` (`%APPDATA%\tuxappins\lists\` on Windows); any path works |
| `l` | open a saved list to change it, or start a new one |
| `I` | install this list on this machine now (the usual confirm popup) |

Also:

- **Starting from marks:** apps marked with `space` in Search, Installed or Updates can be sent to the generator ("add marked to list"), so a list can start from what's installed.
- **Lists can include other lists** (`include = ["base.toml"]`), so a "dev" list can build on a "base" list. The generator shows included apps greyed out.
- **The list being built is kept** if you leave the tab, and offered again (as an unsaved draft) the next time the app starts.
- **From the command line:** `tuxappins list save my-dev.toml firefox ripgrep org.gimp.GIMP` and `tuxappins list script my-dev.toml --sh --ps1`.

### File formats (decided)

The generator saves three formats, alone or together:

| Format | For | Opened again by TuxAppInstaller |
| --- | --- | --- |
| **TOML** (`.toml`) | TuxAppInstaller on the other system; the main, editable format | yes |
| **Shell script** (`.sh`) | Linux and macOS without TuxAppInstaller (POSIX `sh`, no bash-only features) | yes, from the embedded list |
| **PowerShell script** (`.ps1`) | Windows without TuxAppInstaller (Windows PowerShell 5.1 and PowerShell 7) | yes, from the embedded list |

**Why TOML** for the list itself:

- People can read and edit it by hand.
- It allows comments, which JSON doesn't.
- It avoids YAML's indentation and type surprises (in YAML, `no` becomes `false`).
- Each app can carry options (`catalog`, `source`, `only`).
- It's the same format as the settings file (`config.toml`) and as `Cargo.toml`.
- The cost is the `toml` crate (with serde). Decide that together with #46, since both bring in serde.

**Scripts carry their list.** Every generated `.sh` / `.ps1` starts with the TOML list in a comment block, between `# --- tuxappins list ---` markers. So:

- `tuxappins import setup.sh` (or `l` in the Generator tab) reads the list back from a script, and a script can be changed and generated again.
- The script and its list can't drift apart: the script is always generated from the list.
- Only scripts made by TuxAppInstaller are read this way. Arbitrary shell scripts are never parsed or run by import; a script without the markers is refused with a clear message.

Import also accepts a **plain text file with one name per line** (for example the output of `pacman -Qqe` or `brew leaves`). Each name is searched, and you pick the match where it's ambiguous.

### The file

The 0.7.0 export format, plus a name, description and optional per-system choices:

```toml
name = "My dev setup"
description = "Editors, terminal tools and runtimes"
format = 1

[[app]]
name = "Firefox"
catalog = "firefox"              # found in every source the catalog knows

[[app]]
name = "ripgrep"
catalog = "ripgrep"

[[app]]
name = "GIMP"
source = "flatpak:org.gimp.GIMP" # this exact source, wherever Flatpak is available

[[app]]
name = "rustup"
catalog = "rustup"               # a script install (0.6.2)

[[app]]
name = "Visual Studio Code"
catalog = "vscode"
only = ["linux", "macos"]        # skipped elsewhere, and listed as skipped
```

- **`catalog`** apps are matched to the best source on each system, using the source order from the settings file.
- **`source`** apps must come from exactly that source.
- **Apps with neither,** written by hand, are searched by name, and you pick the match.
- **The file has a `format` version** so later releases can read older lists.

### Using a list on another system

**With TuxAppInstaller:** `tuxappins import my-dev.toml`, or open the list in the Generator tab (`l`) and press `I`.

1. Every app is matched to a source on this system.
2. The usual confirm popup shows the full plan, grouped by source: apps already installed, apps to install, apps not found or not available here (with the reason).
3. Then it installs, with per-command results (#44).

**Without TuxAppInstaller,** the generated script:

- Detects the package manager and installs only from the sources the list names for it. For example, a list made from catalog apps has the apt, dnf and pacman names written into the script.
- Starts with a plain-text summary of what it will install, and asks once before doing anything. `--yes` skips the question.
- Never pipes downloads into a shell. Script installs (0.6.2) are downloaded to a temporary file, from the same allowed HTTPS domains, before running.
- Skips apps already installed and prints a summary at the end: installed, skipped, failed.
- Is meant to be read before running: short, commented, and with no hidden downloads.

### Tests and checks

- Generator tab: adding, removing, reordering, naming, switching away and back (the draft is kept), and the preview matching the saved file.
- Round trip: add apps → save → open gives the same list.
- The same list resolves correctly on each distro fixture (Arch, Debian, Fedora, Alpine, openSUSE, Void, macOS brew, Windows choco), and unavailable apps are reported, never dropped.
- Generated `.sh` scripts pass `shellcheck`, and `.ps1` scripts pass `PSScriptAnalyzer`.
- Round trip through scripts: list → `.sh` / `.ps1` → import gives the same list; a script with no list markers is refused.
- `.sh` scripts run under `dash` and `bash`, and on macOS `sh`; `.ps1` scripts run under Windows PowerShell 5.1 and PowerShell 7 (Windows CI).
- A container CI job (building on #48) runs a generated script on Debian and Fedora containers with a small list and checks the apps are installed.
- Invalid and hand-edited files give a clear error with the line number and never install anything.

Built on: the 0.6.1 catalog, 0.6.2 script installs, 0.7.0 file format, import and settings file.

---

## 0.7.2: AppImage, Nix, fuzzing, diagnostics, NO_COLOR

### AppImage source

- **Search** AppImageHub (its public feed of AppImages), shown with a new `appimage` source tag.
- **Install:**
  1. Download the AppImage over HTTPS into `~/Applications` (a setting can change the folder).
  2. Check its checksum, and its embedded signature where the AppImage has one.
  3. Make it executable.
  4. Add a desktop entry and icon to `~/.local/share/applications`, so it appears in the app menu.
  5. No root needed.
- **Installed tab:** AppImages in that folder, recognised by the record TuxAppInstaller keeps of what it installed (name, version, source URL, sha256). AppImages put there by hand are listed as "unmanaged".
- **Updates:** compare with the feed. Where the AppImage carries update information, use it (zsync), so only the changed parts are downloaded.
- **Remove:** delete the file, its desktop entry and its icon.
- **Trust:** the popup says AppImages aren't reviewed by a distro, and shows whether a signature was found and checked. Vulnerabilities show as `? not checked`.
- **The catalog (0.6.1)** and install lists (0.7.1) can point to an AppImage as a source.

### Nix source

- **Detected** when `nix` is installed, on any distro and macOS (and on NixOS).
- **Search** `nix search nixpkgs <query> --json`; details from the same output.
- **Install / remove / update** with `nix profile install|remove|upgrade` for the user's profile, so no root is needed.
- **Installed tab:** `nix profile list --json`.
- **NixOS system packages** (`configuration.nix`) are only listed, never edited: the details pane says to change them in the configuration.
- **Needs flakes / the `nix-command` feature.** When it's off, say how to turn it on instead of failing.
- **The catalog (0.6.1)** and install lists (0.7.1) gain a `nix` package name, which fits "your setup, anywhere".
- **Vulnerabilities:** `? not checked`, unless an OSV ecosystem for nixpkgs becomes usable.

### Fuzzing the parsers

- **`cargo-fuzz` targets** for everything that reads untrusted text:
  - the JSON reader (or serde_json after #46)
  - the PKGBUILD reader
  - the `Key : value` parser
  - each package manager's output parser
  - AppStream catalogs
  - TOML install lists and scripts with an embedded list (0.7.1)
  - the AppImage feed
- **Seed inputs** are the real outputs already used as test fixtures.
- **A scheduled CI job** fuzzes for a fixed time each week. A crash opens an issue, and each crash becomes a regression test.
- **Goal:** no panics on any input; malformed input gives an error, never a wrong "clean" result.

### `tuxappins --diagnose`

Prints everything a bug report needs, and nothing private, ready to paste into an issue:

- TuxAppInstaller version and how it was installed (release binary, AUR, built from source…)
- OS and version, terminal (`TERM`, Windows Terminal or classic console), whether colors and the mouse are on
- each package manager detected, with its version and path, and the root prefix (sudo, doas, gsudo, none)
- the settings file in use and environment variables that change behavior (`PKG_MANAGER`, `NO_VULN_CHECK`, `NO_COLOR`…)
- the errors from the current or last session, with personal paths shortened (`~` instead of the home folder)

Nothing is sent anywhere. The bug report template asks for this output.

### NO_COLOR

- **Follow the [NO_COLOR](https://no-color.org) convention:** when `NO_COLOR` is set to any non-empty value, draw without colors.
- **Meaning stays visible without color.** Everything that color shows today also has a symbol or text: `✓` installed, `●` marked, `!` vulnerable, `⚠` warnings, the reverse-video selection bar, bold for focus, and source tags as text.
- **Also a `--no-color` flag** and a `color = false` setting (0.7.0 settings file).
- **Command output** run in the terminal keeps its own colors; only TuxAppInstaller's screens change.
- **Tests:** every screen drawn with colors off still shows installed, marked, vulnerable and warning states.

---

## 0.8.0: firmware updates

### Goal

Show and install firmware updates (laptop BIOS/UEFI, SSDs, docks, keyboards, mice and
other devices) through [fwupd](https://fwupd.org), next to app updates. Linux only.

### Design

- **Detected** when `fwupdmgr` is installed and the fwupd service runs.
- **A `firmware` source tag** in the Updates tab: the device name, current version → new version, and the vendor.
- **Details pane** for each firmware update:
  - the release notes from the LVFS
  - whether it's a security fix (CVE IDs, when the LVFS lists them)
  - whether the update needs a reboot, the power adapter or a minimum battery level
  - the device's "Update Protocol" and whether the update is signed (fwupd checks the LVFS signature itself)
- **Refresh (`ctrl-r`, 0.5.4):** `fwupdmgr refresh` downloads the latest firmware metadata.
- **Installing:**
  - `fwupdmgr update <device-id>` for one device, or `fwupdmgr update` for all.
  - fwupd asks for permission through polkit, so no `sudo` prefix is needed.
  - Firmware updates are **never included in "update everything" (`U`)**. They are always their own step with their own confirm popup.
- **The confirm popup is stricter than for apps:**
  - a clear warning about what happens if the update is interrupted
  - the reboot and power requirements
  - a check that the laptop is on AC power (fwupd also refuses below its battery limit)
  - auto-answering prompts is off for firmware
- **History (#44):** firmware updates are recorded with the device and both versions.
- **Not included:** firmware for devices fwupd doesn't support, and Windows/macOS firmware (those are updated by the OS). The popup and README say so.

### Tests and checks

- Parser tests with real `fwupdmgr get-updates --json` and `get-devices --json` output from several machines.
- Tests that firmware is never part of `U`, that auto-answering is off for it, and that the AC power check works.
- Manual testing on at least two laptops from different vendors before release; the README lists the tested devices.

---

## 1.0.0: stable release and publishing

### What 1.0 means

- Everything planned for 0.5.4 to 0.8.0 is done, or moved to a later version on purpose and documented.
- The distro test matrix (#48) is green, and the README lists the tested distro and manager versions.
- No open security issues.
- The install list file format (`format = 1`), the settings file and the command-line mode are **stable**: later 1.x releases only add to them and keep reading older files.
- A `CHANGELOG.md` covering 0.x and every release after.

### Publishing to package managers

Each package is updated automatically by the release workflow when a `v*` tag is pushed, wherever the package manager allows it:

| Where | Package | How |
| --- | --- | --- |
| Arch (AUR) | `tux-app-installer-bin` (prebuilt) and `tux-app-installer` (from source) | the release workflow updates the PKGBUILDs with the new version and sha256 |
| Homebrew | a tap `DansPK/tap`, formula `tux-app-installer`; later homebrew-core when it qualifies | formula with the release URLs and sha256, updated by the workflow |
| Debian / Ubuntu | `.deb` attached to each release | built with `cargo-deb`; a PPA or APT repo can follow |
| Fedora / openSUSE | `.rpm` attached to each release | built with `cargo-generate-rpm`; a COPR / OBS repo can follow |
| Windows | WinGet (`DansPK.TuxAppInstaller`), Scoop bucket, Chocolatey package | manifests generated from the release and submitted by the workflow |
| Alpine, Void, Nix | community packages | contributors invited; the README links to them |

- **Every package installs the same verified binaries** that are attached to the GitHub release, with the same sha256 and the #49 attestations.
- **The README's Installation section** leads with the package manager commands (`yay -S`, `brew install`, `winget install`…) and keeps the prebuilt downloads below them.
- **The Arch PKGBUILD in `packaging/`** becomes the AUR source package.

---

## Ongoing polish

Alongside the planned work, every release also includes small improvements:

- **Bug reports first:** issues from users are triaged before new features in each release.
- **UI polish:** wording, layout in narrow and very wide terminals, the classic Windows console, consistent keys and footer hints.
- **Speed:** time to first result, startup time, memory, binary size (benchmarks from #47 catch regressions).
- **Docs:** the README, help screen and `CONTRIBUTING.md` are updated in the same PR as each change.
- **Dependencies:** kept up to date (cargo audit weekly; upgrades like ratatui 0.30 done as their own PR).
- **Tests:** every fixed bug gets a regression test; real output from newly tried distros and manager versions is added as fixtures.
- **Release notes** for every release, written for users rather than developers.
