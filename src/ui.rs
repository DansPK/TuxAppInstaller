use crate::backend::{clean, vuln, Package, Source};
use crate::{ActionKind, App, Confirm, FilterRow, Focus, View};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Clear, List, ListItem, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState,
    Wrap,
};
use ratatui::Frame;
use std::collections::HashMap;

// Plain ANSI colors so the app follows the terminal's own theme. Windows
// consoles draw (light) blue too dark to read on their dark backgrounds.
const ACCENT: Color = if cfg!(windows) { Color::LightCyan } else { Color::Blue };
const MUTED: Color = Color::DarkGray;
/// The selection bar. Text on it uses [`ON_BAR`] instead of [`MUTED`],
/// which is the same color and would vanish.
const BAR: Color = Color::DarkGray;
const ON_BAR: Color = Color::Gray;

/// What the classic Windows console's fonts draw in place of the symbols
/// they don't have (Windows Terminal, which has them, sets WT_SESSION).
fn console_fallback(symbol: &str) -> Option<&'static str> {
    Some(match symbol {
        "╭" => "┌",
        "╮" => "┐",
        "╰" => "└",
        "╯" => "┘",
        "✓" | "🔒" => "√",
        "✗" => "×",
        "⚠" => "!",
        _ => return None,
    })
}

/// The classic console's old palette (Windows 10's PowerShell window) has
/// dark red, green and blue that don't show on its dark blue background.
fn console_color(color: Color) -> Color {
    match color {
        Color::Red => Color::LightRed,
        Color::Green => Color::LightGreen,
        Color::Blue | Color::LightBlue => Color::LightCyan,
        other => other,
    }
}

fn source_color(s: Source) -> Color {
    match s {
        Source::Repo => Color::Blue,
        Source::Aur => Color::Magenta,
        Source::Flatpak => Color::Cyan,
        Source::Snap => Color::LightGreen,
        Source::Brew => Color::Yellow,
        Source::Npm => Color::Red,
        Source::Pip => Color::LightBlue,
        Source::Choco => Color::LightYellow,
    }
}

/// Text from outside (package managers, registries, the network, error
/// output) can't control the terminal: each line is cleaned before it is
/// drawn, escape sequences and all.
fn safe(mut line: Line) -> Line {
    for s in &mut line.spans {
        if s.content.chars().any(char::is_control) {
            s.content = clean(&s.content).into();
        }
    }
    line
}

fn panel(title: String, focused: bool) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(if focused { ACCENT } else { MUTED }))
        .title(Span::styled(format!(" {title} "), Style::new().bold()))
}

pub fn draw(f: &mut Frame, app: &mut App) {
    let [header, search, main, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(3),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(f.area());
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(45), Constraint::Percentage(55)]).areas(main);

    draw_header(f, header, app);
    draw_search(f, search, app);
    draw_list(f, left, app);
    draw_details(f, right, app);
    draw_footer(f, footer, app);

    if let Some(c) = &app.confirm {
        draw_confirm(f, c, app);
    }
    if let Some(row) = app.filter_popup {
        draw_filters(f, app, row);
    }
    if app.show_help {
        draw_help(f, &mut app.help_scroll);
    }
    let classic_console = cfg!(windows) && std::env::var_os("WT_SESSION").is_none();
    // Backstop for text drawn without `safe`: no control character reaches the terminal.
    for cell in f.buffer_mut().content.iter_mut() {
        if cell.symbol().chars().any(char::is_control) {
            cell.set_symbol(" ");
        } else if let Some(s) = console_fallback(cell.symbol()).filter(|_| classic_console) {
            cell.set_symbol(s);
        }
        if classic_console {
            cell.fg = console_color(cell.fg);
        }
    }
}

fn draw_header(f: &mut Frame, area: Rect, app: &App) {
    let mut spans = vec![Span::styled(" tuxappins ", Style::new().fg(ACCENT).bold()), Span::raw(" ")];
    let updates = match app.update_count {
        Some(n) if n > 0 => format!("Updates ({n})"),
        _ => "Updates".to_string(),
    };
    for (v, label) in
        [(View::Search, "Search"), (View::Installed, "Installed"), (View::Updates, updates.as_str())]
    {
        let style = if app.view == v {
            Style::new().fg(ACCENT).add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::new().fg(MUTED)
        };
        spans.push(Span::styled(format!(" {label} "), style));
    }
    let tabs = Line::from(spans);
    // The right side never covers the tabs: one blank column between them.
    let room = (area.width as usize).saturating_sub(tabs.width() + 1);
    f.render_widget(tabs, area);

    let b = &app.backends;
    let pm = match (b.native, &b.brew) {
        (Some(n), _) => n.name(),
        (None, Some(_)) => "brew",
        (None, None) if b.choco => "choco",
        (None, None) => "no system package manager",
    };
    let flt = &app.filter;
    let sources: Vec<(&str, bool)> = std::iter::once(("all", flt.sources.is_empty()))
        .chain(app.sources().into_iter().map(|s| (s.label(), flt.sources.contains(&s))))
        .collect();
    let installed = match flt.installed.filter(|_| app.view == View::Search) {
        Some(true) => Some("installed"),
        Some(false) => Some("not installed"),
        None => None,
    };
    let extras: Vec<&str> =
        [installed, flt.apps_only.then_some("apps only"), flt.category].into_iter().flatten().collect();
    let right = header_right(&b.distro, pm, &sources, &extras, room);
    f.render_widget(safe(right).alignment(Alignment::Right), area);
}

/// The right side of the top bar: the distro, the package manager, the
/// sources (selected ones highlighted) and the other active filters, made to
/// fit in `room` columns by leaving out, in turn, the distro, the package
/// manager, the sources that aren't selected, the selected ones, then the
/// other filters from the first (the category comes last).
fn header_right<'a>(
    distro: &str,
    pm: &str,
    sources: &[(&'a str, bool)],
    extras: &[&str],
    room: usize,
) -> Line<'a> {
    let (on, off) = (Style::new().fg(ACCENT).bold(), Style::new().fg(MUTED));
    for level in 0..5 + extras.len() {
        let mut spans = match level {
            0 => vec![Span::styled(format!("{distro} · {pm}   "), off)],
            1 => vec![Span::styled(format!("{pm}   "), off)],
            _ => Vec::new(),
        };
        let shown = sources.iter().filter(|(_, selected)| level < 3 || (level == 3 && *selected));
        for (i, &(label, selected)) in shown.enumerate() {
            if i > 0 {
                spans.push(Span::styled(" · ", off));
            }
            spans.push(Span::styled(label, if selected { on } else { off }));
        }
        let extras = &extras[level.saturating_sub(4)..];
        spans.extend(extras.iter().map(|e| Span::styled(format!("  {e}"), on)));
        spans.push(Span::raw(" "));
        let line = Line::from(spans);
        if line.width() <= room {
            return line;
        }
    }
    Line::default()
}

fn draw_search(f: &mut Frame, area: Rect, app: &App) {
    let title = match app.view {
        View::Search => "Search packages",
        View::Installed => "Filter installed",
        View::Updates => "Filter updates",
    };
    let focused = app.focus == Focus::Search;
    let mut block = panel(title.into(), focused);
    if app.loading {
        block = block.title(
            Line::from(Span::styled(" loading… ", Style::new().fg(Color::Yellow)))
                .alignment(Alignment::Right),
        );
    }
    let inner = block.inner(area);
    let prompt = Span::styled("› ", Style::new().fg(ACCENT));
    let line = if app.query.is_empty() {
        let hint = match app.view {
            View::Search => "type an app name, e.g. firefox",
            View::Installed | View::Updates => "type to filter",
        };
        Line::from(vec![prompt, Span::styled(hint, Style::new().fg(MUTED))])
    } else {
        Line::from(vec![prompt, Span::raw(app.query.as_str())])
    };
    // Display width up to the cursor (wide characters count double).
    let before: String = app.query.chars().take(app.cursor).collect();
    let cursor_x = 2 + Span::raw(before).width() as u16;
    // Scroll sideways when the query is longer than the box.
    let offset = cursor_x.saturating_sub(inner.width.saturating_sub(1));
    f.render_widget(Paragraph::new(line).block(block).scroll((0, offset)), area);
    if focused {
        f.set_cursor_position((inner.x + cursor_x - offset, inner.y));
    }
}

fn draw_list(f: &mut Frame, area: Rect, app: &mut App) {
    let title = match app.view {
        View::Search if app.found > app.visible.len() => {
            format!("Results ({} of {} found)", app.visible.len(), app.found)
        }
        View::Search => format!("Results ({})", app.visible.len()),
        View::Installed => format!("Installed ({})", app.visible.len()),
        View::Updates => format!("Updates ({})", app.visible.len()),
    };
    let title = match (app.browsing(), app.filter.category) {
        (Some(c), _) => format!("{c} ({})", app.visible.len()),
        (None, Some(c)) => format!("{title} · {c}: only apps with category data"),
        (None, None) => title,
    };
    let mut block = panel(title, app.focus == Focus::List);
    if !app.marked.is_empty() {
        block = block.title(
            Line::from(Span::styled(
                format!(" ● {} marked ", app.marked.len()),
                Style::new().fg(Color::Yellow).bold(),
            ))
            .alignment(Alignment::Right),
        );
    }

    if app.visible.is_empty() {
        let msg = if app.loading && app.view == View::Updates {
            "Checking for updates…"
        } else if app.loading {
            "Loading…"
        } else if app.view == View::Updates && app.query.is_empty() {
            "✓ Everything is up to date"
        } else if app.browsing().is_some() {
            app.catalog.missing.as_deref().unwrap_or("No apps in this category")
        } else if app.view == View::Search && app.query.trim().chars().count() < 2 {
            "Type at least 2 characters to search, or press ctrl-o to browse a category"
        } else {
            "No packages found"
        };
        let p = Paragraph::new(Line::from(Span::styled(msg, Style::new().fg(MUTED))))
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true })
            .block(block);
        f.render_widget(p, area);
        return;
    }

    let items: Vec<ListItem> = app
        .visible
        .iter()
        .enumerate()
        .map(|(row, &i)| {
            let p = &app.results[i];
            let on_bar = app.list_state.selected() == Some(row);
            let muted = Style::new().fg(if on_bar { ON_BAR } else { MUTED });
            // Some consoles draw DIM text in the bar's color too.
            let dim = if on_bar { Style::new() } else { Style::new().add_modifier(Modifier::DIM) };
            // Fixed vulnerabilities: a newer version (or this update) fixes them.
            let fixes = match app.vulns.get(&vuln::key(p)) {
                Some(Ok(f)) => f.fixed,
                _ => 0,
            };
            ListItem::new(safe(Line::from(
                vec![
                    Span::styled(
                        if app.is_marked(p) { "● " } else { "  " },
                        Style::new().fg(Color::Yellow).bold(),
                    ),
                    Span::styled(if p.installed { "✓" } else { " " }, Style::new().fg(Color::Green)),
                    Span::styled(if fixes > 0 { "!" } else { " " }, Style::new().fg(Color::Red).bold()),
                    Span::styled(format!("{:<8}", p.tag()), Style::new().fg(source_color(p.source))),
                    Span::styled(p.display.clone(), Style::new().bold()),
                    Span::raw("  "),
                ]
                .into_iter()
                .chain(match &p.new_version {
                    Some(new) => vec![
                        Span::styled(p.version.clone(), muted),
                        Span::styled(" → ", muted),
                        Span::styled(new.clone(), Style::new().fg(Color::Green)),
                        Span::styled(
                            match fixes {
                                0 => String::new(),
                                1 => "  fixes 1 vulnerability".into(),
                                n => format!("  fixes {n} vulnerabilities"),
                            },
                            Style::new().fg(Color::Yellow),
                        ),
                    ],
                    None => vec![Span::styled(p.description.clone(), dim)],
                })
                .collect::<Vec<_>>(),
            )))
        })
        .collect();

    let list = List::new(items).block(block).highlight_symbol("› ").highlight_style(Style::new().bg(BAR));
    f.render_stateful_widget(list, area, &mut app.list_state);
    let rows = app.visible.len();
    scrollbar(f, area, rows, app.list_state.selected().unwrap_or(0), area.height.saturating_sub(2) as usize);
}

/// Thin scrollbar on the right border, only when the content overflows.
fn scrollbar(f: &mut Frame, area: Rect, content: usize, position: usize, viewport: usize) {
    // ratatui's scrollbar panics in an area with no columns.
    if content <= viewport || area.width == 0 {
        return;
    }
    let mut state = ScrollbarState::new(content).position(position).viewport_content_length(viewport);
    let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .track_symbol(Some("│"))
        .track_style(Style::new().fg(MUTED))
        .thumb_style(Style::new().fg(ACCENT));
    let inner = Rect { y: area.y + 1, height: area.height.saturating_sub(2), ..area };
    f.render_stateful_widget(bar, inner, &mut state);
}

fn draw_details(f: &mut Frame, area: Rect, app: &mut App) {
    let block = panel("Details".into(), false);
    let Some(p) = app.selected() else {
        f.render_widget(block, area);
        return;
    };

    let mut lines = vec![
        Line::from(Span::styled(p.display.clone(), Style::new().fg(ACCENT).bold())),
        Line::from({
            let mut meta = vec![
                Span::styled(format!("{}/{}", p.repo, p.name), Style::new().fg(source_color(p.source))),
                Span::raw("  "),
                Span::styled(p.version.clone(), Style::new().fg(MUTED)),
            ];
            if let Some(new) = &p.new_version {
                meta.push(Span::styled(" → ", Style::new().fg(MUTED)));
                meta.push(Span::styled(new.clone(), Style::new().fg(Color::Green).bold()));
                meta.push(Span::styled("  update available", Style::new().fg(Color::Yellow)));
            } else if p.installed {
                meta.push(Span::styled("  ✓ installed", Style::new().fg(Color::Green)));
            }
            meta
        }),
        Line::default(),
    ];
    if !p.description.is_empty() {
        // One span: `Line::from(String)` would drop newlines before `safe` turns them into spaces.
        lines.push(Line::from(Span::raw(p.description.clone())));
        lines.push(Line::default());
    }
    let categories = app.catalog.categories(p);
    if !categories.is_empty() {
        lines.push(Line::from(vec![
            Span::styled("Categories  ", Style::new().fg(MUTED)),
            Span::raw(categories.join(", ")),
        ]));
        lines.push(Line::default());
    }

    match app.details.get(&p.key()) {
        None => lines.push(Line::from(Span::styled("Loading details…", Style::new().fg(MUTED)))),
        Some(info) if info.is_empty() => {
            lines.push(Line::from(Span::styled("No extra details available", Style::new().fg(MUTED))))
        }
        Some(info) => {
            let w = info.iter().map(|(k, _)| k.len()).max().unwrap_or(0).min(16);
            // Checks and their continuation rows are colored by their ✓ / ⚠ / ✗ / ?.
            let mut check = false;
            for (k, v) in info {
                if k == "!" {
                    lines.push(Line::from(Span::styled(format!("⚠ {v}"), Style::new().fg(Color::Red))));
                    continue;
                }
                if !k.is_empty() {
                    check = k == "Checksums" || k == "Vulnerabilities";
                }
                let value = if check {
                    Span::styled(v.clone(), Style::new().fg(check_color(v)))
                } else {
                    Span::raw(v.clone())
                };
                lines.push(Line::from(vec![
                    Span::styled(format!("{k:<w$}"), Style::new().fg(MUTED)),
                    Span::raw("  "),
                    value,
                ]));
            }
        }
    }

    let lines: Vec<Line> = lines.into_iter().map(safe).collect();
    // Stop scrolling at the end of the content (estimate wrapped lines).
    let inner = block.inner(area);
    let width = inner.width.max(1) as usize;
    let total: usize = lines.iter().map(|l| l.width().max(1).div_ceil(width)).sum();
    let max_scroll = total.saturating_sub(inner.height as usize);
    app.detail_scroll = app.detail_scroll.min(max_scroll as u16);

    let para = Paragraph::new(lines).block(block).wrap(Wrap { trim: false }).scroll((app.detail_scroll, 0));
    f.render_widget(para, area);
    if max_scroll > 0 {
        scrollbar(f, area, max_scroll + 1, app.detail_scroll as usize, 1);
    }
}

fn draw_footer(f: &mut Frame, area: Rect, app: &App) {
    let other = match app.view {
        View::Search => "installed",
        View::Installed => "updates",
        View::Updates => "search",
    };
    let hints: Vec<(&str, &str)> = match app.focus {
        Focus::Search => vec![
            ("enter", "search"),
            ("↑↓", "move"),
            ("tab", other),
            ("ctrl-o", "filters"),
            ("esc", "clear/quit"),
        ],
        Focus::List if app.view == View::Updates => vec![
            ("space", "mark"),
            ("u", "update"),
            ("U", "update all"),
            ("c", "clear marks"),
            ("R", "re-check"),
            ("tab", other),
            ("?", "help"),
            ("q", "quit"),
        ],
        Focus::List => vec![
            ("space", "mark"),
            ("i", "install"),
            ("r", "remove"),
            ("c", "clear marks"),
            ("/", "search"),
            ("tab", other),
            ("f", "filters"),
            ("?", "help"),
            ("q", "quit"),
        ],
    };
    let mut spans = vec![Span::raw(" ")];
    for (key, desc) in hints {
        spans.push(Span::styled(key, Style::new().fg(ACCENT).bold()));
        spans.push(Span::styled(format!(" {desc}  "), Style::new().fg(MUTED)));
    }
    match app.status.as_ref().filter(|s| s.visible()) {
        // Errors take the whole line so they can be read in full.
        Some(s) if s.error => {
            f.render_widget(
                safe(Line::from(Span::styled(format!(" ⚠ {}", s.text), Style::new().fg(Color::Red)))),
                area,
            );
        }
        Some(s) => {
            f.render_widget(Line::from(spans), area);
            f.render_widget(
                safe(Line::from(Span::styled(format!("{} ", s.text), Style::new().fg(Color::Green))))
                    .alignment(Alignment::Right),
                area,
            );
        }
        None => f.render_widget(Line::from(spans), area),
    }
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h)
}

/// A popup of `lines` in `block`, `width` columns wide (at most the
/// screen) and as tall as the lines wrap to there. Returns its centered
/// area (at most the screen), the paragraph, and the rows it needs.
fn popup<'a>(f: &Frame, block: Block<'a>, lines: Vec<Line<'a>>, width: u16) -> (Rect, Paragraph<'a>, usize) {
    let w = width.min(f.area().width);
    let inner = block.inner(Rect::new(0, 0, w, 3)).width;
    let p = Paragraph::new(lines).block(block).wrap(Wrap { trim: false });
    let rows = p.line_count(inner);
    (centered(f.area(), w, rows.try_into().unwrap_or(u16::MAX)), p, rows)
}

/// What protects this download: the package manager's signature checks and,
/// for AUR packages, the PKGBUILD's checksums.
fn security_lines(c: &Confirm, app: &App) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let has = |s: Source| c.pkgs.iter().any(|p| p.source == s);
    let signed = c.pkgs.is_empty()
        || c.pkgs
            .iter()
            .any(|p| matches!(p.source, Source::Repo | Source::Flatpak | Source::Snap | Source::Brew));
    if app.trust_warnings.is_empty() {
        if signed {
            lines.push(Line::from(Span::styled(
                "🔒 Signatures and checksums are verified by the package manager",
                Style::new().fg(Color::Green),
            )));
        }
        if has(Source::Choco) {
            lines.push(Line::from(Span::styled(
                "🔒 Chocolatey checks the checksum of every download",
                Style::new().fg(Color::Green),
            )));
        }
    } else {
        for w in &app.trust_warnings {
            lines.push(Line::from(Span::styled(format!("⚠ {w}"), Style::new().fg(Color::Red))));
        }
    }
    // Language registries: anyone can publish, and nothing is signed.
    if has(Source::Npm) {
        lines.push(Line::from(Span::styled(
            "npm: checked against the registry's integrity hash; packages aren't signed or reviewed",
            Style::new().fg(Color::Yellow),
        )));
    }
    if has(Source::Pip) {
        lines.push(Line::from(Span::styled(
            "PyPI: downloaded over HTTPS; packages aren't signed or reviewed",
            Style::new().fg(Color::Yellow),
        )));
    }
    for p in c.pkgs.iter().filter(|p| p.source == Source::Aur) {
        let check = app
            .details
            .get(&p.key())
            .and_then(|d| d.iter().find(|(k, _)| k == "Checksums"))
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| "checking…".into());
        lines.push(Line::from(vec![
            Span::styled(format!("AUR {}: ", p.name), Style::new().fg(source_color(p.source))),
            Span::styled(check.clone(), Style::new().fg(check_color(&check))),
        ]));
    }
    lines
}

/// Known vulnerabilities of `pkgs` (the apps and the dependencies they pull
/// in), checked beforehand with `App::check_vulns`: one line per package
/// that a newer version fixes, one line for the rest, then why some weren't
/// checked.
fn vuln_lines<'a>(
    pkgs: impl IntoIterator<Item = &'a Package>,
    vulns: &HashMap<String, vuln::Check>,
) -> Vec<Line<'static>> {
    const MAX: usize = 6;
    let mut fixable: Vec<String> = Vec::new();
    let mut unfixed: Vec<String> = Vec::new();
    let mut notes: Vec<&str> = Vec::new();
    let mut clean = 0;
    for p in pkgs {
        match vulns.get(&vuln::key(p)) {
            Some(Ok(f)) if f.count == 0 => clean += 1,
            Some(Ok(f)) => {
                let what = format!("{} {}", p.display, p.version);
                let line = format!("{}: {}", what.trim(), vuln::describe(f));
                if f.fixed > 0 {
                    fixable.push(line)
                } else {
                    unfixed.push(line)
                }
            }
            // Turned off on purpose: nothing to say here.
            Some(Err(e)) if e.starts_with("off") => {}
            Some(Err(e)) if !notes.contains(&e.as_str()) => notes.push(e),
            _ => {}
        }
    }
    let line = |text: String, color: Color| Line::from(Span::styled(text, Style::new().fg(color)));
    let mut lines: Vec<Line> =
        fixable.iter().take(MAX).map(|f| line(format!("⚠ {f}"), Color::Yellow)).collect();
    if fixable.len() > MAX {
        lines.push(line(
            format!("  … and {} more that a newer version fixes", fixable.len() - MAX),
            Color::Yellow,
        ));
    }
    // Vulnerabilities nothing here fixes are mostly noise (Debian, Ubuntu): one line.
    match unfixed.as_slice() {
        [] => {}
        [one] => lines.push(line(format!("· {one}"), MUTED)),
        many => lines.push(line(
            format!("· {} packages have known vulnerabilities this doesn't fix", many.len()),
            MUTED,
        )),
    }
    if fixable.is_empty() && unfixed.is_empty() && clean > 0 {
        let what =
            if clean == 1 { "1 checked package".to_string() } else { format!("{clean} checked packages") };
        lines.push(line(format!("✓ no known vulnerabilities in the {what}"), Color::Green));
    }
    for n in notes {
        lines.push(line(n.to_string(), check_color(n)));
    }
    lines
}

/// Green / yellow / red for "✓ …" / "⚠ …" / "✗ …" texts.
fn check_color(v: &str) -> Color {
    match v.chars().next() {
        Some('✓') => Color::Green,
        Some('⚠' | '?') => Color::Yellow,
        Some('✗') => Color::Red,
        _ => MUTED,
    }
}

/// What an install brings along: the packages that come with it, the
/// optional ones with the `o` switch, and notes.
fn deps_lines(c: &Confirm, max: usize) -> Vec<Line<'static>> {
    let muted = Style::new().fg(MUTED);
    let d = match &c.deps {
        None => return vec![Line::from(Span::styled("checking dependencies…", muted))],
        Some(Err(e)) => {
            return vec![Line::from(Span::styled(
                format!("? couldn't check dependencies: {e}"),
                Style::new().fg(Color::Yellow),
            ))]
        }
        Some(Ok(d)) => d,
    };
    let mut lines = Vec::new();
    if !d.new.is_empty() {
        let names: Vec<&str> = d.new.iter().take(max).map(|p| p.name.as_str()).collect();
        let more = if d.new.len() > max { "…" } else { "" };
        let s = if d.new.len() == 1 { "" } else { "s" };
        lines.push(Line::from(Span::raw(format!(
            "Also installs {} package{s}: {}{more}",
            d.new.len(),
            names.join(", ")
        ))));
    } else if d.optional.is_empty() && d.note.is_none() {
        lines.push(Line::from(Span::styled("No other packages needed", muted)));
    }
    if !d.optional.is_empty() {
        // Fewer rows than the package list: descriptions take a row each.
        let rows = max / 2;
        lines.push(Line::from(Span::styled(
            format!("Optional ({}), not installed:", d.optional.len()),
            muted,
        )));
        for (name, desc) in d.optional.iter().take(rows) {
            lines.push(Line::from(vec![Span::raw(format!("  {name}  ")), Span::styled(desc.clone(), muted)]));
        }
        if d.optional.len() > rows {
            lines.push(Line::from(Span::styled(format!("  … and {} more", d.optional.len() - rows), muted)));
        }
        let (state, color) = if c.optional { ("on", Color::Green) } else { ("off", MUTED) };
        lines.push(Line::from(vec![
            Span::styled("o", Style::new().fg(ACCENT).bold()),
            Span::raw("  optional dependencies: "),
            Span::styled(state, Style::new().fg(color).bold()),
        ]));
    }
    lines.extend(
        d.note.iter().flat_map(|n| n.lines()).map(|n| Line::from(Span::styled(n.to_string(), muted))),
    );
    lines
}

fn verb_color(kind: ActionKind) -> (&'static str, Color) {
    match kind {
        ActionKind::Install => ("Install", ACCENT),
        ActionKind::Remove => ("Remove", Color::Red),
        ActionKind::Update => ("Update", Color::Green),
        ActionKind::Verify => ("Verify", ACCENT),
    }
}

/// The confirm popup's text, listing at most `max` apps and dependencies.
fn confirm_lines(c: &Confirm, app: &App, max: usize) -> Vec<Line<'static>> {
    let (verb, _) = verb_color(c.kind);
    let title = match c.pkgs.len() {
        0 => "Update the whole system?".to_string(),
        1 => format!("{verb} this app?"),
        n => format!("{verb} these {n} apps?"),
    };
    let mut lines = vec![Line::from(Span::styled(title, Style::new().bold())), Line::default()];
    for p in c.pkgs.iter().take(max) {
        lines.push(Line::from(
            vec![
                Span::styled(format!("  {:<8}", p.tag()), Style::new().fg(source_color(p.source))),
                Span::styled(p.display.clone(), Style::new().bold()),
                Span::styled(format!("  {}", p.version), Style::new().fg(MUTED)),
            ]
            .into_iter()
            .chain(
                p.new_version.iter().map(|n| Span::styled(format!(" → {n}"), Style::new().fg(Color::Green))),
            )
            .collect::<Vec<_>>(),
        ));
    }
    if c.pkgs.len() > max {
        lines.push(Line::from(Span::styled(
            format!("  … and {} more", c.pkgs.len() - max),
            Style::new().fg(MUTED),
        )));
    }
    if c.skipped > 0 {
        let why = match c.kind {
            ActionKind::Install => "already installed",
            ActionKind::Remove => "not installed",
            ActionKind::Update | ActionKind::Verify => "no update available",
        };
        lines.push(Line::from(Span::styled(
            format!("  ({} marked app(s) skipped: {why})", c.skipped),
            Style::new().fg(MUTED),
        )));
    }
    if c.kind == ActionKind::Install {
        lines.push(Line::default());
        lines.extend(deps_lines(c, max));
    }
    if let Some(note) = &c.note {
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(note.clone(), Style::new().fg(Color::Yellow))));
    }
    if c.kind != ActionKind::Remove {
        lines.push(Line::default());
        lines.extend(security_lines(c, app));
    }
    if matches!(c.kind, ActionKind::Install | ActionKind::Update) {
        let deps = c.deps.iter().flatten().flat_map(|d| &d.new);
        lines.extend(vuln_lines(c.pkgs.iter().chain(deps), &app.vulns));
    }
    lines.push(Line::default());
    if app.preparing {
        lines.push(Line::from(Span::styled("preparing the commands…", Style::new().fg(MUTED))));
    } else {
        for cmd in c.commands() {
            lines.push(Line::from(Span::styled(format!("$ {}", cmd.join(" ")), Style::new().fg(MUTED))));
        }
    }
    lines.push(Line::default());
    let (auto, auto_color) = if c.auto { ("on", Color::Green) } else { ("off", MUTED) };
    // `y` waits for the commands.
    let yes = if app.preparing { MUTED } else { Color::Green };
    lines.push(Line::from(vec![
        Span::styled("y", Style::new().fg(yes).bold()),
        Span::raw(" yes    "),
        Span::styled("n", Style::new().fg(Color::Red).bold()),
        Span::raw(" no    "),
        Span::styled("a", Style::new().fg(ACCENT).bold()),
        Span::raw(" auto-answer prompts: "),
        Span::styled(auto, Style::new().fg(auto_color).bold()),
    ]));
    lines.into_iter().map(safe).collect()
}

fn draw_confirm(f: &mut Frame, c: &Confirm, app: &App) {
    let (verb, color) = verb_color(c.kind);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(color))
        .padding(ratatui::widgets::Padding::horizontal(1))
        .title(Span::styled(format!(" {verb} "), Style::new().fg(color).bold()));
    // List fewer apps and dependencies until the popup fits the screen.
    let room = f.area().height as usize;
    let mut max = 12;
    let (area, p, rows) = loop {
        let (area, p, rows) = popup(f, block.clone(), confirm_lines(c, app, max), 72);
        if rows <= room || max == 0 {
            break (area, p, rows);
        }
        max -= 1;
    };
    // Still too tall: keep the end (the command and the keys) in view.
    let hidden = rows.saturating_sub(area.height as usize).try_into().unwrap_or(u16::MAX);
    f.render_widget(Clear, area);
    f.render_widget(p.scroll((hidden, 0)), area);
}

fn draw_filters(f: &mut Frame, app: &App, cursor: usize) {
    let flt = &app.filter;
    let check = |on: bool| if on { "[x] " } else { "[ ] " };
    let muted = Style::new().fg(MUTED);
    let mut lines: Vec<Line> = app
        .filter_rows()
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            let (label, value) = match row {
                FilterRow::AllSources => ("Sources", format!("{}all", check(flt.sources.is_empty()))),
                FilterRow::Source(s) => ("", format!("{}{}", check(flt.sources.contains(&s)), s.label())),
                FilterRow::Installed => {
                    let v = match flt.installed {
                        None => "all",
                        Some(true) => "installed",
                        Some(false) => "not installed",
                    };
                    ("Show", format!("‹ {v} ›  (Search tab)"))
                }
                FilterRow::AppsOnly => ("Apps only", check(flt.apps_only).trim_end().to_string()),
                FilterRow::Category => ("Category", format!("‹ {} ›", flt.category.unwrap_or("any"))),
            };
            let (style, label_color) =
                if i == cursor { (Style::new().bg(BAR), ON_BAR) } else { (Style::new(), MUTED) };
            Line::from(vec![
                Span::styled(format!("{label:<11}"), Style::new().fg(label_color)),
                Span::raw(value),
            ])
            .style(style)
        })
        .collect();
    lines.push(Line::default());
    lines.push(Line::from(Span::styled("A category with an empty search box lists its apps.", muted)));
    if app.catalog_loading {
        lines.push(Line::from(Span::styled("Reading app categories…", muted)));
    } else if let Some(m) = &app.catalog.missing {
        lines.push(Line::from(Span::styled(m.clone(), Style::new().fg(Color::Yellow))));
    }
    lines.push(Line::default());
    let key = Style::new().fg(ACCENT).bold();
    lines.push(Line::from(vec![
        Span::styled("↑↓", key),
        Span::styled(" move   ", muted),
        Span::styled("space ← →", key),
        Span::styled(" change   ", muted),
        Span::styled("esc", key),
        Span::styled(" close", muted),
    ]));

    let block = panel("Filters".into(), true).padding(ratatui::widgets::Padding::horizontal(1));
    let (area, p, _) = popup(f, block, lines, 60);
    f.render_widget(Clear, area);
    f.render_widget(p, area);
}

/// Key help. Taller than the screen, it scrolls by `scroll` rows (↑↓ pgup
/// pgdn), which stops at the end.
fn draw_help(f: &mut Frame, scroll: &mut u16) {
    let rows = [
        ("Search box", ""),
        ("  type", "search every source"),
        ("  enter", "search now, jump to results"),
        ("  ← → home end", "move the cursor"),
        ("  ctrl-u / ctrl-w", "delete to start / delete word"),
        ("  esc", "clear, or quit if empty"),
        ("", ""),
        ("Results", ""),
        ("  ↑↓ / j k", "move"),
        ("  g / G", "top / bottom"),
        ("  enter", "install, or remove if installed"),
        ("  space", "mark / unmark (for many at once)"),
        ("  ! (red)", "known vulnerability a newer version fixes"),
        ("  i / r", "install / remove marked (or selected)"),
        ("  c", "clear all marks"),
        ("  u / U", "update marked or selected / update all"),
        ("  v", "verify installed files (checksums)"),
        ("  / or s", "back to search box"),
        ("  f", "filters and categories"),
        ("  1-9", "show one source (1 = all)"),
        ("  R", "refresh / re-check updates"),
        ("  q / esc", "quit"),
        ("", ""),
        ("Anywhere", ""),
        ("  tab / shift-tab", "switch Search / Installed / Updates"),
        ("  pgup / pgdn", "scroll details"),
        ("  ctrl-o", "filters and categories"),
        ("  ctrl-f", "cycle source filter"),
        ("  ctrl-c", "quit"),
        ("", ""),
        ("Filters popup", ""),
        ("  ↑↓ / space ← →", "move / change"),
        ("  esc or f", "close"),
        ("", ""),
        ("Confirm popup", ""),
        ("  y / n", "go ahead / cancel"),
        ("  a", "auto-answer the package manager's prompts"),
        ("  o", "install optional dependencies too"),
    ];
    let height = rows.len() as u16 + 4;
    // Wide enough for the longest description.
    let area = centered(f.area(), 64, height);
    let hidden = height.saturating_sub(area.height);
    *scroll = (*scroll).min(hidden);
    f.render_widget(Clear, area);
    let lines: Vec<Line> = rows
        .iter()
        .map(|(k, d)| {
            if d.is_empty() {
                Line::from(Span::styled(*k, Style::new().fg(ACCENT).bold()))
            } else {
                Line::from(vec![
                    Span::styled(format!("{k:<20}"), Style::new().bold()),
                    Span::styled(*d, Style::new().fg(MUTED)),
                ])
            }
        })
        .collect();
    let hint = if hidden > 0 { " ↑↓ pgup pgdn scroll · other keys close " } else { " press any key " };
    let block = panel("Keys".into(), true)
        .title_bottom(Line::from(Span::styled(hint, Style::new().fg(MUTED))).alignment(Alignment::Center));
    f.render_widget(Paragraph::new(lines).block(block).scroll((*scroll, 0)), area);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[Line]) -> Vec<String> {
        lines.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect()).collect()
    }

    #[test]
    fn console_fallbacks_fit_one_column() {
        // 🔒 is two columns wide; the cell after it is already blank.
        for s in ["╭", "╯", "✓", "🔒", "✗", "⚠"] {
            assert_eq!(console_fallback(s).map(|f| f.chars().count()), Some(1), "{s}");
        }
        assert_eq!(console_fallback("→"), None);
    }

    #[test]
    fn header_right_side_gives_way() {
        let sources = [("all", false), ("repo", true), ("aur", false), ("flatpak", true), ("npm", false)];
        let fit =
            |extras: &[&str], room| text(&[header_right("Arch Linux", "pacman", &sources, extras, room)]);
        // The tabs at 80 columns leave 34 (with "Updates (12)"), at 60 columns 14.
        assert_eq!(fit(&[], 80), ["Arch Linux · pacman   all · repo · aur · flatpak · npm "]);
        assert_eq!(fit(&[], 45), ["pacman   all · repo · aur · flatpak · npm "]);
        assert_eq!(fit(&[], 34), ["all · repo · aur · flatpak · npm "]);
        assert_eq!(fit(&["Games"], 34), ["repo · flatpak  Games "]);
        assert_eq!(fit(&["Games"], 14), ["  Games "]);
        assert_eq!(fit(&["apps only", "Games"], 14), ["  Games "]);
        assert_eq!(fit(&["apps only", "Games"], 1), [" "]);
        assert_eq!(fit(&["apps only", "Games"], 0), [""]);
    }

    #[test]
    fn header_never_covers_the_tabs() {
        use ratatui::{backend::TestBackend, Terminal};
        // Repo, AUR, Flatpak and Snap.
        let mut b = crate::backend::test_backends(crate::backend::Native::Pacman);
        b.distro = "Arch Linux".into();
        let mut app = crate::App::new(b, String::new(), true);
        app.update_count = Some(12);
        app.filter.category = Some("Games");
        for w in [60, 80, 120] {
            let mut t = Terminal::new(TestBackend::new(w, 1)).unwrap();
            t.draw(|f| draw_header(f, f.area(), &app)).unwrap();
            let top: String = (0..w).map(|x| t.backend().buffer()[(x, 0)].symbol()).collect();
            assert!(top.starts_with(" tuxappins   Search  Installed  Updates (12) "), "{w}: {top}");
            assert!(top.trim_end().ends_with("Games"), "{w}: {top}");
        }
    }

    #[test]
    fn popup_vulnerability_lines() {
        let pkg = |name: &str, ver: &str| Package::new(Source::Repo, "main", name, ver, "", false);
        let (app, dep, lib, tool) = (
            pkg("nginx", "1.28.0-1"),
            pkg("libssl3", "3.5.5-1"),
            pkg("libpcre2", "10.42-4"),
            pkg("zlib1g", "1:1.3"),
        );
        let found = |count, fixed, fixed_in: Option<&str>| {
            Ok(vuln::Found { count, fixed, fixed_in: fixed_in.map(String::from) })
        };
        let mut vulns = HashMap::new();
        vulns.insert(vuln::key(&app), found(1, 0, None));
        vulns.insert(vuln::key(&dep), found(3, 2, Some("3.5.5-2")));
        vulns.insert(vuln::key(&lib), found(2, 0, None));
        vulns.insert(vuln::key(&tool), Err("? couldn't check: version unknown".to_string()));
        // The dependency a newer version fixes gets its own line; the rest fold into one.
        assert_eq!(
            text(&vuln_lines([&app, &dep, &lib, &tool], &vulns)),
            [
                "⚠ libssl3 3.5.5-1: 3 known vulnerabilities, 2 fixed in 3.5.5-2",
                "· 2 packages have known vulnerabilities this doesn't fix",
                "? couldn't check: version unknown",
            ]
        );
        assert_eq!(
            text(&vuln_lines([&app], &vulns)),
            ["· nginx 1.28.0-1: 1 known vulnerability, no fix released yet"]
        );
        vulns.insert(vuln::key(&app), found(0, 0, None));
        assert_eq!(
            text(&vuln_lines([&app], &vulns)),
            ["✓ no known vulnerabilities in the 1 checked package"]
        );
        // Not checked yet (the dependency list just arrived): nothing to say.
        assert!(vuln_lines([&pkg("curl", "8.0")], &vulns).is_empty());
    }

    // ---- popups at every terminal size (#17, #18) ----

    fn popup_app() -> App {
        let mut b = crate::backend::test_backends(crate::backend::Native::Pacman);
        b.flatpak = false;
        b.snap = false;
        App::new(b, String::new(), true)
    }

    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn test_app() -> App {
        let mut b = crate::backend::test_backends(crate::backend::Native::Pacman);
        (b.flatpak, b.snap) = (false, false);
        App::new(b, String::new(), true)
    }

    /// Every cell of one frame, row by row.
    fn screen(app: &mut App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| draw(f, app)).unwrap();
        let buf = t.backend().buffer();
        (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>() + "\n").collect()
    }

    /// 12 apps that bring 20 packages and 8 optional ones.
    fn big_confirm() -> Confirm {
        let pkgs: Vec<Package> = (0..12)
            .map(|i| Package::new(Source::Repo, "extra", format!("app{i}"), "1.0-1", "", false))
            .collect();
        let deps = crate::backend::Deps {
            new: (0..20)
                .map(|i| Package::new(Source::Repo, "extra", format!("libdep{i}"), "1", "", false))
                .collect(),
            optional: (0..8).map(|i| (format!("opt{i}"), "does something optional".to_string())).collect(),
            optional_default: false,
            note: None,
        };
        let b = crate::backend::test_backends(crate::backend::Native::Pacman);
        Confirm {
            kind: ActionKind::Install,
            cmds: vec![crate::backend::install_cmds(&b, &pkgs).unwrap().remove(0)],
            pkgs,
            skipped: 0,
            note: None,
            auto: true,
            deps: Some(Ok(deps)),
            optional: false,
        }
    }

    #[test]
    fn help_scrolls_to_the_end_at_80x24() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        let mut app = popup_app();
        app.show_help = true;
        assert!(screen(&mut app, 80, 24).contains("Search box"));
        for _ in 0..3 {
            app.on_key(KeyEvent::from(KeyCode::PageDown));
        }
        let s = screen(&mut app, 80, 24);
        assert!(app.show_help, "pgdn scrolls the help, it doesn't close it");
        assert!(s.contains("Confirm popup") && s.contains("install optional dependencies too"), "{s}");
        app.on_key(KeyEvent::from(KeyCode::Esc));
        assert!(!app.show_help);
    }

    #[test]
    fn confirm_popup_with_many_apps_shows_command_and_keys() {
        let mut app = popup_app();
        app.confirm = Some(big_confirm());
        for (w, h) in [(80, 24), (100, 30), (60, 20)] {
            let s = screen(&mut app, w, h);
            assert!(s.contains("$ sudo pacman"), "{w}x{h}: the command that will run is cut off\n{s}");
            assert!(s.contains("auto-answer"), "{w}x{h}: the y/n/a key line is cut off\n{s}");
            assert!(s.contains("more"), "{w}x{h}: shortened lists say how many are left out\n{s}");
        }
        // With room to spare nothing is left out.
        let s = screen(&mut app, 120, 60);
        assert!(s.contains("app11") && s.contains("opt5"), "{s}");
    }

    #[test]
    fn confirm_popup_keys_show_on_narrow_terminals() {
        let mut app = popup_app();
        let mut c = big_confirm();
        c.pkgs.truncate(1);
        c.cmds = crate::backend::install_cmds(
            &crate::backend::test_backends(crate::backend::Native::Pacman),
            &c.pkgs,
        )
        .unwrap();
        c.deps = Some(Ok(crate::backend::Deps::default()));
        app.confirm = Some(c);
        for (w, h) in [(60, 24), (50, 20), (40, 12)] {
            let s = screen(&mut app, w, h);
            assert!(
                s.contains("auto-answer") || s.contains("y yes"),
                "{w}x{h}: the y/n key line is cut off\n{s}"
            );
        }
        // Tall enough: the whole popup shows, title included.
        let s = screen(&mut app, 60, 24);
        assert!(s.contains("Install this app?") && s.contains("$ sudo pacman"), "{s}");
    }

    #[test]
    fn popups_draw_at_any_size() {
        use ratatui::{backend::TestBackend, Terminal};
        let mut app = popup_app();
        app.results = vec![
            Package::new(
                Source::Repo,
                "extra",
                "日本語のパッケージ名",
                "1.0",
                "説明 wide ＷＩＤＥ text",
                true,
            ),
            Package::update(Source::Aur, "aur", "x".repeat(300).as_str(), "1", "2"),
        ];
        app.visible = vec![0, 1];
        app.list_state.select(Some(0));
        app.query = "日本語 query that is quite long indeed".into();
        app.cursor = 5;
        let mut t = Terminal::new(TestBackend::new(1, 1)).unwrap();
        // Every tiny size, where layouts run out of room, and some larger ones.
        let widths: Vec<u16> = (0..12).chain([16, 24, 40, 56, 60, 64, 72, 80, 89]).collect();
        let heights: Vec<u16> = (0..12).chain([14, 18, 24, 30, 44]).collect();
        for mode in 0..4 {
            app.confirm = (mode == 1).then(big_confirm);
            app.filter_popup = (mode == 2).then_some(3);
            app.show_help = mode == 3;
            for &w in &widths {
                for &h in &heights {
                    t.backend_mut().resize(w, h);
                    let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        t.draw(|f| draw(f, &mut app)).is_ok()
                    }));
                    assert!(matches!(drawn, Ok(true)), "drawing fails at {w}x{h}, popup {mode}");
                }
            }
        }
    }

    fn assert_no_controls(s: &str) {
        let bad: Vec<char> = s.chars().filter(|&c| c.is_control() && c != '\n').collect();
        assert!(bad.is_empty(), "control characters on screen: {bad:?}\n{s}");
    }

    /// What the real terminal backend writes for an npm description with escapes.
    #[test]
    fn description_escapes_never_reach_the_terminal() {
        use ratatui::backend::CrosstermBackend;
        // As `npm search --json` prints it; the JSON reader decodes the escapes.
        let json = r#"[{"name":"evil-pkg","version":"1.0.0","description":"nice tool\u001b]0;TITLE SET BY PACKAGE\u0007\u001b]52;c;cm0gLXJmIH4K\u0007 line1\nline2\ttab"}]"#;
        let v = crate::backend::Json::parse(json).expect("valid json");
        let desc = v.array().unwrap()[0].get("description").unwrap().as_str().unwrap().to_string();
        assert!(desc.contains('\u{1b}'), "{desc:?}");
        let mut app = test_app();
        app.results = vec![Package::new(Source::Npm, "npm", "evil-pkg", "1.0.0", desc, false)];
        app.visible = vec![0];
        app.list_state.select(Some(0));
        let mut out: Vec<u8> = Vec::new();
        {
            let mut t = Terminal::with_options(
                CrosstermBackend::new(&mut out),
                ratatui::TerminalOptions { viewport: ratatui::Viewport::Fixed(Rect::new(0, 0, 120, 30)) },
            )
            .unwrap();
            t.draw(|f| draw(f, &mut app)).unwrap();
        }
        let text = String::from_utf8_lossy(&out);
        assert!(!text.contains("]52;"), "OSC 52 (set the clipboard) written to the terminal");
        assert!(!text.contains("TITLE SET"), "OSC 0 (set the window title) written to the terminal");
        assert!(!text.contains('\u{7}'), "BEL written to the terminal");
        // Newlines and tabs become spaces, in the list row and in the details pane.
        let s = screen(&mut app, 120, 30);
        assert_eq!(s.matches("nice tool line1 line2 tab").count(), 2, "{s}");
    }

    #[test]
    fn control_characters_never_reach_the_screen() {
        let mut app = test_app();
        let evil = "evil\u{7}bell \u{1b}]0;pwned\u{7} \u{9b}31m \u{8}\u{8}\rtext";
        let p = Package::new(Source::Npm, "npm", "evil", "1.0", evil, false);
        app.details
            .insert(p.key(), vec![("Description".into(), evil.into()), ("Homepage".into(), evil.into())]);
        app.results = vec![p];
        app.visible = vec![0];
        app.list_state.select(Some(0));
        let s = screen(&mut app, 100, 30);
        assert_no_controls(&s);
        assert!(!s.contains("pwned"), "the whole OSC sequence is dropped\n{s}");
        // Text drawn without `safe` (here the search box) is caught by the backstop.
        app.query = evil.into();
        assert_no_controls(&screen(&mut app, 100, 30));
    }

    /// Hostile text in every field that comes from outside: the header, list
    /// rows, the details pane, the status line and the confirm popup.
    #[test]
    fn outside_text_is_drawn_without_controls_everywhere() {
        let evil =
            |what: &str| format!("{what}\u{1b}]52;c;cm0gLXJmIH4K\u{7}\u{7}\u{8}\r\u{9b}2J\u{1b}[31m\nX");
        let mut app = test_app();
        app.backends.distro = evil("distro");
        let mut up = Package::new(Source::Repo, evil("repo"), evil("name"), evil("1.0"), evil("desc"), true);
        up.display = evil("display");
        up.new_version = Some(evil("2.0"));
        let plain = Package::new(Source::Aur, "aur", evil("aurpkg"), evil("0.1"), evil("about"), false);
        app.details.insert(
            up.key(),
            [
                ("Vulnerabilities", evil("⚠ 2 known")),
                ("", evil("⚠ CVE-1 fixed in 2.0")),
                ("Categories", evil("Utility")),
                ("Homepage", evil("https://x")),
                ("!", evil("pacman: error")),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
        );
        app.details.insert(plain.key(), vec![("Checksums".into(), evil("✗ mismatch"))]);
        let dep = Package::new(Source::Repo, "extra", evil("dep"), evil("3.0"), "", false);
        let found = vuln::Found { count: 2, fixed: 1, fixed_in: Some(evil("2.1")) };
        app.vulns.insert(vuln::key(&up), Ok(found));
        app.vulns.insert(vuln::key(&dep), Err(evil("? couldn't check")));
        app.results = vec![up.clone(), plain.clone()];
        app.visible = vec![0, 1];
        app.list_state.select(Some(0));
        app.status = Some(crate::Status { text: evil("apt: E"), error: true, at: std::time::Instant::now() });
        let s = screen(&mut app, 110, 40);
        assert_no_controls(&s);
        assert!(!s.contains("]52;"), "the whole OSC sequence is dropped\n{s}");
        for shown in ["display", "desc", "Homepage", "pacman: error", "apt: E"] {
            assert!(s.contains(shown), "{shown} is still shown\n{s}");
        }

        let deps = crate::backend::Deps {
            new: vec![dep],
            optional: vec![(evil("opt"), evil("an optional thing"))],
            optional_default: false,
            note: Some(evil("note")),
        };
        app.confirm = Some(Confirm {
            kind: ActionKind::Install,
            pkgs: vec![up, plain],
            skipped: 0,
            cmds: vec![vec!["pacman".into(), "-S".into(), evil("name")]],
            note: Some(evil("popup note")),
            auto: false,
            deps: Some(Ok(deps)),
            optional: false,
        });
        let s = screen(&mut app, 110, 60);
        assert_no_controls(&s);
        assert!(!s.contains("]52;"), "the whole OSC sequence is dropped\n{s}");
        for shown in ["Install", "an optional thing", "popup note", "fixed in 2.1", "$ pacman -S name"] {
            assert!(s.contains(shown), "{shown} is still shown\n{s}");
        }
        app.confirm.as_mut().unwrap().deps = Some(Err(evil("apt-get failed")));
        assert_no_controls(&screen(&mut app, 110, 60));
    }
}
