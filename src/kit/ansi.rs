//! Les séquences d'échappement d'une ligne de log. Un programme qui écrit en
//! couleurs dans son terminal les écrit aussi dans ses logs : les couleurs sont
//! gardées, tout le reste — déplacements du curseur, titres de fenêtre — est
//! retiré, pour qu'il n'en reste que du texte.

use ratatui::style::{Color, Modifier, Style};

/// Largeur d'une tabulation.
const TAB: usize = 8;

/// Une ligne prête à être dessinée : son texte, sans séquence d'échappement,
/// et ses styles, par longueurs en caractères.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Styled {
    pub text: String,
    pub spans: Vec<(u32, Style)>,
}

impl Styled {
    /// Une ligne d'un seul style.
    pub fn plain(text: impl Into<String>, style: Style) -> Styled {
        let text = text.into();
        let count = text.chars().count() as u32;
        Styled { text, spans: vec![(count, style)] }
    }

    /// Ajoute du texte à la fin, dans un style.
    pub fn push(&mut self, text: &str, style: Style) {
        for c in text.chars() {
            self.push_char(c, style);
        }
    }

    fn push_char(&mut self, c: char, style: Style) {
        self.text.push(c);
        match self.spans.last_mut() {
            Some((len, last)) if *last == style => *len += 1,
            _ => self.spans.push((1, style)),
        }
    }

    /// Donne un style aux `count` premiers caractères, à la place du leur :
    /// c'est ainsi qu'un préfixe prend la couleur de celui qui parle.
    pub fn tint_head(&mut self, count: usize, style: Style) {
        let styles: Vec<Style> = self.styles().collect();
        let mut spans: Vec<(u32, Style)> = Vec::new();
        for (i, own) in styles.into_iter().enumerate() {
            let style = if i < count { style } else { own };
            match spans.last_mut() {
                Some((len, last)) if *last == style => *len += 1,
                _ => spans.push((1, style)),
            }
        }
        self.spans = spans;
    }

    /// Le style de chaque caractère, dans l'ordre du texte.
    pub fn styles(&self) -> impl Iterator<Item = Style> + '_ {
        self.spans.iter().flat_map(|&(len, style)| std::iter::repeat_n(style, len as usize))
    }
}

/// Lit une ligne brute : les couleurs deviennent des styles, le reste des
/// séquences disparaît. Un retour chariot au milieu de la ligne efface ce qui
/// précède, comme le fait un terminal sous une barre de progression.
pub fn parse(raw: &str) -> Styled {
    let mut out = Styled::default();
    let mut style = Style::new();
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                Some('[') => {
                    let mut params = String::new();
                    let mut last = None;
                    for c in chars.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&c) {
                            last = Some(c);
                            break;
                        }
                        params.push(c);
                    }
                    if last == Some('m') {
                        style = sgr(style, &params);
                    }
                }
                // Titre de fenêtre, lien : jusqu'à la sonnerie ou à `ESC \`.
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                // Jeu de caractères : un octet de plus.
                Some('(' | ')') => {
                    chars.next();
                }
                _ => {}
            },
            '\r' => {
                if chars.peek().is_some() {
                    out = Styled::default();
                }
            }
            '\t' => {
                let count = out.text.chars().count();
                for _ in 0..TAB - count % TAB {
                    out.push_char(' ', style);
                }
            }
            c if c.is_control() => {}
            c => out.push_char(c, style),
        }
    }
    out
}

/// Applique les paramètres d'une séquence `ESC [ … m` à un style.
fn sgr(mut style: Style, params: &str) -> Style {
    let mut codes = params.split(';').map(|code| code.parse::<u16>().unwrap_or(0));
    while let Some(code) = codes.next() {
        style = match code {
            0 => Style::new(),
            1 => style.add_modifier(Modifier::BOLD),
            2 => style.add_modifier(Modifier::DIM),
            3 => style.add_modifier(Modifier::ITALIC),
            4 => style.add_modifier(Modifier::UNDERLINED),
            7 => style.add_modifier(Modifier::REVERSED),
            22 => style.remove_modifier(Modifier::BOLD | Modifier::DIM),
            23 => style.remove_modifier(Modifier::ITALIC),
            24 => style.remove_modifier(Modifier::UNDERLINED),
            27 => style.remove_modifier(Modifier::REVERSED),
            30..=37 => style.fg(Color::Indexed(code as u8 - 30)),
            38 => match extended(&mut codes) {
                Some(color) => style.fg(color),
                None => style,
            },
            39 => Style { fg: None, ..style },
            40..=47 => style.bg(Color::Indexed(code as u8 - 40)),
            48 => match extended(&mut codes) {
                Some(color) => style.bg(color),
                None => style,
            },
            49 => Style { bg: None, ..style },
            90..=97 => style.fg(Color::Indexed(code as u8 - 90 + 8)),
            100..=107 => style.bg(Color::Indexed(code as u8 - 100 + 8)),
            _ => style,
        };
    }
    style
}

/// Une couleur étendue : `5;n` dans la palette, `2;r;g;b` en 24 bits.
fn extended(codes: &mut impl Iterator<Item = u16>) -> Option<Color> {
    match codes.next()? {
        5 => Some(Color::Indexed(codes.next()? as u8)),
        2 => Some(Color::Rgb(codes.next()? as u8, codes.next()? as u8, codes.next()? as u8)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_kept_and_the_rest_is_dropped() {
        let line = parse("\u{1b}[32mINFO\u{1b}[0m ready \u{1b}[1;38;5;208mnow\u{1b}[m\u{1b}[2K");
        assert_eq!(line.text, "INFO ready now");
        let green = Style::new().fg(Color::Indexed(2));
        let orange = Style::new().add_modifier(Modifier::BOLD).fg(Color::Indexed(208));
        assert_eq!(line.spans, [(4, green), (7, Style::new()), (3, orange)]);
    }

    #[test]
    fn a_carriage_return_restarts_the_line() {
        assert_eq!(parse("10%\r50%\r100%").text, "100%");
        // Celui d'une fin de ligne de Windows ne retire rien.
        assert_eq!(parse("done\r").text, "done");
    }

    #[test]
    fn a_head_takes_another_style() {
        let mut line = parse("web | \u{1b}[31mdown\u{1b}[0m");
        let blue = Style::new().fg(Color::Blue);
        line.tint_head(3, blue);
        assert_eq!(line.spans, [(3, blue), (3, Style::new()), (4, Style::new().fg(Color::Indexed(1)))]);
    }

    #[test]
    fn tabs_and_titles() {
        assert_eq!(parse("a\tb").text, "a       b");
        assert_eq!(parse("\u{1b}]0;title\u{7}text").text, "text");
        assert_eq!(parse("\u{1b}[38;2;1;2;3mx").spans, [(1, Style::new().fg(Color::Rgb(1, 2, 3)))]);
    }
}
