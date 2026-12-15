mod backend;
mod ui;

use backend::{Backends, Job, Package, Source};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::widgets::ListState;
use ratatui::DefaultTerminal;
use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);
const DETAILS_DEBOUNCE: Duration = Duration::from_millis(120);
const MIN_QUERY: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Search,
    List,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Search,
    Installed,
    Updates,
}

impl View {
    pub const ALL: [View; 3] = [View::Search, View::Installed, View::Updates];

    fn index(self) -> usize {
        self as usize
    }
}

/// What the list shows. Applied locally by `refilter`, without searching
/// again (except a new category with an empty search box, which browses it).
#[derive(Default)]
pub struct Filter {
    /// Sources shown; empty = all.
    pub sources: Vec<Source>,
    /// Search tab: only installed (Some(true)) or not installed (Some(false)) apps.
    pub installed: Option<bool>,
    /// Hide libraries, fonts, plugins, -dev and -doc packages.
    pub apps_only: bool,
    pub category: Option<&'static str>,
}

impl Filter {
    /// Add or remove a source; all of them, or none, means all.
    fn toggle_source(&mut self, s: Source, available: usize) {
        match self.sources.iter().position(|&x| x == s) {
            Some(i) => {
                self.sources.remove(i);
            }
            None => self.sources.push(s),
        }
        if self.sources.len() >= available {
            self.sources.clear();
        }
    }
}

/// One line of the filter popup.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FilterRow {
    AllSources,
    Source(Source),
    Installed,
    AppsOnly,
    Category,
}

/// The option after (`dir` 1) or before (-1) `cur` in `opts`, wrapping.
fn step<T: Copy + PartialEq>(opts: &[T], cur: T, dir: isize) -> T {
    let i = opts.iter().position(|&o| o == cur).unwrap_or(0) as isize;
    opts[(i + dir).rem_euclid(opts.len() as isize) as usize]
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Install,
    Remove,
    Update,
    /// Check installed files against the package manager's checksums.
    Verify,
}

pub struct Confirm {
    pub kind: ActionKind,
    pub pkgs: Vec<Package>,
    /// Marked packages left out (already installed / not installed).
    pub skipped: usize,
    pub cmds: Vec<Vec<String>>,
    /// Extra explanation shown in the confirm popup.
    pub note: Option<String>,
    /// Answer the package manager's own yes/no prompts automatically.
    pub auto: bool,
    /// Install only: what comes along, `None` while it is being checked.
    pub deps: Option<Result<backend::Deps, String>>,
    /// Install the optional dependencies too (`o`).
    pub optional: bool,
}

impl Confirm {
    /// The commands as they will run, with auto-yes flags if enabled.
    pub fn commands(&self) -> Vec<Vec<String>> {
        if self.auto {
            backend::auto_yes(&self.cmds)
        } else {
            self.cmds.clone()
        }
    }
}

pub struct Status {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

impl Status {
    /// Messages fade after a while; errors stay a bit longer.
    pub fn visible(&self) -> bool {
        self.at.elapsed() < Duration::from_secs(if self.error { 12 } else { 5 })
    }
}

enum Msg {
    /// Full replacement of the list (installed view).
    Results {
        gen: u64,
        pkgs: Vec<Package>,
        errors: Vec<String>,
    },
    /// Results from one search source; merged as they arrive.
    Partial {
        gen: u64,
        source: Source,
        pkgs: Vec<Package>,
        errors: Vec<String>,
    },
    Details {
        key: String,
        info: Vec<(String, String)>,
        errors: Vec<String>,
    },
    /// Result of the quiet update check done at startup.
    UpdateCount(usize),
    /// Dependencies for the install popup opened as number `seq`.
    Deps {
        seq: u64,
        deps: Result<backend::Deps, String>,
    },
    /// Commands (and a note) for the confirm popup opened as number `seq`,
    /// with the errors of the commands run to build them.
    Cmds {
        seq: u64,
        cmds: Result<(backend::Cmds, Option<String>), String>,
        errors: Vec<String>,
    },
    /// Known vulnerabilities, by `vuln::key`.
    Vulns(Vec<(String, backend::vuln::Check)>),
    /// The AppStream catalogs (app categories), read once at startup.
    Catalog(backend::Catalog, Vec<String>),
}

enum Action {
    None,
    Quit,
    Run(Confirm),
}

pub struct App {
    pub backends: Backends,
    pub query: String,
    /// Cursor position in `query`, in characters.
    pub cursor: usize,
    pub focus: Focus,
    pub view: View,
    pub filter: Filter,
    /// Cursor row of the filter popup while it is open.
    pub filter_popup: Option<usize>,
    /// App categories (empty until the catalogs are read).
    pub catalog: Arc<backend::Catalog>,
    pub catalog_loading: bool,
    /// Category the Search results were browsed for (empty search box).
    browsed: Option<&'static str>,
    pub results: Vec<Package>,
    pub visible: Vec<usize>,
    pub list_state: ListState,
    pub details: HashMap<String, Vec<(String, String)>>,
    pub detail_scroll: u16,
    pub loading: bool,
    /// How many results the sources returned before capping the list.
    pub found: usize,
    pub status: Option<Status>,
    pub confirm: Option<Confirm>,
    pub show_help: bool,
    /// Packages marked with space for a batch install / remove.
    pub marked: Vec<Package>,
    pending: HashSet<String>,
    gen: u64,
    /// Shared copy of `gen` so background commands for old work get killed.
    live_gen: Arc<AtomicU64>,
    /// Generation the current `results` belong to.
    results_gen: u64,
    /// Search sources still running for the current generation.
    searching: usize,
    query_dirty: Option<Instant>,
    last_searched: String,
    sel_changed: Instant,
    reselect: Option<(String, usize)>,
    /// Number of available updates from the last check.
    pub update_count: Option<usize>,
    /// Query and results of each view while it is not shown, and whether
    /// they must be loaded again when it is (left while loading, or an
    /// install / remove / update ran since).
    saved: [(String, Vec<Package>, bool); 3],
    /// Answer yes/no prompts of the package manager automatically.
    pub auto_yes: bool,
    /// Ways the system accepts unsigned / unchecked packages (empty = fine).
    pub trust_warnings: Vec<String>,
    /// Counts confirm popups; moving it cancels the open popup's dependency
    /// check and command build.
    deps_seq: Arc<AtomicU64>,
    /// The confirm popup's commands are still being built (`y` waits).
    pub preparing: bool,
    /// Rows the help popup is scrolled down.
    pub help_scroll: u16,
    /// Known vulnerabilities by `vuln::key` (package and version), for the session.
    pub vulns: HashMap<String, backend::vuln::Check>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl App {
    fn new(backends: Backends, initial_query: String, auto_yes: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let trust_warnings = backend::trust_warnings(&backends);
        let mut app = App {
            backends,
            cursor: initial_query.chars().count(),
            query: initial_query,
            focus: Focus::Search,
            view: View::Search,
            filter: Filter::default(),
            filter_popup: None,
            catalog: Arc::default(),
            catalog_loading: true,
            browsed: None,
            results: Vec::new(),
            visible: Vec::new(),
            list_state: ListState::default(),
            details: HashMap::new(),
            detail_scroll: 0,
            loading: false,
            found: 0,
            status: None,
            confirm: None,
            show_help: false,
            marked: Vec::new(),
            pending: HashSet::new(),
            gen: 0,
            live_gen: Arc::new(AtomicU64::new(0)),
            results_gen: 0,
            searching: 0,
            query_dirty: None,
            last_searched: String::new(),
            sel_changed: Instant::now(),
            reselect: None,
            update_count: None,
            saved: Default::default(),
            auto_yes,
            trust_warnings,
            deps_seq: Arc::new(AtomicU64::new(0)),
            preparing: false,
            help_scroll: 0,
            vulns: HashMap::new(),
            tx,
            rx,
        };
        app.spawn_update_count();
        let (b, tx) = (app.backends.clone(), app.tx.clone());
        thread::spawn(move || {
            let (catalog, errors) = backend::within(None, || backend::load_catalog(&b));
            let _ = tx.send(Msg::Catalog(catalog, errors));
        });
        if !app.query.is_empty() {
            app.start_search();
            app.focus = Focus::List;
        }
        app
    }

    /// Sources on this machine, in header order (`2`–`9` pick them).
    pub fn sources(&self) -> Vec<Source> {
        backend::search_sources(&self.backends)
    }

    pub fn filter_rows(&self) -> Vec<FilterRow> {
        let mut rows = vec![FilterRow::AllSources];
        rows.extend(self.sources().into_iter().map(FilterRow::Source));
        rows.extend([FilterRow::Installed, FilterRow::AppsOnly, FilterRow::Category]);
        rows
    }

    /// The category being browsed, when the Search tab lists one.
    pub fn browsing(&self) -> Option<&'static str> {
        self.browsed.filter(|_| self.view == View::Search)
    }

    pub fn selected(&self) -> Option<&Package> {
        self.list_state.selected().and_then(|i| self.visible.get(i)).map(|&j| &self.results[j])
    }

    fn set_status(&mut self, text: impl Into<String>, error: bool) {
        self.status = Some(Status { text: text.into(), error, at: Instant::now() });
    }

    /// Show the first error from a background job, if any.
    fn show_errors(&mut self, what: &str, errors: &[String]) {
        if let Some(e) = errors.first() {
            let more =
                if errors.len() > 1 { format!(" (+{} more)", errors.len() - 1) } else { String::new() };
            self.set_status(format!("{what}: {e}{more}"), true);
        }
    }

    /// Start new background work; everything still running for older
    /// work is cancelled.
    fn bump_gen(&mut self) -> u64 {
        self.gen += 1;
        self.live_gen.store(self.gen, Ordering::SeqCst);
        self.gen
    }

    /// Count available updates in the background so the tab can show it.
    fn spawn_update_count(&self) {
        let (b, tx) = (self.backends.clone(), self.tx.clone());
        thread::spawn(move || {
            let n = thread::scope(|sc| {
                let jobs: Vec<_> = backend::search_sources(&b)
                    .into_iter()
                    .map(|src| {
                        let b = &b;
                        sc.spawn(move || backend::updates_source(b, src).len())
                    })
                    .collect();
                jobs.into_iter().map(|j| j.join().unwrap_or(0)).sum()
            });
            let _ = tx.send(Msg::UpdateCount(n));
        });
    }

    // ---- background work -------------------------------------------------

    fn start_search(&mut self) {
        self.query_dirty = None;
        let q = self.query.trim().to_string();
        self.last_searched = q.clone();
        self.bump_gen();
        self.browsed = self.filter.category.filter(|_| q.is_empty());
        if let Some(category) = self.browsed {
            return self.browse(category);
        }
        if q.chars().count() < MIN_QUERY {
            self.loading = false;
            self.results.clear();
            self.refilter();
            return;
        }
        let sources = backend::search_sources(&self.backends);
        self.searching = sources.len();
        self.loading = true;
        for source in sources {
            let (gen, b, tx, q) = (self.gen, self.backends.clone(), self.tx.clone(), q.clone());
            let job = Job::new(&self.live_gen);
            thread::spawn(move || {
                let (pkgs, errors) = backend::within(Some(job), || backend::search_source(&b, source, &q));
                let _ = tx.send(Msg::Partial { gen, source, pkgs, errors });
            });
        }
    }

    /// List the apps of `category` (empty search box): repo and Flatpak apps
    /// from the catalogs, snaps from the store sections.
    fn browse(&mut self, category: &'static str) {
        self.results.clear();
        self.found = 0;
        self.refilter();
        self.loading = true;
        if self.catalog_loading {
            // Browsed again when the catalogs are read.
            self.searching = 0;
            return;
        }
        let sources: Vec<Source> = self
            .sources()
            .into_iter()
            .filter(|s| matches!(s, Source::Repo | Source::Flatpak | Source::Snap))
            .collect();
        self.searching = sources.len();
        self.loading = !sources.is_empty();
        for source in sources {
            let (gen, b, tx, cat) = (self.gen, self.backends.clone(), self.tx.clone(), self.catalog.clone());
            let job = Job::new(&self.live_gen);
            thread::spawn(move || {
                let (pkgs, errors) =
                    backend::within(Some(job), || backend::browse_source(&b, &cat, source, category));
                let _ = tx.send(Msg::Partial { gen, source, pkgs, errors });
            });
        }
    }

    fn load_installed(&mut self) {
        let gen = self.bump_gen();
        self.loading = true;
        let (b, tx, job) = (self.backends.clone(), self.tx.clone(), Job::new(&self.live_gen));
        thread::spawn(move || {
            let (pkgs, errors) = backend::within(Some(job), || backend::installed(&b));
            let _ = tx.send(Msg::Results { gen, pkgs, errors });
        });
    }

    fn load_updates(&mut self) {
        self.bump_gen();
        self.results.clear();
        self.refilter();
        let sources = backend::search_sources(&self.backends);
        self.searching = sources.len();
        self.loading = true;
        for source in sources {
            let (gen, b, tx) = (self.gen, self.backends.clone(), self.tx.clone());
            let job = Job::new(&self.live_gen);
            thread::spawn(move || {
                let (pkgs, errors) = backend::within(Some(job), || backend::updates_source(&b, source));
                let _ = tx.send(Msg::Partial { gen, source, pkgs, errors });
            });
        }
    }

    fn refresh(&mut self) {
        match self.view {
            View::Search => self.start_search(),
            View::Installed => self.load_installed(),
            View::Updates => self.load_updates(),
        }
    }

    fn tick(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Results { gen, pkgs, errors } if gen == self.gen => {
                    self.loading = false;
                    self.results_gen = gen;
                    self.found = pkgs.len();
                    self.results = pkgs;
                    self.show_errors("Couldn't list installed apps", &errors);
                    self.refilter();
                    self.restore_selection(None, true);
                    self.check_vulns(&self.results.clone());
                }
                Msg::Partial { gen, source, pkgs, errors } if gen == self.gen => {
                    self.searching = self.searching.saturating_sub(1);
                    self.loading = self.searching > 0;
                    self.show_errors(source.label(), &errors);
                    // Keep the cursor on the same package if the user moved it.
                    let keep = match self.list_state.selected() {
                        Some(i) if i > 0 && self.results_gen == gen => self.selected().map(|p| p.key()),
                        _ => None,
                    };
                    if self.results_gen == gen {
                        self.found += pkgs.len();
                        self.results.extend(pkgs);
                    } else {
                        self.results_gen = gen;
                        self.found = pkgs.len();
                        self.results = pkgs;
                    }
                    if self.view == View::Search && self.browsed.is_none() {
                        backend::sort_results(&mut self.results, &self.last_searched);
                    } else {
                        self.results.sort_by_cached_key(|p| p.display.to_lowercase());
                    }
                    if self.view == View::Updates && !self.loading {
                        self.update_count = Some(self.results.len());
                    }
                    self.refilter();
                    self.restore_selection(keep, !self.loading);
                    if self.view == View::Updates && !self.loading {
                        self.check_vulns(&self.results.clone());
                    }
                }
                Msg::Results { .. } | Msg::Partial { .. } => {}
                Msg::UpdateCount(n) => {
                    if self.update_count.is_none() {
                        self.update_count = Some(n);
                    }
                }
                Msg::Catalog(catalog, errors) => {
                    self.catalog = Arc::new(catalog);
                    self.catalog_loading = false;
                    self.show_errors("Reading app categories", &errors);
                    if self.browsing().is_some() {
                        self.start_search();
                    } else if self.filter.apps_only || self.filter.category.is_some() {
                        self.refilter();
                    }
                }
                Msg::Details { key, mut info, errors } => {
                    self.pending.remove(&key);
                    // Nothing but the vulnerability rows: show why the rest failed.
                    if info.iter().all(|(k, _)| k.is_empty() || k == "Vulnerabilities") {
                        // "!" rows are drawn as errors in the details pane.
                        info.extend(errors.into_iter().map(|e| ("!".to_string(), e)));
                    }
                    self.details.insert(key, info);
                }
                Msg::Deps { seq, deps } => {
                    // Ignored when its popup was closed or replaced.
                    let live = seq == self.deps_seq.load(Ordering::SeqCst);
                    if let Some(c) = self.confirm.as_mut().filter(|_| live) {
                        c.optional = deps.as_ref().is_ok_and(|d| d.optional_default);
                        // What the install adds gets checked for known vulnerabilities too.
                        let new = deps.as_ref().map(|d| d.new.clone()).unwrap_or_default();
                        c.deps = Some(deps);
                        self.check_vulns(&new);
                    }
                }
                Msg::Cmds { seq, cmds, errors } => {
                    // Ignored when its popup was closed or replaced.
                    if seq != self.deps_seq.load(Ordering::SeqCst) || self.confirm.is_none() {
                        continue;
                    }
                    self.preparing = false;
                    self.show_errors("Preparing the commands", &errors);
                    match cmds {
                        Ok((cmds, note)) => {
                            if let Some(c) = self.confirm.as_mut() {
                                (c.cmds, c.note) = (cmds, note);
                            }
                        }
                        // Nothing to confirm (e.g. npm can't install here): close the popup.
                        Err(e) => {
                            self.confirm = None;
                            self.deps_seq.fetch_add(1, Ordering::SeqCst);
                            self.set_status(e, true);
                        }
                    }
                }
                Msg::Vulns(found) => self.vulns.extend(found),
            }
        }

        if self.view == View::Search && self.query_dirty.is_some_and(|t| t.elapsed() >= SEARCH_DEBOUNCE) {
            self.start_search();
        }

        if self.sel_changed.elapsed() >= DETAILS_DEBOUNCE {
            if let Some(p) = self.selected().cloned() {
                self.request_details(p);
            }
        }
    }

    /// Load the details of `p` in the background unless known or loading.
    fn request_details(&mut self, p: Package) {
        let key = p.key();
        if !self.details.contains_key(&key) && !self.pending.contains(&key) {
            self.pending.insert(key.clone());
            let (b, tx) = (self.backends.clone(), self.tx.clone());
            thread::spawn(move || {
                let (info, errors) = backend::within(None, || backend::details(&b, &p));
                let _ = tx.send(Msg::Details { key, info, errors });
            });
        }
    }

    /// Look up known vulnerabilities of `pkgs` in one background batch,
    /// once per package version: answers are kept for the session, a lookup
    /// that couldn't check is tried again.
    pub fn check_vulns(&mut self, pkgs: &[Package]) {
        let mut todo: Vec<Package> = Vec::new();
        for p in pkgs {
            let key = backend::vuln::key(p);
            if self.vulns.get(&key).map_or(true, backend::vuln::failed) {
                self.vulns.insert(key, Err("? checking for known vulnerabilities…".into()));
                todo.push(p.clone());
            }
        }
        if todo.is_empty() {
            return;
        }
        let (b, tx) = (self.backends.clone(), self.tx.clone());
        thread::spawn(move || {
            let found = backend::within(None, || backend::vuln::check(&b, &todo)).0;
            let _ = tx.send(Msg::Vulns(vuln_answers(&todo, found)));
        });
    }

    // ---- list / filtering --------------------------------------------------

    fn refilter(&mut self) {
        let q = self.query.trim().to_lowercase();
        let local = self.view != View::Search && !q.is_empty();
        let f = &self.filter;
        // Browsed apps are all in the category (snaps have no catalog data).
        let category = f.category.filter(|_| self.browsing().is_none());
        let mut visible: Vec<usize> = self
            .results
            .iter()
            .enumerate()
            .filter(|(_, p)| f.sources.is_empty() || f.sources.contains(&p.source))
            .filter(|(_, p)| self.view != View::Search || f.installed.map_or(true, |i| p.installed == i))
            .filter(|(_, p)| !f.apps_only || self.catalog.is_app(p))
            .filter(|(_, p)| category.map_or(true, |c| self.catalog.categories(p).contains(&c)))
            .filter(|(_, p)| {
                !local
                    || p.name.to_lowercase().contains(&q)
                    || p.display.to_lowercase().contains(&q)
                    || p.description.to_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect();
        // Cap after filtering, so apps only or a category still finds them all.
        if self.view == View::Search && self.browsing().is_none() {
            visible.truncate(backend::MAX_RESULTS);
        }
        self.visible = visible;
        if self.visible.is_empty() {
            self.list_state.select(None);
        } else {
            self.select(0);
        }
    }

    /// Put the cursor back on `keep`, or on the package that was just
    /// installed/removed. `done` = no more results are coming.
    fn restore_selection(&mut self, keep: Option<String>, done: bool) {
        let find = |app: &App, key: &str| app.visible.iter().position(|&i| app.results[i].key() == key);
        if let Some(pos) = keep.and_then(|k| find(self, &k)) {
            self.select(pos);
            return;
        }
        if let Some((key, idx)) = self.reselect.clone() {
            if let Some(pos) = find(self, &key) {
                self.reselect = None;
                self.select(pos);
            } else if done {
                self.reselect = None;
                if !self.visible.is_empty() {
                    self.select(idx.min(self.visible.len() - 1));
                }
            }
        }
    }

    fn select(&mut self, i: usize) {
        self.list_state.select(Some(i));
        self.detail_scroll = 0;
        self.sel_changed = Instant::now();
    }

    fn move_sel(&mut self, delta: isize) {
        if self.visible.is_empty() {
            return;
        }
        let cur = self.list_state.selected().unwrap_or(0) as isize;
        let max = self.visible.len() as isize - 1;
        self.select((cur + delta).clamp(0, max) as usize);
    }

    /// all -> first source -> ... -> last source -> all.
    fn cycle_source(&mut self) {
        let srcs = self.sources();
        let next = match self.filter.sources.as_slice() {
            [s] => srcs.iter().position(|x| x == s).map_or(0, |i| i + 2),
            _ => 1,
        };
        self.set_source(next % (srcs.len() + 1));
    }

    /// Show one source: 0 = all, then the sources in header order.
    fn set_source(&mut self, n: usize) {
        match n.checked_sub(1) {
            None => self.filter.sources.clear(),
            Some(i) => match self.sources().get(i) {
                Some(&s) => self.filter.sources = vec![s],
                None => return,
            },
        }
        self.refilter();
    }

    /// Keys in the filter popup: move, change the row under the cursor, or close.
    fn on_filter_key(&mut self, k: KeyEvent, row: usize) {
        let rows = self.filter_rows();
        let dir = match k.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.filter_popup = Some(row.saturating_sub(1));
                return;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.filter_popup = Some((row + 1).min(rows.len() - 1));
                return;
            }
            KeyCode::Left | KeyCode::Char('h') => -1,
            KeyCode::Right | KeyCode::Char('l' | ' ') | KeyCode::Enter => 1,
            _ => {
                self.filter_popup = None;
                return;
            }
        };
        let category = self.filter.category;
        match rows[row] {
            FilterRow::AllSources => self.filter.sources.clear(),
            FilterRow::Source(s) => self.filter.toggle_source(s, self.sources().len()),
            FilterRow::Installed => {
                self.filter.installed = step(&[None, Some(true), Some(false)], self.filter.installed, dir)
            }
            FilterRow::AppsOnly => self.filter.apps_only = !self.filter.apps_only,
            FilterRow::Category => {
                let opts: Vec<_> =
                    std::iter::once(None).chain(backend::CATEGORIES.iter().map(|c| Some(c.0))).collect();
                self.filter.category = step(&opts, category, dir);
            }
        }
        // A new category with an empty search box lists its apps.
        if self.filter.category != category && self.view == View::Search && self.query.trim().is_empty() {
            self.start_search();
        } else {
            self.refilter();
        }
    }

    /// Move to the next (+1) or previous (-1) tab.
    fn switch_view(&mut self, dir: isize) {
        let n = View::ALL.len() as isize;
        let next = View::ALL[(self.view.index() as isize + dir).rem_euclid(n) as usize];
        let slot = &mut self.saved[self.view.index()];
        slot.0 = std::mem::take(&mut self.query);
        slot.1 = std::mem::take(&mut self.results);
        // Its work is cancelled below, so it's loaded again when shown.
        slot.2 = self.loading || self.query_dirty.is_some();
        let (q, r, stale) = std::mem::take(&mut self.saved[next.index()]);
        self.query = q;
        self.results = r;
        self.view = next;

        // One generation for the list on screen: hidden tabs don't keep working.
        self.bump_gen(); // cancel anything still in flight
        self.cursor = self.query.chars().count();
        self.loading = false;
        self.searching = 0;
        self.query_dirty = None;
        self.refilter();
        match self.view {
            View::Installed => self.load_installed(),
            View::Updates if self.results.is_empty() || stale => self.load_updates(),
            // The category may have changed in another tab.
            View::Search
                if stale
                    || self.query.trim() != self.last_searched
                    || self.filter.category.filter(|_| self.query.trim().is_empty()) != self.browsed =>
            {
                self.query_dirty = Some(Instant::now())
            }
            _ => {}
        }
    }

    fn on_query_changed(&mut self) {
        match self.view {
            View::Search => self.query_dirty = Some(Instant::now()),
            _ => self.refilter(),
        }
    }

    pub fn is_marked(&self, p: &Package) -> bool {
        self.marked.iter().any(|m| m.same_app(p))
    }

    fn toggle_mark(&mut self) {
        let Some(p) = self.selected().cloned() else { return };
        if self.is_marked(&p) {
            self.marked.retain(|m| !m.same_app(&p));
        } else {
            self.marked.push(p);
        }
        self.move_sel(1);
    }

    /// Install / remove the marked packages, or the selected one if none
    /// are marked.
    fn prepare(&mut self, kind: ActionKind) {
        if kind == ActionKind::Update {
            return self.prepare_update();
        }
        let targets: Vec<Package> = if self.marked.is_empty() {
            self.selected().cloned().into_iter().collect()
        } else {
            self.marked.clone()
        };
        if targets.is_empty() {
            return;
        }
        let wanted = |p: &Package| match kind {
            ActionKind::Install => !p.installed,
            ActionKind::Remove | ActionKind::Update | ActionKind::Verify => p.installed,
        };
        let total = targets.len();
        let pkgs: Vec<Package> = targets.into_iter().filter(wanted).collect();
        if pkgs.is_empty() {
            let what = match (kind, total) {
                (ActionKind::Install, 1) => "Already installed",
                (ActionKind::Install, _) => "All marked apps are already installed",
                (ActionKind::Remove, 1) => "Not installed",
                (_, _) => "None of the marked apps are installed",
            };
            return self.set_status(what, false);
        }
        let skipped = total - pkgs.len();
        self.ask(Confirm {
            kind,
            pkgs: pkgs.clone(),
            skipped,
            cmds: Vec::new(),
            note: None,
            auto: self.auto_yes,
            deps: None,
            optional: false,
        });
        self.build_cmds(move |b| match kind {
            ActionKind::Install => backend::install_cmds(b, &pkgs).map(|c| (c, None)),
            ActionKind::Remove => Ok((backend::remove_cmds(b, &pkgs), None)),
            ActionKind::Update | ActionKind::Verify => unreachable!(),
        });
    }

    /// Update the marked apps of the Updates list, or the selected one when
    /// none of them is in it (marks made in other tabs are skipped).
    fn prepare_update(&mut self) {
        if self.view != View::Updates {
            return self.set_status("Open the Updates tab to pick updates (U updates everything)", false);
        }
        let mut pkgs: Vec<Package> = self.results.iter().filter(|p| self.is_marked(p)).cloned().collect();
        let skipped = self.marked.len().saturating_sub(pkgs.len());
        if pkgs.is_empty() {
            pkgs.extend(self.selected().cloned());
        }
        if pkgs.is_empty() {
            return self.set_status("Nothing to update", false);
        }
        self.ask(Confirm {
            kind: ActionKind::Update,
            pkgs: pkgs.clone(),
            skipped,
            cmds: Vec::new(),
            note: None,
            auto: self.auto_yes,
            deps: None,
            optional: false,
        });
        self.build_cmds(move |b| Ok(backend::update_cmds(b, &pkgs)));
    }

    /// Full system update: system packages plus all Flatpak apps / snaps.
    fn prepare_update_all(&mut self) {
        let pkgs = if self.view == View::Updates { self.results.clone() } else { Vec::new() };
        self.ask(Confirm {
            kind: ActionKind::Update,
            pkgs,
            skipped: 0,
            cmds: Vec::new(),
            note: None,
            auto: self.auto_yes,
            deps: None,
            optional: false,
        });
        self.build_cmds(|b| Ok((backend::full_update_cmds(b), None)));
    }

    /// Build the open popup's commands in the background: some builders run
    /// slow commands (npm, pip). `Msg::Cmds` brings them back.
    fn build_cmds(
        &mut self,
        build: impl FnOnce(&Backends) -> Result<(backend::Cmds, Option<String>), String> + Send + 'static,
    ) {
        let seq = self.deps_seq.load(Ordering::SeqCst);
        let (b, tx, job) = (self.backends.clone(), self.tx.clone(), Job::new(&self.deps_seq));
        self.preparing = true;
        thread::spawn(move || {
            let (cmds, errors) = backend::within(Some(job), || Some(build(&b)));
            // None: building them panicked, and `errors` says why.
            let cmds = cmds.unwrap_or_else(|| Err(errors.join("; ")));
            let _ = tx.send(Msg::Cmds { seq, cmds, errors });
        });
    }

    /// Show the confirm popup, fetching the details of AUR packages so their
    /// checksum check shows up in it, and for an install what comes along.
    fn ask(&mut self, c: Confirm) {
        for p in c.pkgs.iter().filter(|p| p.source == Source::Aur && c.kind != ActionKind::Remove) {
            self.request_details(p.clone());
        }
        let seq = self.deps_seq.fetch_add(1, Ordering::SeqCst) + 1;
        if c.kind == ActionKind::Install {
            let (b, tx, pkgs, job) =
                (self.backends.clone(), self.tx.clone(), c.pkgs.clone(), Job::new(&self.deps_seq));
            thread::spawn(move || {
                let (deps, errors) = backend::within(Some(job), || backend::deps(&b, &pkgs));
                let deps = match errors.into_iter().next() {
                    Some(e) => Err(e),
                    None => Ok(deps),
                };
                let _ = tx.send(Msg::Deps { seq, deps });
            });
        }
        if matches!(c.kind, ActionKind::Install | ActionKind::Update) {
            self.check_vulns(&c.pkgs);
        }
        self.confirm = Some(c);
    }

    /// Check the files of the marked (or selected) installed packages.
    fn prepare_verify(&mut self) -> Action {
        let pkgs: Vec<Package> = if self.marked.is_empty() {
            self.selected().cloned().into_iter().collect()
        } else {
            self.marked.clone()
        };
        let pkgs: Vec<Package> = pkgs.into_iter().filter(|p| p.installed).collect();
        if pkgs.is_empty() {
            self.set_status("Only installed apps can be verified", false);
            return Action::None;
        }
        match backend::verify_cmds(&self.backends, &pkgs) {
            Ok(cmds) => Action::Run(Confirm {
                kind: ActionKind::Verify,
                pkgs,
                skipped: 0,
                cmds,
                note: None,
                auto: false,
                deps: None,
                optional: false,
            }),
            Err(e) => {
                self.set_status(e, false);
                Action::None
            }
        }
    }

    fn after_run(&mut self, c: &Confirm, ok: bool) {
        let what = match c.pkgs.as_slice() {
            [] => "the system".to_string(),
            [p] => p.display.clone(),
            many => format!("{} apps", many.len()),
        };
        let verb = match c.kind {
            ActionKind::Install => "Installed",
            ActionKind::Remove => "Removed",
            ActionKind::Update => "Updated",
            ActionKind::Verify => {
                return if ok {
                    self.set_status(format!("✓ Files of {what} match their checksums"), false)
                } else {
                    self.set_status(format!("Some files of {what} differ from the package"), true)
                };
            }
        };
        if ok {
            self.set_status(format!("{verb} {what}"), false);
            self.marked.retain(|m| !c.pkgs.iter().any(|p| p.same_app(m)));
        } else {
            self.set_status(format!("Something went wrong ({what})"), true);
        }
        self.details.clear();
        for slot in &mut self.saved {
            slot.2 = true;
        }
        self.update_count = None;
        self.spawn_update_count();
        if let Some(p) = self.selected() {
            self.reselect = Some((p.key(), self.list_state.selected().unwrap_or(0)));
        }
        self.refresh();
    }

    // ---- keys --------------------------------------------------------------

    fn on_key(&mut self, k: KeyEvent) -> Action {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && k.code == KeyCode::Char('c') {
            return Action::Quit;
        }
        if self.show_help {
            match k.code {
                KeyCode::Up => self.help_scroll = self.help_scroll.saturating_sub(1),
                KeyCode::Down => self.help_scroll = self.help_scroll.saturating_add(1),
                KeyCode::PageUp => self.help_scroll = self.help_scroll.saturating_sub(10),
                KeyCode::PageDown => self.help_scroll = self.help_scroll.saturating_add(10),
                _ => (self.show_help, self.help_scroll) = (false, 0),
            }
            return Action::None;
        }
        if let Some(mut c) = self.confirm.take() {
            if k.code == KeyCode::Char('a') {
                self.auto_yes = !self.auto_yes;
                c.auto = self.auto_yes;
                self.confirm = Some(c);
                return Action::None;
            }
            // Only while the popup offers optional dependencies.
            if let (KeyCode::Char('o'), Some(Ok(d))) = (k.code, &c.deps) {
                if !d.optional.is_empty() {
                    c.optional = !c.optional;
                    let (pkgs, d, optional) = (c.pkgs.clone(), d.clone(), c.optional);
                    self.confirm = Some(c);
                    // A new number: a build still running for the old choice is dropped.
                    self.deps_seq.fetch_add(1, Ordering::SeqCst);
                    self.build_cmds(move |b| {
                        backend::install_cmds_with(b, &pkgs, &d, optional).map(|c| (c, None))
                    });
                    return Action::None;
                }
            }
            // Nothing to say yes to before the commands are built.
            if self.preparing && matches!(k.code, KeyCode::Char('y') | KeyCode::Char('Y')) {
                self.confirm = Some(c);
                return Action::None;
            }
            // The popup closes: stop its dependency check and command build.
            self.deps_seq.fetch_add(1, Ordering::SeqCst);
            self.preparing = false;
            if matches!(k.code, KeyCode::Char('y') | KeyCode::Char('Y')) {
                return Action::Run(c);
            }
            self.set_status("Cancelled", false);
            return Action::None;
        }
        if let Some(row) = self.filter_popup {
            self.on_filter_key(k, row);
            return Action::None;
        }

        match k.code {
            KeyCode::Up => self.move_sel(-1),
            KeyCode::Down => self.move_sel(1),
            KeyCode::PageUp => self.detail_scroll = self.detail_scroll.saturating_sub(5),
            KeyCode::PageDown => self.detail_scroll = self.detail_scroll.saturating_add(5),
            KeyCode::Tab => self.switch_view(1),
            KeyCode::BackTab => self.switch_view(-1),
            KeyCode::Char('f') if ctrl => self.cycle_source(),
            KeyCode::Char('o') if ctrl => self.filter_popup = Some(0),
            _ => {
                return match self.focus {
                    Focus::Search => self.on_search_key(k, ctrl),
                    Focus::List => self.on_list_key(k),
                }
            }
        }
        Action::None
    }

    fn on_search_key(&mut self, k: KeyEvent, ctrl: bool) -> Action {
        match k.code {
            KeyCode::Enter => {
                if self.view == View::Search && self.query.trim() != self.last_searched {
                    self.start_search();
                }
                if self.loading || !self.visible.is_empty() {
                    self.focus = Focus::List;
                }
            }
            KeyCode::Esc => {
                if self.query.is_empty() {
                    return Action::Quit;
                }
                self.edit_query(|q, _| {
                    q.clear();
                    0
                });
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.query.chars().count()),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.query.chars().count(),
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::Char('e') if ctrl => self.cursor = self.query.chars().count(),
            KeyCode::Backspace => self.edit_query(|q, c| {
                if c > 0 {
                    q.remove(byte_index(q, c - 1));
                    c - 1
                } else {
                    c
                }
            }),
            KeyCode::Delete => self.edit_query(|q, c| {
                if c < q.chars().count() {
                    q.remove(byte_index(q, c));
                }
                c
            }),
            // Delete everything before the cursor.
            KeyCode::Char('u') if ctrl => self.edit_query(|q, c| {
                q.replace_range(..byte_index(q, c), "");
                0
            }),
            // Delete the word before the cursor.
            KeyCode::Char('w') if ctrl => self.edit_query(|q, c| {
                let end = byte_index(q, c);
                let head = q[..end].trim_end();
                let start = head.rfind(char::is_whitespace).map_or(0, |i| i + 1);
                let removed = q[start..end].chars().count();
                q.replace_range(start..end, "");
                c - removed
            }),
            KeyCode::Char(c) if !ctrl => self.edit_query(|q, cur| {
                q.insert(byte_index(q, cur), c);
                cur + 1
            }),
            _ => {}
        }
        Action::None
    }

    /// Change the query with `f(query, cursor) -> new cursor`.
    fn edit_query(&mut self, f: impl FnOnce(&mut String, usize) -> usize) {
        let before = self.query.clone();
        let cursor = self.cursor.min(self.query.chars().count());
        self.cursor = f(&mut self.query, cursor);
        if self.query != before {
            self.on_query_changed();
        }
    }

    fn on_list_key(&mut self, k: KeyEvent) -> Action {
        match k.code {
            KeyCode::Char('q') | KeyCode::Esc => return Action::Quit,
            KeyCode::Char('j') => self.move_sel(1),
            KeyCode::Char('k') => self.move_sel(-1),
            KeyCode::Char('g') | KeyCode::Home => self.move_sel(isize::MIN / 2),
            KeyCode::Char('G') | KeyCode::End => self.move_sel(isize::MAX / 2),
            KeyCode::Char('/') | KeyCode::Char('s') => self.focus = Focus::Search,
            KeyCode::Char('i') => self.prepare(ActionKind::Install),
            KeyCode::Char('r') | KeyCode::Char('x') | KeyCode::Delete => self.prepare(ActionKind::Remove),
            KeyCode::Enter if self.view == View::Updates => self.prepare(ActionKind::Update),
            KeyCode::Char('u') => self.prepare(ActionKind::Update),
            KeyCode::Char('U') => self.prepare_update_all(),
            KeyCode::Char('v') => return self.prepare_verify(),
            KeyCode::Enter => {
                let install = if self.marked.is_empty() {
                    self.selected().is_some_and(|p| !p.installed)
                } else {
                    self.marked.iter().any(|p| !p.installed)
                };
                self.prepare(if install { ActionKind::Install } else { ActionKind::Remove });
            }
            KeyCode::Char(' ') => self.toggle_mark(),
            KeyCode::Char('c') => {
                if !self.marked.is_empty() {
                    let n = self.marked.len();
                    self.marked.clear();
                    self.set_status(format!("Cleared {n} marks"), false);
                }
            }
            KeyCode::Char('f') => self.filter_popup = Some(0),
            KeyCode::Char(c @ '1'..='9') => self.set_source(c as usize - '1' as usize),
            KeyCode::Char('R') => {
                self.details.clear();
                self.refresh();
            }
            KeyCode::Char('?') => self.show_help = true,
            _ => {}
        }
        Action::None
    }
}

/// Byte offset of the `chars`-th character of `s`.
fn byte_index(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(i, _)| i)
}

/// One answer for every package looked up, so none stays at "checking…",
/// even when the lookup stopped short.
fn vuln_answers(pkgs: &[Package], found: Vec<backend::vuln::Check>) -> Vec<(String, backend::vuln::Check)> {
    let mut found = found.into_iter();
    pkgs.iter()
        .map(|p| {
            let stopped = || Err("? couldn't check: the lookup stopped".to_string());
            (backend::vuln::key(p), found.next().unwrap_or_else(stopped))
        })
        .collect()
}

/// Leave the TUI, run a command in the real terminal (so sudo can ask for a
/// password and the output is visible), then come back.
/// Run a verify command, showing its output. dpkg, rpm, apk and xbps only
/// print problems (and dpkg exits 0 anyway), so any output means a failed
/// check; pacman prints a summary and has a reliable exit code.
fn run_verify(argv: &[String]) -> io::Result<std::process::ExitStatus> {
    use std::io::BufRead;
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    #[cfg(windows)]
    use std::os::windows::process::ExitStatusExt;
    let mut child = Command::new(backend::program(&argv[0]))
        .args(&argv[1..])
        .stdout(std::process::Stdio::piped())
        .spawn()?;
    let mut problems = 0;
    if let Some(out) = child.stdout.take() {
        for line in io::BufReader::new(out).lines() {
            let line = line?;
            println!("{}", backend::clean(&line));
            problems += usize::from(!line.trim().is_empty());
        }
    }
    let status = child.wait()?;
    let summary_tool = argv.iter().any(|a| a == "pacman");
    Ok(if status.success() && problems > 0 && !summary_tool {
        // Exit code 1: a wait status on Unix, the code itself on Windows.
        ExitStatusExt::from_raw(if cfg!(unix) { 1 << 8 } else { 1 })
    } else {
        status
    })
}

/// After a successful run it goes back by itself unless `always_wait`; after
/// a failure it waits for Enter so the error can be read.
fn run_external(terminal: &mut DefaultTerminal, cmds: &[Vec<String>], verify: bool) -> io::Result<bool> {
    let always_wait = verify;
    use ratatui::crossterm::{
        cursor::Show,
        execute,
        terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    };
    disable_raw_mode()?;
    execute!(io::stdout(), LeaveAlternateScreen, Show)?;

    let mut ok = true;
    for argv in cmds {
        // Package names come from outside: shown cleaned, run as they are.
        println!("\n\x1b[1;34m::\x1b[0m \x1b[1m{}\x1b[0m\n", backend::clean(&argv.join(" ")));
        let result = if verify {
            run_verify(argv)
        } else {
            Command::new(backend::program(&argv[0])).args(&argv[1..]).status()
        };
        ok = match result {
            Ok(s) => s.success(),
            Err(e) => {
                eprintln!("failed to run {}: {e}", argv[0]);
                false
            }
        };
        if !ok {
            break;
        }
    }
    if verify {
        if ok {
            print!("\n\x1b[32m✓ Every file matches the checksum its package recorded.\x1b[0m");
        } else {
            print!(
                "\n\x1b[33mThe files listed above differ from their package.\x1b[0m Edited config \
                 files are normal; changed programs or libraries are not:\nreinstall the package \
                 to restore them."
            );
        }
    }
    if ok && !always_wait {
        print!("\n\x1b[32mDone.\x1b[0m Going back in 3s (any key: now, s: stay)...");
        io::stdout().flush()?;
        enable_raw_mode()?;
        let mut stay = false;
        let start = std::time::Instant::now();
        while let Some(left) = Duration::from_secs(3).checked_sub(start.elapsed()) {
            if event::poll(left)? {
                if let Event::Key(k) = event::read()? {
                    if k.kind == KeyEventKind::Press {
                        stay = k.code == KeyCode::Char('s');
                        break;
                    }
                }
            }
        }
        if stay {
            disable_raw_mode()?;
            print!("\r\n\x1b[32mDone.\x1b[0m Press Enter to go back...");
            io::stdout().flush()?;
            io::stdin().read_line(&mut String::new())?;
        }
    } else {
        if verify {
            print!("\n\nPress Enter to go back...");
        } else if ok {
            print!("\n\x1b[32mDone.\x1b[0m Press Enter to go back...");
        } else {
            print!("\n\x1b[31mSomething went wrong.\x1b[0m Press Enter to go back...");
        }
        io::stdout().flush()?;
        io::stdin().read_line(&mut String::new())?;
    }

    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen)?;
    // Drop keys typed while the command ran so they don't trigger actions.
    while event::poll(Duration::ZERO)? {
        let _ = event::read()?;
    }
    terminal.clear()?;
    Ok(ok)
}

fn run(
    terminal: &mut DefaultTerminal,
    backends: Backends,
    initial_query: String,
    auto_yes: bool,
) -> io::Result<()> {
    let mut app = App::new(backends, initial_query, auto_yes);
    loop {
        terminal.draw(|f| ui::draw(f, &mut app))?;
        if event::poll(Duration::from_millis(50))? {
            if let Event::Key(k) = event::read()? {
                if k.kind == KeyEventKind::Press {
                    match app.on_key(k) {
                        Action::None => {}
                        Action::Quit => return Ok(()),
                        Action::Run(c) => {
                            let ok = run_external(terminal, &c.commands(), c.kind == ActionKind::Verify)?;
                            app.after_run(&c, ok);
                        }
                    }
                }
            }
        }
        app.tick();
    }
}

const USAGE: &str = "\
TuxAppInstaller (tuxappins) - search, install, update and remove apps on
Linux, macOS and Windows

Usage: tuxappins [--ask] [QUERY]

  --ask   let the package manager ask its own yes/no questions
          (default: answered for you after the confirm popup;
          also toggled with 'a' in that popup, or PKG_ASK=1)

Package managers: pacman (+ yay/paru for the AUR), apt, dnf, yum, zypper,
apk and xbps, plus Flatpak, Snap, Homebrew, Chocolatey (Windows), npm (global
packages) and pipx/pip. The system one is detected automatically; set
PKG_MANAGER=apt (etc.) to force one. On Windows, run tuxappins as
administrator or install gsudo so Chocolatey can install.
Known vulnerabilities are looked up on api.osv.dev (package names and
versions are sent) and in the Arch security tracker; NO_VULN_CHECK=1 turns
this off.
Press ? inside the app for key bindings.";

fn main() -> io::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let ask = args.iter().any(|a| a == "--ask") || std::env::var_os("PKG_ASK").is_some_and(|v| v != "0");
    args.retain(|a| a != "--ask");
    match args.first().map(String::as_str) {
        Some("-h" | "--help") => {
            println!("{USAGE}");
            return Ok(());
        }
        Some("-V" | "--version") => {
            println!("tuxappins {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        _ => {}
    }
    let backends = Backends::detect();
    if !backends.any() {
        eprintln!(
            "No supported package manager found (pacman, apt, dnf, yum, zypper, apk, xbps, flatpak, snap, brew, choco, npm, pipx, pip)."
        );
        std::process::exit(1);
    }

    // Ctrl-C while an install runs must stop the install, not this program.
    // In the TUI itself Ctrl-C arrives as a key press (raw mode).
    let _ = signal_hook::flag::register(signal_hook::consts::SIGINT, Arc::new(AtomicBool::new(false)));

    use std::io::IsTerminal;
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        eprintln!("tuxappins needs an interactive terminal.");
        std::process::exit(1);
    }
    let mut terminal = match ratatui::try_init() {
        Ok(t) => t,
        Err(e) => {
            ratatui::restore();
            eprintln!("Couldn't start the terminal UI: {e}");
            std::process::exit(1);
        }
    };
    // Background work turns a panic into an error message (`backend::within`):
    // only a panic on this thread takes the terminal down and prints it.
    let restore_and_print = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if thread::current().name() == Some("main") {
            restore_and_print(info);
        }
    }));
    let result = run(&mut terminal, backends, args.join(" "), !ask);
    backend::shutdown();
    ratatui::restore();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A failed vulnerability lookup is tried again; an answer stays cached.
    #[test]
    fn failed_vuln_check_is_tried_again() {
        let mut b = backend::test_backends(backend::Native::Pacman);
        (b.flatpak, b.snap) = (false, false);
        let mut app = App::new(b, String::new(), true);
        // A Flatpak app: checking it again needs no network.
        let p = Package::new(Source::Flatpak, "flathub", "org.example.App", "1", "", true);
        app.vulns.insert(
            backend::vuln::key(&p),
            Err("? couldn't check: no answer from api.osv.dev (offline?)".into()),
        );
        app.focus = Focus::List;
        app.on_key(KeyEvent::new(KeyCode::Char('R'), KeyModifiers::NONE));
        app.check_vulns(std::slice::from_ref(&p));
        let v = &app.vulns[&backend::vuln::key(&p)];
        assert!(!matches!(v, Err(e) if e.contains("no answer")), "still: {v:?}");

        let ok = Package::new(Source::Flatpak, "flathub", "org.example.Ok", "1", "", true);
        app.vulns.insert(backend::vuln::key(&ok), Ok(backend::vuln::Found::default()));
        app.check_vulns(std::slice::from_ref(&ok));
        assert_eq!(app.vulns[&backend::vuln::key(&ok)], Ok(backend::vuln::Found::default()), "kept");
    }

    /// Every package gets an answer, also when the lookup gave fewer (or
    /// none, after a panic): none stays at "checking…" forever.
    #[test]
    fn every_vuln_lookup_answers() {
        let pkgs = [
            Package::new(Source::Repo, "extra", "vim", "1", "", true),
            Package::new(Source::Repo, "extra", "git", "2", "", true),
        ];
        let answers = vuln_answers(&pkgs, vec![Ok(backend::vuln::Found::default())]);
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[0], (backend::vuln::key(&pkgs[0]), Ok(backend::vuln::Found::default())));
        assert!(backend::vuln::failed(&answers[1].1), "{answers:?}");
        assert!(vuln_answers(&pkgs, Vec::new()).iter().all(|(_, a)| backend::vuln::failed(a)));
    }

    #[test]
    fn toggling_sources() {
        let mut f = Filter::default();
        f.toggle_source(Source::Repo, 3);
        f.toggle_source(Source::Flatpak, 3);
        assert_eq!(f.sources, [Source::Repo, Source::Flatpak]);
        f.toggle_source(Source::Aur, 3);
        assert!(f.sources.is_empty(), "every source = all");
        f.toggle_source(Source::Aur, 3);
        f.toggle_source(Source::Aur, 3);
        assert!(f.sources.is_empty(), "none = all");
    }

    /// Pacman with the AUR: two search sources.
    fn test_app(query: &str) -> App {
        let mut b = backend::test_backends(backend::Native::Pacman);
        (b.flatpak, b.snap) = (false, false);
        App::new(b, query.into(), true)
    }

    fn done(kind: ActionKind) -> Confirm {
        Confirm {
            kind,
            pkgs: vec![],
            skipped: 0,
            cmds: vec![],
            note: None,
            auto: true,
            deps: None,
            optional: false,
        }
    }

    #[test]
    fn search_tab_reloads_after_an_action_in_another_tab() {
        let mut app = test_app("firefox");
        app.results = vec![Package::new(Source::Repo, "extra", "firefox", "1", "", false)];
        app.loading = false;
        app.refilter();
        app.switch_view(1); // Installed
        app.after_run(&done(ActionKind::Remove), true);
        app.switch_view(-1); // back to Search
        assert_eq!(app.query, "firefox");
        assert!(app.query_dirty.is_some(), "the search runs again, for fresh installed marks");
    }

    #[test]
    fn search_cancelled_by_a_tab_switch_runs_again() {
        let mut app = test_app("firefox");
        assert!(app.loading && app.searching == 2, "repo + aur still searching");
        app.switch_view(1);
        app.switch_view(-1);
        assert!(app.query_dirty.is_some(), "the cancelled search runs again");
        // Left again before it ran: still due when shown.
        app.switch_view(1);
        app.switch_view(-1);
        assert!(app.query_dirty.is_some());
    }

    #[test]
    fn updates_cancelled_by_a_tab_switch_are_checked_again() {
        let mut app = test_app("");
        app.switch_view(-1); // Updates: starts the repo and AUR checks
        assert!(app.view == View::Updates && app.searching == 2);
        let gen = app.gen;
        let yay = Package::update(Source::Aur, "aur", "yay", "1", "2");
        let partial = Msg::Partial { gen, source: Source::Aur, pkgs: vec![yay], errors: vec![] };
        app.tx.send(partial).unwrap();
        while app.results.is_empty() {
            app.tick();
        }
        let still_loading = app.loading;
        app.switch_view(1); // Search
        app.switch_view(-1); // Updates again
        assert!(!still_loading || app.loading, "the cancelled repo check runs again");
    }

    #[test]
    fn update_with_marks_from_other_tabs() {
        let mut app = test_app("");
        // Marked in Search: pacman calls the repo "extra" there and "local" in Updates.
        app.marked.push(Package::new(Source::Repo, "extra", "gimp", "1", "", false));
        app.view = View::Updates;
        app.results = vec![
            Package::update(Source::Repo, "local", "vim", "1", "2"),
            Package::update(Source::Repo, "local", "gimp", "1", "2"),
        ];
        app.refilter();
        assert!(app.is_marked(&app.results[1]), "the mark shows in every tab");
        app.prepare(ActionKind::Update);
        let c = app.confirm.take().expect("the marked gimp");
        assert_eq!((c.pkgs[0].name.as_str(), c.pkgs.len(), c.skipped), ("gimp", 1, 0));

        // No marked app in the list: the selected one, the marks are skipped.
        app.results.pop();
        app.refilter();
        app.prepare(ActionKind::Update);
        let c = app.confirm.take().unwrap_or_else(|| panic!("{:?}", app.status.as_ref().map(|s| &s.text)));
        assert_eq!((c.pkgs[0].name.as_str(), c.pkgs.len(), c.skipped), ("vim", 1, 1));
    }

    #[test]
    fn stepping_wraps() {
        let opts = [None, Some(true), Some(false)];
        assert_eq!(step(&opts, None, 1), Some(true));
        assert_eq!(step(&opts, None, -1), Some(false));
        assert_eq!(step(&opts, Some(false), 1), None);
    }

    // ---- commands built off the UI thread (#21) ----

    /// Run the app's message loop until the popup's commands are built.
    fn wait_for_cmds(app: &mut App) {
        let t = Instant::now();
        while app.preparing && t.elapsed() < Duration::from_secs(10) {
            app.tick();
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!app.preparing, "the commands never arrived");
    }

    #[test]
    fn confirm_popup_opens_before_its_commands_are_built() {
        let b = backend::test_backends(backend::Native::Pacman);
        let mut app = App::new(b.clone(), String::new(), true);
        app.prepare_update_all();
        assert!(app.preparing && app.confirm.as_ref().is_some_and(|c| c.cmds.is_empty()));
        // `y` waits for the commands and leaves the popup open.
        assert!(matches!(app.on_key(KeyEvent::from(KeyCode::Char('y'))), Action::None));
        assert!(app.confirm.is_some());
        wait_for_cmds(&mut app);
        assert_eq!(app.confirm.as_ref().unwrap().cmds, backend::full_update_cmds(&b));
        // A build for an older popup is dropped.
        let seq = app.deps_seq.load(Ordering::SeqCst) - 1;
        app.tx.send(Msg::Cmds { seq, cmds: Ok((vec![vec!["stale".into()]], None)), errors: vec![] }).unwrap();
        app.tick();
        assert_eq!(app.confirm.as_ref().unwrap().cmds, backend::full_update_cmds(&b));
        assert!(matches!(app.on_key(KeyEvent::from(KeyCode::Char('y'))), Action::Run(_)));
    }

    #[test]
    fn confirm_popup_closes_when_its_commands_fail() {
        let mut b = backend::test_backends(backend::Native::Pacman);
        b.aur_helper = None;
        let mut app = App::new(b, String::new(), true);
        app.results = vec![Package::new(Source::Aur, "aur", "yay-bin", "1", "", false)];
        app.visible = vec![0];
        app.list_state.select(Some(0));
        app.prepare(ActionKind::Install);
        assert!(app.confirm.is_some());
        wait_for_cmds(&mut app);
        assert!(app.confirm.is_none());
        assert!(app.status.as_ref().is_some_and(|s| s.error && s.text.contains("No AUR helper")));
    }

    /// How long the UI thread waits before each popup opens, and how long
    /// the commands take in the background, with this machine's npm / pip.
    /// `cargo test -- --ignored live_popup_opens_at_once --nocapture`
    #[test]
    #[ignore]
    fn live_popup_opens_at_once() {
        let b = Backends::detect();
        println!("npm: {}, pip: {:?}", b.npm, b.pip);
        let pkgs = vec![
            Package::new(Source::Npm, "npm", "cowsay", "1.6.0", "", false),
            Package::new(Source::Pip, "pypi", "httpie", "3", "", false),
        ];
        for key in ["U", "i", "r"] {
            let mut app = App::new(b.clone(), String::new(), true);
            let t = Instant::now();
            match key {
                "U" => app.prepare_update_all(),
                _ => {
                    app.marked.clone_from(&pkgs);
                    app.marked.iter_mut().for_each(|p| p.installed = key == "r");
                    app.prepare(if key == "i" { ActionKind::Install } else { ActionKind::Remove });
                }
            }
            let opened = t.elapsed();
            wait_for_cmds(&mut app);
            let cmds = app.confirm.as_ref().map(|c| c.cmds.clone());
            println!("{key}: popup after {opened:?}, commands after {:?}: {cmds:?}", t.elapsed());
            if let Some(s) = app.status.as_ref().filter(|s| s.error) {
                println!("   status: {}", s.text);
            }
            assert!(opened < Duration::from_millis(100), "{key}: the UI thread waited {opened:?}");
        }
    }
}
