//! Un terminal dans le terminal : un programme lancé dans un pseudo-terminal, et
//! l'écran qu'il y dessine, tenu à jour pour être redessiné dans un volet.
//! C'est ce qui porte le shell ouvert dans un container.

use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::thread;

use anyhow::{Context, Result};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Lignes gardées au-dessus de l'écran, pour remonter dans ce qui a défilé.
const SCROLLBACK: usize = 5000;

/// Ce que le programme écrit, puis sa fin.
pub enum Output {
    Bytes(Vec<u8>),
    End,
}

pub struct Term {
    parser: vt100::Parser,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    /// Le programme s'est terminé : l'écran reste lisible, plus rien ne s'y écrit.
    pub exited: bool,
}

impl Drop for Term {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn size(rows: u16, cols: u16) -> PtySize {
    PtySize { rows: rows.max(2), cols: cols.max(2), pixel_width: 0, pixel_height: 0 }
}

fn non_zero(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n.max(2)).unwrap_or(NonZeroU16::MIN)
}

impl Term {
    /// Lance `argv` dans un pseudo-terminal de cette taille. Ce qu'il écrit est
    /// donné à `sink` depuis un fil à part : à rendre à `feed`.
    pub fn spawn(argv: &[String], rows: u16, cols: u16, sink: impl Fn(Output) + Send + 'static) -> Result<Term> {
        let pair = native_pty_system().openpty(size(rows, cols)).context("cannot open a pseudo-terminal")?;
        let mut command = CommandBuilder::new(argv.first().context("nothing to run")?);
        command.args(&argv[1..]);
        command.env("TERM", "xterm-256color");
        if let Ok(dir) = std::env::current_dir() {
            command.cwd(dir);
        }
        let child = pair.slave.spawn_command(command).with_context(|| format!("cannot run {}", argv[0]))?;
        // Notre côté de l'esclave se ferme : sans cela, la fin du programme ne se voit pas.
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;
        thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => sink(Output::Bytes(chunk[..n].to_vec())),
                }
            }
            sink(Output::End);
        });
        Ok(Term { parser: vt100::Parser::new(non_zero(rows), non_zero(cols), SCROLLBACK), master: pair.master, writer, child, exited: false })
    }

    /// Ce que le programme a écrit : l'écran se met à jour.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
    }

    pub fn screen(&self) -> &vt100::Screen {
        self.parser.screen()
    }

    /// Taille de l'écran : lignes, colonnes.
    pub fn size(&self) -> (u16, u16) {
        let (rows, cols) = self.parser.screen().size();
        (rows.get(), cols.get())
    }

    /// Le volet a changé de taille : le programme en est prévenu.
    pub fn resize(&mut self, rows: u16, cols: u16) {
        if self.size() == (rows.max(2), cols.max(2)) {
            return;
        }
        self.parser.set_size(non_zero(rows), non_zero(cols));
        let _ = self.master.resize(size(rows, cols));
    }

    /// Envoie des octets au programme, comme s'ils étaient tapés.
    pub fn send(&mut self, bytes: &[u8]) {
        if self.exited {
            return;
        }
        // Taper ramène à ce qui s'écrit.
        self.parser.screen_mut().set_scrollback(0);
        let _ = self.writer.write_all(bytes);
        let _ = self.writer.flush();
    }

    /// Une touche, traduite en ce qu'un terminal enverrait.
    pub fn key(&mut self, key: KeyEvent) {
        if let Some(bytes) = encode(key, self.parser.screen().application_cursor()) {
            self.send(&bytes);
        }
    }

    /// Un texte collé : encadré si le programme l'a demandé, pour qu'il ne le
    /// prenne pas pour des commandes.
    pub fn paste(&mut self, text: &str) {
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        match self.parser.screen().bracketed_paste() {
            true => self.send(format!("\u{1b}[200~{text}\u{1b}[201~").as_bytes()),
            false => self.send(text.as_bytes()),
        }
    }

    /// Remonte (`delta` négatif) ou redescend dans ce qui a défilé.
    pub fn scroll(&mut self, delta: isize) {
        let now = self.parser.screen().scrollback() as isize;
        self.parser.screen_mut().set_scrollback((now - delta).max(0) as usize);
    }

    /// Lignes remontées au-dessus de ce qui s'écrit ; zéro quand on y est.
    pub fn scrolled(&self) -> usize {
        self.parser.screen().scrollback()
    }
}

/// Ce qu'un terminal envoie pour une touche. `application` : le programme a
/// demandé les flèches dans leur forme « application », comme le fait vi.
pub fn encode(key: KeyEvent, application: bool) -> Option<Vec<u8>> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    // Le paramètre de xterm pour une touche tenue avec des modificateurs.
    let held = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    let arrow = |letter: char| match (held, application) {
        (1, true) => format!("\u{1b}O{letter}"),
        (1, false) => format!("\u{1b}[{letter}"),
        _ => format!("\u{1b}[1;{held}{letter}"),
    };
    let tilde = |number: u8| match held {
        1 => format!("\u{1b}[{number}~"),
        _ => format!("\u{1b}[{number};{held}~"),
    };
    let text = match key.code {
        KeyCode::Char(c) if ctrl => {
            let byte = match c.to_ascii_lowercase() {
                c @ 'a'..='z' => c as u8 - b'a' + 1,
                ' ' | '@' | '2' => 0,
                '[' | '3' => 0x1b,
                // Un terminal Unix rend Ctrl+\ comme Ctrl+4, et ainsi de suite.
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '_' | '7' | '/' => 0x1f,
                '?' | '8' => 0x7f,
                _ => return None,
            };
            let mut bytes = if alt { vec![0x1b] } else { Vec::new() };
            bytes.push(byte);
            return Some(bytes);
        }
        KeyCode::Char(c) if alt => format!("\u{1b}{c}"),
        KeyCode::Char(c) => c.to_string(),
        KeyCode::Enter if alt => "\u{1b}\r".to_string(),
        KeyCode::Enter => "\r".to_string(),
        KeyCode::Backspace if alt => "\u{1b}\u{7f}".to_string(),
        KeyCode::Backspace if ctrl => "\u{8}".to_string(),
        KeyCode::Backspace => "\u{7f}".to_string(),
        KeyCode::Tab => "\t".to_string(),
        KeyCode::BackTab => "\u{1b}[Z".to_string(),
        KeyCode::Esc => "\u{1b}".to_string(),
        KeyCode::Up => arrow('A'),
        KeyCode::Down => arrow('B'),
        KeyCode::Right => arrow('C'),
        KeyCode::Left => arrow('D'),
        KeyCode::Home => arrow('H'),
        KeyCode::End => arrow('F'),
        KeyCode::Insert => tilde(2),
        KeyCode::Delete => tilde(3),
        KeyCode::PageUp => tilde(5),
        KeyCode::PageDown => tilde(6),
        KeyCode::F(n @ 1..=4) => format!("\u{1b}O{}", (b'P' + n - 1) as char),
        KeyCode::F(n @ 5..=12) => tilde([15, 17, 18, 19, 20, 21, 23, 24][n as usize - 5]),
        _ => return None,
    };
    Some(text.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(code: KeyCode, modifiers: KeyModifiers) -> Vec<u8> {
        encode(KeyEvent::new(code, modifiers), false).unwrap()
    }

    #[test]
    fn keys_become_what_a_terminal_sends() {
        assert_eq!(bytes(KeyCode::Char('é'), KeyModifiers::NONE), "é".as_bytes());
        assert_eq!(bytes(KeyCode::Char('c'), KeyModifiers::CONTROL), [3]);
        assert_eq!(bytes(KeyCode::Char('4'), KeyModifiers::CONTROL), [0x1c]);
        assert_eq!(bytes(KeyCode::Char('b'), KeyModifiers::ALT), b"\x1bb");
        assert_eq!(bytes(KeyCode::Enter, KeyModifiers::NONE), b"\r");
        assert_eq!(bytes(KeyCode::Backspace, KeyModifiers::NONE), [0x7f]);
        assert_eq!(bytes(KeyCode::Up, KeyModifiers::NONE), b"\x1b[A");
        assert_eq!(bytes(KeyCode::Right, KeyModifiers::CONTROL), b"\x1b[1;5C");
        assert_eq!(bytes(KeyCode::Delete, KeyModifiers::NONE), b"\x1b[3~");
        assert_eq!(bytes(KeyCode::F(1), KeyModifiers::NONE), b"\x1bOP");
        assert_eq!(bytes(KeyCode::F(12), KeyModifiers::NONE), b"\x1b[24~");
        // vi demande les flèches dans leur forme « application ».
        assert_eq!(encode(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), true).unwrap(), b"\x1bOA");
    }

    #[cfg(unix)]
    #[test]
    fn a_program_draws_on_the_screen() {
        use std::sync::mpsc;
        let (tx, rx) = mpsc::channel();
        let argv = ["sh".to_string(), "-c".to_string(), "printf 'hello \\033[31mred\\033[0m'".to_string()];
        let mut term = Term::spawn(&argv, 5, 40, move |output| drop(tx.send(output))).unwrap();
        while let Ok(Output::Bytes(bytes)) = rx.recv() {
            term.feed(&bytes);
        }
        assert_eq!(term.screen().contents().trim(), "hello red");
        assert_eq!(term.screen().cell(0, 6).unwrap().fgcolor(), vt100::Color::Idx(1));
        assert_eq!(term.size(), (5, 40));
    }
}
