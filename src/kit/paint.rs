//! Briques de dessin communes aux outils de la suite : les teintes, le texte
//! coupé, les panneaux, les menus, l'aide et les messages. Un outil compose son
//! écran avec elles : c'est ce qui donne à la suite un seul visage.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

/// Ligne sous le curseur, dans une liste.
pub const SEL_BG: Color = Color::Indexed(237);

/// Lignes prises par une sélection (`V`).
pub const SELECT_BG: Color = Color::Indexed(18);

/// Occurrences d'une recherche, en noir sur ces fonds : la courante, puis les
/// autres.
pub const FIND_CURRENT_BG: Color = Color::Indexed(208);
pub const FIND_BG: Color = Color::Indexed(179);

/// Encadré d'un titre, en tête d'un volet.
pub const CARD_BG: Color = Color::Indexed(236);

/// Fond d'un panneau flottant.
pub const PANEL_BG: Color = Color::Indexed(235);

/// Teinte d'accent : touches du panneau des raccourcis, onglet courant.
pub const ACCENT: Color = Color::LightBlue;

/// Pastille d'un compteur, dans un en-tête.
pub const CHIP_BG: Color = Color::Indexed(238);

/// Texte en retrait : rappels, ce qui s'efface derrière le contenu.
pub const DIM: Color = Color::DarkGray;

pub fn width(text: &str) -> u16 {
    Span::raw(text).width() as u16
}

/// Écrit `text` à partir de `x` sans dépasser `end` ; renvoie la colonne suivante.
pub fn put(buf: &mut Buffer, x: u16, y: u16, end: u16, text: &str, style: Style) -> u16 {
    if x >= end {
        return x;
    }
    buf.set_stringn(x, y, text, (end - x) as usize, style).0
}

/// Écrit `text` aligné à droite sur `end` ; renvoie sa colonne de départ.
pub fn put_right(buf: &mut Buffer, start: u16, y: u16, end: u16, text: &str, style: Style) -> u16 {
    let x = end.saturating_sub(width(text)).max(start);
    put(buf, x, y, end, text, style);
    x
}

/// Coupe un texte trop long et le dit d'une ellipse.
pub fn clip(text: &str, max: u16) -> String {
    if width(text) <= max {
        return text.to_string();
    }
    let mut out = String::new();
    for c in text.chars() {
        if width(&out) + width(c.encode_utf8(&mut [0; 4])) + 1 > max {
            break;
        }
        out.push(c);
    }
    out.push('…');
    out
}

pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Applique un style à un passage d'une ligne dessinée en `x` : `from` et `to`
/// sont des rangs de caractères dans le texte, `skip` le défilement.
pub fn mark_span(buf: &mut Buffer, (x, y, end): (u16, u16, u16), skip: usize, (from, to): (usize, usize), style: Style) {
    let room = end.saturating_sub(x) as usize;
    let (start, stop) = (from.saturating_sub(skip).min(room), to.saturating_sub(skip).min(room));
    if start < stop {
        buf.set_style(Rect::new(x + start as u16, y, (stop - start) as u16, 1), style);
    }
}

/// Cadre d'un panneau flottant : fond uni, titre en haut, rappel de fermeture en bas.
pub fn draw_panel(buf: &mut Buffer, panel: Rect, title: &str, close: &str) {
    if panel.is_empty() {
        return;
    }
    let base = Style::new().bg(PANEL_BG);
    let frame = base.fg(ACCENT);
    let (left, right, top, bottom) = (panel.x, panel.right() - 1, panel.y, panel.bottom() - 1);
    for y in top..=bottom {
        for x in left..=right {
            let symbol = match (x == left, x == right, y == top, y == bottom) {
                (true, _, true, _) => "╭",
                (_, true, true, _) => "╮",
                (true, _, _, true) => "╰",
                (_, true, _, true) => "╯",
                (true, ..) | (_, true, ..) => "│",
                (_, _, true, _) | (_, _, _, true) => "─",
                _ => " ",
            };
            buf[(x, y)].reset();
            buf[(x, y)].set_symbol(symbol).set_style(frame);
        }
    }
    put(buf, left + 2, top, right, title, frame.add_modifier(Modifier::BOLD));
    put_right(buf, left + 2, bottom, right.saturating_sub(1), close, base.fg(DIM));
}

/// Une ligne d'un sous-menu : sa touche, ce qu'elle fait, et si elle mène
/// quelque part ici.
pub struct MenuRow {
    pub key: String,
    pub text: String,
    pub live: bool,
}

impl MenuRow {
    pub fn new(key: impl Into<String>, text: impl Into<String>, live: bool) -> MenuRow {
        MenuRow { key: key.into(), text: text.into(), live }
    }
}

/// Sous-menu d'une touche à deux temps, posé en bas à gauche. Une ligne qui ne
/// mène nulle part reste à sa place, en retrait.
pub fn draw_rows(buf: &mut Buffer, area: Rect, title: &str, close: &str, rows: &[MenuRow]) {
    let key_w = rows.iter().map(|row| width(&row.key)).max().unwrap_or(0).max(2);
    let text_w = rows.iter().map(|row| width(&row.text)).max().unwrap_or(0);
    let w = (key_w + 2 + text_w + 6).max(width(title) + width(close) + 4).min(area.width);
    let h = (rows.len() as u16 + 2).min(area.height);
    if w < 4 || h < 3 {
        return;
    }
    let panel = Rect::new(area.x + 1.min(area.width - w), area.bottom() - h, w, h);
    draw_panel(buf, panel, title, close);
    let base = Style::new().bg(PANEL_BG);
    let (x0, right) = (panel.x + 3, panel.right() - 1);
    for (i, row) in rows.iter().enumerate().take(h.saturating_sub(2) as usize) {
        let y = panel.y + 1 + i as u16;
        let (key_style, text_style) = match row.live {
            true => (base.fg(ACCENT).add_modifier(Modifier::BOLD), base),
            false => (base.fg(DIM), base.fg(DIM)),
        };
        put(buf, x0, y, right, &row.key, key_style);
        put(buf, x0 + key_w + 2, y, right, &row.text, text_style);
    }
}

/// Panneau flottant des raccourcis, centré par-dessus la vue courante. Plus
/// long que l'écran, il défile : `top` est sa première ligne montrée, ramenée
/// ici à ce qui a un sens. Renvoie cette ligne, pour que l'outil la retienne.
pub fn draw_help(buf: &mut Buffer, area: Rect, shortcuts: &[(&str, &str)], top: usize) -> usize {
    let key_w = shortcuts.iter().map(|(keys, _)| width(keys)).max().unwrap_or(0);
    let text_w = shortcuts
        .iter()
        .map(|(keys, text)| if keys.is_empty() { width(text) } else { key_w + 2 + width(text) })
        .max()
        .unwrap_or(0);
    let w = (text_w + 6).min(area.width);
    let h = (shortcuts.len() as u16 + 2).min(area.height);
    let shown = h.saturating_sub(2) as usize;
    let top = top.min(shortcuts.len().saturating_sub(shown));
    let more = shortcuts.len() > shown;
    let panel = Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h);
    draw_panel(buf, panel, " Keyboard shortcuts ", if more { " j k to scroll · ? or Esc to close " } else { " ? or Esc to close " });
    let base = Style::new().bg(PANEL_BG);
    let (left, right) = (panel.x, panel.right() - 1);

    let x0 = left + 3;
    for (i, (keys, text)) in shortcuts.iter().skip(top).take(shown).enumerate() {
        let y = panel.y + 1 + i as u16;
        if keys.is_empty() {
            put(buf, x0, y, right, text, base.fg(Color::White).add_modifier(Modifier::BOLD));
        } else {
            put(buf, x0, y, right, keys, base.fg(ACCENT));
            put(buf, x0 + key_w + 2, y, right, text, base);
        }
    }
    top
}

/// Message éphémère (copie, action, erreur) : une pastille en bas à droite,
/// par-dessus la vue. Une erreur de docker est souvent plus longue que
/// l'écran : elle se replie, sur trois lignes au plus, plutôt que d'être coupée.
pub fn draw_flash(buf: &mut Buffer, area: Rect, shown: Option<(&str, bool)>) {
    let Some((text, error)) = shown else { return };
    let room = area.width.saturating_sub(4) as usize;
    if room == 0 {
        return;
    }
    let chars: Vec<char> = text.chars().collect();
    let most = if error { 3.min(area.height as usize) } else { 1 };
    let mut lines: Vec<String> = chars.chunks(room).take(most).map(|line| line.iter().collect()).collect();
    if chars.len() > room * most
        && let Some(last) = lines.last_mut()
    {
        last.pop();
        last.push('…');
    }
    let color = if error { Color::LightRed } else { Color::LightGreen };
    let style = Style::new().fg(color).bg(PANEL_BG).add_modifier(Modifier::BOLD);
    let wide = lines.iter().map(|line| line.chars().count()).max().unwrap_or(0);
    let end = area.right() - 1;
    for (i, line) in lines.iter().enumerate() {
        let text = format!(" {line:<wide$} ");
        let y = area.bottom() - (lines.len() - i) as u16;
        let x = end.saturating_sub(width(&text)).max(area.x);
        for cell_x in x..end {
            buf[(cell_x, y)].reset();
        }
        put(buf, x, y, end, &text, style);
    }
}

/// Ce que dit le champ de recherche : l'occurrence où l'on se trouve et leur
/// nombre.
pub fn find_status(query: &str, current: Option<usize>, count: usize) -> String {
    match (current, count) {
        (_, 0) if query.is_empty() => String::new(),
        (_, 0) => "no match".to_string(),
        (Some(current), count) => format!("match {}/{}", current + 1, thousands(count)),
        (None, 1) => "1 match".to_string(),
        (None, count) => format!("{} matches", thousands(count)),
    }
}

/// Champ de saisie, sur une ligne : ce qui est tapé derrière son libellé, un
/// curseur tant que la saisie dure, et à droite ce qu'il y a à en dire.
pub fn draw_find_bar(buf: &mut Buffer, area: Rect, label: &str, query: &str, editing: bool, status: &str) {
    let base = Style::new().bg(PANEL_BG);
    for x in area.left()..area.right() {
        buf[(x, area.y)].reset();
    }
    buf.set_style(area, base);
    let end = area.right() - 1;
    let text_end = put_right(buf, area.x + 1, area.y, end, status, base.fg(DIM)).saturating_sub(2);
    let x = put(buf, area.x + 1, area.y, text_end, label, base.fg(ACCENT).add_modifier(Modifier::BOLD)) + 1;
    // Une saisie plus longue que le champ garde sa fin visible, curseur compris.
    let room = text_end.saturating_sub(x + 1) as usize;
    let length = query.chars().count();
    let shown: String = query.chars().skip(length.saturating_sub(room)).collect();
    let x = put(buf, x, area.y, text_end, &shown, base.fg(Color::White));
    if editing {
        put(buf, x, area.y, text_end, " ", Style::new().bg(Color::Gray));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1234567), "1,234,567");
    }

    #[test]
    fn a_long_error_wraps_instead_of_being_cut() {
        let area = Rect::new(0, 0, 24, 4);
        let rows = |buf: &Buffer| -> Vec<String> { (0..4).map(|y| (0..24).map(|x| buf[(x, y)].symbol()).collect::<String>().trim().to_string()).collect() };
        let mut buf = Buffer::empty(area);
        draw_flash(&mut buf, area, Some(("failed to parse compose.yml: line 25", true)));
        assert_eq!(rows(&buf), ["", "", "failed to parse comp", "ose.yml: line 25"]);
        // Ce qui n'est pas une erreur tient sur une ligne, coupé s'il le faut.
        let mut buf = Buffer::empty(area);
        draw_flash(&mut buf, area, Some(("Copied: registry.example.com/shop/api", false)));
        assert_eq!(rows(&buf), ["", "", "", "Copied: registry.ex…"]);
    }

    #[test]
    fn long_texts_are_clipped() {
        assert_eq!(clip("nginx", 10), "nginx");
        assert_eq!(clip("registry.example.com/team/app:1.2.3", 12), "registry.ex…");
    }
}
