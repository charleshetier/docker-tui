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
        command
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
    fn a_missing_command_is_said_not_thrown() {
        let err = Docker::new("no-such-docker-command").output(&[]).unwrap_err();
        assert!(err.starts_with("cannot run no-such-docker-command"), "{err}");
    }
}
