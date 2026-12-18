//! Clavier et souris de `dockercontainer` : chaque touche, chaque geste devient
//! une action de l'application.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;

use crate::container::app::{Action, App, Button, Menu, Prompt, Tab, Verb};
use crate::container::ui;
use crate::kit::term::Screen;

/// Lignes défilées par cran de molette.
const WHEEL: isize = 3;

impl Screen for App {
    fn tick(&mut self) -> bool {
        App::tick(self)
    }

    fn busy(&self) -> bool {
        App::busy(self)
    }

    fn on_key(&mut self, key: KeyEvent) -> bool {
        on_key(self, key).map(|action| self.apply(action)).is_some()
    }

    fn on_mouse(&mut self, mouse: MouseEvent) -> bool {
        on_mouse(self, mouse).map(|action| self.apply(action)).is_some()
    }

    fn on_paste(&mut self, text: &str) -> bool {
        self.apply(Action::Paste(text.to_string()));
        true
    }

    fn draw(&mut self, frame: &mut Frame) {
        ui::draw(frame, self);
    }

    fn should_quit(&self) -> bool {
        self.should_quit
    }
}

pub fn on_key(app: &App, key: KeyEvent) -> Option<Action> {
    // Le clavier est au shell du container : rien n'est un raccourci, pas même
    // Ctrl+C. L'application y reconnaît la sortie, `Ctrl+\` puis `Ctrl+N`.
    if app.typing && !app.help {
        return Some(Action::TermKey(key));
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return match key.code {
            KeyCode::Char('c') => Some(Action::Quit),
            _ if app.prompt.is_some() => None,
            // Les demi-pages et les pages de vi.
            KeyCode::Char('d') => Some(Action::Page(1, 2)),
            KeyCode::Char('u') => Some(Action::Page(-1, 2)),
            KeyCode::Char('f') => Some(Action::Page(1, 1)),
            KeyCode::Char('b') => Some(Action::Page(-1, 1)),
            _ => None,
        };
    }
    // Pendant une saisie ou sous un menu, les lettres ne sont pas des raccourcis.
    if app.prompt.is_some() && !app.help {
        // Une question se referme sur n'importe quelle touche : seul `y` y consent.
        if matches!(app.prompt, Some(Prompt::Confirm { .. })) && !matches!(key.code, KeyCode::Char(_)) {
            return Some(Action::PromptCancel);
        }
        return Some(match key.code {
            KeyCode::Char(c) => Action::PromptKey(c),
            KeyCode::Backspace => Action::PromptBackspace,
            KeyCode::Enter => Action::PromptSubmit,
            KeyCode::Esc => Action::PromptCancel,
            _ => return None,
        });
    }
    // Une touche tenue avec Alt ne vaut jamais la touche seule.
    if key.modifiers.contains(KeyModifiers::ALT) {
        return None;
    }
    Some(match key.code {
        KeyCode::Char('q') => Action::Back { quit: true },
        KeyCode::Esc => Action::Back { quit: false },
        KeyCode::Up | KeyCode::Char('k') => Action::Move(-1),
        KeyCode::Down | KeyCode::Char('j') => Action::Move(1),
        KeyCode::PageUp => Action::Page(-1, 1),
        KeyCode::PageDown | KeyCode::Char(' ') => Action::Page(1, 1),
        KeyCode::Home | KeyCode::Char('g') => Action::Top,
        KeyCode::End | KeyCode::Char('G') => Action::Bottom,
        KeyCode::Enter => Action::Open,
        KeyCode::Left | KeyCode::Char('h') => Action::Horizontal(-4),
        KeyCode::Right | KeyCode::Char('l') => Action::Horizontal(4),
        KeyCode::Char('z') => Action::ToggleWrap,
        KeyCode::Char('/') => Action::Find,
        KeyCode::Char('n') => Action::Step(1),
        KeyCode::Char('N') => Action::Step(-1),
        KeyCode::Tab => Action::Sibling(1),
        KeyCode::BackTab => Action::Sibling(-1),
        KeyCode::Char('R') => Action::Refresh,
        KeyCode::Char('y') => Action::Menu(Menu::Copy),
        KeyCode::Char('d') => Action::Menu(Menu::Delete),
        KeyCode::Char('v') => Action::Menu(Menu::View),
        KeyCode::Char('V') => Action::Pick,
        KeyCode::Char('c') => Action::ToggleFold,
        KeyCode::Char('C') => Action::ExpandAll,
        KeyCode::Char('s') => Action::Run(Verb::Toggle),
        KeyCode::Char('r') => Action::Run(Verb::Restart),
        KeyCode::Char('p') => Action::Run(Verb::Pause),
        KeyCode::Char('o') => Action::Browse,
        KeyCode::Char('L') => Action::OpenTab(Tab::Logs),
        KeyCode::Char('T') => Action::OpenTab(Tab::Terminal),
        KeyCode::Char('I') => Action::OpenTab(Tab::Inspect),
        KeyCode::Char('S') => Action::OpenTab(Tab::Stats),
        KeyCode::Char('-') => Action::Zoom(1),
        KeyCode::Char('+' | '=') => Action::Zoom(-1),
        KeyCode::Char('i' | 'a') => Action::Type,
        KeyCode::Char('?') => Action::ToggleHelp,
        KeyCode::Char(c @ '1'..='2') => Action::GoLevel(c as u8 - b'0'),
        _ => return None,
    })
}

/// Traduit un clic ou la molette en action, d'après les zones du dernier rendu.
pub fn on_mouse(app: &App, mouse: MouseEvent) -> Option<Action> {
    let hit = &app.hit;
    let pos = Position::new(mouse.column, mouse.row);
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            // Un clic referme le panneau des raccourcis, et un menu resté ouvert.
            if app.help {
                return Some(Action::ToggleHelp);
            }
            // Dans le terminal, le shell garde le clavier tant qu'on ne clique pas ailleurs.
            if app.typing && hit.body.contains(pos) {
                return None;
            }
            if matches!(app.prompt, Some(Prompt::Menu(_) | Prompt::Confirm { .. })) {
                return Some(Action::PromptCancel);
            }
            if let Some((_, button, target)) = hit.buttons.iter().find(|(rect, ..)| rect.contains(pos)) {
                return Some(Action::ClickButton(*button, target.clone()));
            }
            if let Some((_, project)) = hit.folds.iter().find(|(rect, _)| rect.contains(pos)) {
                return Some(Action::ClickFold(project.clone()));
            }
            if let Some((_, tab)) = hit.tabs.iter().find(|(rect, _)| rect.contains(pos)) {
                return Some(Action::OpenTab(*tab));
            }
            if hit.list.contains(pos) {
                // Sous la dernière ligne de la liste, il n'y a rien à sélectionner.
                let row = *hit.list_rows.get((mouse.row - hit.list.y) as usize)?;
                return Some(Action::ClickRow(row));
            }
            // Un clic dans le terminal lui rend le clavier ; un clic ailleurs le reprend.
            let terminal = app.detail.as_ref().is_some_and(|detail| detail.tab == Tab::Terminal);
            // Sur le texte des logs ou de l'inspection, le bouton commence une sélection.
            if app.detail.is_some() && !terminal && hit.body.contains(pos) {
                return Some(Action::SelectStart(pos));
            }
            match (terminal && hit.body.contains(pos), app.typing) {
                (true, false) => Some(Action::Type),
                (false, true) => Some(Action::Untype),
                _ => None,
            }
        }
        MouseEventKind::Drag(MouseButton::Left) if app.selecting => Some(Action::SelectDrag(pos)),
        MouseEventKind::Up(MouseButton::Left) if app.selecting => Some(Action::SelectEnd),
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            let delta = if mouse.kind == MouseEventKind::ScrollUp { -WHEEL } else { WHEEL };
            if hit.body.contains(pos) {
                Some(Action::ScrollDetail(delta))
            } else if hit.list.contains(pos) {
                Some(Action::ScrollList(delta))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Écrit la liste en texte, sans interface : utile pour vérifier ce que l'outil
/// lit de docker.
pub fn dump(app: &App) {
    use crate::container::model::Row;
    for row in &app.rows {
        match row {
            Row::Group { project, total, up, .. } => println!("{project}  {up}/{total} running"),
            Row::Item { index, nested } => {
                let container = &app.containers[*index];
                let (indent, name) = if *nested { ("  ", container.short_name()) } else { ("", container.name.as_str()) };
                println!("{indent}{name}  {}  {}  {}", container.image, container.status, container.ports);
            }
        }
    }
}

/// Bouton d'une ligne : ce qu'il fait d'un clic.
pub const ROW_BUTTONS: [Button; 4] =
    [Button::Do(Verb::Toggle), Button::Do(Verb::Restart), Button::Open(Tab::Terminal), Button::Do(Verb::Remove { force: false, volumes: false })];

/// Boutons de l'en-tête du détail.
pub const DETAIL_BUTTONS: [Button; 4] =
    [Button::Do(Verb::Toggle), Button::Do(Verb::Restart), Button::Do(Verb::Pause), Button::Do(Verb::Remove { force: false, volumes: false })];
