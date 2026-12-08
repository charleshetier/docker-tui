//! Socle docker : la commande `docker`, lancée comme le ferait l'utilisateur.
//! Son contexte, son hôte distant et ses identifiants sont ceux du shell : rien
//! n'est réglé ici, et ce qui marche dans le terminal marche dans l'outil.

use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::thread;

/// La commande à lancer : `docker`, ou ce qui en tient lieu (`podman`, un chemin).
#[derive(Clone, Debug)]
pub struct Docker {
    program: String,
}

/// Une étape d'une action qui en demande plusieurs à docker.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Une commande.
    Run(Vec<String>),
    /// Ce qu'une commande liste, un objet par ligne, est donné à une autre :
    /// `network ls --quiet …` puis `network rm …`. Rien de listé, rien de lancé.
    Each { list: Vec<String>, then: Vec<String> },
}

/// Ce qu'une commande suivie écrit, ligne à ligne, puis sa fin.
pub enum Chunk {
    /// Une ligne, de la sortie standard ou de la sortie d'erreur : un
    /// container écrit ses logs sur l'une comme sur l'autre.
    Line(String),
    End,
}

/// Une commande suivie (`docker logs -f`) : la lâcher l'arrête.
pub struct Stream {
    child: Child,
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Docker {
    pub fn new(program: impl Into<String>) -> Docker {
        Docker { program: program.into() }
    }

    pub fn program(&self) -> &str {
        &self.program
    }

    fn command(&self, args: &[String]) -> Command {
        let mut command = Command::new(&self.program);
        command.args(args).stdin(Stdio::null());
        // Compose, à qui l'on nomme un projet, n'a aucun fichier à lire. Il en
        // lit pourtant un quand COMPOSE_FILE le lui désigne, depuis
        // l'environnement ou depuis le `.env` du dossier courant : un fichier
        // en cours d'écriture, invalide, ferait alors tout échouer. Il part donc
        // d'un dossier vide, sans ces variables.
        if args.first().is_some_and(|arg| arg == "compose") {
            command.env_remove("COMPOSE_FILE").env_remove("COMPOSE_ENV_FILES");
            if let Some(dir) = empty_dir() {
                command.current_dir(dir);
            }
        }
        command
    }

    /// Déroule les étapes d'une action, dans l'ordre ; la première qui échoue
    /// arrête tout, et c'est son échec qui est rendu.
    pub fn perform(&self, steps: &[Step]) -> Result<(), String> {
        for step in steps {
            match step {
                Step::Run(args) => drop(self.output(args)?),
                Step::Each { list, then } => {
                    let found: Vec<String> = self.output(list)?.lines().map(str::trim).filter(|line| !line.is_empty()).map(String::from).collect();
                    if !found.is_empty() {
                        self.output(&[then.clone(), found].concat())?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Lance une commande et attend sa fin : ce qu'elle a écrit, ou ce qu'elle
    /// a dit de son échec.
    pub fn output(&self, args: &[String]) -> Result<String, String> {
        let output = self.command(args).output().map_err(|err| format!("cannot run {}: {err}", self.program))?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        Err(complaint(&String::from_utf8_lossy(&output.stderr)).unwrap_or_else(|| format!("{} failed ({})", self.program, output.status)))
    }

    /// Lance une commande et rend la main : chaque ligne qu'elle écrit est
    /// donnée à `sink`, depuis un fil à part, puis sa fin.
    pub fn stream(&self, args: &[String], sink: impl Fn(Chunk) + Send + Sync + 'static) -> Result<Stream, String> {
        let mut child = self
            .command(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| format!("cannot run {}: {err}", self.program))?;
        let sink = Arc::new(sink);
        let errors = child.stderr.take().map(|pipe| {
            let sink = sink.clone();
            thread::spawn(move || lines(pipe, |text| sink(Chunk::Line(text))))
        });
        if let Some(pipe) = child.stdout.take() {
            thread::spawn(move || {
                lines(pipe, |text| sink(Chunk::Line(text)));
                // La fin se dit une fois les deux sorties lues.
                if let Some(errors) = errors {
                    let _ = errors.join();
                }
                sink(Chunk::End);
            });
        }
        Ok(Stream { child })
    }
}

/// Un dossier à nous, où rien n'est jamais écrit.
fn empty_dir() -> Option<std::path::PathBuf> {
    let dir = std::env::temp_dir().join("docker-tui-empty");
    std::fs::create_dir_all(&dir).ok().map(|()| dir)
}

/// Lit des lignes jusqu'à la fin du tuyau. Ce qui n'est pas de l'UTF-8 est
/// gardé au mieux : un log ne se refuse pas.
fn lines(pipe: impl Read, mut each: impl FnMut(String)) {
    let mut reader = BufReader::new(pipe);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                if line.last() == Some(&b'\n') {
                    line.pop();
                }
                each(String::from_utf8_lossy(&line).into_owned());
            }
        }
    }
}

/// La première ligne utile de ce que docker dit d'un échec, sans son préambule.
pub fn complaint(stderr: &str) -> Option<String> {
    let line = stderr.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(line.trim_start_matches("Error response from daemon: ").trim_start_matches("error during connect: ").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_complaint_is_the_first_line_that_says_something() {
        assert_eq!(complaint("\nError response from daemon: No such container: web\nmore"), Some("No such container: web".to_string()));
        assert_eq!(complaint("  \n"), None);
    }

    #[test]
    fn compose_is_kept_away_from_the_files_of_the_shell() {
        let args = |args: &[&str]| -> Vec<String> { args.iter().map(|arg| arg.to_string()).collect() };
        let docker = Docker::new("docker");
        let compose = docker.command(&args(&["compose", "-p", "shop", "logs"]));
        assert!(compose.get_envs().any(|(name, value)| name == "COMPOSE_FILE" && value.is_none()));
        assert!(compose.get_current_dir().is_some_and(|dir| dir.read_dir().is_ok_and(|mut entries| entries.next().is_none())));
        // Le reste de docker part d'où l'on est, avec l'environnement du shell.
        let plain = docker.command(&args(&["ps"]));
        assert!(plain.get_current_dir().is_none() && plain.get_envs().next().is_none());
    }

    #[test]
    fn a_missing_command_is_said_not_thrown() {
        let err = Docker::new("no-such-docker-command").output(&[]).unwrap_err();
        assert!(err.starts_with("cannot run no-such-docker-command"), "{err}");
    }
}
