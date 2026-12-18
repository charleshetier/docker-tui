//! `docker-tui` : une suite d'outils docker pour le terminal, bâtie sur un
//! tronc commun.
//!
//! - `kit` : ce que tous les outils partagent. Le terminal et sa boucle
//!   d'événements, la commande docker, les briques de dessin, le texte qu'on
//!   fait défiler, le terminal intégré, la consommation des containers et ses
//!   courbes, la recherche, les messages et le presse-papier.
//! - `container` : `dockercontainer`, les containers regroupés par projet
//!   compose, leurs actions, et le détail de celui qu'on ouvre.
//! - `cli` : les arguments et l'aide de chaque commande.
//!
//! Chaque outil est un binaire de quelques lignes, dans `src/bin`.

mod cli;
mod container;
mod kit;

pub use cli::launch;
pub use kit::Tool;
