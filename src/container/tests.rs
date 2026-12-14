//! Essais de `dockercontainer` sans docker : l'application reçoit des listes
//! toutes faites, note les commandes qu'elle lancerait, et se dessine dans un
//! écran de test.

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use crate::container::app::{App, Msg, Tab};
use crate::container::model::{Container, Row, State, Target};
use crate::container::ui;
use crate::kit::docker::Docker;
use crate::kit::term::Screen;

fn container(name: &str, project: Option<&str>, state: State) -> Container {
    let status = match state {
        State::Running => "Up 2 hours",
        State::Paused => "Up 2 hours (Paused)",
        _ => "Exited (0) 3 days ago",
    };
    Container {
        id: format!("{name:f<64}"),
        name: name.to_string(),
        image: format!("{}:latest", name.rsplit('-').nth(1).unwrap_or(name)),
        state,
        status: status.to_string(),
        ports: if name == "shop-web-1" { "8080:80".to_string() } else { String::new() },
        project: project.map(str::to_string),
        workdir: project.map(|project| format!("/srv/{project}")),
    }
}

/// Deux projets compose et deux containers seuls, comme docker les rendrait.
fn fleet() -> Vec<Container> {
    vec![
        container("blog-db-1", Some("blog"), State::Exited),
        container("blog-web-1", Some("blog"), State::Exited),
        container("portainer", None, State::Paused),
        container("redis", None, State::Running),
        container("shop-api-1", Some("shop"), State::Running),
        container("shop-web-1", Some("shop"), State::Running),
        container("shop-worker-1", Some("shop"), State::Exited),
    ]
}

fn app() -> App {
    let mut app = App::new(Docker::new("docker"), true);
    app.dry = true;
    app.take(Msg::Snapshot(Ok(fleet())));
    app
}

/// Tape des touches : chaque caractère en est une, `⏎` vaut Entrée, `⎋` Échap,
/// `⇥` Tab, `⇤` Maj+Tab.
fn press(app: &mut App, keys: &str) {
    for c in keys.chars() {
        let code = match c {
            '⏎' => KeyCode::Enter,
            '⎋' => KeyCode::Esc,
            '⇥' => KeyCode::Tab,
            '⇤' => KeyCode::BackTab,
            c => KeyCode::Char(c),
        };
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }
}

/// Dessine l'application ; renvoie l'écran, styles compris.
fn buffer(app: &mut App, width: u16, height: u16) -> ratatui::buffer::Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| ui::draw(frame, app)).unwrap();
    terminal.backend().buffer().clone()
}

/// Dessine l'application ; renvoie les lignes de l'écran.
fn screen(app: &mut App, width: u16, height: u16) -> Vec<String> {
    let buf = buffer(app, width, height);
    (0..height).map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>().trim_end().to_string()).collect()
}

fn click(app: &mut App, x: u16, y: u16) {
    app.on_mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x, row: y, modifiers: KeyModifiers::NONE });
}

fn mouse(app: &mut App, kind: MouseEventKind, x: u16, y: u16) {
    app.on_mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE });
}

/// Où un texte se trouve à l'écran.
fn find(lines: &[String], text: &str) -> (u16, u16) {
    let y = lines.iter().position(|line| line.contains(text)).unwrap();
    let x = lines[y][..lines[y].find(text).unwrap()].chars().count();
    (x as u16, y as u16)
}

/// Ce que chaque ligne de la liste désigne, en court.
fn names(app: &App) -> Vec<String> {
    (0..app.rows.len())
        .map(|row| match app.row_target(row) {
            Some(Target::Project(project)) => format!("[{project}]"),
            Some(Target::Container(name)) => name,
            None => String::new(),
        })
        .collect()
}

fn cursor(app: &App) -> String {
    app.cursor_target().map(|target| target.name().to_string()).unwrap_or_default()
}

#[test]
fn compose_projects_come_first_each_under_its_header() {
    let mut app = app();
    assert_eq!(names(&app), ["[blog]", "blog-db-1", "blog-web-1", "[shop]", "shop-api-1", "shop-web-1", "shop-worker-1", "portainer", "redis"]);
    assert_eq!(app.rows[3], Row::Group { project: "shop".to_string(), total: 3, up: 2, folded: false });
    // v g : la liste à plat, dans l'ordre des noms.
    press(&mut app, "vg");
    assert_eq!(names(&app), ["blog-db-1", "blog-web-1", "portainer", "redis", "shop-api-1", "shop-web-1", "shop-worker-1"]);
    // v a : sans les containers arrêtés ; un projet qui n'a plus rien à montrer disparaît.
    press(&mut app, "vgva");
    assert_eq!(names(&app), ["[shop]", "shop-api-1", "shop-web-1", "portainer", "redis"]);
    assert_eq!(app.rows[0], Row::Group { project: "shop".to_string(), total: 3, up: 2, folded: false });
}

#[test]
fn a_project_collapses_behind_its_header() {
    let mut app = app();
    press(&mut app, "jjjjj");
    assert_eq!(cursor(&app), "shop-web-1");
    // c sur un de ses containers replie le projet : le curseur passe sur l'en-tête.
    press(&mut app, "c");
    assert_eq!(names(&app), ["[blog]", "blog-db-1", "blog-web-1", "[shop]", "portainer", "redis"]);
    assert_eq!(cursor(&app), "shop");
    press(&mut app, "c");
    assert_eq!(names(&app).len(), 9);
    press(&mut app, "cggcC");
    assert_eq!(names(&app).len(), 9);
}

#[test]
fn tab_goes_from_project_to_project_in_the_list() {
    let mut app = app();
    press(&mut app, "⇥");
    assert_eq!(cursor(&app), "shop");
    // Il n'y a pas de projet après le dernier : on y reste.
    press(&mut app, "⇥");
    assert_eq!(cursor(&app), "shop");
    press(&mut app, "⇤");
    assert_eq!(cursor(&app), "blog");
    // Depuis un container, le voisin est celui de son projet, pas son propre en-tête.
    press(&mut app, "jjjjj");
    assert_eq!(cursor(&app), "shop-web-1");
    press(&mut app, "⇤");
    assert_eq!(cursor(&app), "blog");
    press(&mut app, "j⇥");
    assert_eq!(cursor(&app), "shop");
    // Depuis un container seul, le précédent est le dernier projet.
    press(&mut app, "G⇤");
    assert_eq!(cursor(&app), "shop");
    // Rien ne s'ouvre en chemin, et un projet replié reste une étape.
    assert!(app.detail.is_none() && app.ran.is_empty());
    press(&mut app, "c⇤⇥");
    assert_eq!(cursor(&app), "shop");
    // Sans regroupement, il n'y a pas d'en-tête où aller : c'est dit.
    press(&mut app, "vg");
    let at = cursor(&app);
    press(&mut app, "⇥⇤");
    assert_eq!(cursor(&app), at);
    assert_eq!(app.flash(), Some(("Not grouped by compose project: v g groups", false)));
}

#[test]
fn the_cursor_stays_on_its_container_when_the_list_changes() {
    let mut app = app();
    press(&mut app, "G");
    assert_eq!(cursor(&app), "redis");
    let mut fleet = fleet();
    fleet.retain(|c| c.project.as_deref() != Some("blog"));
    app.take(Msg::Snapshot(Ok(fleet)));
    assert_eq!(cursor(&app), "redis");
    assert_eq!(app.cursor, 5);
}

#[test]
fn s_stops_what_runs_and_starts_what_does_not() {
    let mut app = app();
    press(&mut app, "jjjjs");
    assert_eq!(app.ran.pop().unwrap(), ["stop", "shop-api-1"]);
    press(&mut app, "ggjs");
    assert_eq!(app.ran.pop().unwrap(), ["start", "blog-db-1"]);
    // Sur l'en-tête d'un projet : ce qui tourne s'arrête, le reste n'est pas touché.
    press(&mut app, "jjs");
    assert_eq!(cursor(&app), "shop");
    assert_eq!(app.ran.pop().unwrap(), ["stop", "shop-api-1", "shop-web-1"]);
    press(&mut app, "r");
    assert_eq!(app.ran.pop().unwrap(), ["restart", "shop-api-1", "shop-web-1", "shop-worker-1"]);
}

#[test]
fn p_pauses_and_resumes() {
    let mut app = app();
    press(&mut app, "Gp");
    assert_eq!(app.ran.pop().unwrap(), ["pause", "redis"]);
    press(&mut app, "kp");
    assert_eq!(app.ran.pop().unwrap(), ["unpause", "portainer"]);
    // Rien ne tourne dans ce projet : rien n'est lancé, et c'est dit.
    press(&mut app, "ggp");
    assert!(app.ran.is_empty());
    assert_eq!(app.flash(), Some(("nothing running to pause", false)));
}

#[test]
fn removing_asks_first() {
    let mut app = app();
    press(&mut app, "jdd");
    assert!(app.ran.is_empty());
    assert!(screen(&mut app, 100, 12).last().unwrap().contains("Remove blog-db-1?"));
    // Toute autre touche que y renonce.
    press(&mut app, "n");
    assert!(app.ran.is_empty() && app.prompt.is_none());
    press(&mut app, "ddy");
    assert_eq!(app.ran.pop().unwrap(), ["rm", "blog-db-1"]);
    press(&mut app, "dfy");
    assert_eq!(app.ran.pop().unwrap(), ["rm", "--force", "blog-db-1"]);
    press(&mut app, "dvy");
    assert_eq!(app.ran.pop().unwrap(), ["rm", "--volumes", "blog-db-1"]);
}

#[test]
fn a_project_is_removed_without_reading_any_compose_file() {
    let mut app = app();
    // Rien ne tourne dans blog : ses containers, puis les réseaux qui portent son étiquette.
    press(&mut app, "ddy");
    let blog = "label=com.docker.compose.project=blog";
    assert_eq!(
        app.ran.drain(..).collect::<Vec<_>>(),
        [
            vec!["rm", "blog-db-1", "blog-web-1"],
            vec!["network", "ls", "--quiet", "--filter", blog],
            vec!["network", "rm"],
        ]
    );
    // Ce qui tourne est arrêté d'abord, comme `compose down` le fait ; d v
    // retire aussi les volumes, anonymes et nommés.
    press(&mut app, "jjjdv");
    assert_eq!(cursor(&app), "shop");
    assert!(screen(&mut app, 100, 14).last().unwrap().contains("Remove project shop and its volumes?"));
    press(&mut app, "y");
    let shop = "label=com.docker.compose.project=shop";
    assert_eq!(
        app.ran.drain(..).collect::<Vec<_>>(),
        [
            vec!["stop", "shop-api-1", "shop-web-1"],
            vec!["rm", "--volumes", "shop-api-1", "shop-web-1", "shop-worker-1"],
            vec!["network", "ls", "--quiet", "--filter", shop],
            vec!["network", "rm"],
            vec!["volume", "ls", "--quiet", "--filter", shop],
            vec!["volume", "rm"],
        ]
    );
    // Compose n'y est pour rien : aucun fichier n'est lu.
    assert!(!app.ran.iter().flatten().any(|arg| arg == "compose"));
}

#[test]
fn a_selection_takes_the_action_for_all_its_lines() {
    let mut app = app();
    // L'en-tête de blog et ses deux containers : chacun ne compte qu'une fois.
    press(&mut app, "Vjjr");
    assert_eq!(app.ran.pop().unwrap(), ["restart", "blog-db-1", "blog-web-1"]);
    assert_eq!(app.anchor, None);
    // À cheval sur deux projets, on retire des containers, pas un projet.
    assert_eq!(cursor(&app), "blog-web-1");
    press(&mut app, "Vjddy");
    assert_eq!(app.ran.pop().unwrap(), ["rm", "blog-web-1", "shop-api-1", "shop-web-1", "shop-worker-1"]);
    // Échap lâche la sélection sans rien fermer d'autre.
    press(&mut app, "V⎋");
    assert!(app.anchor.is_none() && !app.should_quit);
}

#[test]
fn enter_opens_the_detail_on_its_logs() {
    let mut app = app();
    press(&mut app, "jjjj⏎");
    let detail = app.detail.as_ref().unwrap();
    assert_eq!((detail.target.clone(), detail.tab), (Target::Container("shop-api-1".to_string()), Tab::Logs));
    assert_eq!(app.ran.pop().unwrap(), ["logs", "--follow", "--tail", "1000", "shop-api-1"]);
    // Tab passe au container voisin sans quitter le détail.
    press(&mut app, "⇥");
    assert_eq!(app.ran.pop().unwrap(), ["logs", "--follow", "--tail", "1000", "shop-web-1"]);
    // I inspecte ; l'onglet reste le même sur le voisin.
    press(&mut app, "I");
    assert_eq!(app.ran.pop().unwrap(), ["inspect", "shop-web-1"]);
    press(&mut app, "⇥");
    assert_eq!(app.ran.pop().unwrap(), ["inspect", "shop-worker-1"]);
    assert_eq!(app.detail.as_ref().unwrap().tab, Tab::Inspect);
    // v t : les logs sont relus avec l'heure de chaque ligne.
    press(&mut app, "Lvt");
    assert_eq!(app.ran.pop().unwrap(), ["logs", "--follow", "--tail", "1000", "--timestamps", "shop-worker-1"]);
    // Échap referme le détail, q quitte.
    press(&mut app, "⎋");
    assert!(app.detail.is_none() && !app.should_quit);
    press(&mut app, "q");
    assert!(app.should_quit);
}

#[test]
fn a_project_shows_the_logs_of_all_its_containers() {
    let mut app = app();
    press(&mut app, "jjj⏎");
    assert_eq!(app.ran.pop().unwrap(), ["compose", "-p", "shop", "logs", "--follow", "--no-color", "--tail", "1000"]);
    // Un projet n'a ni terminal ni inspection.
    press(&mut app, "T");
    assert_eq!(app.detail.as_ref().unwrap().tab, Tab::Logs);
    assert!(app.ran.is_empty());
    let run = 1;
    app.take(Msg::Log { run, text: "web-1  | GET / 200".to_string() });
    app.take(Msg::Log { run: run + 7, text: "from a reading that is over".to_string() });
    let lines = screen(&mut app, 120, 12);
    assert!(lines[0].contains("shop  compose project · 2/3 running"), "{}", lines[0]);
    assert!(lines[3].ends_with("web-1  | GET / 200"), "{}", lines[3]);
    assert!(!lines.iter().any(|line| line.contains("over")));
}

#[test]
fn t_opens_a_shell_in_a_running_container_only() {
    let mut app = app();
    press(&mut app, "jT");
    assert_eq!(app.detail.as_ref().unwrap().tab, Tab::Terminal);
    assert_eq!(app.flash(), Some(("blog-db-1 is not running: s starts it", false)));
    // Le détail ouvert, G fait défiler le détail : on le referme pour aller en bas de la liste.
    press(&mut app, "⎋G");
    assert_eq!(cursor(&app), "redis");
    app.ran.clear();
    press(&mut app, "T");
    let argv = app.ran.pop().unwrap();
    assert_eq!(argv[..6], ["docker", "exec", "-it", "-e", "TERM=xterm-256color", "redis"]);
    assert!(screen(&mut app, 120, 12).last().unwrap().starts_with(" NORMAL "));
}

#[test]
fn in_the_terminal_every_key_goes_to_the_shell() {
    let mut app = app();
    press(&mut app, "GT");
    app.typing = true;
    // Ni q ni Ctrl+C ne sont des raccourcis ici.
    press(&mut app, "q?");
    app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(app.typing && !app.should_quit && !app.help && app.detail.is_some());
    assert!(screen(&mut app, 120, 12).last().unwrap().starts_with(" TERMINAL "));
    // Ctrl+\ puis Ctrl+N rend le clavier, comme dans nvim. Un terminal Unix
    // rend Ctrl+\ comme Ctrl+4.
    app.on_key(KeyEvent::new(KeyCode::Char('4'), KeyModifiers::CONTROL));
    assert!(app.typing);
    app.on_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
    assert!(!app.typing);
    // Ctrl+\ suivi d'autre chose n'est pas la sortie.
    app.typing = true;
    app.on_key(KeyEvent::new(KeyCode::Char('\\'), KeyModifiers::CONTROL));
    press(&mut app, "x");
    assert!(app.typing);
}

#[test]
fn a_click_selects_and_enter_opens() {
    let mut app = app();
    let lines = screen(&mut app, 120, 16);
    let y = lines.iter().position(|line| line.contains("web-1") && line.contains("Up")).unwrap() as u16;
    // Un clic déplace le curseur et n'ouvre rien : le détail est à une Entrée de là.
    click(&mut app, 10, y);
    assert_eq!(cursor(&app), "shop-web-1");
    assert!(app.detail.is_none() && app.ran.is_empty());
    press(&mut app, "⏎");
    assert_eq!(app.detail.as_ref().map(|detail| detail.tab), Some(Tab::Logs));
    // Seul un détail déjà ouvert suit le clic, sur l'onglet où l'on est.
    press(&mut app, "I");
    screen(&mut app, 120, 16);
    app.ran.clear();
    click(&mut app, 10, y - 1);
    assert_eq!(cursor(&app), "shop-api-1");
    assert_eq!(app.detail.as_ref().map(|detail| (detail.target.clone(), detail.tab)), Some((Target::Container("shop-api-1".to_string()), Tab::Inspect)));
    // Un clic sur un onglet y passe.
    let lines = screen(&mut app, 120, 16);
    let x = lines[2].find("Logs").unwrap();
    let x = lines[2][..x].chars().count() as u16;
    click(&mut app, x, 2);
    assert_eq!(app.detail.as_ref().map(|detail| detail.tab), Some(Tab::Logs));
}

#[test]
fn buttons_and_chevrons_answer_the_mouse() {
    let mut app = app();
    let lines = screen(&mut app, 120, 16);
    let y = lines.iter().position(|line| line.contains("redis")).unwrap() as u16;
    // Le premier bouton de la ligne arrête ce qui tourne.
    let (rect, ..) = app.hit.buttons.iter().find(|(rect, ..)| rect.y == y).unwrap();
    let (x, y) = (rect.x, rect.y);
    click(&mut app, x, y);
    assert_eq!(app.ran.pop().unwrap(), ["stop", "redis"]);
    assert_eq!(cursor(&app), "redis");
    assert!(app.detail.is_none());
    // Le dernier le retire, après accord.
    click(&mut app, x + 9, y);
    assert!(app.ran.is_empty());
    press(&mut app, "y");
    assert_eq!(app.ran.pop().unwrap(), ["rm", "redis"]);
    // Le chevron d'un projet le replie, sans déplacer le curseur.
    click(&mut app, 1, 3);
    assert_eq!(names(&app)[..2], ["[blog]", "[shop]"]);
    assert_eq!(cursor(&app), "redis");
}

#[test]
fn a_search_walks_the_list() {
    let mut app = app();
    press(&mut app, "/web");
    assert_eq!(cursor(&app), "blog-web-1");
    assert!(screen(&mut app, 120, 16).last().unwrap().contains("2 matches"));
    // Entrée garde la recherche : n et N la parcourent, en faisant le tour.
    press(&mut app, "⏎n");
    assert_eq!(cursor(&app), "shop-web-1");
    press(&mut app, "n");
    assert_eq!(cursor(&app), "blog-web-1");
    press(&mut app, "N");
    assert_eq!(cursor(&app), "shop-web-1");
    // Les lettres d'une recherche ne sont pas des raccourcis.
    assert!(app.ran.is_empty());
    press(&mut app, "⎋");
    assert!(app.list_find.is_none() && !app.should_quit);
}

#[test]
fn logs_are_searched_and_their_lines_copied() {
    let mut app = app();
    press(&mut app, "G⏎");
    for n in 1..=30 {
        let text = if n % 10 == 0 { format!("\u{1b}[31mERROR\u{1b}[0m request {n} failed") } else { format!("INFO request {n}") };
        app.take(Msg::Log { run: 1, text });
    }
    let lines = screen(&mut app, 120, 12);
    assert!(lines[2].ends_with("following · 30 lines"), "{}", lines[2]);
    assert!(lines[11].ends_with("ERROR request 30 failed"), "{}", lines[11]);
    // La recherche part de la fin, là où sont les lignes les plus récentes.
    press(&mut app, "/error⏎");
    let logs = &app.detail.as_ref().unwrap().logs;
    assert_eq!(logs.find.as_ref().map(|find| (find.count, find.at)), Some((3, Some((29, 0)))));
    press(&mut app, "N");
    assert_eq!(app.detail.as_ref().unwrap().logs.find.as_ref().unwrap().at, Some((19, 0)));
    // V prend la première ligne montrée, j étend, y copie.
    screen(&mut app, 120, 12);
    press(&mut app, "⎋ggVjy");
    assert_eq!(app.clipboard.taken(), Some("INFO request 1\nINFO request 2"));
    assert!(app.detail.as_ref().unwrap().logs.pick.is_none());
    // Du début, V puis G prend tout, comme ggVG.
    press(&mut app, "ggVG");
    assert!(screen(&mut app, 120, 12)[2].ends_with("30 lines selected"));
    press(&mut app, "y");
    assert_eq!(app.clipboard.taken().map(|text| text.lines().count()), Some(30));
    assert_eq!(app.flash(), Some(("Copied 30 lines", false)));
    // o passe à l'autre bout : j y retire la première ligne, et la sélection
    // commence à la deuxième. Aucun navigateur ne s'ouvre.
    press(&mut app, "ggVjjoj");
    assert_eq!(app.flash(), Some(("Copied 30 lines", false)));
    press(&mut app, "y");
    assert_eq!(app.clipboard.taken(), Some("INFO request 2\nINFO request 3"));
    // À la fin des logs aussi, là où aucune ligne ne peut plus monter en haut.
    press(&mut app, "G");
    let lines = screen(&mut app, 120, 12);
    assert!(lines[3].ends_with("INFO request 22"), "{}", lines[3]);
    press(&mut app, "VjojGy");
    assert_eq!(app.clipboard.taken().and_then(|text| text.lines().next()), Some("INFO request 23"));
    assert_eq!(app.clipboard.taken().and_then(|text| text.lines().last()), Some("ERROR request 30 failed"));
    // g remonte jusqu'à la première ligne, les pages étendent d'autant.
    screen(&mut app, 120, 12);
    press(&mut app, "Vg");
    assert!(screen(&mut app, 120, 12)[2].ends_with("22 lines selected"));
    press(&mut app, "⎋ggV ");
    assert!(screen(&mut app, 120, 12)[2].ends_with("9 lines selected"));
    press(&mut app, "⎋");
    assert!(app.detail.as_ref().is_some_and(|detail| detail.logs.pick.is_none()));
}

#[test]
fn dragging_over_the_logs_copies_what_it_selects() {
    use ratatui::style::Color;
    let (down, drag, up) = (MouseEventKind::Down(MouseButton::Left), MouseEventKind::Drag(MouseButton::Left), MouseEventKind::Up(MouseButton::Left));
    let mut app = app();
    press(&mut app, "G⏎");
    for n in 1..=30 {
        app.take(Msg::Log { run: 1, text: format!("INFO request {n}") });
    }
    let lines = screen(&mut app, 120, 12);
    let (x, y) = find(&lines, "request 25");
    // Un clic sans déplacement ne sélectionne rien et ne copie rien.
    mouse(&mut app, down, x, y);
    assert!(app.selecting);
    mouse(&mut app, up, x, y);
    assert!(!app.selecting && app.clipboard.taken().is_none());
    assert!(app.detail.as_ref().unwrap().logs.pick.is_none());
    // Du « r » de « request 25 » à la fin du « INFO » de la ligne suivante.
    mouse(&mut app, down, x, y);
    mouse(&mut app, drag, x - 2, y + 1);
    // Ce qui arrive pendant qu'on tire ne déplace pas le texte sous le pointeur.
    app.take(Msg::Log { run: 1, text: "INFO request 31".to_string() });
    let buf = buffer(&mut app, 120, 12);
    let selected = |x: u16, y: u16| buf[(x, y)].bg == Color::Indexed(18);
    assert!(selected(x, y) && !selected(x - 1, y) && selected(x - 2, y + 1) && !selected(x - 1, y + 1));
    assert!(screen(&mut app, 120, 12)[2].ends_with("2 lines selected"));
    assert!(app.clipboard.taken().is_none());
    // Le bouton relâché, c'est copié, sans autre touche.
    mouse(&mut app, up, x - 2, y + 1);
    assert_eq!(app.clipboard.taken(), Some("request 25\nINFO"));
    assert_eq!(app.flash(), Some(("Copied 2 lines", false)));
    assert!(!app.selecting);
    // Les logs suivent de nouveau leur fin ; la sélection reste montrée
    // jusqu'à Échap, qui ne referme pas le détail.
    assert!(screen(&mut app, 120, 12)[2].ends_with("following · 31 lines"));
    assert!(app.detail.as_ref().unwrap().logs.pick.is_some());
    press(&mut app, "⎋");
    assert!(app.detail.as_ref().is_some_and(|detail| detail.logs.pick.is_none()));
    // L'inspection se sélectionne de même.
    press(&mut app, "I");
    app.take(Msg::Inspect { run: 1, result: Ok("[\n    {\n        \"Id\": \"abc\",".to_string()) });
    let lines = screen(&mut app, 120, 12);
    let (x, y) = find(&lines, "abc");
    mouse(&mut app, down, x, y);
    mouse(&mut app, drag, x + 2, y);
    mouse(&mut app, up, x + 2, y);
    assert_eq!(app.clipboard.taken(), Some("abc"));
    // Dans le terminal, un clic rend le clavier au shell : rien ne s'y sélectionne.
    press(&mut app, "T");
    screen(&mut app, 120, 12);
    mouse(&mut app, down, x, y);
    assert!(!app.selecting);
}

#[test]
fn y_copies_what_the_line_stands_for() {
    let mut app = app();
    press(&mut app, "jjjjjyy");
    assert_eq!(app.clipboard.taken(), Some("shop-web-1"));
    press(&mut app, "yh");
    assert_eq!(app.clipboard.taken(), Some("shop-web-1ff"));
    press(&mut app, "yp");
    assert_eq!(app.clipboard.taken(), Some("8080:80"));
    press(&mut app, "yf");
    assert_eq!(app.clipboard.taken(), Some("/srv/shop"));
    // Sur l'en-tête d'un projet, la ligne vaut son nom.
    press(&mut app, "kkyy");
    assert_eq!(app.clipboard.taken(), Some("shop"));
}

#[test]
fn a_recreated_container_has_its_logs_read_again() {
    let mut app = app();
    press(&mut app, "G⏎");
    app.ran.clear();
    // Le même nom, un autre identifiant : compose l'a recréé.
    let mut fleet = fleet();
    fleet[3].id = "f".repeat(64);
    app.take(Msg::Snapshot(Ok(fleet.clone())));
    assert_eq!(app.ran.pop().unwrap(), ["logs", "--follow", "--tail", "1000", "redis"]);
    // Retiré, son détail se referme.
    fleet.remove(3);
    app.take(Msg::Snapshot(Ok(fleet)));
    assert!(app.detail.is_none());
    assert_eq!(app.flash(), Some(("redis is gone", false)));
}

#[test]
fn docker_out_of_reach_is_said_in_the_list() {
    let mut app = App::new(Docker::new("docker"), true);
    assert!(screen(&mut app, 100, 10)[4].contains("Reading the containers"));
    app.take(Msg::Snapshot(Err("Cannot connect to the Docker daemon".to_string())));
    let lines = screen(&mut app, 100, 10);
    assert!(lines[0].contains("docker error"));
    assert!(lines[4].contains("Cannot read from docker: Cannot connect to the Docker daemon"));
    // Il répond de nouveau : la liste revient.
    app.take(Msg::Snapshot(Ok(fleet())));
    assert!(screen(&mut app, 100, 14)[3].contains("blog"));
}

#[test]
fn the_list_draws_its_groups_and_buttons() {
    let mut app = app();
    let lines = screen(&mut app, 120, 14);
    assert!(lines[0].contains("containers") && lines[0].contains("4 running of 7 containers"), "{}", lines[0]);
    assert!(lines[3].starts_with("▌▾ ▣ blog  0/2"), "{}", lines[3]);
    // Un trait fin descend du chevron le long des containers du projet, et
    // s'arrête au dernier ; ils sont un peu en retrait de l'en-tête.
    assert!(lines[4].starts_with(" │  ○ db-1") && lines[5].starts_with(" ╵  ○ web-1"), "{}\n{}", lines[4], lines[5]);
    assert!(lines[7].starts_with(" │  ● api-1"), "{}", lines[7]);
    assert!(lines[9].starts_with(" ╵  ○ worker-1"), "{}", lines[9]);
    assert!(lines[7].contains("Up 2 hours") && lines[7].ends_with("■  ↻  $  ✕"), "{}", lines[7]);
    assert!(lines[10].starts_with(" ◐ portainer"), "{}", lines[10]);
    // À côté du détail, la liste ne garde que les noms.
    press(&mut app, "⏎");
    let lines = screen(&mut app, 120, 14);
    assert!(lines[4].starts_with(" │  ○ db-1") && !lines[4].contains("Exited"), "{}", lines[4]);
    assert!(lines[2].contains("Logs"));
    // Replié, un projet n'a plus de trait sous son chevron.
    press(&mut app, "⎋c");
    let lines = screen(&mut app, 120, 14);
    assert!(lines[3].starts_with("▌▸ ▣ blog") && lines[4].starts_with(" ▾ ▣ shop"), "{}\n{}", lines[3], lines[4]);
}

#[test]
fn container_buttons_light_up_under_the_cursor_and_project_buttons_always() {
    use ratatui::style::Color;
    let mut app = app();
    // La couleur du premier bouton de chaque ligne : arrêter, ou démarrer.
    let firsts = |app: &mut App| -> Vec<Option<Color>> {
        let buf = buffer(app, 120, 14);
        (3..12).map(|y| app.hit.buttons.iter().find(|(rect, ..)| rect.y == y).map(|(rect, ..)| buf[(rect.x, rect.y)].fg)).collect()
    };
    let (dim, green, red) = (Some(Color::DarkGray), Some(Color::LightGreen), Some(Color::LightRed));
    // Le curseur est sur l'en-tête de blog : seuls les projets sont en couleur.
    assert_eq!(firsts(&mut app), [green, dim, dim, red, dim, dim, dim, dim, dim]);
    // Sur un container, ses boutons s'allument ; ceux des projets ne bougent pas.
    press(&mut app, "jjjj");
    assert_eq!(cursor(&app), "shop-api-1");
    assert_eq!(firsts(&mut app), [green, dim, dim, red, red, dim, dim, dim, dim]);
}
