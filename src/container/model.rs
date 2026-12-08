//! Ce que docker dit de ses containers, et la liste qu'on en tire : les lignes
//! à l'écran, regroupées ou non par projet compose.

use std::collections::{HashMap, HashSet};

/// Séparateur des champs demandés à `docker ps` : aucun nom n'en contient.
const TAB: char = '\t';

/// Champs demandés à `docker ps`, dans l'ordre où `parse_ps` les lit. Les
/// étiquettes de compose disent à quel projet appartient un container.
const FIELDS: [&str; 8] = [
    "{{.ID}}",
    "{{.Names}}",
    "{{.Image}}",
    "{{.State}}",
    "{{.Status}}",
    "{{.Ports}}",
    "{{.Label \"com.docker.compose.project\"}}",
    "{{.Label \"com.docker.compose.project.working_dir\"}}",
];

/// Arguments de la lecture des containers.
pub fn ps_args() -> Vec<String> {
    let format = FIELDS.join(&TAB.to_string());
    ["ps", "--all", "--no-trunc", "--format", &format].map(String::from).to_vec()
}

/// Arguments de la lecture de la consommation de chaque container en marche.
pub fn stats_args() -> Vec<String> {
    let format = ["{{.Name}}", "{{.CPUPerc}}", "{{.MemUsage}}"].join(&TAB.to_string());
    ["stats", "--no-stream", "--format", &format].map(String::from).to_vec()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Paused,
    Restarting,
    Created,
    Exited,
    Dead,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Container {
    pub id: String,
    /// Son nom : c'est lui qui le désigne ici, car il survit à une recréation
    /// par compose, là où l'identifiant change.
    pub name: String,
    pub image: String,
    pub state: State,
    /// L'état tel que docker le dit : « Up 2 hours (healthy) ».
    pub status: String,
    /// Les ports publiés, resserrés : « 8080:80 ».
    pub ports: String,
    pub project: Option<String>,
    /// Dossier d'où le projet compose a été lancé.
    pub workdir: Option<String>,
}

impl Container {
    /// En marche, au sens où il y a quelque chose à arrêter.
    pub fn is_up(&self) -> bool {
        matches!(self.state, State::Running | State::Paused | State::Restarting)
    }

    /// Mal fini, ou mal en point : sorti avec une erreur, mort, ou en mauvaise santé.
    pub fn is_failing(&self) -> bool {
        match self.state {
            State::Dead => true,
            State::Exited => !self.status.starts_with("Exited (0)"),
            _ => self.status.contains("(unhealthy)"),
        }
    }

    /// Les douze premiers caractères de l'identifiant, comme docker les montre.
    pub fn short_id(&self) -> &str {
        self.id.get(..12).unwrap_or(&self.id)
    }

    /// Son nom sous l'en-tête de son projet : le préfixe du projet n'y dit plus rien.
    pub fn short_name(&self) -> &str {
        let Some(project) = &self.project else { return &self.name };
        match self.name.strip_prefix(project.as_str()).and_then(|rest| rest.strip_prefix(['-', '_'])) {
            Some(rest) if !rest.is_empty() => rest,
            _ => &self.name,
        }
    }

    /// Adresse du premier port publié, pour l'ouvrir dans un navigateur.
    pub fn url(&self) -> Option<String> {
        let port = self.ports.split(", ").next()?.split(':').next().filter(|port| !port.is_empty())?;
        let port = port.split('-').next()?;
        port.parse::<u16>().ok().map(|port| format!("http://localhost:{port}"))
    }
}

/// Consommation d'un container en marche, telle que `docker stats` l'écrit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stat {
    pub cpu: f32,
    /// Mémoire, en octets.
    pub mem: f64,
}

/// Lit la sortie de `docker ps`. Une ligne qui n'a pas la forme attendue est
/// écartée plutôt que de faire tomber la liste.
pub fn parse_ps(output: &str) -> Vec<Container> {
    let mut containers: Vec<Container> = output.lines().filter_map(parse_container).collect();
    containers.sort_by_key(|container| container.name.to_lowercase());
    containers
}

fn parse_container(line: &str) -> Option<Container> {
    let fields: Vec<&str> = line.split(TAB).collect();
    let [id, names, image, state, status, ports, project, workdir] = fields[..] else { return None };
    let filled = |text: &str| Some(text.trim()).filter(|text| !text.is_empty()).map(str::to_string);
    let state = match state {
        "running" => State::Running,
        "paused" => State::Paused,
        "restarting" => State::Restarting,
        "created" => State::Created,
        "dead" => State::Dead,
        _ => State::Exited,
    };
    Some(Container {
        id: id.to_string(),
        // Un container relié à d'autres porte plusieurs noms : le sien vient en premier.
        name: names.split(',').next().unwrap_or(names).to_string(),
        image: image.to_string(),
        state,
        status: status.to_string(),
        ports: published(ports),
        project: filled(project),
        workdir: filled(workdir),
    })
}

/// Resserre les ports de docker : « 0.0.0.0:8080->80/tcp, :::8080->80/tcp,
/// 5432/tcp » devient « 8080:80 ». Seuls les ports publiés sont gardés, une fois
/// chacun, et le protocole n'est dit que s'il n'est pas tcp.
pub fn published(ports: &str) -> String {
    let mut seen: Vec<String> = Vec::new();
    for entry in ports.split(',').map(str::trim) {
        let Some((host, inside)) = entry.split_once("->") else { continue };
        let host = host.rsplit(':').next().unwrap_or(host);
        let inside = inside.strip_suffix("/tcp").unwrap_or(inside);
        let text = if host == inside { host.to_string() } else { format!("{host}:{inside}") };
        if !seen.contains(&text) {
            seen.push(text);
        }
    }
    seen.join(", ")
}

/// Lit la sortie de `docker stats`, par nom de container.
pub fn parse_stats(output: &str) -> HashMap<String, Stat> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(TAB);
            let (name, cpu, mem) = (fields.next()?, fields.next()?, fields.next()?);
            let cpu = cpu.trim().trim_end_matches('%').parse().ok()?;
            let mem = bytes(mem.split('/').next()?.trim())?;
            Some((name.to_string(), Stat { cpu, mem }))
        })
        .collect()
}

/// Lit une taille telle que docker l'écrit : « 12.5MiB », « 1.2GiB », « 300kB ».
fn bytes(text: &str) -> Option<f64> {
    let digits = text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len());
    let value: f64 = text[..digits].parse().ok()?;
    let unit = match text[digits..].trim() {
        "B" | "" => 1.0,
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some(value * unit)
}

/// Écrit une taille en mémoire, courte : « 12 MB », « 1.2 GB ».
pub fn human(bytes: f64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    match bytes {
        b if b >= 1024.0 * MIB => format!("{:.1} GB", b / (1024.0 * MIB)),
        b if b >= 10.0 * MIB => format!("{:.0} MB", b / MIB),
        b if b >= MIB => format!("{:.1} MB", b / MIB),
        b => format!("{:.0} kB", b / 1024.0),
    }
}

/// Ce qu'une ligne désigne, et ce sur quoi une action porte.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    /// Un container, par son nom.
    Container(String),
    /// Un projet compose : tous ses containers.
    Project(String),
}

impl Target {
    pub fn name(&self) -> &str {
        match self {
            Target::Container(name) | Target::Project(name) => name,
        }
    }
}

/// Une ligne de la liste.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// L'en-tête d'un projet compose.
    Group { project: String, total: usize, up: usize, folded: bool },
    /// Un container : son rang dans la liste lue, et s'il est sous un en-tête.
    Item { index: usize, nested: bool },
}

/// Ce qui règle la liste.
#[derive(Clone, Debug)]
pub struct View {
    /// Les containers d'un projet compose sont rangés sous son en-tête.
    pub grouped: bool,
    /// Les containers arrêtés sont montrés aussi.
    pub stopped: bool,
    /// Projets repliés derrière leur en-tête.
    pub folded: HashSet<String>,
}

impl Default for View {
    fn default() -> Self {
        View { grouped: true, stopped: true, folded: HashSet::new() }
    }
}

/// Les lignes de la liste. Regroupée : les projets compose d'abord, dans
/// l'ordre de leur nom, chacun sous son en-tête, puis les containers seuls. Un
/// en-tête compte tous les containers de son projet, montrés ou non.
pub fn rows(containers: &[Container], view: &View) -> Vec<Row> {
    let shown = |c: &Container| view.stopped || c.is_up();
    let item = |nested: bool| move |index: usize| Row::Item { index, nested };
    if !view.grouped {
        return (0..containers.len()).filter(|&i| shown(&containers[i])).map(item(false)).collect();
    }
    let mut projects: Vec<&str> = containers.iter().filter_map(|c| c.project.as_deref()).collect();
    projects.sort_by_key(|name| name.to_lowercase());
    projects.dedup();
    let mut rows = Vec::new();
    for project in projects {
        let members: Vec<usize> = (0..containers.len()).filter(|&i| containers[i].project.as_deref() == Some(project)).collect();
        let visible: Vec<usize> = members.iter().copied().filter(|&i| shown(&containers[i])).collect();
        // Un projet dont rien n'est à montrer ne garde pas son en-tête.
        if visible.is_empty() {
            continue;
        }
        let folded = view.folded.contains(project);
        let up = members.iter().filter(|&&i| containers[i].is_up()).count();
        rows.push(Row::Group { project: project.to_string(), total: members.len(), up, folded });
        if !folded {
            rows.extend(visible.into_iter().map(item(true)));
        }
    }
    rows.extend((0..containers.len()).filter(|&i| containers[i].project.is_none() && shown(&containers[i])).map(item(false)));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_are_tightened() {
        assert_eq!(published("0.0.0.0:8080->80/tcp, :::8080->80/tcp, 5432/tcp"), "8080:80");
        assert_eq!(published("0.0.0.0:5432->5432/tcp, 0.0.0.0:53->53/udp"), "5432, 53:53/udp");
        assert_eq!(published("0.0.0.0:8000-8001->8000-8001/tcp"), "8000-8001");
        assert_eq!(published(""), "");
    }

    #[test]
    fn sizes_are_read_and_written() {
        assert_eq!(bytes("12.5MiB"), Some(12.5 * 1024.0 * 1024.0));
        assert_eq!(bytes("300kB"), Some(300_000.0));
        assert_eq!(bytes("lots"), None);
        assert_eq!(human(12.5 * 1024.0 * 1024.0), "12 MB");
        assert_eq!(human(1.5 * 1024.0 * 1024.0 * 1024.0), "1.5 GB");
        let stats = parse_stats("web\t1.25%\t12.5MiB / 7.6GiB\nbroken line\n");
        assert_eq!(stats.len(), 1);
        assert_eq!(stats["web"].cpu, 1.25);
    }

    #[test]
    fn a_line_of_docker_ps_is_read() {
        let line = "0123456789abcdef\tshop-web-1,other/alias\tnginx:1.27\trunning\tUp 2 hours (healthy)\t0.0.0.0:8080->80/tcp\tshop\t/srv/shop";
        let container = &parse_ps(line)[0];
        assert_eq!((container.name.as_str(), container.short_name(), container.short_id()), ("shop-web-1", "web-1", "0123456789ab"));
        assert_eq!((container.state, container.project.as_deref()), (State::Running, Some("shop")));
        assert_eq!(container.url().as_deref(), Some("http://localhost:8080"));
        assert!(!container.is_failing());
        assert!(parse_ps("not a container").is_empty());
    }
}
