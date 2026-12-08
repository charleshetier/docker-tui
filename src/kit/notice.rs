//! Ce qu'un outil dit en passant : un message éphémère, en bas de l'écran, et la
//! copie dans le presse-papier du système.

use std::time::{Duration, Instant};

/// Durée d'affichage d'un message éphémère.
const FLASH: Duration = Duration::from_millis(1500);
/// Une erreur se lit plus longtemps qu'une confirmation.
const FLASH_ERROR: Duration = Duration::from_millis(6000);

/// Message éphémère (copie faite, action lancée, erreur de docker), effacé de
/// lui-même.
#[derive(Default)]
pub struct Flash(Option<(String, Instant, bool)>);

impl Flash {
    pub fn set(&mut self, text: impl Into<String>) {
        self.0 = Some((text.into(), Instant::now(), false));
    }

    /// Une erreur : en rouge, et plus longtemps.
    pub fn error(&mut self, text: impl Into<String>) {
        self.0 = Some((text.into(), Instant::now(), true));
    }

    /// Le message et s'il dit une erreur.
    pub fn shown(&self) -> Option<(&str, bool)> {
        self.0.as_ref().map(|(text, _, error)| (text.as_str(), *error))
    }

    pub fn is_shown(&self) -> bool {
        self.0.is_some()
    }

    /// Efface le message une fois son temps écoulé ; vrai s'il vient de l'être.
    pub fn expire(&mut self) -> bool {
        let over = self.0.as_ref().is_some_and(|(_, since, error)| since.elapsed() >= if *error { FLASH_ERROR } else { FLASH });
        if over {
            self.0 = None;
        }
        over
    }
}

/// Presse-papier du système, ouvert à la première copie.
#[derive(Default)]
pub struct Clipboard {
    board: Option<arboard::Clipboard>,
    /// La dernière copie faite d'ici, pour les tests.
    #[cfg(test)]
    mine: Option<String>,
}

impl Clipboard {
    /// Copie `text` ; faux si le presse-papier n'est pas disponible.
    fn copy(&mut self, text: &str) -> bool {
        if cfg!(test) {
            return true;
        }
        if self.board.is_none() {
            self.board = arboard::Clipboard::new().ok();
        }
        self.board.as_mut().is_some_and(|clipboard| clipboard.set_text(text).is_ok())
    }

    /// La dernière copie faite d'ici.
    #[cfg(test)]
    pub fn taken(&self) -> Option<&str> {
        self.mine.as_deref()
    }

    /// Copie `text` et dit ce qui a été fait, pour le message éphémère.
    pub fn copy_and_tell(&mut self, text: &str) -> String {
        #[cfg(test)]
        {
            self.mine = Some(text.to_string());
        }
        // Un extrait de plusieurs lignes ne tient pas dans le message.
        let said = match text.lines().count() {
            lines if lines > 1 => format!("Copied {lines} lines"),
            _ => format!("Copied: {}", text.trim()),
        };
        match self.copy(text) {
            false => format!("{said} · here only, no system clipboard"),
            true => said,
        }
    }
}
