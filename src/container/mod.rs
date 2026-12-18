//! `dockercontainer` : les containers, regroupés par projet compose, et le
//! détail de celui qu'on ouvre.

pub mod app;
pub mod keys;
pub mod model;
pub mod stats;
pub mod ui;

#[cfg(test)]
mod tests;
