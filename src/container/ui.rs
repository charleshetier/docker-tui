//! Rendu de `dockercontainer` : la liste des containers, puis le détail de
//! celui qu'on ouvre — ses logs, son terminal, son inspection, sa consommation.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};

use crate::container::app::{App, Button, Menu, Prompt, SPANS, Tab, Verb};
use crate::container::keys::{DETAIL_BUTTONS, ROW_BUTTONS};
use crate::container::model::{Container, Row, State, Target};
use crate::container::stats;
use crate::kit::paint::{
    ACCENT, CARD_BG, CHIP_BG, DIM, FIND_BG, MenuRow, PANEL_BG, SEL_BG, SELECT_BG, clip, draw_find_bar, draw_flash, draw_help, draw_rows, find_status, mark_span,
    put, put_right, thousands, width,
};
use crate::kit::stats::human;

/// Glyphes de Font Awesome (Nerd Font), puis leurs équivalents standard.
struct Glyphs {
    docker: &'static str,
    project: &'static str,
    play: &'static str,
    stop: &'static str,
    restart: &'static str,
    pause: &'static str,
    terminal: &'static str,
    trash: &'static str,
}

const NERD: Glyphs = Glyphs {
    docker: "\u{f308}",
    project: "\u{f1b3}",
    play: "\u{f04b}",
    stop: "\u{f04d}",
    restart: "\u{f021}",
    pause: "\u{f04c}",
    terminal: "\u{f120}",
    trash: "\u{f1f8}",
};

const PLAIN: Glyphs = Glyphs { docker: "◆", project: "▣", play: "▶", stop: "■", restart: "↻", pause: "‖", terminal: "$", trash: "✕" };

const FOLDED: &str = "▸";
const UNFOLDED: &str = "▾";

/// Images de l'indicateur d'une action en cours.
const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// Largeur d'un bouton, son espace compris.
const BUTTON_W: u16 = 3;

/// Retrait d'un container sous l'en-tête de son projet : petit, juste assez
/// pour qu'il se lise comme en faisant partie.
const NEST: u16 = 4;

/// Trait fin qui descend du chevron d'un projet le long de ses containers, et
/// sa fin, au dernier.
const GUIDE: &str = "│";
const GUIDE_END: &str = "╵";

const SHORTCUTS: &[(&str, &str)] = &[
    ("", "Move"),
    ("j k ↑ ↓", "down, up · in the detail, scroll"),
    ("g G", "top, bottom · in the logs, G follows them again"),
    ("PgUp PgDn Space", "a page · Ctrl+U Ctrl+D half a page"),
    ("Enter", "open the detail, on its logs"),
    ("Tab Shift+Tab", "next, previous compose project · in the detail, container"),
    ("1 2", "the list alone, the detail"),
    ("q Esc", "go back · q quits from the list"),
    ("", "Containers"),
    ("s", "start, or stop when running"),
    ("r", "restart"),
    ("p", "pause, or resume"),
    ("d", "remove, then: d remove · f force · v with volumes"),
    ("o", "open the first published port in the browser"),
    ("V", "select lines: the action then applies to all of them"),
    ("", "Compose projects"),
    ("c C", "collapse or expand the project · expand all"),
    ("v", "view, then: g group by project · a stopped · t timestamps"),
    ("", "Detail"),
    ("L T I S", "logs · terminal · inspect · stats"),
    ("i a Enter", "in the terminal: type in the shell"),
    ("Ctrl+\\ Ctrl+N", "in the terminal: back to the shortcuts"),
    ("h l ← →", "scroll sideways"),
    ("z", "wrap or cut the long lines"),
    ("V", "select lines of the logs, then y copies them"),
    ("j k g G", "with lines selected: extend, to the first, the last"),
    ("o", "with lines selected: the other end, to move the start"),
    ("Drag on the logs", "select text: it is copied when the button is released"),
    ("- +", "in the stats: a longer, a shorter span of time · the wheel too"),
    ("", "Everywhere"),
    ("/", "search, then n N next, previous · Esc clears"),
    ("y", "copy, then: y name · i id · h short id · m image · p ports"),
    ("R", "read again from docker"),
    ("?", "this panel · Ctrl+C quit"),
];

/// Ce que chaque partie de l'écran occupe.
pub struct Plan {
    pub header: Rect,
    pub list: Rect,
    /// Colonne du séparateur, quand le détail est ouvert.
    pub divider: Option<u16>,
    pub detail_header: Rect,
    pub tabs: Rect,
    /// Corps du détail ; vide tant qu'il est fermé.
    pub body: Rect,
    /// Ligne du bas : une saisie, une question, ou le mode du terminal.
    pub bottom: Option<Rect>,
}

/// Découpe l'écran. Sans calcul caché : le terminal intégré en tire sa taille
/// avant même d'être dessiné.
pub fn plan(area: Rect, detail: bool, bottom: bool) -> Plan {
    let body_y = area.y + 2;
    let body_h = area.height.saturating_sub(2 + u16::from(bottom));
    let bottom = bottom.then(|| Rect::new(area.x, body_y + body_h, area.width, 1));
    // La liste garde un tiers de la largeur à côté du détail.
    let list_w = if detail { (area.width * 3 / 10).clamp(26, 44).min(area.width / 2) } else { area.width };
    let x = area.x + list_w + 1;
    let detail_w = area.right().saturating_sub(x);
    Plan {
        header: Rect::new(area.x, area.y, list_w, 1),
        list: Rect::new(area.x, body_y, list_w, body_h),
        divider: detail.then_some(area.x + list_w),
        detail_header: Rect::new(x, area.y, detail_w, 1),
        tabs: Rect::new(x, body_y, detail_w, body_h.min(1)),
        body: if detail { Rect::new(x, body_y + 1, detail_w, body_h.saturating_sub(1)) } else { Rect::default() },
        bottom,
    }
}

/// La ligne du bas est prise : une saisie, une question, le mode du terminal,
/// ou une recherche gardée.
fn wants_bottom(app: &App) -> bool {
    let finding = match &app.detail {
        Some(detail) => detail.tab == Tab::Terminal || detail.text().is_some_and(|pager| pager.find.is_some()),
        None => app.list_find.is_some(),
    };
    finding || matches!(app.prompt, Some(Prompt::Find { .. } | Prompt::Confirm { .. }))
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    app.screen = area;
    app.hit = Default::default();
    let buf = frame.buffer_mut();
    if area.width < 40 || area.height < 8 {
        put(buf, area.x, area.y, area.right(), "Window too small", Style::new());
        return;
    }
    let plan = plan(area, app.detail.is_some(), wants_bottom(app));
    let dim = Style::new().fg(DIM);
    for x in area.left()..area.right() {
        put(buf, x, area.y + 1, area.right(), "─", dim);
    }
    if let Some(x) = plan.divider {
        for y in area.y..plan.list.bottom() {
            put(buf, x, y, area.right(), "│", dim);
        }
        put(buf, x, area.y + 1, area.right(), "┼", dim);
    }

    draw_header(buf, app, plan.header);
    draw_list(buf, app, plan.list, plan.divider.is_some());
    let mut caret = None;
    if app.detail.is_some() {
        app.hit.body = plan.body;
        draw_detail_header(buf, app, plan.detail_header);
        draw_tabs(buf, app, plan.tabs);
        caret = draw_body(buf, app, plan.body);
    }
    if let Some(bottom) = plan.bottom {
        draw_bottom(buf, app, bottom);
    }
    draw_flash(buf, area, app.flash());
    if let Some(Prompt::Menu(menu)) = &app.prompt {
        draw_menu(buf, app, Rect::new(area.x, area.y + 2, area.width, plan.list.height), *menu);
    }
    if app.help {
        app.help_top = draw_help(buf, area, SHORTCUTS, app.help_top);
    }
    // Le curseur du terminal est celui du shell, là où il écrit.
    if let Some(caret) = caret.filter(|_| !app.help) {
        frame.set_cursor_position(caret);
    }
}

fn glyphs(app: &App) -> &'static Glyphs {
    if app.plain { &PLAIN } else { &NERD }
}

fn draw_header(buf: &mut Buffer, app: &App, area: Rect) {
    let end = area.right().saturating_sub(1);
    let dim = Style::new().fg(DIM);
    let up = app.containers.iter().filter(|c| c.is_up()).count();
    let count = match app.containers.len() {
        _ if app.error.is_some() => "docker error".to_string(),
        _ if !app.loaded => "reading…".to_string(),
        // À côté du détail, l'en-tête n'a pas la place d'une phrase.
        total if area.width < 56 => format!("{up}/{} running", thousands(total)),
        1 => format!("{up} running of 1 container"),
        total => format!("{up} running of {} containers", thousands(total)),
    };
    let hint = if area.width >= 80 { "  ? shortcuts" } else { "" };
    let right_x = put_right(buf, area.x + 14, area.y, end, &format!("{count}{hint}"), dim);
    let text_end = right_x.saturating_sub(2);
    let x = put(buf, area.x + 1, area.y, text_end, glyphs(app).docker, Style::new().fg(ACCENT));
    let mut x = put(buf, x + 1, area.y, text_end, "containers", Style::new().add_modifier(Modifier::BOLD));
    // La liste ne montre pas tout, ou pas rangé comme d'habitude : l'en-tête le rappelle.
    let notes = [(!app.view.stopped).then_some("running only"), (!app.view.grouped).then_some("not grouped")];
    for note in notes.into_iter().flatten() {
        x = put(buf, x, area.y, text_end, &format!(" · {note}"), Style::new().fg(Color::Yellow));
    }
}

/// Colonnes de la liste : le nom prend ce qui reste, les autres n'apparaissent
/// que si la largeur le permet. Chaque colonne est donnée par son début et sa fin.
struct Columns {
    name_end: u16,
    image: Option<(u16, u16)>,
    status: Option<(u16, u16)>,
    ports: Option<(u16, u16)>,
    /// Bords droits des colonnes de consommation.
    cpu: Option<u16>,
    mem: Option<u16>,
    buttons: Option<u16>,
}

fn columns(area: Rect, compact: bool) -> Columns {
    let mut right = area.right().saturating_sub(1);
    if compact {
        return Columns { name_end: right, image: None, status: None, ports: None, cpu: None, mem: None, buttons: None };
    }
    let buttons = right.saturating_sub(BUTTON_W * ROW_BUTTONS.len() as u16 - 1);
    right = buttons.saturating_sub(2);
    let (mut cpu, mut mem) = (None, None);
    if area.width >= 90 {
        (mem, cpu) = (Some(right), Some(right - 9));
        right -= 17;
    }
    let room = right.saturating_sub(area.x);
    let share = |percent: u32| area.x + (u32::from(room) * percent / 100) as u16;
    let part = |from: u32, to: u32| (share(from), share(to) - 2);
    let (name_end, image, status, ports) = match room {
        84.. => (part(0, 28).1, Some(part(28, 55)), Some(part(55, 82)), Some((part(82, 100).0, right))),
        64.. => (part(0, 36).1, Some(part(36, 68)), Some((part(68, 100).0, right)), None),
        40.. => (part(0, 55).1, None, Some((part(55, 100).0, right)), None),
        _ => (right, None, None, None),
    };
    Columns { name_end, image, status, ports, cpu, mem, buttons: Some(buttons) }
}

fn draw_list(buf: &mut Buffer, app: &mut App, area: Rect, compact: bool) {
    if area.height < 2 {
        return;
    }
    let dim = Style::new().fg(DIM);
    let cols = columns(area, compact);
    // Titres des colonnes.
    put(buf, area.x + 3, area.y, cols.name_end, "NAME", dim);
    for (column, title) in [(cols.image, "IMAGE"), (cols.status, "STATUS"), (cols.ports, "PORTS")] {
        if let Some((x, end)) = column {
            put(buf, x, area.y, end, title, dim);
        }
    }
    for (edge, title) in [(cols.cpu, "CPU"), (cols.mem, "MEM")] {
        if let Some(edge) = edge {
            put_right(buf, area.x, area.y, edge, title, dim);
        }
    }

    let body = Rect::new(area.x, area.y + 1, area.width, area.height - 1);
    app.hit.list = body;
    if app.rows.is_empty() {
        let (text, style) = match (&app.error, app.loaded, app.containers.len()) {
            (Some(err), ..) => (format!("Cannot read from docker: {err}"), Style::new().fg(Color::LightRed)),
            (None, false, _) => ("Reading the containers…".to_string(), dim),
            (None, true, 0) => ("No container. Start one with docker run or docker compose up.".to_string(), dim),
            (None, true, hidden) => (format!("{hidden} stopped containers are hidden: v a shows them."), dim),
        };
        let mut rest = text.as_str();
        let room = body.width.saturating_sub(4);
        for y in body.y + 1..body.bottom() {
            if rest.is_empty() || room == 0 {
                break;
            }
            let mut cut = rest.len();
            while width(&rest[..cut]) > room {
                cut = rest[..cut].char_indices().next_back().map_or(0, |(at, _)| at);
            }
            // De préférence sur une espace.
            if cut < rest.len() {
                cut = rest[..cut].rfind(' ').filter(|&space| space > 0).unwrap_or(cut);
            }
            put(buf, body.x + 2, y, body.right(), &rest[..cut], style);
            rest = rest[cut..].trim_start();
        }
        return;
    }

    // La liste défile pour montrer le curseur quand il a bougé, et ne laisse
    // pas de vide sous sa dernière ligne.
    let height = body.height as usize;
    if app.reveal {
        app.list_top = app.list_top.clamp((app.cursor + 1).saturating_sub(height), app.cursor);
    }
    app.list_top = app.list_top.min(app.rows.len().saturating_sub(height));
    let selection = app.selection();
    for (line, row) in (app.list_top..app.rows.len()).take(height).enumerate() {
        let y = body.y + line as u16;
        app.hit.list_rows.push(row);
        let current = row == app.cursor;
        let bg = match (selection.is_some_and(|(from, to)| (from..=to).contains(&row)), current) {
            (true, _) => Some(SELECT_BG),
            (false, true) => Some(SEL_BG),
            _ => None,
        };
        if let Some(bg) = bg {
            buf.set_style(Rect::new(body.x, y, body.width, 1), Style::new().bg(bg));
        }
        if current {
            put(buf, body.x, y, body.right(), "▌", Style::new().fg(ACCENT));
        }
        draw_row(buf, app, &cols, (body.x, y), row, current);
    }
}

/// Ce qu'une ligne montre de l'état d'un container : son glyphe et sa couleur.
fn state_glyph(container: &Container) -> (&'static str, Color) {
    match container.state {
        State::Running if container.is_failing() => ("●", Color::LightRed),
        State::Running => ("●", Color::LightGreen),
        State::Paused => ("◐", Color::Yellow),
        State::Restarting => ("◌", Color::Yellow),
        State::Dead => ("✕", Color::LightRed),
        State::Exited if container.is_failing() => ("○", Color::LightRed),
        State::Exited | State::Created => ("○", DIM),
    }
}

/// Dessine les occurrences de la recherche de la liste dans un texte posé en `x`.
fn mark_finds(buf: &mut Buffer, app: &App, (x, y, end): (u16, u16, u16), text: &str) {
    let Some((_, needle)) = &app.list_find else { return };
    for start in needle.starts(text) {
        mark_span(buf, (x, y, end), 0, (start, start + needle.len()), Style::new().fg(Color::Black).bg(FIND_BG));
    }
}

fn draw_row(buf: &mut Buffer, app: &mut App, cols: &Columns, (x0, y): (u16, u16), row: usize, current: bool) {
    let dim = Style::new().fg(DIM);
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let Some(target) = app.row_target(row) else { return };
    let members = app.members(&target);
    let (cpu, mem) = members.iter().filter_map(|c| app.history.latest(&c.name)).fold((0.0, 0.0), |(cpu, mem), stat| (cpu + stat.cpu, mem + stat.mem));
    let measured = members.iter().any(|c| app.history.latest(&c.name).is_some());
    let (any_up, any_paused) = (members.iter().any(|c| c.is_up()), members.iter().any(|c| c.state == State::Paused));

    match &app.rows[row] {
        Row::Group { project, total, up, folded } => {
            put(buf, x0 + 1, y, cols.name_end, if *folded { FOLDED } else { UNFOLDED }, Style::new().fg(ACCENT));
            let x = put(buf, x0 + 3, y, cols.name_end, glyphs(app).project, Style::new().fg(ACCENT));
            let name_end = cols.buttons.map_or(cols.name_end, |buttons| buttons.saturating_sub(20).max(cols.name_end));
            let name = clip(project, name_end.saturating_sub(x + 9));
            let end = put(buf, x + 1, y, name_end, &name, bold);
            mark_finds(buf, app, (x + 1, y, name_end), &name);
            // La pastille dit combien de ses containers tournent.
            let tint = match *up {
                0 => DIM,
                up if up == *total => Color::LightGreen,
                _ => Color::Yellow,
            };
            put(buf, end + 1, y, name_end, &format!(" {up}/{total} "), Style::new().fg(tint).bg(CHIP_BG));
            app.hit.folds.push((Rect::new(x0, y, 3, 1), project.clone()));
        }
        Row::Item { index, nested } => {
            let container = &app.containers[*index];
            let x = x0 + if *nested { NEST } else { 1 };
            if *nested {
                // Le trait s'arrête au dernier container du projet.
                let last = !matches!(app.rows.get(row + 1), Some(Row::Item { nested: true, .. }));
                put(buf, x0 + 1, y, cols.name_end, if last { GUIDE_END } else { GUIDE }, dim);
            }
            let doing = app.pending.get(&container.name).copied();
            let (glyph, tint) = match doing {
                Some(_) => (SPINNER[app.spin() % SPINNER.len()], Color::Yellow),
                None => state_glyph(container),
            };
            put(buf, x, y, cols.name_end, glyph, Style::new().fg(tint));
            let name = clip(if *nested { container.short_name() } else { &container.name }, cols.name_end.saturating_sub(x + 2));
            let style = match (container.is_up(), current) {
                (true, true) => bold,
                (true, false) => Style::new(),
                (false, _) => dim,
            };
            put(buf, x + 2, y, cols.name_end, &name, style);
            mark_finds(buf, app, (x + 2, y, cols.name_end), &name);
            if let Some((x, end)) = cols.image {
                let image = clip(&container.image, end.saturating_sub(x));
                put(buf, x, y, end, &image, Style::new().fg(Color::Gray));
                mark_finds(buf, app, (x, y, end), &image);
            }
            if let Some((x, end)) = cols.status {
                let (text, style) = match doing {
                    Some(doing) => (format!("{doing}…"), Style::new().fg(Color::Yellow)),
                    None if container.is_failing() => (container.status.clone(), Style::new().fg(Color::LightRed)),
                    None if container.state == State::Paused => (container.status.clone(), Style::new().fg(Color::Yellow)),
                    None if container.is_up() => (container.status.clone(), Style::new()),
                    None => (container.status.clone(), dim),
                };
                put(buf, x, y, end, &clip(&text, end.saturating_sub(x)), style);
            }
            if let Some((x, end)) = cols.ports {
                put(buf, x, y, end, &clip(&container.ports, end.saturating_sub(x)), Style::new().fg(Color::Cyan));
            }
        }
    }

    if measured {
        if let Some(edge) = cols.cpu {
            put_right(buf, x0, y, edge, &format!("{cpu:.1}%"), if cpu >= 0.05 { Style::new() } else { dim });
        }
        if let Some(edge) = cols.mem {
            put_right(buf, x0, y, edge, &human(mem), Style::new());
        }
    }
    if let Some(x) = cols.buttons {
        let group = matches!(target, Target::Project(_));
        for (slot, button) in ROW_BUTTONS.iter().enumerate() {
            // Un projet n'a pas de terminal : la place reste vide, les boutons alignés.
            if group && matches!(button, Button::Open(_)) {
                continue;
            }
            // Les boutons d'un projet gardent leur couleur ; ceux d'un container
            // ne la prennent que sous le curseur.
            draw_button(buf, app, (x + slot as u16 * BUTTON_W, y), *button, &target, (any_up, any_paused), group || current);
        }
    }
}

/// Dessine un bouton et note où il se clique. Sa couleur dit ce qu'il fait ;
/// `lit` faux, il reste en retrait : là sans prendre le regard.
fn draw_button(buf: &mut Buffer, app: &mut App, (x, y): (u16, u16), button: Button, target: &Target, (up, paused): (bool, bool), lit: bool) {
    let glyphs = glyphs(app);
    let (glyph, tint) = match button {
        Button::Do(Verb::Toggle) if up => (glyphs.stop, Color::LightRed),
        Button::Do(Verb::Toggle) => (glyphs.play, Color::LightGreen),
        Button::Do(Verb::Restart) => (glyphs.restart, Color::LightBlue),
        Button::Do(Verb::Pause) if paused => (glyphs.play, Color::Yellow),
        Button::Do(Verb::Pause) => (glyphs.pause, Color::Yellow),
        Button::Do(Verb::Remove { .. }) => (glyphs.trash, Color::LightRed),
        Button::Open(_) => (glyphs.terminal, Color::White),
    };
    put(buf, x, y, x + BUTTON_W, glyph, Style::new().fg(if lit { tint } else { DIM }));
    app.hit.buttons.push((Rect::new(x, y, BUTTON_W - 1, 1), button, target.clone()));
}

fn draw_detail_header(buf: &mut Buffer, app: &mut App, area: Rect) {
    let Some(target) = app.detail.as_ref().map(|detail| detail.target.clone()) else { return };
    let end = area.right().saturating_sub(1);
    let dim = Style::new().fg(DIM);
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let members = app.members(&target);
    let state = (members.iter().any(|c| c.is_up()), members.iter().any(|c| c.state == State::Paused));
    let buttons_x = end.saturating_sub(BUTTON_W * DETAIL_BUTTONS.len() as u16 - 1);
    let text_end = buttons_x.saturating_sub(2);
    // Une action en cours sur l'un de ses containers se dit ici aussi.
    let doing = members.iter().find_map(|c| app.pending.get(&c.name).copied());
    let (glyph, tint, facts) = match (&target, members.first()) {
        (_, Some(_)) if doing.is_some() => (SPINNER[app.spin() % SPINNER.len()], Color::Yellow, format!("{}…", doing.unwrap_or_default())),
        (Target::Container(_), Some(container)) => {
            let (glyph, tint) = state_glyph(container);
            let facts: Vec<&str> = [container.image.as_str(), container.status.as_str(), container.ports.as_str()].into_iter().filter(|fact| !fact.is_empty()).collect();
            (glyph, tint, facts.join(" · "))
        }
        (Target::Project(_), Some(_)) => {
            let up = members.iter().filter(|c| c.is_up()).count();
            (glyphs(app).project, ACCENT, format!("compose project · {up}/{} running", members.len()))
        }
        // Docker ne répond plus : le détail reste lisible, sans rien à en dire.
        (_, None) => ("○", DIM, String::new()),
    };
    let x = put(buf, area.x + 1, area.y, text_end, glyph, Style::new().fg(tint));
    let x = put(buf, x + 1, area.y, text_end, target.name(), bold);
    put(buf, x + 2, area.y, text_end, &facts, dim);
    if !members.is_empty() {
        for (slot, button) in DETAIL_BUTTONS.iter().enumerate() {
            draw_button(buf, app, (buttons_x + slot as u16 * BUTTON_W, area.y), *button, &target, state, true);
        }
    }
}

fn draw_tabs(buf: &mut Buffer, app: &mut App, area: Rect) {
    let Some(detail) = &app.detail else { return };
    if area.is_empty() {
        return;
    }
    let end = area.right().saturating_sub(1);
    let dim = Style::new().fg(DIM);
    // Ce que l'onglet a à dire de lui-même, à droite.
    let said = match detail.tab {
        Tab::Logs => {
            let state = match (detail.logs.follow, detail.ended.is_some()) {
                (_, true) => "ended · ",
                (true, false) => "following · ",
                (false, false) => "",
            };
            format!("{state}{}", detail.logs.position())
        }
        Tab::Inspect => detail.inspect.as_ref().map_or(String::new(), |pager| pager.position()),
        Tab::Terminal => match &detail.target {
            Target::Container(name) => app.terms.get(name).map_or(String::new(), |session| match (session.term.exited, session.term.scrolled()) {
                (true, _) => "shell closed".to_string(),
                (false, 0) => String::new(),
                (false, rows) => format!("{} lines up", thousands(rows)),
            }),
            Target::Project(_) => String::new(),
        },
        Tab::Stats => format!("last {} · - + zoom", SPANS[app.span].1),
    };
    let tabs: &[(Tab, &str)] = match detail.target {
        Target::Container(_) => &[(Tab::Logs, "Logs"), (Tab::Terminal, "Terminal"), (Tab::Inspect, "Inspect"), (Tab::Stats, "Stats")],
        Target::Project(_) => &[(Tab::Logs, "Logs"), (Tab::Stats, "Stats")],
    };
    // Ce qui se dit à droite laisse leur place aux onglets.
    let tabs_end = area.x + 1 + tabs.iter().map(|(_, label)| width(label) + 3).sum::<u16>();
    let said_x = put_right(buf, tabs_end + 1, area.y, end, &said, dim);
    let current = detail.tab;
    let mut x = area.x + 1;
    for (tab, label) in tabs {
        let start = x;
        let text = format!(" {label} ");
        if *tab == current {
            x = put(buf, x, area.y, said_x, &text, Style::new().fg(Color::White).bg(CARD_BG).add_modifier(Modifier::BOLD | Modifier::UNDERLINED));
        } else {
            x = put(buf, x, area.y, said_x, &text, dim);
            // Son initiale est sa touche.
            put(buf, start + 1, area.y, said_x, &label[..1], Style::new().fg(ACCENT));
        }
        app.hit.tabs.push((Rect::new(start, area.y, x.saturating_sub(start), 1), *tab));
        x += 1;
    }
}

/// Écrit un message au milieu d'un volet vide.
pub fn say(buf: &mut Buffer, area: Rect, text: &str) {
    if area.height == 0 {
        return;
    }
    let x = area.x + area.width.saturating_sub(width(text)) / 2;
    put(buf, x.max(area.x + 1), area.y + area.height / 3, area.right(), text, Style::new().fg(DIM));
}

/// Dessine le corps du détail ; renvoie où poser le curseur du terminal, s'il
/// a le clavier.
fn draw_body(buf: &mut Buffer, app: &mut App, area: Rect) -> Option<Position> {
    let wrap = app.wrap;
    // Les courbes lisent toute l'application, pas le seul détail.
    if app.detail.as_ref()?.tab == Tab::Stats {
        stats::draw(buf, app, area);
        return None;
    }
    let detail = app.detail.as_mut()?;
    match detail.tab {
        Tab::Stats => None,
        Tab::Logs => {
            match (detail.logs.is_empty(), detail.ended.is_some()) {
                (true, true) => say(buf, area, "No logs."),
                (true, false) => say(buf, area, "Waiting for the logs…"),
                _ => detail.logs.draw(buf, area, wrap),
            }
            None
        }
        Tab::Inspect => {
            match &mut detail.inspect {
                Some(pager) => pager.draw(buf, area, wrap),
                None => say(buf, area, "Reading from docker…"),
            }
            None
        }
        Tab::Terminal => {
            let Target::Container(name) = detail.target.clone() else { return None };
            let running = app.container(&name).is_some_and(|container| container.state == State::Running);
            let typing = app.typing;
            match app.terms.get_mut(&name) {
                Some(session) => {
                    session.term.resize(area.height, area.width);
                    draw_screen(buf, area, session.term.screen(), typing)
                }
                None if running => {
                    say(buf, area, &format!("Press i or Enter to open a shell in {name}."));
                    None
                }
                None => {
                    say(buf, area, &format!("{name} is not running: s starts it."));
                    None
                }
            }
        }
    }
}

fn term_color(color: vt100::Color) -> Option<Color> {
    match color {
        vt100::Color::Default => None,
        vt100::Color::Idx(index) => Some(Color::Indexed(index)),
        vt100::Color::Rgb(r, g, b) => Some(Color::Rgb(r, g, b)),
    }
}

/// Dessine l'écran du terminal intégré, cellule par cellule. Renvoie la place
/// du curseur quand le shell a le clavier ; sinon elle est marquée d'un pavé.
fn draw_screen(buf: &mut Buffer, area: Rect, screen: &vt100::Screen, typing: bool) -> Option<Position> {
    for row in 0..area.height {
        for col in 0..area.width {
            let Some(cell) = screen.cell(row, col) else { continue };
            if cell.is_wide_continuation() {
                continue;
            }
            let mut style = Style::new();
            (style.fg, style.bg) = (term_color(cell.fgcolor()), term_color(cell.bgcolor()));
            for (on, modifier) in [
                (cell.bold(), Modifier::BOLD),
                (cell.dim(), Modifier::DIM),
                (cell.italic(), Modifier::ITALIC),
                (cell.underline(), Modifier::UNDERLINED),
                (cell.inverse(), Modifier::REVERSED),
            ] {
                if on {
                    style = style.add_modifier(modifier);
                }
            }
            let symbol = if cell.has_contents() { cell.contents() } else { " " };
            buf.set_stringn(area.x + col, area.y + row, symbol, (area.width - col) as usize, style);
        }
    }
    // Remonté dans ce qui a défilé, le curseur n'est plus à l'écran.
    if screen.hide_cursor() || screen.scrollback() > 0 {
        return None;
    }
    let (row, col) = screen.cursor_position();
    let at = Position::new(area.x + col.min(area.width.saturating_sub(1)), area.y + row.min(area.height.saturating_sub(1)));
    if typing {
        return Some(at);
    }
    buf.set_style(Rect::new(at.x, at.y, 1, 1), Style::new().bg(DIM));
    None
}

fn draw_bottom(buf: &mut Buffer, app: &App, area: Rect) {
    let base = Style::new().bg(PANEL_BG);
    let bar = |buf: &mut Buffer| {
        for x in area.left()..area.right() {
            buf[(x, area.y)].reset();
        }
        buf.set_style(area, base);
    };
    // Ce que la recherche a trouvé : des lignes dans la liste, des occurrences dans un texte.
    let found = |query: &str| match &app.detail {
        None => {
            let Some((_, needle)) = &app.list_find else { return String::new() };
            let count = (0..app.rows.len()).filter(|&row| !needle.starts(&app.haystack(row)).is_empty()).count();
            find_status(query, None, count)
        }
        Some(detail) => {
            detail.text().and_then(|pager| pager.find.as_ref()).map_or(String::new(), |find| find_status(query, None, find.count))
        }
    };
    let end = area.right().saturating_sub(1);
    match &app.prompt {
        Some(Prompt::Find { query }) => draw_find_bar(buf, area, "/", query, true, &found(query)),
        Some(Prompt::Confirm { text, .. }) => {
            bar(buf);
            let x = put(buf, area.x + 1, area.y, end, text, base.fg(Color::Yellow).add_modifier(Modifier::BOLD));
            put(buf, x + 2, area.y, end, "y confirms · any other key cancels", base.fg(DIM));
        }
        _ => match &app.detail {
            Some(detail) if detail.tab == Tab::Terminal => {
                bar(buf);
                let (chip, tint, hint) = match app.typing {
                    true => (" TERMINAL ", Color::LightGreen, "Ctrl+\\ Ctrl+N gives the keys back to dockercontainer"),
                    false => (" NORMAL ", ACCENT, "i a Enter type in the shell · j k scroll back · Tab next container · L logs · q close"),
                };
                let x = put(buf, area.x, area.y, end, chip, Style::new().fg(Color::Black).bg(tint).add_modifier(Modifier::BOLD));
                put(buf, x + 1, area.y, end, hint, base.fg(DIM));
            }
            Some(detail) => {
                if let Some(find) = detail.text().and_then(|pager| pager.find.as_ref()) {
                    draw_find_bar(buf, area, "/", &find.query, false, &format!("{} · n N · Esc clears", found(&find.query)));
                }
            }
            None => {
                if let Some((query, _)) = &app.list_find {
                    draw_find_bar(buf, area, "/", query, false, &format!("{} · n N · Esc clears", found(query)));
                }
            }
        },
    }
}

fn draw_menu(buf: &mut Buffer, app: &App, area: Rect, menu: Menu) {
    let on = |state: bool| if state { "on" } else { "off" };
    let project = app.selection().is_none() && matches!(app.cursor_target(), Some(Target::Project(_)));
    let (title, rows) = match menu {
        Menu::Copy => (" Copy ", app.copy_entries().into_iter().map(|(key, text, value)| MenuRow::new(format!("y{key}"), text, value.is_some())).collect()),
        Menu::Delete if project => (
            " Remove ",
            vec![
                MenuRow::new("dd", "the project: its containers and its networks", true),
                MenuRow::new("dv", "the project, and its volumes too", true),
            ],
        ),
        Menu::Delete => (
            " Remove ",
            vec![
                MenuRow::new("dd", "the container, once stopped", true),
                MenuRow::new("df", "the container, even running (force)", true),
                MenuRow::new("dv", "the container and its anonymous volumes", true),
            ],
        ),
        Menu::View => (
            " View ",
            vec![
                MenuRow::new("vg", format!("group by compose project: {}", on(app.view.grouped)), true),
                MenuRow::new("va", format!("stopped containers: {}", if app.view.stopped { "shown" } else { "hidden" }), true),
                MenuRow::new("vt", format!("timestamps in the logs: {}", on(app.timestamps)), true),
            ],
        ),
    };
    draw_rows(buf, area, title, " Esc to cancel ", &rows);
}
