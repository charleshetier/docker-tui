//! Un texte qu'on fait défiler : des logs qui arrivent encore, ou le résultat
//! d'une inspection. Il suit sa fin tant qu'on ne remonte pas, se cherche avec
//! `/`, et se sélectionne pour être copié : des lignes entières avec `V`, ou
//! d'un caractère à un autre en tirant la souris.

use std::collections::VecDeque;

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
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

/// Une sélection dans le texte : des lignes entières, avec `V`, ou d'un
/// caractère à un autre, à la souris. Chaque borne donne la ligne et le rang
/// du caractère.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pick {
    /// Là où elle a commencé, puis là où l'on est.
    anchor: (usize, usize),
    head: (usize, usize),
    /// Des lignes entières (`V`).
    whole: bool,
    /// Le bouton de la souris est encore enfoncé.
    held: bool,
    /// Le texte suivait sa fin quand le bouton a été enfoncé : la première
    /// ligne alors montrée. Il la reprend au relâchement, s'il n'est pas remonté.
    resume: Option<usize>,
}

impl Pick {
    /// Ses deux bouts, dans l'ordre du texte.
    fn bounds(&self) -> ((usize, usize), (usize, usize)) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    /// Caractères pris sur une ligne : du premier, inclus, au dernier, exclu ;
    /// `usize::MAX` quand la sélection continue à la ligne suivante.
    fn columns(&self, line: usize) -> Option<(usize, usize)> {
        let (start, end) = self.bounds();
        if line < start.0 || line > end.0 {
            return None;
        }
        if self.whole {
            return Some((0, usize::MAX));
        }
        // Un clic sans déplacement ne sélectionne rien.
        if start == end {
            return None;
        }
        let from = if line == start.0 { start.1 } else { 0 };
        let to = if line == end.0 { end.1 + 1 } else { usize::MAX };
        Some((from, to))
    }

    /// Elle se fait encore : au clavier, ou le bouton enfoncé. Le texte ne
    /// reprend pas sa fin sous elle.
    fn live(&self) -> bool {
        self.whole || self.held
    }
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
    pub pick: Option<Pick>,
    /// Hauteur du dernier rendu, pour avancer d'une page.
    height: usize,
    /// Le dernier rendu, pour savoir ce qu'il y a sous la souris : où il s'est
    /// fait, et pour chaque rangée sa ligne et le rang de son premier caractère.
    area: Rect,
    rows: Vec<(usize, usize)>,
    wrap: bool,
    /// Première ligne montrée quand la dernière est en bas.
    end_top: usize,
    /// Rangée de l'écran où une sélection commence à faire défiler vers le bas.
    lower_edge: u16,
}

impl Pager {
    pub fn new(cap: usize, follow: bool) -> Pager {
        Pager {
            lines: VecDeque::new(),
            cap,
            top: 0,
            follow,
            skip: 0,
            find: None,
            pick: None,
            height: 1,
            area: Rect::default(),
            rows: Vec::new(),
            wrap: false,
            end_top: 0,
            lower_edge: 0,
        }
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
        if let Some(pick) = &mut self.pick {
            (pick.anchor.0, pick.head.0) = (pick.anchor.0.saturating_sub(1), pick.head.0.saturating_sub(1));
            pick.resume = pick.resume.map(|top| top.saturating_sub(1));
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
        self.scroll(direction * self.page_size(part));
    }

    /// Lignes d'une part de page.
    fn page_size(&self, part: usize) -> isize {
        (self.height.saturating_sub(1) / part).max(1) as isize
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
        // Une sélection faite à la souris, une fois copiée, n'a plus rien à dire.
        let picking = self.pick.filter(|pick| pick.live() && (pick.whole || pick.anchor != pick.head));
        match (picking, self.follow) {
            (Some(pick), _) => match pick.anchor.0.abs_diff(pick.head.0) + 1 {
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

    /// Commence une sélection de lignes à la première montrée.
    pub fn pick_start(&mut self) {
        if !self.lines.is_empty() {
            self.follow = false;
            self.pick = Some(Pick { anchor: (self.top, 0), head: (self.top, 0), whole: true, held: false, resume: None });
        }
    }

    /// Des lignes entières sont en train d'être prises : `j` `k`, `g` `G` et
    /// les pages étendent la sélection au lieu de faire défiler.
    pub fn picks_lines(&self) -> bool {
        self.pick.is_some_and(|pick| pick.whole)
    }

    /// Étend ou réduit la sélection ; la ligne où l'on est reste en vue.
    pub fn pick_move(&mut self, delta: isize) {
        let last = self.lines.len().saturating_sub(1);
        let Some(pick) = &mut self.pick else { return };
        pick.head.0 = pick.head.0.saturating_add_signed(delta).min(last);
        let to = pick.head.0;
        self.keep_in_view(to);
    }

    /// Étend ou réduit la sélection d'une part de page, comme `page` fait défiler.
    pub fn pick_page(&mut self, direction: isize, part: usize) {
        self.pick_move(direction * self.page_size(part));
    }

    /// Étend la sélection jusqu'à la première ligne (`direction` négatif) ou
    /// jusqu'à la dernière.
    pub fn pick_end(&mut self, direction: isize) {
        self.pick_move(if direction < 0 { isize::MIN } else { isize::MAX });
    }

    /// Passe à l'autre bout de la sélection, comme `o` en mode visuel : c'est
    /// lui que `j` et `k` déplacent ensuite, et le début se choisit ainsi.
    pub fn pick_swap(&mut self) {
        let Some(pick) = &mut self.pick else { return };
        (pick.anchor, pick.head) = (pick.head, pick.anchor);
        let to = pick.head.0;
        self.keep_in_view(to);
    }

    /// Amène une ligne en vue en défilant le moins possible : en haut si elle
    /// était au-dessus, en bas si elle était dessous, repliée ou non.
    fn keep_in_view(&mut self, line: usize) {
        if line < self.top || line >= self.lines.len() {
            self.top = self.top.min(line);
            return;
        }
        // La première ligne à montrer pour que celle-ci tienne encore en bas.
        let room = self.area.width as usize;
        let (mut first, mut used) = (line, rows_of(&self.lines[line].text, room, self.wrap));
        while first > self.top {
            used += rows_of(&self.lines[first - 1].text, room, self.wrap);
            if used > self.height {
                break;
            }
            first -= 1;
        }
        self.top = first;
    }

    /// Ligne et rang du caractère sous un point, d'après le dernier rendu.
    /// Hors du texte, le point est ramené à son bord le plus proche.
    fn locate(&self, pos: Position) -> Option<(usize, usize)> {
        let last = self.lines.len().checked_sub(1)?;
        let area = self.area;
        if area.is_empty() {
            return None;
        }
        let y = pos.y.clamp(area.y, area.bottom() - 1);
        // Sous la dernière rangée dessinée, le point vaut pour celle-ci.
        let &(line, first) = self.rows.get((y - area.y) as usize).or(self.rows.last())?;
        let line = line.min(last);
        let (room, reach) = (area.width as usize, (pos.x.clamp(area.x, area.right() - 1) - area.x) as usize);
        let (mut col, mut used) = (first, 0);
        for c in self.lines[line].text.chars().skip(first) {
            let width = c.width().unwrap_or(0);
            // Repliée, la rangée s'arrête où la suivante commence.
            if self.wrap && used > 0 && used + width > room {
                return Some((line, col - 1));
            }
            if used + width > reach {
                break;
            }
            (col, used) = (col + 1, used + width);
        }
        Some((line, col))
    }

    /// Bouton enfoncé sur le texte : une sélection y commence, la précédente
    /// s'efface. Le texte cesse de suivre sa fin, pour ne pas filer sous le
    /// pointeur. Faux s'il n'y a rien à sélectionner.
    pub fn pick_at(&mut self, pos: Position) -> bool {
        let Some(point) = self.locate(pos) else { return false };
        let resume = self.follow.then_some(self.top);
        self.follow = false;
        self.pick = Some(Pick { anchor: point, head: point, whole: false, held: true, resume });
        true
    }

    /// Le pointeur se déplace, bouton enfoncé : la sélection le suit. Passé le
    /// haut ou le bas du texte, il défile d'une ligne.
    pub fn pick_drag(&mut self, pos: Position) {
        if !self.pick.is_some_and(|pick| pick.held) {
            return;
        }
        let Some((mut line, col)) = self.locate(pos) else { return };
        let last = self.lines.len().saturating_sub(1);
        // Après un défilement, la ligne visée est celle qui vient sous le pointeur.
        if pos.y < self.area.y {
            self.top = self.top.saturating_sub(1);
            line = self.top;
        } else if pos.y >= self.lower_edge {
            // Pas plus bas que la fin : il n'y a rien à montrer dessous.
            self.top = (self.top + 1).min(self.end_top.max(self.top));
            // La dernière ligne dessinée, décalée d'autant que le texte depuis ce rendu.
            let (first, shown) = (self.rows.first().map_or(self.top, |row| row.0), self.rows.last().map_or(self.top, |row| row.0));
            line = (shown + self.top.saturating_sub(first)).min(last);
        }
        if let Some(pick) = &mut self.pick {
            pick.head = (line, col);
        }
    }

    /// Bouton relâché : rend le texte pris, à copier. La sélection reste
    /// montrée ; après un simple clic, il n'en reste aucune. Le texte reprend
    /// sa fin s'il la suivait.
    pub fn pick_release(&mut self) -> Option<String> {
        let pick = self.pick.as_mut().filter(|pick| pick.held)?;
        pick.held = false;
        if pick.resume.take().is_some_and(|top| self.top >= top) {
            self.follow = true;
        }
        let text = self.picked();
        if text.is_none() {
            self.pick = None;
        }
        text
    }

    /// Le texte sélectionné, ligne par ligne.
    pub fn picked(&self) -> Option<String> {
        let pick = self.pick?;
        let (start, end) = pick.bounds();
        let last = end.0.min(self.lines.len().checked_sub(1)?);
        let lines: Vec<String> = (start.0..=last)
            .filter_map(|line| {
                let (from, to) = pick.columns(line)?;
                Some(self.lines[line].text.chars().skip(from).take(to.saturating_sub(from)).collect())
            })
            .collect();
        // Tirer la souris dans le vide ne prend rien.
        (pick.whole || lines.iter().any(|line| !line.is_empty())).then(|| lines.join("\n"))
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
        self.rows.clear();
        (self.area, self.wrap) = (area, wrap);
        if area.is_empty() {
            return;
        }
        let (height, room) = (area.height as usize, area.width as usize);
        self.height = height;
        let (end_top, end_cut) = self.end_top(height, room, wrap);
        self.end_top = end_top;
        // Le pointeur ne va pas plus bas que l'écran : sa dernière rangée fait défiler.
        self.lower_edge = if area.bottom() >= buf.area.bottom() { area.bottom() - 1 } else { area.bottom() };
        // Revenu à la fin, le texte la suit de nouveau, sauf sous une sélection qui se fait.
        if !self.pick.is_some_and(|pick| pick.live()) && self.top >= end_top {
            self.follow = true;
        }
        let (top, mut cut) = if self.follow { (end_top, end_cut) } else { (self.top.min(self.lines.len().saturating_sub(1)), 0) };
        self.top = top;
        let mut y = area.y;
        for index in top..self.lines.len() {
            if y >= area.bottom() {
                break;
            }
            let next = self.draw_line(buf, area, y, index, cut, wrap);
            let starts = row_starts(&self.lines[index].text, room, wrap, self.skip);
            let shown = (y..next.min(area.bottom())).len();
            self.rows.extend(starts.into_iter().skip(cut).chain(std::iter::repeat(0)).take(shown).map(|first| (index, first)));
            (y, cut) = (next, 0);
        }
    }

    /// Dessine une ligne à partir de la rangée `y`, sans ses `cut` premières
    /// rangées ; renvoie la rangée suivante.
    fn draw_line(&self, buf: &mut Buffer, area: Rect, y: u16, index: usize, cut: usize, wrap: bool) -> u16 {
        let line = &self.lines[index];
        let room = area.width as usize;
        let rows = rows_of(&line.text, room, wrap).saturating_sub(cut).min((area.bottom() - y) as usize) as u16;
        let picked = self.pick.and_then(|pick| pick.columns(index));
        // Des lignes entières prennent toute la largeur.
        let whole = picked.is_some() && self.picks_lines();
        if whole {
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
                if picked.is_some_and(|(from, to)| (from..to).contains(&i)) && style.bg.is_none() {
                    style = style.bg(SELECT_BG);
                }
                if let Some(&(_, current)) = marks.iter().find(|(start, _)| (*start..start + length).contains(&i)) {
                    style = Style::new().fg(Color::Black).bg(if current { FIND_CURRENT_BG } else { FIND_BG });
                }
                buf.set_stringn(area.x + col as u16, line_y, c.encode_utf8(&mut [0; 4]), room - col, style);
            }
            col += width;
        }
        // Une ligne prise jusqu'au bout déborde d'une cellule : son saut de ligne.
        let line_y = y + row.saturating_sub(cut) as u16;
        if !whole && picked.is_some_and(|(_, to)| to == usize::MAX) && row >= cut && col < room && line_y < area.bottom() {
            buf.set_style(Rect::new(area.x + col as u16, line_y, 1, 1), Style::new().bg(SELECT_BG));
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

/// Rang du premier caractère de chaque rangée qu'une ligne occupe.
fn row_starts(text: &str, room: usize, wrap: bool, skip: usize) -> Vec<usize> {
    if !wrap || room == 0 {
        return vec![skip];
    }
    let (mut starts, mut used) = (vec![0], 0);
    for (i, c) in text.chars().enumerate() {
        let width = c.width().unwrap_or(0);
        if used + width > room && used > 0 {
            starts.push(i);
            used = 0;
        }
        used += width;
    }
    starts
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

    #[test]
    fn picked_lines_reach_the_ends_and_start_where_one_wants() {
        let lines: Vec<String> = (1..=10).map(|n| format!("line {n}")).collect();
        let mut pager = pager(&lines.iter().map(String::as_str).collect::<Vec<_>>(), 100);
        // Tout le texte : du début, `V` puis `G`.
        pager.go_top();
        shown(&mut pager, 10, 3, false);
        pager.pick_start();
        pager.pick_end(1);
        assert_eq!(pager.picked().map(|text| text.lines().count()), Some(10));
        assert_eq!(pager.position(), "10 lines selected");
        // La dernière ligne prise est en vue, et ce qui arrive ne déplace rien.
        pager.push(Styled::plain("line 11", Style::new()));
        assert_eq!(shown(&mut pager, 10, 3, false), ["line 8", "line 9", "line 10"]);
        // De la fin, `g` remonte jusqu'à la première.
        pager.pick = None;
        pager.go_bottom();
        shown(&mut pager, 10, 3, false);
        pager.pick_start();
        pager.pick_end(-1);
        assert_eq!(pager.picked().map(|text| text.lines().count()), Some(9));
        assert_eq!(shown(&mut pager, 10, 3, false), ["line 1", "line 2", "line 3"]);
        // Une page à la fois : deux lignes sur un écran de trois.
        pager.pick = None;
        pager.pick_start();
        pager.pick_page(1, 1);
        assert_eq!(pager.picked().as_deref(), Some("line 1\nline 2\nline 3"));
        // À l'autre bout, `j` retire la première ligne : la sélection commence à la deuxième.
        pager.pick_swap();
        pager.pick_move(1);
        assert_eq!(pager.picked().as_deref(), Some("line 2\nline 3"));
        // Revenu au premier bout, elle s'étend de nouveau vers le bas.
        pager.pick_swap();
        pager.pick_move(1);
        assert_eq!(pager.picked().as_deref(), Some("line 2\nline 3\nline 4"));
    }

    #[test]
    fn the_end_of_picked_lines_stays_in_view_when_they_wrap() {
        let mut pager = pager(&["abcdefgh", "ijklmnop", "qr", "st"], 100);
        pager.go_top();
        assert_eq!(shown(&mut pager, 4, 3, true), ["abcd", "efgh", "ijkl"]);
        pager.pick_start();
        // La troisième ligne tient en bas avec la deuxième, sur ses deux rangées.
        pager.pick_move(2);
        assert_eq!(shown(&mut pager, 4, 3, true), ["ijkl", "mnop", "qr"]);
        // Une ligne se montre depuis son début : la deuxième ne tient plus au-dessus.
        pager.pick_end(1);
        assert_eq!(shown(&mut pager, 4, 3, true), ["qr", "st", ""]);
    }

    #[test]
    fn a_drag_takes_the_text_from_one_character_to_another() {
        let mut pager = pager(&["alpha one", "beta two", "gamma three"], 100);
        shown(&mut pager, 20, 3, false);
        // Du « o » de « one » au « a » de « beta », sur la ligne suivante.
        assert!(pager.pick_at(Position::new(6, 0)));
        assert_eq!(pager.picked(), None);
        pager.pick_drag(Position::new(3, 1));
        assert_eq!(pager.picked().as_deref(), Some("one\nbeta"));
        assert_eq!(pager.position(), "2 lines selected");
        // Revenu avant son point de départ, le pointeur prend dans l'autre sens.
        pager.pick_drag(Position::new(2, 0));
        assert_eq!(pager.picked().as_deref(), Some("pha o"));
        // Passé la fin d'une ligne, il n'y a que la ligne à prendre.
        pager.pick_drag(Position::new(19, 1));
        assert_eq!(pager.picked().as_deref(), Some("one\nbeta two"));
        // Le bouton relâché rend le texte ; la sélection reste montrée.
        assert_eq!(pager.pick_release().as_deref(), Some("one\nbeta two"));
        let area = Rect::new(0, 0, 20, 3);
        let mut buf = Buffer::empty(area);
        pager.draw(&mut buf, area, false);
        let taken = |x: u16, y: u16| buf[(x, y)].bg == SELECT_BG;
        assert!(!taken(5, 0) && taken(6, 0) && taken(8, 0) && taken(0, 1) && taken(7, 1) && !taken(8, 1) && !taken(0, 2));
        // La première ligne continue sur la suivante : son saut de ligne est pris.
        assert!(taken(9, 0) && !taken(10, 0));
        assert_eq!(pager.position(), "3 lines");
        // Un clic sans déplacement ne prend rien, et efface ce qui l'était.
        assert!(pager.pick_at(Position::new(2, 2)));
        assert_eq!(pager.pick_release(), None);
        assert!(pager.pick.is_none());
        // Sans texte, il n'y a rien à sélectionner.
        assert!(!Pager::new(10, true).pick_at(Position::new(0, 0)));
    }

    #[test]
    fn a_drag_follows_what_is_shown() {
        // Lignes repliées : chaque rangée reprend où la précédente s'arrête.
        let mut pager = pager(&["abcdefgh", "ij"], 100);
        shown(&mut pager, 4, 3, true);
        pager.pick_at(Position::new(1, 1));
        pager.pick_drag(Position::new(0, 2));
        assert_eq!(pager.pick_release().as_deref(), Some("fgh\ni"));
        // Défilées de côté, les colonnes sont décalées d'autant.
        pager.sideways(2);
        shown(&mut pager, 4, 2, false);
        pager.pick_at(Position::new(0, 0));
        pager.pick_drag(Position::new(2, 0));
        assert_eq!(pager.pick_release().as_deref(), Some("cde"));
        // Un caractère large tient sur deux cellules : l'une ou l'autre le désigne.
        let mut pager = self::pager(&["日本語 ok"], 100);
        shown(&mut pager, 12, 1, false);
        pager.pick_at(Position::new(3, 0));
        pager.pick_drag(Position::new(7, 0));
        assert_eq!(pager.pick_release().as_deref(), Some("本語 o"));
    }

    #[test]
    fn a_drag_past_the_edge_scrolls() {
        let lines: Vec<String> = (1..=10).map(|n| format!("line {n}")).collect();
        let mut pager = pager(&lines.iter().map(String::as_str).collect::<Vec<_>>(), 100);
        pager.go_top();
        shown(&mut pager, 10, 3, false);
        // Le texte touche le bas de l'écran : sa dernière rangée fait défiler.
        pager.pick_at(Position::new(5, 0));
        for _ in 0..3 {
            pager.pick_drag(Position::new(5, 2));
        }
        assert_eq!(pager.top, 3);
        // De la fin de « line 1 » au même rang dans « line 6 », venue sous le pointeur.
        let text = pager.picked().unwrap();
        assert!(text.starts_with("1\nline 2\n") && text.ends_with("\nline 5\nline 6"), "{text}");
        // Passé le haut, il remonte.
        shown(&mut pager, 10, 3, false);
        pager.pick_drag(Position::new(0, 0));
        assert_eq!(pager.top, 3);
        let area = Rect::new(0, 2, 10, 3);
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 8));
        pager.draw(&mut buf, area, false);
        pager.pick_drag(Position::new(0, 1));
        assert_eq!(pager.top, 2);
        // Le texte ne touche plus le bas de l'écran : il faut en sortir pour qu'il défile.
        pager.pick_drag(Position::new(0, 4));
        assert_eq!(pager.top, 2);
        pager.pick_drag(Position::new(0, 5));
        assert_eq!(pager.top, 3);
        // Arrivé à la fin, il ne défile pas dans le vide.
        for _ in 0..20 {
            pager.draw(&mut buf, area, false);
            pager.pick_drag(Position::new(0, 5));
        }
        assert_eq!(pager.top, 7);
    }

    #[test]
    fn the_text_waits_under_a_selection_then_follows_again() {
        let mut pager = pager(&["one", "two", "three"], 100);
        assert_eq!(shown(&mut pager, 10, 2, false), ["two", "three"]);
        pager.pick_at(Position::new(0, 0));
        pager.pick_drag(Position::new(2, 1));
        // Ce qui arrive pendant qu'on tire ne déplace rien sous le pointeur.
        pager.push(Styled::plain("four", Style::new()));
        assert_eq!(shown(&mut pager, 10, 2, false), ["two", "three"]);
        assert_eq!(pager.pick_release().as_deref(), Some("two\nthr"));
        // Le bouton relâché, le texte reprend sa fin.
        assert_eq!(shown(&mut pager, 10, 2, false), ["three", "four"]);
        assert!(pager.follow);
    }
}
