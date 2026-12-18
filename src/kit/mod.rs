//! Tronc commun de la suite : ce que tous les outils partagent.

pub mod ansi;
pub mod chart;
pub mod docker;
pub mod find;
pub mod notice;
pub mod pager;
pub mod paint;
pub mod pty;
pub mod stats;
pub mod term;

/// Outil de la suite.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    /// `dockercontainer` : les containers, regroupés par projet compose, puis
    /// le détail de celui qu'on ouvre : ses logs, un terminal, son inspection,
    /// sa consommation.
    Container,
}

impl Tool {
    /// Nom de la commande.
    pub fn name(self) -> &'static str {
        match self {
            Tool::Container => "dockercontainer",
        }
    }
}
