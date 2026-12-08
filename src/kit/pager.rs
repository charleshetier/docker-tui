//! Un texte qu'on fait défiler : des logs qui arrivent encore, ou le résultat
//! d'une inspection. Il suit sa fin tant qu'on ne remonte pas, se cherche avec
//! `/`, et ses lignes se sélectionnent avec `V` pour être copiées.

use std::collections::VecDeque;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use unicode_width::UnicodeWidthChar;

use crate::kit::ansi::Styled;
use crate::kit::find::Needle;
use crate::kit::paint::{FIND_BG, FIND_CURRENT_BG, SELECT_BG, thousands};

/// Une recherche dans le texte.
pub struct Find {
    pub query: String,
    needle: Needle,
    /// L'occurrence où l'on se trouve : sa ligne, et le rang de son premier caractère.
    pub at: Option<(usize, usize)>,
    /// Nombre d'occurrences, tenu à jour quand des lignes arrivent ou s'en vont.
    pub count: usize,
}

pub struct Pager {
    lines: VecDeque<Styled>,
    /// Nombre de lignes gardées : les plus anciennes s'en vont.
    cap: usize,
    /// Première ligne montrée.
    pub top: usize,
    /// Le texte reste collé à sa fin : ce qui arrive se voit.
    pub follow: bool,
    /// Défilement horizontal, en caractères, quand les lignes ne sont pas repliées.
    pub skip: usize,
    pub find: Option<Find>,
    /// Lignes sélectionnées : celle d'où l'on est parti, celle où l'on est.
    pub pick: Option<(usize, usize)>,
    /// Hauteur du dernier rendu, pour avancer d'une page.
    height: usize,
}

impl Pager {
    pub fn new(cap: usize, follow: bool) -> Pager {
        Pager { lines: VecDeque::new(), cap, top: 0, follow, skip: 0, find: None, pick: None, height: 1 }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn push(&mut self, line: Styled) {
        if let Some(find) = &mut self.find {
            find.count += find.needle.starts(&line.text).len();
        }
        self.lines.push_back(line);
        if self.lines.len() > self.cap {
            self.drop_first();
        }
    }

    /// La plus ancienne ligne s'en va : tout ce qui désigne une ligne recule d'un rang.
    fn drop_first(&mut self) {
        let Some(gone) = self.lines.pop_front() else { return };
        self.top = self.top.saturating_sub(1);
        if let Some((from, to)) = &mut self.pick {
            (*from, *to) = (from.saturating_sub(1), to.saturating_sub(1));
        }
        if let Some(find) = &mut self.find {
            find.count = find.count.saturating_sub(find.needle.starts(&gone.text).len());
            find.at = find.at.and_then(|(line, start)| Some((line.checked_sub(1)?, start)));
        }
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        (self.top, self.skip, self.pick) = (0, 0, None);
        if let Some(find) = &mut self.find {
            (find.at, find.count) = (None, 0);
        }
    }

    /// Remonte (`delta` négatif) ou descend d'autant de lignes. Remonter lâche
    /// la fin ; y revenir la reprend, au prochain rendu.
    pub fn scroll(&mut self, delta: isize) {
        if delta < 0 {
            self.follow = false;
            self.top = self.top.saturating_sub(delta.unsigned_abs());
        } else {
            self.top = (self.top + delta as usize).min(self.lines.len().saturating_sub(1));
        }
    }

    /// Avance d'une part de page : `part` vaut 1 pour une page, 2 pour une demie.
    pub fn page(&mut self, direction: isize, part: usize) {
        self.scroll(direction * (self.height.saturating_sub(1) / part).max(1) as isize);
    }

    pub fn go_top(&mut self) {
        (self.follow, self.top) = (false, 0);
    }

    pub fn go_bottom(&mut self) {
        self.follow = true;
    }

    pub fn sideways(&mut self, delta: isize) {
        self.skip = self.skip.saturating_add_signed(delta);
    }

    /// Où l'on en est, pour l'en-tête.
    pub fn position(&self) -> String {
        match (self.pick, self.follow) {
            (Some((from, to)), _) => match from.abs_diff(to) + 1 {
                1 => "1 line selected".to_string(),
                count => format!("{} lines selected", thousands(count)),
            },
            (None, true) if self.lines.len() == 1 => "1 line".to_string(),
            (None, true) => format!("{} lines", thousands(self.lines.len())),
            (None, false) => format!("line {} of {}", thousands(self.top + 1), thousands(self.lines.len())),
        }
    }

    /// Cherche `query` : les occurrences suivent la saisie. On va à la plus
    /// récente quand le texte suit sa fin, à la première en vue sinon.
    pub fn search(&mut self, query: &str) {
        let needle = Needle::new(query);
        let count = self.lines.iter().map(|line| needle.starts(&line.text).len()).sum();
        self.find = Some(Find { query: query.to_string(), needle, at: None, count });
        let (from, direction) = if self.follow { ((self.lines.len(), 0), -1) } else { ((self.top, 0), 1) };
        let found = self.next_from(from, direction, true);
        self.go(found);
    }

    /// Va à l'occurrence suivante ou précédente, en repartant de l'autre bout
    /// une fois arrivé au dernier ; faux s'il n'y en a aucune.
    pub fn step(&mut self, direction: isize) -> bool {
        let Some(find) = &self.find else { return false };
        let from = find.at.unwrap_or((self.top, 0));
        let found = self.next_from(from, direction, find.at.is_none());
        self.go(found);
        found.is_some()
    }

    /// L'occurrence après ou avant `from` ; `inclusive` : celle qui s'y trouve convient.
    fn next_from(&self, from: (usize, usize), direction: isize, inclusive: bool) -> Option<(usize, usize)> {
        let find = self.find.as_ref()?;
        let count = self.lines.len();
        if count == 0 || find.needle.is_empty() {
            return None;
        }
        let starts = |line: usize| find.needle.starts(&self.lines[line].text);
        // La ligne de départ d'abord, puis les autres, puis un tour complet.
        if from.0 < count {
            let here = starts(from.0);
            let hit = match direction > 0 {
                true => here.iter().copied().find(|&start| start > from.1 || (inclusive && start == from.1)),
                false => here.iter().copied().rev().find(|&start| start < from.1 || (inclusive && start == from.1)),
            };
            if let Some(start) = hit {
                return Some((from.0, start));
            }
        }
        (1..=count).find_map(|offset| {
            let line = match direction > 0 {
                true => (from.0 + offset) % count,
                false => (from.0.min(count) + count - offset) % count,
            };
            let here = starts(line);
            let start = if direction > 0 { here.first() } else { here.last() };
            start.map(|&start| (line, start))
        })
    }

    fn go(&mut self, found: Option<(usize, usize)>) {
        if let Some(find) = &mut self.find {
            find.at = found;
        }
        if let Some((line, _)) = found {
            self.reveal(line);
        }
    }

    /// Amène une ligne en vue, avec un peu de ce qui la précède.
    fn reveal(&mut self, line: usize) {
        self.follow = false;
        if line < self.top || line >= self.top + self.height {
            self.top = line.saturating_sub(self.height / 3);
        }
    }

    /// Commence une sélection à la première ligne montrée.
    pub fn pick_start(&mut self) {
        if !self.lines.is_empty() {
            self.follow = false;
            self.pick = Some((self.top, self.top));
        }
    }

    /// Étend ou réduit la sélection ; la ligne où l'on est reste en vue.
    pub fn pick_move(&mut self, delta: isize) {
        let Some((_, to)) = &mut self.pick else { return };
        *to = to.saturating_add_signed(delta).min(self.lines.len().saturating_sub(1));
        let to = *to;
        if to < self.top {
            self.top = to;
        } else if to >= self.top + self.height {
            self.top = to + 1 - self.height;
        }
    }

    /// Le texte des lignes sélectionnées.
    pub fn picked(&self) -> Option<String> {
        let (from, to) = self.pick?;
        let (from, to) = (from.min(to), from.max(to));
        Some(self.lines.range(from..=to.min(self.lines.len().saturating_sub(1))).map(|line| line.text.as_str()).collect::<Vec<_>>().join("\n"))
    }

    /// Première ligne à montrer pour que la dernière soit en bas, et le nombre
    /// de rangées de cette ligne qui restent au-dessus de l'écran.
    fn end_top(&self, height: usize, room: usize, wrap: bool) -> (usize, usize) {
        let mut used = 0;
        for index in (0..self.lines.len()).rev() {
            used += rows_of(&self.lines[index].text, room, wrap);
            if used >= height {
                return (index, used - height);
            }
        }
        (0, 0)
    }

    pub fn draw(&mut self, buf: &mut Buffer, area: Rect, wrap: bool) {
        if area.is_empty() {
            return;
        }
        let (height, room) = (area.height as usize, area.width as usize);
        self.height = height;
        let (end_top, end_cut) = self.end_top(height, room, wrap);
        // Revenu à la fin, le texte la suit de nouveau.
        if self.pick.is_none() && self.top >= end_top {
            self.follow = true;
        }
        let (top, mut cut) = if self.follow { (end_top, end_cut) } else { (self.top.min(self.lines.len().saturating_sub(1)), 0) };
        self.top = top;
        let mut y = area.y;
        for index in top..self.lines.len() {
            if y >= area.bottom() {
                break;
            }
            y = self.draw_line(buf, area, y, index, cut, wrap);
            cut = 0;
        }
    }

    /// Dessine une ligne à partir de la rangée `y`, sans ses `cut` premières
    /// rangées ; renvoie la rangée suivante.
    fn draw_line(&self, buf: &mut Buffer, area: Rect, y: u16, index: usize, cut: usize, wrap: bool) -> u16 {
        let line = &self.lines[index];
        let room = area.width as usize;
        let rows = rows_of(&line.text, room, wrap).saturating_sub(cut).min((area.bottom() - y) as usize) as u16;
        let picked = self.pick.is_some_and(|(from, to)| (from.min(to)..=from.max(to)).contains(&index));
        if picked {
            buf.set_style(Rect::new(area.x, y, area.width, rows), Style::new().bg(SELECT_BG));
        }
        let marks: Vec<(usize, bool)> = match &self.find {
            Some(find) if !find.needle.is_empty() => find.needle.starts(&line.text).into_iter().map(|start| (start, find.at == Some((index, start)))).collect(),
            _ => Vec::new(),
        };
        let length = self.find.as_ref().map_or(0, |find| find.needle.len());
        let skip = if wrap { 0 } else { self.skip };
        let (mut row, mut col) = (0usize, 0usize);
        for (i, (c, mut style)) in line.text.chars().zip(line.styles()).enumerate().skip(skip) {
            let width = c.width().unwrap_or(0);
            if width == 0 {
                continue;
            }
            if col + width > room && col > 0 {
                if !wrap {
                    break;
                }
                (row, col) = (row + 1, 0);
            }
            if row >= cut {
                let line_y = y + (row - cut) as u16;
                if line_y >= area.bottom() {
                    break;
                }
                if picked && style.bg.is_none() {
                    style = style.bg(SELECT_BG);
                }
                if let Some(&(_, current)) = marks.iter().find(|(start, _)| (*start..start + length).contains(&i)) {
                    style = Style::new().fg(Color::Black).bg(if current { FIND_CURRENT_BG } else { FIND_BG });
                }
                buf.set_stringn(area.x + col as u16, line_y, c.encode_utf8(&mut [0; 4]), room - col, style);
            }
            col += width;
        }
        y + rows.max(1)
    }
}

/// Nombre de rangées qu'une ligne occupe sur `room` colonnes.
fn rows_of(text: &str, room: usize, wrap: bool) -> usize {
    if !wrap || room == 0 {
        return 1;
    }
    let (mut rows, mut used) = (1, 0);
    for c in text.chars() {
        let width = c.width().unwrap_or(0);
        if used + width > room && used > 0 {
            (rows, used) = (rows + 1, 0);
        }
        used += width;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pager(lines: &[&str], cap: usize) -> Pager {
        let mut pager = Pager::new(cap, true);
        for line in lines {
            pager.push(Styled::plain(*line, Style::new()));
        }
        pager
    }

    fn shown(pager: &mut Pager, width: u16, height: u16, wrap: bool) -> Vec<String> {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        pager.draw(&mut buf, area, wrap);
        (0..height).map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>().trim_end().to_string()).collect()
    }

    #[test]
    fn it_follows_its_end_until_one_scrolls_up() {
        let mut pager = pager(&["one", "two", "three", "four"], 100);
        assert_eq!(shown(&mut pager, 10, 2, false), ["three", "four"]);
        pager.scroll(-1);
        assert_eq!(shown(&mut pager, 10, 2, false), ["two", "three"]);
        // Ce qui arrive ne déplace pas ce qu'on lit.
        pager.push(Styled::plain("five", Style::new()));
        assert_eq!(shown(&mut pager, 10, 2, false), ["two", "three"]);
        assert_eq!(pager.position(), "line 2 of 5");
        // Revenu en bas, on suit de nouveau.
        pager.scroll(2);
        assert_eq!(shown(&mut pager, 10, 2, false), ["four", "five"]);
        assert!(pager.follow);
    }

    #[test]
    fn long_lines_wrap_or_scroll_sideways() {
        let mut pager = pager(&["abcdefgh", "ij"], 100);
        assert_eq!(shown(&mut pager, 4, 3, true), ["abcd", "efgh", "ij"]);
        // Trop haute pour l'écran, la fin reste en bas et le début sort par le haut.
        assert_eq!(shown(&mut pager, 4, 2, true), ["efgh", "ij"]);
        pager.sideways(2);
        assert_eq!(shown(&mut pager, 4, 2, false), ["cdef", ""]);
    }

    #[test]
    fn old_lines_leave_and_the_rest_keeps_its_place() {
        let mut pager = pager(&["a1", "b", "a2", "c"], 4);
        pager.search("a");
        assert_eq!(pager.find.as_ref().map(|find| (find.count, find.at)), Some((2, Some((2, 0)))));
        pager.push(Styled::plain("d", Style::new()));
        assert_eq!(pager.len(), 4);
        assert_eq!(pager.find.as_ref().map(|find| (find.count, find.at)), Some((1, Some((1, 0)))));
    }

    #[test]
    fn a_search_goes_round() {
        let mut pager = pager(&["error one", "fine", "Error two", "fine"], 100);
        pager.follow = false;
        pager.search("error");
        assert_eq!(pager.find.as_ref().unwrap().at, Some((0, 0)));
        assert!(pager.step(1));
        assert_eq!(pager.find.as_ref().unwrap().at, Some((2, 0)));
        assert!(pager.step(1));
        assert_eq!(pager.find.as_ref().unwrap().at, Some((0, 0)));
        assert!(pager.step(-1));
        assert_eq!(pager.find.as_ref().unwrap().at, Some((2, 0)));
        // Une majuscule rend la recherche exacte.
        pager.search("Error");
        assert_eq!(pager.find.as_ref().unwrap().count, 1);
        pager.search("absent");
        assert!(!pager.step(1));
    }

    #[test]
    fn picked_lines_are_copied_whole() {
        let mut pager = pager(&["one", "two", "three"], 100);
        shown(&mut pager, 10, 2, false);
        pager.pick_start();
        pager.pick_move(-1);
        assert_eq!(pager.picked().as_deref(), Some("one\ntwo"));
        assert_eq!(pager.position(), "2 lines selected");
    }
}
