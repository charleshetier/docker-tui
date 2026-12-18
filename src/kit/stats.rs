//! Consommation des containers : ce que `docker stats` en dit à chaque lecture,
//! et l'histoire qu'on en garde pour en tracer les courbes.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// Séparateur des champs demandés à `docker stats` : aucun nom n'en contient.
const TAB: char = '\t';

/// Durée de l'histoire gardée : les mesures plus anciennes s'en vont.
pub const KEEP: Duration = Duration::from_secs(3600);

/// Champs demandés à `docker stats`, dans l'ordre où `parse` les lit. Tout
/// docker connaît les trois premiers ; les suivants, podman ne les nomme pas
/// tous ainsi : `full` faux, on s'en tient aux premiers.
const FIELDS: [&str; 6] = ["{{.Name}}", "{{.CPUPerc}}", "{{.MemUsage}}", "{{.NetIO}}", "{{.BlockIO}}", "{{.PIDs}}"];

/// Arguments de la lecture de la consommation de chaque container en marche.
pub fn args(full: bool) -> Vec<String> {
    let format = FIELDS[..if full { FIELDS.len() } else { 3 }].join(&TAB.to_string());
    ["stats", "--no-stream", "--format", &format].map(String::from).to_vec()
}

/// Consommation d'un container en marche, telle que `docker stats` l'écrit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stat {
    /// Processeur, en pour cent d'un cœur.
    pub cpu: f64,
    /// Mémoire, en octets.
    pub mem: f64,
    /// Mémoire qu'il peut prendre au plus : sans limite posée, celle de la machine.
    pub limit: Option<f64>,
    /// Octets reçus du réseau et envoyés, depuis son démarrage.
    pub net: Option<(f64, f64)>,
    /// Octets lus sur disque et écrits, depuis son démarrage.
    pub disk: Option<(f64, f64)>,
    /// Processus et fils d'exécution.
    pub pids: Option<f64>,
}

/// Lit la sortie de `docker stats`, par nom de container. Une ligne qui n'a
/// pas la forme attendue est écartée ; un champ qui manque ou ne se lit pas
/// manque à la lecture, sans l'écarter.
pub fn parse(output: &str) -> HashMap<String, Stat> {
    // « 1.2kB / 648B » : ce qui est entré, ce qui est sorti.
    let both = |text: &str| -> Option<(f64, f64)> {
        let (left, right) = text.split_once('/')?;
        Some((bytes(left.trim())?, bytes(right.trim())?))
    };
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(TAB);
            let (name, cpu, mem) = (fields.next()?, fields.next()?, fields.next()?);
            let cpu = cpu.trim().trim_end_matches('%').parse().ok()?;
            let mut sides = mem.split('/').map(|side| bytes(side.trim()));
            let (mem, limit) = (sides.next()??, sides.next().flatten());
            let (net, disk) = (fields.next().and_then(both), fields.next().and_then(both));
            let pids = fields.next().and_then(|pids| pids.trim().parse().ok());
            Some((name.to_string(), Stat { cpu, mem, limit, net, disk, pids }))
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
        "TB" => 1e12,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some(value * unit)
}

/// Écrit une taille, courte : « 12 MB », « 1.2 GB ».
pub fn human(bytes: f64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    match bytes {
        b if b >= 1024.0 * MIB => format!("{:.1} GB", b / (1024.0 * MIB)),
        b if b >= 10.0 * MIB => format!("{:.0} MB", b / MIB),
        b if b >= MIB => format!("{:.1} MB", b / MIB),
        b if b >= 1024.0 => format!("{:.0} kB", b / 1024.0),
        b => format!("{b:.0} B"),
    }
}

/// Une mesure dans l'histoire d'un container. Docker compte ce qui passe par
/// le réseau et le disque depuis le démarrage : les débits se tirent de deux
/// lectures qui se suivent.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub cpu: f64,
    pub mem: f64,
    /// Octets reçus et envoyés, par seconde.
    pub net: Option<(f64, f64)>,
    /// Octets lus et écrits, par seconde.
    pub disk: Option<(f64, f64)>,
    pub pids: Option<f64>,
}

/// L'histoire de la consommation de tous les containers : une mesure par
/// lecture, les mêmes instants pour tous. Elle se remplit dès le lancement de
/// l'outil, que le détail d'un container soit ouvert ou non.
#[derive(Default)]
pub struct History {
    /// L'instant de chaque lecture, de la plus ancienne à la dernière.
    times: VecDeque<Instant>,
    /// Les mesures de chaque container, une par lecture : un blanc là où il
    /// n'était pas en marche.
    tracks: HashMap<String, VecDeque<Option<Point>>>,
    /// La dernière lecture.
    last: HashMap<String, Stat>,
}

impl History {
    /// Ajoute une lecture, faite à l'instant `at`.
    pub fn push(&mut self, at: Instant, stats: HashMap<String, Stat>) {
        let lapse = self.times.back().map(|&before| at.saturating_duration_since(before).as_secs_f64()).filter(|&lapse| lapse > 0.0);
        let count = self.times.len();
        for (name, stat) in &stats {
            // Un compteur qui recule est celui d'un container reparti de zéro :
            // il n'y a pas de débit à en tirer.
            let rate = |now: Option<(f64, f64)>, before: Option<(f64, f64)>| {
                let ((now_in, now_out), (in_before, out_before), lapse) = (now?, before?, lapse?);
                (now_in >= in_before && now_out >= out_before).then(|| ((now_in - in_before) / lapse, (now_out - out_before) / lapse))
            };
            let before = self.last.get(name);
            let point = Point {
                cpu: stat.cpu,
                mem: stat.mem,
                net: rate(stat.net, before.and_then(|before| before.net)),
                disk: rate(stat.disk, before.and_then(|before| before.disk)),
                pids: stat.pids,
            };
            self.tracks.entry(name.clone()).or_insert_with(|| std::iter::repeat_n(None, count).collect()).push_back(Some(point));
        }
        self.times.push_back(at);
        for track in self.tracks.values_mut().filter(|track| track.len() <= count) {
            track.push_back(None);
        }
        self.last = stats;
        while self.times.front().is_some_and(|&first| at.saturating_duration_since(first) > KEEP) {
            self.times.pop_front();
            for track in self.tracks.values_mut() {
                track.pop_front();
            }
        }
        // Un container qui n'a plus aucune mesure n'a plus d'histoire.
        self.tracks.retain(|_, track| track.iter().any(Option::is_some));
    }

    /// Ce que la dernière lecture dit d'un container ; rien s'il n'y était pas.
    pub fn latest(&self, name: &str) -> Option<&Stat> {
        self.last.get(name)
    }

    /// Les mesures des dernières `span`, comptées depuis la dernière lecture.
    pub fn window(&self, span: Duration) -> Window<'_> {
        let Some(&end) = self.times.back() else { return Window { history: self, from: 0, xs: Vec::new() } };
        let from = self.times.partition_point(|&at| end.saturating_duration_since(at) > span);
        let xs = self.times.range(from..).map(|&at| 1.0 - end.saturating_duration_since(at).as_secs_f64() / span.as_secs_f64()).collect();
        Window { history: self, from, xs }
    }
}

/// Une fenêtre sur l'histoire : ses dernières mesures.
pub struct Window<'a> {
    history: &'a History,
    from: usize,
    /// La place de chaque mesure sur l'axe du temps : 0 au début de la
    /// fenêtre, 1 à la dernière lecture.
    pub xs: Vec<f64>,
}

impl Window<'_> {
    /// Une grandeur d'un container, mesure par mesure : un blanc là où il
    /// n'était pas en marche, ou là où docker ne l'a pas donnée.
    pub fn values(&self, name: &str, pick: impl Fn(&Point) -> Option<f64>) -> Vec<Option<f64>> {
        match self.history.tracks.get(name) {
            Some(track) => track.range(self.from..).map(|point| point.as_ref().and_then(&pick)).collect(),
            None => vec![None; self.xs.len()],
        }
    }
}

/// Ajoute des grandeurs mesure par mesure : la somme de celles qui sont
/// connues, un blanc là où aucune ne l'est.
pub fn sum(tracks: &[Vec<Option<f64>>]) -> Vec<Option<f64>> {
    let count = tracks.iter().map(Vec::len).max().unwrap_or(0);
    (0..count).map(|at| tracks.iter().filter_map(|track| track.get(at).copied().flatten()).reduce(|sum, value| sum + value)).collect()
}

/// Ce qu'on retient d'une grandeur sur une fenêtre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    /// Ce qu'elle vaut à la dernière lecture ; rien si elle n'y est pas.
    pub now: Option<f64>,
    pub max: f64,
    pub avg: f64,
}

/// Résume une grandeur ; rien si elle n'a aucune mesure.
pub fn summary(values: &[Option<f64>]) -> Option<Summary> {
    let known: Vec<f64> = values.iter().copied().flatten().collect();
    let max = known.iter().copied().reduce(f64::max)?;
    Some(Summary { now: values.last().copied().flatten(), max, avg: known.iter().sum::<f64>() / known.len() as f64 })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: f64 = 1024.0 * 1024.0;

    fn reading(lines: &str) -> HashMap<String, Stat> {
        parse(lines)
    }

    #[test]
    fn sizes_are_read_and_written() {
        assert_eq!(bytes("12.5MiB"), Some(12.5 * MIB));
        assert_eq!(bytes("300kB"), Some(300_000.0));
        assert_eq!(bytes("lots"), None);
        assert_eq!(human(12.5 * MIB), "12 MB");
        assert_eq!(human(1.5 * 1024.0 * MIB), "1.5 GB");
        assert_eq!(human(300.0), "300 B");
    }

    #[test]
    fn a_line_of_docker_stats_is_read() {
        let stats = parse("web\t1.25%\t12.5MiB / 7.6GiB\t1.2kB / 648B\t0B / 4MB\t5\nbroken line\n");
        assert_eq!(stats.len(), 1);
        let web = &stats["web"];
        assert_eq!((web.cpu, web.mem, web.limit), (1.25, 12.5 * MIB, Some(7.6 * 1024.0 * MIB)));
        assert_eq!((web.net, web.disk, web.pids), (Some((1200.0, 648.0)), Some((0.0, 4e6)), Some(5.0)));
    }

    #[test]
    fn a_docker_that_says_less_is_read_of_what_it_says() {
        // Les trois premiers champs seuls, comme on les demande à podman.
        assert_eq!(args(false).last().unwrap().split(TAB).count(), 3);
        let stats = parse("web\t1.25%\t12.5MiB / 7.6GiB\n");
        assert_eq!(stats["web"], Stat { cpu: 1.25, mem: 12.5 * MIB, limit: Some(7.6 * 1024.0 * MIB), ..Stat::default() });
        // Docker n'a pas encore mesuré : des tirets à la place des valeurs.
        assert!(parse("web\t--\t-- / --\t--\t--\t--\n").is_empty());
    }

    #[test]
    fn rates_come_from_two_readings_in_a_row() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut history = History::default();
        history.push(at(0), reading("web\t1%\t10MiB / 1GiB\t1000B / 0B\t0B / 0B\t2\n"));
        history.push(at(2), reading("web\t3%\t20MiB / 1GiB\t5000B / 600B\t0B / 2MB\t4\n"));
        let window = history.window(Duration::from_secs(60));
        assert_eq!(window.values("web", |point| Some(point.cpu)), [Some(1.0), Some(3.0)]);
        // Le premier débit attend une seconde lecture.
        assert_eq!(window.values("web", |point| point.net.map(|(received, _)| received)), [None, Some(2000.0)]);
        assert_eq!(window.values("web", |point| point.net.map(|(_, sent)| sent)), [None, Some(300.0)]);
        assert_eq!(window.values("web", |point| point.disk.map(|(_, written)| written)), [None, Some(1e6)]);
        assert_eq!(history.latest("web").map(|stat| stat.mem), Some(20.0 * MIB));

        // Reparti, le container compte de nouveau depuis zéro : pas de débit négatif.
        history.push(at(4), reading("web\t0%\t5MiB / 1GiB\t100B / 0B\t0B / 0B\t1\n"));
        let window = history.window(Duration::from_secs(60));
        assert_eq!(window.values("web", |point| point.net.map(|(received, _)| received)), [None, Some(2000.0), None]);
    }

    #[test]
    fn a_container_that_stops_leaves_a_gap() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut history = History::default();
        history.push(at(0), reading("web\t1%\t10MiB / 1GiB\n"));
        history.push(at(1), reading("web\t2%\t10MiB / 1GiB\ndb\t9%\t50MiB / 1GiB\n"));
        history.push(at(2), reading("db\t7%\t50MiB / 1GiB\n"));
        let window = history.window(Duration::from_secs(60));
        let cpu = |name: &str| window.values(name, |point| Some(point.cpu));
        // Chacun a une mesure par lecture, même arrivé en cours de route.
        assert_eq!((cpu("web"), cpu("db")), (vec![Some(1.0), Some(2.0), None], vec![None, Some(9.0), Some(7.0)]));
        assert_eq!(cpu("unknown"), [None, None, None]);
        assert_eq!(history.latest("web"), None);
        assert_eq!(sum(&[cpu("web"), cpu("db")]), [Some(1.0), Some(11.0), Some(7.0)]);
        assert_eq!(summary(&cpu("web")), Some(Summary { now: None, max: 2.0, avg: 1.5 }));
        assert_eq!(summary(&cpu("unknown")), None);
    }

    #[test]
    fn a_window_keeps_the_last_measures_and_the_history_forgets_the_oldest() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut history = History::default();
        for second in [0, 30, 60, 90, 120] {
            history.push(at(second), reading("web\t1%\t10MiB / 1GiB\n"));
        }
        // Une minute : la dernière lecture, et celles des soixante secondes d'avant.
        assert_eq!(history.window(Duration::from_secs(60)).xs, [0.0, 0.5, 1.0]);
        assert_eq!(history.window(Duration::from_secs(600)).xs.len(), 5);
        // Passé une heure, les premières mesures s'en vont, et le container
        // qui n'en a plus d'autres avec elles.
        history.push(at(120 + 3600), reading("db\t1%\t10MiB / 1GiB\n"));
        assert_eq!(history.window(KEEP).xs, [0.0, 1.0]);
        history.push(at(121 + 3600), reading("db\t1%\t10MiB / 1GiB\n"));
        assert_eq!(history.window(KEEP).values("web", |point| Some(point.cpu)), [None, None]);
        assert!(!history.tracks.contains_key("web"));
    }
}
