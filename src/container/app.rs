//! État de `dockercontainer` : la liste des containers, le détail ouvert, et
//! ce que chaque action en fait. Rien ici ne lit le clavier ni ne dessine.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Style};

use crate::container::model::{self, Container, Row, State, Target, View};
use crate::container::ui;
use crate::kit::ansi::{self, Styled};
use crate::kit::docker::{Chunk, Docker, Step, Stream};
use crate::kit::find::Needle;
use crate::kit::notice::{Clipboard, Flash};
use crate::kit::pager::Pager;
use crate::kit::pty::{Output, Term};
use crate::kit::stats::{self, History, Stat};

/// Lignes de logs lues à l'ouverture, puis gardées au plus.
const LOG_TAIL: &str = "1000";
const LOG_CAP: usize = 20_000;

/// Délai entre deux lectures de la liste des containers.
const POLL: Duration = Duration::from_secs(2);

/// Délai le plus court entre deux lectures de la consommation.
const PACE: Duration = Duration::from_secs(1);

/// Ce que les courbes de consommation montrent du passé : la durée, en
/// secondes, et comment elle se dit. `-` et `+` vont de l'une à l'autre.
pub const SPANS: [(u64, &str); 4] = [(60, "1 min"), (300, "5 min"), (900, "15 min"), (3600, "1 h")];

/// Durée d'une image de l'indicateur d'action en cours.
const SPIN: Duration = Duration::from_millis(100);

/// Messages de fond traités par tour de boucle : un container bavard ne doit
/// pas geler l'écran.
const BATCH: usize = 5000;

/// Le shell ouvert dans un container : bash s'il y est, sh sinon.
const SHELL: &str = "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi";

/// Onglet du détail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Logs,
    Terminal,
    Inspect,
    /// Sa consommation, en courbes.
    Stats,
}

/// Ce qu'on fait à un container, comme les boutons de Docker Desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    /// L'arrête s'il tourne, le démarre sinon.
    Toggle,
    Restart,
    /// Le met en pause, ou l'en sort.
    Pause,
    Remove { force: bool, volumes: bool },
}

/// Sous-menu d'une touche à deux temps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    Copy,
    Delete,
    View,
}

/// Une action prête à partir, et ce qu'on en dit.
#[derive(Clone, Debug, PartialEq)]
pub struct Planned {
    /// Les commandes docker qui la font, dans l'ordre.
    pub steps: Vec<Step>,
    /// Containers concernés : ils portent l'indicateur tant qu'elle tourne.
    pub names: Vec<String>,
    /// « Stopping », affiché en attendant.
    pub doing: &'static str,
    /// « Stopped web-1 », affiché une fois faite.
    pub done: String,
}

/// Ce qui attend une suite au clavier.
pub enum Prompt {
    /// La saisie d'une recherche.
    Find { query: String },
    Menu(Menu),
    /// Une action sans retour attend son accord.
    Confirm { text: String, planned: Planned },
}

pub enum Action {
    Quit,
    /// Referme ce qui est ouvert ; `quit` : quitte quand il n'y a plus rien à refermer.
    Back { quit: bool },
    Move(isize),
    /// Une part de page : 1 pour une page, 2 pour une demie.
    Page(isize, usize),
    Top,
    Bottom,
    Open,
    OpenTab(Tab),
    Horizontal(isize),
    ToggleWrap,
    Find,
    Step(isize),
    /// Le voisin, un niveau au-dessus : le container voisin sans quitter le
    /// détail, ou depuis la liste le projet compose voisin.
    Sibling(isize),
    Refresh,
    Menu(Menu),
    Pick,
    ToggleFold,
    ExpandAll,
    Run(Verb),
    Browse,
    ToggleHelp,
    GoLevel(u8),
    /// Rend le clavier au shell du terminal intégré.
    Type,
    /// Le reprend.
    Untype,
    PromptKey(char),
    PromptBackspace,
    PromptSubmit,
    PromptCancel,
    /// Une touche pour le shell du terminal intégré.
    TermKey(KeyEvent),
    Paste(String),
    ClickRow(usize),
    ClickFold(String),
    ClickButton(Button, Target),
    /// Bouton enfoncé sur le texte du détail : une sélection y commence.
    SelectStart(Position),
    SelectDrag(Position),
    /// Bouton relâché : ce qui est sélectionné est copié.
    SelectEnd,
    ScrollList(isize),
    ScrollDetail(isize),
    /// Les courbes de consommation montrent plus de passé (1), ou moins (-1).
    Zoom(isize),
}

/// Bouton d'action, sur une ligne ou dans l'en-tête du détail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Do(Verb),
    Open(Tab),
}

/// Ce qui arrive des fils de fond.
pub enum Msg {
    Snapshot(Result<Vec<Container>, String>),
    /// La consommation de chaque container en marche, lue à l'instant `at`.
    Stats { at: Instant, stats: HashMap<String, Stat> },
    Log { run: u64, text: String },
    LogEnd { run: u64 },
    Inspect { run: u64, result: Result<String, String> },
    Done { planned: Planned, result: Result<(), String> },
    Term { name: String, run: u64, output: Output },
}

/// Zones cliquables du dernier rendu.
#[derive(Default)]
pub struct HitMap {
    pub list: Rect,
    /// La ligne de la liste montrée sur chaque rangée.
    pub list_rows: Vec<usize>,
    pub folds: Vec<(Rect, String)>,
    pub buttons: Vec<(Rect, Button, Target)>,
    pub tabs: Vec<(Rect, Tab)>,
    /// Corps du détail.
    pub body: Rect,
}

/// Le détail ouvert : un container, ou un projet compose entier.
pub struct Detail {
    pub target: Target,
    pub tab: Tab,
    pub logs: Pager,
    /// L'inspection, une fois lue ; elle l'est à la première ouverture de l'onglet.
    pub inspect: Option<Pager>,
    /// L'inspection a été demandée : elle ne l'est pas deux fois.
    inspect_asked: bool,
    stream: Option<Stream>,
    /// Numéro de la lecture en cours : ce qui vient d'une lecture passée est ignoré.
    run: u64,
    /// Identifiant du container lu : il change quand compose le recrée.
    id: String,
    /// Le container tournait quand la lecture des logs a commencé.
    up_at_start: bool,
    started: Instant,
    /// La lecture des logs s'est terminée, au bout de ce temps.
    pub ended: Option<Duration>,
}

impl Detail {
    /// Le texte de l'onglet courant, s'il en montre un : c'est lui qu'on fait
    /// défiler, où l'on cherche et où l'on sélectionne.
    pub fn text(&self) -> Option<&Pager> {
        match self.tab {
            Tab::Logs => Some(&self.logs),
            Tab::Inspect => self.inspect.as_ref(),
            Tab::Terminal | Tab::Stats => None,
        }
    }
}

/// Un shell ouvert dans un container. Il vit jusqu'à la fin de l'outil : on le
/// retrouve en revenant sur son container.
pub struct Session {
    pub term: Term,
    run: u64,
}

pub struct App {
    docker: Docker,
    pub plain: bool,
    pub containers: Vec<Container>,
    /// La consommation de chaque container, lecture après lecture.
    pub history: History,
    /// Ce que les courbes en montrent : un rang de `SPANS`.
    pub span: usize,
    pub view: View,
    pub rows: Vec<Row>,
    pub cursor: usize,
    /// Première ligne montrée de la liste.
    pub list_top: usize,
    /// Le curseur a bougé : la liste défile pour le montrer.
    pub reveal: bool,
    /// Sélection de lignes (`V`) : celle d'où l'on est parti.
    pub anchor: Option<usize>,
    /// Recherche gardée dans la liste.
    pub list_find: Option<(String, Needle)>,
    pub detail: Option<Detail>,
    pub terms: HashMap<String, Session>,
    /// Le clavier est au shell du terminal intégré.
    pub typing: bool,
    /// Une sélection à la souris est en cours dans le texte du détail.
    pub selecting: bool,
    /// `Ctrl+\` vient d'être tapé dans le terminal : `Ctrl+N` rend le clavier.
    leader: bool,
    /// Containers sur lesquels une action tourne, et ce qu'elle fait.
    pub pending: HashMap<String, &'static str>,
    pub prompt: Option<Prompt>,
    pub help: bool,
    /// Première ligne montrée du panneau des raccourcis, quand il défile.
    pub help_top: usize,
    pub wrap: bool,
    /// Les logs portent l'heure de chaque ligne.
    pub timestamps: bool,
    /// La liste a été lue au moins une fois.
    pub loaded: bool,
    /// Docker ne répond pas : ce qu'il en dit.
    pub error: Option<String>,
    flash: Flash,
    pub clipboard: Clipboard,
    pub should_quit: bool,
    pub hit: HitMap,
    /// Taille de l'écran au dernier rendu.
    pub screen: Rect,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    /// Demande une lecture de la liste sans attendre la prochaine.
    poke: Option<Sender<()>>,
    runs: u64,
    born: Instant,
    spun: usize,
    /// Rien n'est lancé : les commandes sont notées dans `ran`. Pour les tests.
    pub dry: bool,
    pub ran: Vec<Vec<String>>,
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| arg.to_string()).collect()
}

impl App {
    pub fn new(docker: Docker, plain: bool) -> App {
        let (tx, rx) = mpsc::channel();
        App {
            docker,
            plain,
            containers: Vec::new(),
            history: History::default(),
            span: 1,
            view: View::default(),
            rows: Vec::new(),
            cursor: 0,
            list_top: 0,
            reveal: true,
            anchor: None,
            list_find: None,
            detail: None,
            terms: HashMap::new(),
            typing: false,
            selecting: false,
            leader: false,
            pending: HashMap::new(),
            prompt: None,
            help: false,
            help_top: 0,
            wrap: false,
            timestamps: false,
            loaded: false,
            error: None,
            flash: Flash::default(),
            clipboard: Clipboard::default(),
            should_quit: false,
            hit: HitMap::default(),
            screen: Rect::new(0, 0, 120, 40),
            tx,
            rx,
            poke: None,
            runs: 0,
            born: Instant::now(),
            spun: 0,
            dry: false,
            ran: Vec::new(),
        }
    }

    /// Lit la liste une fois, sans fil de fond : pour l'afficher en texte.
    pub fn read_once(&mut self) -> Result<(), String> {
        let output = self.docker.output(&model::ps_args())?;
        self.take(Msg::Snapshot(Ok(model::parse_ps(&output))));
        Ok(())
    }

    /// Lance les lectures de fond : la liste des containers, relue à
    /// intervalle et sur demande, et leur consommation.
    pub fn watch(&mut self) {
        let (poke, poked) = mpsc::channel();
        self.poke = Some(poke);
        let (docker, tx) = (self.docker.clone(), self.tx.clone());
        thread::spawn(move || {
            loop {
                let snapshot = docker.output(&model::ps_args()).map(|output| model::parse_ps(&output));
                if tx.send(Msg::Snapshot(snapshot)).is_err() {
                    return;
                }
                if poked.recv_timeout(POLL) == Err(RecvTimeoutError::Disconnected) {
                    return;
                }
                // Plusieurs demandes en attente n'en font qu'une.
                while poked.try_recv().is_ok() {}
            }
        });
        let (docker, tx) = (self.docker.clone(), self.tx.clone());
        thread::spawn(move || {
            // Tous les champs d'abord. Un docker qui ne les connaît pas tous
            // (podman) refuse la commande : il n'est plus lu que des premiers.
            let mut full = true;
            loop {
                // La commande prend elle-même une seconde ou deux : elle mesure.
                // Relancée aussitôt finie, elle donne aux courbes un point
                // toutes les deux secondes environ.
                let began = Instant::now();
                let mut read = docker.output(&stats::args(full));
                if full
                    && read.is_err()
                    && let Ok(short) = docker.output(&stats::args(false))
                {
                    (full, read) = (false, Ok(short));
                }
                let stats = read.map(|output| stats::parse(&output)).unwrap_or_default();
                if tx.send(Msg::Stats { at: Instant::now(), stats }).is_err() {
                    return;
                }
                thread::sleep(PACE.saturating_sub(began.elapsed()));
            }
        });
    }

    pub fn flash(&self) -> Option<(&str, bool)> {
        self.flash.shown()
    }

    /// Image courante de l'indicateur d'action en cours.
    pub fn spin(&self) -> usize {
        (self.born.elapsed().as_millis() / SPIN.as_millis()) as usize
    }

    /// Avance le travail de fond ; vrai s'il y a quelque chose à redessiner.
    pub fn tick(&mut self) -> bool {
        let mut dirty = self.flash.expire();
        for _ in 0..BATCH {
            let Ok(msg) = self.rx.try_recv() else { break };
            self.take(msg);
            dirty = true;
        }
        // L'indicateur tourne tant qu'une action est en cours.
        if !self.pending.is_empty() && self.spin() != self.spun {
            self.spun = self.spin();
            dirty = true;
        }
        dirty
    }

    pub fn busy(&self) -> bool {
        // Docker parle sans qu'on lui demande rien : la boucle reste à l'écoute.
        self.poke.is_some() || self.flash.is_shown()
    }

    /// Reçoit ce qu'un fil de fond a lu.
    pub fn take(&mut self, msg: Msg) {
        match msg {
            Msg::Snapshot(Ok(containers)) => {
                (self.loaded, self.error) = (true, None);
                if containers != self.containers {
                    let at = self.cursor_target();
                    self.containers = containers;
                    self.rebuild(at);
                    self.resync();
                    self.follow_target();
                }
            }
            Msg::Snapshot(Err(err)) => {
                (self.loaded, self.error) = (true, Some(err));
                self.containers.clear();
                self.rebuild(None);
            }
            Msg::Stats { at, stats } => self.history.push(at, stats),
            Msg::Log { run, text } => {
                if let Some(detail) = self.detail.as_mut().filter(|detail| detail.run == run) {
                    let merged = matches!(detail.target, Target::Project(_));
                    detail.logs.push(log_line(&text, merged));
                }
            }
            Msg::LogEnd { run } => {
                if let Some(detail) = self.detail.as_mut().filter(|detail| detail.run == run) {
                    detail.ended = Some(detail.started.elapsed());
                    detail.stream = None;
                }
            }
            Msg::Inspect { run, result } => {
                if let Some(detail) = self.detail.as_mut().filter(|detail| detail.run == run) {
                    let mut pager = Pager::new(usize::MAX, false);
                    match result {
                        Ok(text) => text.lines().for_each(|line| pager.push(json_line(line))),
                        Err(err) => pager.push(Styled::plain(err, Style::new().fg(Color::LightRed))),
                    }
                    detail.inspect = Some(pager);
                }
            }
            Msg::Done { planned, result } => {
                for name in &planned.names {
                    self.pending.remove(name);
                }
                match result {
                    Ok(()) => self.flash.set(planned.done),
                    Err(err) => self.flash.error(err),
                }
                self.refresh();
            }
            Msg::Term { name, run, output } => {
                let Some(session) = self.terms.get_mut(&name).filter(|session| session.run == run) else { return };
                match output {
                    Output::Bytes(bytes) => session.term.feed(&bytes),
                    Output::End => {
                        session.term.exited = true;
                        // Le shell fermé, le clavier revient à l'outil.
                        if self.detail.as_ref().is_some_and(|detail| detail.target == Target::Container(name)) {
                            self.typing = false;
                        }
                    }
                }
            }
        }
    }

    /// Demande une lecture de la liste sans attendre la prochaine.
    fn refresh(&mut self) {
        if let Some(poke) = &self.poke {
            let _ = poke.send(());
        }
    }

    // ───── La liste ─────

    /// Refait les lignes ; le curseur reste sur ce qu'il désignait.
    fn rebuild(&mut self, at: Option<Target>) {
        let count = self.rows.len();
        self.rows = model::rows(&self.containers, &self.view);
        let found = at.and_then(|at| (0..self.rows.len()).find(|&row| self.row_target(row).as_ref() == Some(&at)));
        let cursor = found.unwrap_or(self.cursor).min(self.rows.len().saturating_sub(1));
        // La liste ne revient au curseur que s'il a changé de ligne : relue
        // toutes les deux secondes, elle ne doit pas défaire un défilement.
        self.reveal |= cursor != self.cursor;
        self.cursor = cursor;
        // Une sélection ne survit pas à une liste qui change de longueur.
        if self.rows.len() != count {
            self.anchor = None;
        }
    }

    pub fn container(&self, name: &str) -> Option<&Container> {
        self.containers.iter().find(|container| container.name == name)
    }

    /// Les containers d'une cible : lui-même, ou tous ceux de son projet.
    pub fn members(&self, target: &Target) -> Vec<&Container> {
        match target {
            Target::Container(name) => self.container(name).into_iter().collect(),
            Target::Project(project) => self.containers.iter().filter(|c| c.project.as_deref() == Some(project)).collect(),
        }
    }

    pub fn row_target(&self, row: usize) -> Option<Target> {
        match self.rows.get(row)? {
            Row::Group { project, .. } => Some(Target::Project(project.clone())),
            Row::Item { index, .. } => Some(Target::Container(self.containers.get(*index)?.name.clone())),
        }
    }

    pub fn cursor_target(&self) -> Option<Target> {
        self.row_target(self.cursor)
    }

    /// Lignes prises par la sélection, bornes comprises.
    pub fn selection(&self) -> Option<(usize, usize)> {
        self.anchor.map(|anchor| (anchor.min(self.cursor), anchor.max(self.cursor)))
    }

    /// Ce sur quoi une action porte : la sélection, sinon la ligne du curseur.
    fn targets(&self) -> Vec<Target> {
        let (from, to) = self.selection().unwrap_or((self.cursor, self.cursor));
        (from..=to).filter_map(|row| self.row_target(row)).collect()
    }

    /// Ce que la recherche de la liste regarde dans une ligne.
    pub fn haystack(&self, row: usize) -> String {
        match self.rows.get(row) {
            Some(Row::Group { project, .. }) => project.clone(),
            Some(Row::Item { index, .. }) => {
                let container = &self.containers[*index];
                format!("{} {}", container.name, container.image)
            }
            None => String::new(),
        }
    }

    fn move_cursor(&mut self, to: usize) {
        let to = to.min(self.rows.len().saturating_sub(1));
        if to != self.cursor || !self.reveal {
            (self.cursor, self.reveal) = (to, true);
            // Le détail ouvert suit le curseur.
            if self.detail.is_some() {
                self.open(None);
            }
        }
    }

    /// Va à la ligne suivante ou précédente qui contient la recherche ; faux
    /// s'il n'y en a aucune. `inclusive` : celle du curseur convient.
    fn list_step(&mut self, direction: isize, inclusive: bool) -> bool {
        let Some((_, needle)) = &self.list_find else { return false };
        let count = self.rows.len();
        if count == 0 || needle.is_empty() {
            return false;
        }
        // Un tour complet à partir du curseur, qui vient en dernier s'il ne convient pas d'emblée.
        let first = usize::from(!inclusive);
        let found = (first..first + count)
            .map(|offset| match direction < 0 {
                true => (self.cursor + count - offset % count) % count,
                false => (self.cursor + offset) % count,
            })
            .find(|&row| !needle.starts(&self.haystack(row)).is_empty());
        match found {
            Some(row) => {
                self.move_cursor(row);
                true
            }
            None => false,
        }
    }

    /// Le détail ouvert suit le curseur, que la liste a pu déplacer : son
    /// container n'est plus montré, ou n'existe plus.
    fn resync(&mut self) {
        let Some(detail) = &self.detail else { return };
        if self.cursor_target().as_ref() == Some(&detail.target) {
            return;
        }
        if self.members(&detail.target).is_empty() {
            let name = detail.target.name().to_string();
            self.close();
            self.flash.set(format!("{name} is gone"));
        } else if self.cursor_target().is_some() {
            self.open(None);
        } else {
            self.close();
        }
    }

    // ───── Le détail ─────

    /// Ouvre le détail de la ligne du curseur, ou y change d'onglet.
    fn open(&mut self, tab: Option<Tab>) {
        let Some(target) = self.cursor_target() else { return };
        let same = self.detail.as_ref().is_some_and(|detail| detail.target == target);
        if !same {
            // L'onglet reste le même en passant d'un container à son voisin.
            let kept = self.detail.as_ref().map_or(Tab::Logs, |detail| detail.tab);
            self.typing = false;
            self.detail = Some(Detail {
                target,
                tab: kept,
                logs: Pager::new(LOG_CAP, true),
                inspect: None,
                inspect_asked: false,
                stream: None,
                run: 0,
                id: String::new(),
                up_at_start: false,
                started: Instant::now(),
                ended: None,
            });
            self.read_logs();
        }
        let Some(detail) = &mut self.detail else { return };
        // Un projet a ses logs et sa consommation : on ne s'y connecte pas, on
        // ne l'inspecte pas.
        let project = matches!(detail.target, Target::Project(_));
        detail.tab = match tab.unwrap_or(detail.tab) {
            Tab::Terminal | Tab::Inspect if project => Tab::Logs,
            tab => tab,
        };
        if detail.tab != Tab::Terminal {
            self.typing = false;
        }
        if detail.tab == Tab::Inspect {
            self.read_inspect();
        }
    }

    fn close(&mut self) {
        self.detail = None;
        self.typing = false;
    }

    fn next_run(&mut self) -> u64 {
        self.runs += 1;
        self.runs
    }

    /// (Re)lance la lecture des logs du détail, depuis leur fin.
    fn read_logs(&mut self) {
        let run = self.next_run();
        let Some(target) = self.detail.as_ref().map(|detail| detail.target.clone()) else { return };
        let members = self.members(&target);
        let (id, up) = (members.first().map_or(String::new(), |c| c.id.clone()), members.iter().any(|c| c.is_up()));
        let mut args = match &target {
            Target::Container(name) => strings(&["logs", "--follow", "--tail", LOG_TAIL, name]),
            Target::Project(project) => strings(&["compose", "-p", project, "logs", "--follow", "--no-color", "--tail", LOG_TAIL]),
        };
        if self.timestamps {
            args.insert(args.len() - usize::from(matches!(target, Target::Container(_))), "--timestamps".to_string());
        }
        let stream = match self.dry {
            true => {
                self.ran.push(args);
                None
            }
            false => {
                let tx = self.tx.clone();
                let sink = move |chunk| {
                    let _ = tx.send(match chunk {
                        Chunk::Line(text) => Msg::Log { run, text },
                        Chunk::End => Msg::LogEnd { run },
                    });
                };
                match self.docker.stream(&args, sink) {
                    Ok(stream) => Some(stream),
                    Err(err) => {
                        let _ = self.tx.send(Msg::Log { run, text: err });
                        let _ = self.tx.send(Msg::LogEnd { run });
                        None
                    }
                }
            }
        };
        let Some(detail) = &mut self.detail else { return };
        detail.logs.clear();
        detail.logs.follow = true;
        (detail.stream, detail.run, detail.id, detail.up_at_start) = (stream, run, id, up);
        (detail.started, detail.ended) = (Instant::now(), None);
        // L'inspection décrivait peut-être un container remplacé depuis.
        (detail.inspect, detail.inspect_asked) = (None, false);
        if detail.tab == Tab::Inspect {
            self.read_inspect();
        }
    }

    fn read_inspect(&mut self) {
        let Some(detail) = &mut self.detail else { return };
        let Target::Container(name) = &detail.target else { return };
        if std::mem::replace(&mut detail.inspect_asked, true) {
            return;
        }
        let (run, args) = (detail.run, strings(&["inspect", name]));
        if self.dry {
            self.ran.push(args);
            return;
        }
        let (docker, tx) = (self.docker.clone(), self.tx.clone());
        thread::spawn(move || {
            let _ = tx.send(Msg::Inspect { run, result: docker.output(&args) });
        });
    }

    /// La liste a changé : le détail suit ce qu'est devenu son container.
    fn follow_target(&mut self) {
        let Some(detail) = &self.detail else { return };
        let members = self.members(&detail.target);
        let up = members.iter().any(|c| c.is_up());
        let recreated = matches!(detail.target, Target::Container(_)) && members.first().is_some_and(|c| c.id != detail.id);
        // Les logs se sont tus avec le container : reparti, on les relit. Une
        // lecture qui échoue d'emblée sur un container en marche n'est pas relancée.
        let restarted = up && detail.ended.is_some_and(|lived| !detail.up_at_start || lived > POLL);
        if recreated || restarted {
            self.read_logs();
        }
    }

    /// Le pager que les touches font défiler : celui de l'onglet courant.
    fn pager(&mut self) -> Option<&mut Pager> {
        let detail = self.detail.as_mut()?;
        match detail.tab {
            Tab::Logs => Some(&mut detail.logs),
            Tab::Inspect => detail.inspect.as_mut(),
            Tab::Terminal | Tab::Stats => None,
        }
    }

    /// Bouton relâché : le texte sélectionné part dans le presse-papier. Après
    /// un simple clic, il ne reste aucune sélection.
    fn select_end(&mut self) {
        self.selecting = false;
        let Some(detail) = &mut self.detail else { return };
        // Les deux textes du détail : on a pu changer d'onglet en tirant.
        let taken = [Some(&mut detail.logs), detail.inspect.as_mut()].into_iter().flatten().find_map(Pager::pick_release);
        if let Some(text) = taken {
            let said = self.clipboard.copy_and_tell(&text);
            self.flash.set(said);
        }
    }

    /// Le shell du container dont le détail est ouvert, s'il y en a un.
    pub fn session(&mut self) -> Option<&mut Session> {
        let Target::Container(name) = &self.detail.as_ref()?.target else { return None };
        self.terms.get_mut(name)
    }

    /// Rend le clavier au shell du container, en l'ouvrant s'il le faut.
    fn type_in_terminal(&mut self) {
        let Some(Target::Container(name)) = self.detail.as_ref().map(|detail| detail.target.clone()) else { return };
        if self.container(&name).is_none_or(|container| container.state != State::Running) {
            self.flash.set(format!("{name} is not running: s starts it"));
            return;
        }
        if self.terms.get(&name).is_none_or(|session| session.term.exited) {
            let run = self.next_run();
            let argv = [vec![self.docker.program().to_string()], strings(&["exec", "-it", "-e", "TERM=xterm-256color", &name, "sh", "-c", SHELL])].concat();
            if self.dry {
                self.ran.push(argv);
                return;
            }
            let area = ui::plan(self.screen, true, true).body;
            let (tx, owner) = (self.tx.clone(), name.clone());
            let sink = move |output| drop(tx.send(Msg::Term { name: owner.clone(), run, output }));
            match Term::spawn(&argv, area.height, area.width, sink) {
                Ok(term) => self.terms.insert(name, Session { term, run }),
                Err(err) => {
                    self.flash.error(format!("{err:#}"));
                    return;
                }
            };
        }
        (self.typing, self.leader) = (true, false);
    }

    /// Une touche tapée dans le terminal. Tout va au shell, sauf la sortie
    /// de nvim : `Ctrl+\` puis `Ctrl+N` rend le clavier à l'outil.
    fn term_key(&mut self, key: KeyEvent) {
        let ctrl = |c: char| key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char(c);
        // Un terminal Unix rend Ctrl+\ comme Ctrl+4.
        let lead = ctrl('\\') || ctrl('4');
        if self.leader {
            self.leader = false;
            if ctrl('n') {
                self.typing = false;
                return;
            }
            // Ce n'était pas la sortie : le shell reçoit le Ctrl+\ retenu.
            if let Some(session) = self.session() {
                session.term.send(&[0x1c]);
            }
        } else if lead {
            self.leader = true;
            return;
        }
        if let Some(session) = self.session() {
            session.term.key(key);
        }
    }

    // ───── Les actions sur les containers ─────

    /// Nomme ce sur quoi une action porte : « web-1 », « project shop », « 3 containers ».
    fn subject(targets: &[Target], names: &[String]) -> String {
        match targets {
            [Target::Project(project)] => format!("project {project}"),
            _ if names.len() == 1 => names[0].clone(),
            _ => format!("{} containers", names.len()),
        }
    }

    /// Prépare une action sur la sélection, ou sur la ligne du curseur.
    pub fn plan(&self, verb: Verb) -> Result<Planned, String> {
        let targets = self.targets();
        // Un container pris avec l'en-tête de son projet ne compte qu'une fois.
        let mut members: Vec<&Container> = Vec::new();
        for container in targets.iter().flat_map(|target| self.members(target)) {
            if !members.iter().any(|seen| seen.name == container.name) {
                members.push(container);
            }
        }
        if members.is_empty() {
            return Err("no container here".to_string());
        }
        let names = |keep: &dyn Fn(&Container) -> bool| -> Vec<String> { members.iter().filter(|c| keep(c)).map(|c| c.name.clone()).collect() };
        let planned = |command: &[&str], names: Vec<String>, doing: &'static str, done: &str| {
            let done = format!("{done} {}", App::subject(&targets, &names));
            Planned { steps: vec![Step::Run([strings(command), names.clone()].concat())], names, doing, done }
        };
        Ok(match verb {
            Verb::Toggle => match names(&|c| c.is_up()) {
                up if up.is_empty() => planned(&["start"], names(&|_| true), "Starting", "Started"),
                up => planned(&["stop"], up, "Stopping", "Stopped"),
            },
            Verb::Restart => planned(&["restart"], names(&|_| true), "Restarting", "Restarted"),
            Verb::Pause => match names(&|c| c.state == State::Paused) {
                paused if !paused.is_empty() => planned(&["unpause"], paused, "Resuming", "Resumed"),
                _ => match names(&|c| c.state == State::Running) {
                    running if running.is_empty() => return Err("nothing running to pause".to_string()),
                    running => planned(&["pause"], running, "Pausing", "Paused"),
                },
            },
            Verb::Remove { force, volumes } => {
                let flags: Vec<&str> = [(force, "--force"), (volumes, "--volumes")].iter().filter(|(on, _)| *on).map(|(_, flag)| *flag).collect();
                match &targets[..] {
                    // Un projet entier se retire comme `compose down` le ferait : ses
                    // containers arrêtés puis retirés, ses réseaux avec eux. Mais
                    // tout est retrouvé par l'étiquette que compose y a posée, sans
                    // passer par lui : il n'y a pas de fichier compose à lire, donc
                    // aucun qui puisse manquer ou être invalide.
                    [Target::Project(project)] => {
                        let label = format!("label=com.docker.compose.project={project}");
                        let (all, up) = (names(&|_| true), names(&|c| c.is_up()));
                        let listed = |kind: &str| Step::Each { list: strings(&[kind, "ls", "--quiet", "--filter", &label]), then: strings(&[kind, "rm"]) };
                        let remove = if volumes { strings(&["rm", "--volumes"]) } else { strings(&["rm"]) };
                        let mut steps = Vec::new();
                        if !up.is_empty() {
                            steps.push(Step::Run([strings(&["stop"]), up].concat()));
                        }
                        steps.push(Step::Run([remove, all.clone()].concat()));
                        steps.push(listed("network"));
                        if volumes {
                            steps.push(listed("volume"));
                        }
                        Planned { steps, names: all, doing: "Removing", done: format!("Removed project {project}") }
                    }
                    _ => planned(&[&["rm"][..], &flags[..]].concat(), names(&|_| true), "Removing", "Removed"),
                }
            }
        })
    }

    fn run(&mut self, verb: Verb) {
        let planned = match self.plan(verb) {
            Ok(planned) => planned,
            Err(err) => return self.flash.set(err),
        };
        match verb {
            // Retirer ne se défait pas : l'accord est demandé.
            Verb::Remove { volumes, .. } => {
                let subject = planned.done.trim_start_matches("Removed ");
                let with = if volumes { " and its volumes" } else { "" };
                self.prompt = Some(Prompt::Confirm { text: format!("Remove {subject}{with}?"), planned });
            }
            _ => self.launch(planned),
        }
    }

    /// Lance une action sur un fil à part ; ses containers portent
    /// l'indicateur jusqu'à ce qu'elle ait fini.
    fn launch(&mut self, planned: Planned) {
        self.anchor = None;
        if self.dry {
            for step in planned.steps {
                match step {
                    Step::Run(args) => self.ran.push(args),
                    Step::Each { list, then } => self.ran.extend([list, then]),
                }
            }
            return;
        }
        for name in &planned.names {
            self.pending.insert(name.clone(), planned.doing);
        }
        let (docker, tx) = (self.docker.clone(), self.tx.clone());
        thread::spawn(move || {
            let result = docker.perform(&planned.steps);
            let _ = tx.send(Msg::Done { planned, result });
        });
    }

    /// Ouvre le premier port publié dans le navigateur.
    fn browse(&mut self) {
        let Some(target) = self.cursor_target() else { return };
        let Some(url) = self.members(&target).iter().find_map(|container| container.url()) else {
            return self.flash.set(format!("{} publishes no port", target.name()));
        };
        match self.dry || open_url(&url) {
            true => self.flash.set(format!("Opening {url}")),
            false => self.flash.error(format!("cannot open a browser for {url}")),
        }
    }

    // ───── Les menus ─────

    /// Lignes du menu de copie pour la ligne du curseur : la touche, ce
    /// qu'elle copie, et la valeur s'il y en a une.
    pub fn copy_entries(&self) -> Vec<(char, &'static str, Option<String>)> {
        let filled = |text: &str| Some(text.to_string()).filter(|text| !text.is_empty());
        match self.cursor_target() {
            Some(Target::Container(name)) => {
                let Some(c) = self.container(&name) else { return Vec::new() };
                vec![
                    ('y', "this line: the name", filled(&c.name)),
                    ('i', "the id", filled(&c.id)),
                    ('h', "the short id", filled(c.short_id())),
                    ('m', "the image", filled(&c.image)),
                    ('p', "the published ports", filled(&c.ports)),
                    ('c', "the compose project", c.project.clone()),
                    ('f', "the folder of the compose project", c.workdir.clone()),
                ]
            }
            Some(Target::Project(project)) => {
                let workdir = self.members(&Target::Project(project.clone())).iter().find_map(|c| c.workdir.clone());
                vec![('y', "this line: the project", Some(project.clone())), ('c', "the compose project", Some(project)), ('f', "its folder", workdir)]
            }
            None => Vec::new(),
        }
    }

    fn menu_key(&mut self, menu: Menu, key: char) {
        match (menu, key) {
            (Menu::Copy, key) => {
                if let Some(value) = self.copy_entries().into_iter().find(|(k, ..)| *k == key).and_then(|(.., value)| value) {
                    let said = self.clipboard.copy_and_tell(&value);
                    self.flash.set(said);
                }
            }
            (Menu::Delete, 'd') => self.run(Verb::Remove { force: false, volumes: false }),
            (Menu::Delete, 'f') => self.run(Verb::Remove { force: true, volumes: false }),
            (Menu::Delete, 'v') => self.run(Verb::Remove { force: false, volumes: true }),
            (Menu::View, 'g') => {
                self.view.grouped = !self.view.grouped;
                self.rebuild(self.cursor_target());
                self.resync();
                self.flash.set(if self.view.grouped { "Grouped by compose project" } else { "Not grouped" });
            }
            (Menu::View, 'a') => {
                self.view.stopped = !self.view.stopped;
                self.rebuild(self.cursor_target());
                self.resync();
                self.flash.set(if self.view.stopped { "All containers" } else { "Running containers only" });
            }
            (Menu::View, 't') => {
                self.timestamps = !self.timestamps;
                self.flash.set(if self.timestamps { "Logs with timestamps" } else { "Logs without timestamps" });
                if self.detail.is_some() {
                    self.read_logs();
                }
            }
            _ => {}
        }
    }

    /// La recherche en cours de saisie s'applique : au texte du détail s'il
    /// est ouvert, à la liste sinon.
    fn search(&mut self, query: &str) {
        if self.detail.is_some() {
            if let Some(pager) = self.pager() {
                pager.search(query);
            }
        } else {
            self.list_find = Some((query.to_string(), Needle::new(query)));
            self.list_step(1, true);
        }
    }

    fn clear_find(&mut self) -> bool {
        if self.detail.is_some() {
            return self.pager().is_some_and(|pager| pager.find.take().is_some());
        }
        self.list_find.take().is_some()
    }

    // ───── Chaque geste ─────

    pub fn apply(&mut self, action: Action) {
        match action {
            Action::Quit => self.should_quit = true,
            Action::ToggleHelp => (self.help, self.help_top) = (!self.help, 0),
            // Le bouton se relâche quoi qu'il y ait à l'écran.
            Action::SelectEnd => self.select_end(),
            // Le panneau des raccourcis défile s'il est plus long que l'écran ;
            // tout autre geste le referme.
            Action::Move(delta) | Action::ScrollList(delta) | Action::ScrollDetail(delta) if self.help => self.help_top = self.help_top.saturating_add_signed(delta),
            Action::Page(direction, _) if self.help => self.help_top = self.help_top.saturating_add_signed(direction * 10),
            _ if self.help => self.help = false,
            Action::Back { quit } => {
                // On referme du plus récent au plus ancien : la sélection, la
                // recherche, le détail, puis l'outil.
                let dropped = self.pager().is_some_and(|pager| pager.pick.take().is_some()) || self.anchor.take().is_some() || self.clear_find();
                if !dropped && self.detail.is_some() {
                    self.close();
                } else if !dropped && quit {
                    self.should_quit = true;
                }
            }
            Action::Move(delta) => match self.detail.as_ref().map(|detail| detail.tab) {
                None => self.move_cursor(self.cursor.saturating_add_signed(delta)),
                Some(Tab::Terminal) => self.scroll_terminal(delta),
                Some(_) => {
                    if let Some(pager) = self.pager() {
                        match pager.picks_lines() {
                            true => pager.pick_move(delta),
                            false => pager.scroll(delta),
                        }
                    }
                }
            },
            Action::Page(direction, part) => {
                let page = (self.hit.list.height.max(2) as usize - 1) / part;
                match self.detail.as_ref().map(|detail| detail.tab) {
                    None => self.move_cursor(self.cursor.saturating_add_signed(direction * page.max(1) as isize)),
                    Some(Tab::Terminal) => {
                        let rows = self.hit.body.height.max(2) as usize / part;
                        self.scroll_terminal(direction * rows.max(1) as isize);
                    }
                    Some(_) => {
                        if let Some(pager) = self.pager() {
                            match pager.picks_lines() {
                                true => pager.pick_page(direction, part),
                                false => pager.page(direction, part),
                            }
                        }
                    }
                }
            }
            Action::Top => match self.detail.is_some() {
                false => self.move_cursor(0),
                true => {
                    self.scroll_terminal(-(isize::MAX / 2));
                    if let Some(pager) = self.pager() {
                        // Des lignes sélectionnées : la sélection va jusqu'au bout.
                        match pager.picks_lines() {
                            true => pager.pick_end(-1),
                            false => pager.go_top(),
                        }
                    }
                }
            },
            Action::Bottom => match self.detail.is_some() {
                false => self.move_cursor(usize::MAX),
                true => {
                    self.scroll_terminal(isize::MAX / 2);
                    if let Some(pager) = self.pager() {
                        match pager.picks_lines() {
                            true => pager.pick_end(1),
                            false => pager.go_bottom(),
                        }
                    }
                }
            },
            Action::Open => match self.detail.as_ref().map(|detail| detail.tab) {
                None => self.open(None),
                Some(Tab::Terminal) => self.type_in_terminal(),
                Some(_) => {}
            },
            Action::OpenTab(tab) => {
                self.open(Some(tab));
                if self.detail.as_ref().is_some_and(|detail| detail.tab == Tab::Terminal) && tab == Tab::Terminal {
                    self.type_in_terminal();
                }
            }
            Action::Type => {
                if self.detail.as_ref().is_some_and(|detail| detail.tab == Tab::Terminal) {
                    self.type_in_terminal();
                }
            }
            Action::Untype => self.typing = false,
            Action::Horizontal(delta) => {
                if let Some(pager) = self.pager() {
                    pager.sideways(delta);
                }
            }
            Action::ToggleWrap => {
                self.wrap = !self.wrap;
                self.flash.set(if self.wrap { "Long lines wrapped" } else { "Long lines cut" });
            }
            Action::Find => {
                // Ni le terminal ni les courbes n'ont de texte où chercher.
                if self.detail.as_ref().is_none_or(|detail| !matches!(detail.tab, Tab::Terminal | Tab::Stats)) {
                    self.prompt = Some(Prompt::Find { query: String::new() });
                }
            }
            Action::Step(direction) => {
                let found = match self.detail.is_some() {
                    true => self.pager().and_then(|pager| pager.find.is_some().then(|| pager.step(direction))),
                    false => self.list_find.is_some().then(|| self.list_step(direction, false)),
                };
                match found {
                    Some(false) => self.flash.set("No match"),
                    None => self.flash.set("No search: / starts one"),
                    Some(true) => {}
                }
            }
            Action::Sibling(direction) => match self.detail.is_some() {
                true => {
                    self.typing = false;
                    self.move_cursor(self.cursor.saturating_add_signed(direction));
                }
                false => self.go_project(direction),
            },
            Action::Refresh => {
                self.refresh();
                if self.detail.is_some() {
                    self.read_logs();
                }
                self.flash.set("Read again from docker");
            }
            Action::Menu(Menu::Copy) if self.pager().is_some_and(|pager| pager.pick.is_some()) => {
                // Des lignes sélectionnées se copient d'emblée, comme en mode visuel.
                if let Some(text) = self.pager().and_then(|pager| pager.picked()) {
                    let said = self.clipboard.copy_and_tell(&text);
                    self.flash.set(said);
                }
                if let Some(pager) = self.pager() {
                    pager.pick = None;
                }
            }
            Action::Menu(menu) => {
                if menu == Menu::View || self.cursor_target().is_some() {
                    self.prompt = Some(Prompt::Menu(menu));
                }
            }
            Action::Pick => match self.detail.is_some() {
                true => {
                    if let Some(pager) = self.pager() {
                        match pager.pick {
                            Some(_) => pager.pick = None,
                            None => pager.pick_start(),
                        }
                    }
                }
                false => self.anchor = if self.anchor.is_some() || self.rows.is_empty() { None } else { Some(self.cursor) },
            },
            Action::ToggleFold => {
                if let Some(project) = self.cursor_target().and_then(|target| self.members(&target).first().and_then(|c| c.project.clone())) {
                    self.fold(project);
                }
            }
            Action::ExpandAll => {
                self.view.folded.clear();
                self.rebuild(self.cursor_target());
            }
            Action::Run(verb) => self.run(verb),
            // Des lignes sélectionnées : `o` passe à l'autre bout, comme en mode visuel.
            Action::Browse if self.pager().is_some_and(|pager| pager.picks_lines()) => {
                if let Some(pager) = self.pager() {
                    pager.pick_swap();
                }
            }
            Action::Browse => self.browse(),
            Action::GoLevel(1) => self.close(),
            Action::GoLevel(_) => {
                if self.detail.is_none() {
                    self.open(None);
                }
            }
            Action::PromptKey(key) => match self.prompt.take() {
                Some(Prompt::Find { mut query }) => {
                    query.push(key);
                    self.search(&query);
                    self.prompt = Some(Prompt::Find { query });
                }
                Some(Prompt::Menu(menu)) => self.menu_key(menu, key),
                Some(Prompt::Confirm { planned, .. }) if key == 'y' => self.launch(planned),
                Some(Prompt::Confirm { .. }) => self.flash.set("Cancelled"),
                _ => {}
            },
            Action::PromptBackspace => {
                if let Some(Prompt::Find { query }) = &mut self.prompt {
                    query.pop();
                    let query = query.clone();
                    self.search(&query);
                }
            }
            Action::Paste(text) => match &mut self.prompt {
                Some(Prompt::Find { query }) => {
                    query.push_str(text.lines().next().unwrap_or(""));
                    let query = query.clone();
                    self.search(&query);
                }
                _ if self.typing => {
                    if let Some(session) = self.session() {
                        session.term.paste(&text);
                    }
                }
                _ => {}
            },
            // Entrée garde la recherche : n et N la parcourent ensuite.
            Action::PromptSubmit => match self.prompt.take() {
                Some(Prompt::Find { query }) if query.is_empty() => drop(self.clear_find()),
                Some(Prompt::Confirm { .. }) => self.flash.set("Cancelled"),
                _ => {}
            },
            Action::PromptCancel => match self.prompt.take() {
                Some(Prompt::Find { .. }) => drop(self.clear_find()),
                Some(Prompt::Confirm { .. }) => self.flash.set("Cancelled"),
                _ => {}
            },
            Action::TermKey(key) => self.term_key(key),
            Action::ClickRow(row) => {
                // Un clic sélectionne sans rien ouvrir : Entrée ouvre. Seul un
                // détail déjà ouvert suit le clic, comme il suit le curseur.
                self.typing = false;
                self.anchor = None;
                self.move_cursor(row);
            }
            Action::ClickFold(project) => self.fold(project),
            Action::ClickButton(button, target) => {
                self.typing = false;
                self.anchor = None;
                if let Some(row) = (0..self.rows.len()).find(|&row| self.row_target(row).as_ref() == Some(&target)) {
                    (self.cursor, self.reveal) = (row, true);
                    if self.detail.is_some() {
                        self.open(None);
                    }
                }
                match button {
                    Button::Do(verb) => self.run(verb),
                    Button::Open(tab) => self.apply(Action::OpenTab(tab)),
                }
            }
            Action::SelectStart(pos) => self.selecting = self.pager().is_some_and(|pager| pager.pick_at(pos)),
            Action::SelectDrag(pos) => {
                if let Some(pager) = self.pager() {
                    pager.pick_drag(pos);
                }
            }
            Action::ScrollList(delta) => {
                self.list_top = self.list_top.saturating_add_signed(delta).min(self.rows.len().saturating_sub(1));
                self.reveal = false;
            }
            // Sur les courbes, la molette fait ce que font `-` et `+`.
            Action::ScrollDetail(delta) if self.detail.as_ref().is_some_and(|detail| detail.tab == Tab::Stats) => self.zoom(delta.signum()),
            Action::ScrollDetail(delta) => {
                self.scroll_terminal(delta);
                if let Some(pager) = self.pager() {
                    pager.scroll(delta);
                }
            }
            Action::Zoom(direction) => {
                if self.detail.as_ref().is_some_and(|detail| detail.tab == Tab::Stats) {
                    self.zoom(direction);
                }
            }
        }
    }

    /// Les courbes de consommation montrent plus de passé, ou moins.
    fn zoom(&mut self, direction: isize) {
        self.span = self.span.saturating_add_signed(direction).min(SPANS.len() - 1);
    }

    /// Va à l'en-tête du projet compose suivant ou précédent. Depuis un
    /// container, c'est le voisin de son projet, pas son propre en-tête ;
    /// depuis un container seul, le précédent est le dernier projet.
    fn go_project(&mut self, direction: isize) {
        let headers: Vec<usize> = (0..self.rows.len()).filter(|&row| matches!(self.rows[row], Row::Group { .. })).collect();
        if headers.is_empty() {
            return self.flash.set(if self.view.grouped { "No compose project here" } else { "Not grouped by compose project: v g groups" });
        }
        let inside = matches!(self.rows.get(self.cursor), Some(Row::Group { .. } | Row::Item { nested: true, .. }));
        let to = match direction > 0 {
            true => headers.iter().find(|&&header| header > self.cursor),
            false => {
                // Le projet où l'on est commence à son en-tête : le précédent est avant lui.
                let own = headers.iter().rev().find(|&&header| header <= self.cursor).filter(|_| inside);
                let limit = own.copied().unwrap_or(self.cursor);
                headers.iter().rev().find(|&&header| header < limit)
            }
        };
        if let Some(&row) = to {
            self.move_cursor(row);
        }
    }

    /// Replie ou déplie un projet ; le curseur se retrouve sur son en-tête
    /// quand sa ligne disparaît.
    fn fold(&mut self, project: String) {
        if !self.view.folded.remove(&project) {
            self.view.folded.insert(project.clone());
        }
        let at = self.cursor_target();
        self.rebuild(at.clone());
        if self.cursor_target() != at {
            self.rebuild(Some(Target::Project(project)));
            if self.detail.is_some() {
                self.open(None);
            }
        }
    }

    /// Remonte ou redescend dans ce que le terminal intégré a fait défiler.
    fn scroll_terminal(&mut self, delta: isize) {
        if self.detail.as_ref().is_some_and(|detail| detail.tab == Tab::Terminal)
            && let Some(session) = self.session()
        {
            session.term.scroll(delta);
        }
    }
}

/// Teintes des containers d'un projet : celles de leurs préfixes dans ses
/// logs, et de leurs courbes.
pub const SERVICE_TINTS: [Color; 6] = [Color::Cyan, Color::Yellow, Color::Green, Color::Magenta, Color::Blue, Color::LightRed];

/// Une ligne de log prête à être dessinée. Dans les logs d'un projet, compose
/// fait précéder chaque ligne du nom de son container : il prend une couleur
/// qui lui est propre.
fn log_line(text: &str, merged: bool) -> Styled {
    let mut line = ansi::parse(text);
    if merged && let Some(bar) = line.text.find(" | ") {
        let name = line.text[..bar].trim_end();
        let tint = SERVICE_TINTS[name.bytes().map(usize::from).sum::<usize>() % SERVICE_TINTS.len()];
        let head = line.text[..bar].chars().count() + 2;
        line.tint_head(head, Style::new().fg(tint));
    }
    line
}

/// Une ligne de l'inspection : du JSON déjà mis en forme par docker. La clé
/// et la valeur se distinguent par leur couleur.
fn json_line(text: &str) -> Styled {
    let key = Style::new().fg(Color::Indexed(117));
    let mut line = Styled::default();
    let indent = text.len() - text.trim_start().len();
    line.push(&text[..indent], Style::new());
    let rest = &text[indent..];
    let value = match rest.strip_prefix('"').and_then(|after| after.find("\": ").map(|end| end + 2)) {
        Some(end) => {
            line.push(&rest[..end], key);
            &rest[end..]
        }
        None => rest,
    };
    let style = match value.trim_start_matches([':', ' ']).chars().next() {
        Some('"') => Style::new().fg(Color::Indexed(180)),
        Some(c) if c.is_ascii_digit() || c == '-' => Style::new().fg(Color::Indexed(151)),
        Some('t' | 'f' | 'n') => Style::new().fg(Color::Indexed(75)),
        _ => Style::new().fg(Color::DarkGray),
    };
    line.push(value, style);
    line
}

/// Ouvre une adresse dans le navigateur du système ; sous WSL, dans celui de Windows.
fn open_url(url: &str) -> bool {
    use std::process::{Command, Stdio};
    let quiet = |program: &str, args: &[&str]| {
        Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
    };
    if cfg!(windows) {
        return quiet("cmd", &["/C", "start", "", url]);
    }
    if cfg!(target_os = "macos") {
        return quiet("open", &[url]);
    }
    let wsl = std::fs::read_to_string("/proc/version").is_ok_and(|version| version.to_lowercase().contains("microsoft"));
    (wsl && (quiet("wslview", &[url]) || quiet("explorer.exe", &[url]))) || quiet("xdg-open", &[url])
}
