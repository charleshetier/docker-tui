//! Lancement d'un outil de la suite : ses arguments, son aide, puis son écran
//! dans le terminal. Chaque binaire s'y réduit.

use std::process::ExitCode;

use anyhow::{Context, Result, anyhow, bail};

use crate::container::app::App;
use crate::container::keys;
use crate::kit::Tool;
use crate::kit::docker::Docker;
use crate::kit::term;

const CONTAINER_HELP: &str = "\
dockercontainer: the docker containers, grouped by compose project

Usage: dockercontainer [OPTIONS]

  --plain        standard glyphs, without a Nerd Font
                 (also: environment variable DOCKERTUI_PLAIN=1)
  --docker CMD   the command to run instead of docker, podman for instance
                 (also: environment variable DOCKERTUI_DOCKER)
  --dump         print the list as text, without the interface
  -h, --help     show this help

The context, the host and the credentials are those of your shell: what
`docker ps` shows there is what is listed here.

Keys: ↑↓ j k move · Enter open the detail on its logs · q or Esc go back
      s start or stop · r restart · p pause or resume · o open in the browser
      d remove, then d remove · f force · v with volumes; it asks first
      V select lines: the action then applies to all of them
      c collapse or expand a compose project · C expand all
      v view, then g group by project · a stopped containers · t timestamps
      Tab Shift+Tab next / previous compose project
      L logs · T terminal · I inspect · S stats; there, Tab Shift+Tab next /
        previous container without leaving the detail
      in the stats, - shows more of the past and + less
      in the terminal, the keys go to the shell: Ctrl+\\ then Ctrl+N gives
        them back, i a or Enter hands them over again
      / search, then n N next / previous match, Esc to clear
      y copy, then y name · i id · h short id · m image · p ports
      in the logs, V selects lines from the first one shown: j k g G extend,
        o goes to the other end, y copies; g V G takes them all
      drag the mouse over the logs to select text: it is copied on release
      z wrap or cut the long lines · ←→ h l scroll sideways · PgUp PgDn g G
      R read again from docker · ? all shortcuts · Ctrl+C quit";

struct Args {
    plain: bool,
    docker: String,
    dump: bool,
}

fn parse_args() -> Result<Option<Args>> {
    let set = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let mut args = Args {
        plain: set("DOCKERTUI_PLAIN").is_some_and(|value| value != "0"),
        docker: set("DOCKERTUI_DOCKER").unwrap_or_else(|| "docker".to_string()),
        dump: false,
    };
    let mut argv = std::env::args().skip(1);
    while let Some(arg) = argv.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--plain" => args.plain = true,
            "--dump" => args.dump = true,
            "--docker" => args.docker = argv.next().context("--docker expects a command")?,
            other => bail!("unknown option: {other} (see --help)"),
        }
    }
    Ok(Some(args))
}

/// Point d'entrée d'un outil : chaque binaire de la suite s'y réduit.
pub fn launch(tool: Tool) -> ExitCode {
    match run(tool) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{}: {err:#}", tool.name());
            ExitCode::FAILURE
        }
    }
}

fn run(tool: Tool) -> Result<()> {
    let Some(args) = parse_args()? else {
        println!("{}", help(tool));
        return Ok(());
    };
    match tool {
        Tool::Container => {
            let mut app = App::new(Docker::new(args.docker), args.plain);
            if args.dump {
                app.read_once().map_err(|err| anyhow!(err))?;
                keys::dump(&app);
                return Ok(());
            }
            // Docker absent ou arrêté ne ferme pas l'outil : la liste le dit, et
            // se remplit dès qu'il répond.
            app.watch();
            term::run(&mut app)
        }
    }
}

fn help(tool: Tool) -> &'static str {
    match tool {
        Tool::Container => CONTAINER_HELP,
    }
}
