//! dockercontainer : les containers, regroupés par projet compose.

use std::process::ExitCode;

use docker_tui::{Tool, launch};

fn main() -> ExitCode {
    launch(Tool::Container)
}
