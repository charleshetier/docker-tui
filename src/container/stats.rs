//! L'onglet Stats du détail : ce que consomme un container, ou un projet
//! compose entier, courbe par courbe au-dessus d'un même axe du temps.

use std::time::Duration;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::container::app::{App, SERVICE_TINTS, SPANS};
use crate::container::model::{Container, Target};
use crate::container::ui::say;
use crate::kit::chart::{self, Curve};
use crate::kit::paint::{DIM, put, put_right, width};
use crate::kit::stats::{self, Point, Stat, Window, human};

/// Place de l'échelle, à gauche des courbes.
const GUTTER: u16 = 10;

/// Teintes des courbes d'un container : son processeur, sa mémoire, puis ce
/// qui entre et ce qui sort, les mêmes pour le réseau et pour le disque.
const CPU: Color = Color::LightGreen;
const MEM: Color = Color::LightBlue;
const IN: Color = Color::Cyan;
const OUT: Color = Color::Yellow;

/// Ce qui s'écrit à la place d'une valeur qui n'est pas mesurée à présent.
const NONE: &str = "—";

const MIB: f64 = 1024.0 * 1024.0;

/// Les valeurs d'une courbe, sa teinte, et si l'aire dessous est pleine.
type Drawn = (Vec<Option<f64>>, Color, bool);

/// Un volet : une grandeur, ce qu'elle vaut, et ses courbes.
struct Panel {
    name: &'static str,
    /// Ce qu'elle vaut à présent, morceau par morceau, chacun dans sa teinte.
    now: Vec<(String, Color)>,
    /// Ce qu'on en dit à droite, du plus utile au moins utile : il n'en reste
    /// que ce qui tient.
    said: Vec<String>,
    curves: Vec<Drawn>,
    /// Le haut de l'échelle, et comment il s'écrit.
    top: f64,
    scale: String,
    /// Sa part de la hauteur.
    weight: usize,
}

impl Panel {
    /// L'échelle va de zéro à la première valeur ronde au-dessus de la plus
    /// haute mesure ; `floor` est le moins qu'elle montre, pour qu'un
    /// container au repos ne voie pas son bruit grossi à toute la hauteur.
    fn new(name: &'static str, weight: usize, curves: Vec<Drawn>, (floor, base, label): (f64, f64, fn(f64) -> String)) -> Panel {
        let peak = curves.iter().flat_map(|(values, ..)| values.iter().flatten()).copied().fold(floor, f64::max);
        let top = chart::ceiling(peak, base);
        Panel { name, now: Vec::new(), said: Vec::new(), curves, top, scale: label(top), weight }
    }
}

fn percent(value: f64) -> String {
    format!("{value:.1}%")
}

/// Le haut d'une échelle en pour cent : sans décimale quand il n'en a pas.
fn round_percent(value: f64) -> String {
    if value.fract() == 0.0 { format!("{value:.0}%") } else { percent(value) }
}

fn rate(bytes: f64) -> String {
    format!("{}/s", human(bytes))
}

fn count(value: f64) -> String {
    format!("{value:.0}")
}

/// Ce qu'une grandeur vaut à présent, ou un tiret si elle n'est pas mesurée.
fn present(now: Option<f64>, write: fn(f64) -> String) -> String {
    now.map_or(NONE.to_string(), write)
}

fn tint(at: usize) -> Color {
    SERVICE_TINTS[at % SERVICE_TINTS.len()]
}

/// Les volets d'une cible sur une fenêtre de temps, puis sa ligne des
/// processus ; aucun volet si rien n'y a été mesuré.
fn panels(app: &App, members: &[&Container], single: bool, window: &Window) -> (Vec<Panel>, Option<Panel>) {
    let track = |pick: &dyn Fn(&Point) -> Option<f64>| -> Vec<Vec<Option<f64>>> { members.iter().map(|c| window.values(&c.name, pick)).collect() };
    let total = |tracks: &[Vec<Option<f64>>]| stats::summary(&stats::sum(tracks));
    // Ce que docker a compté depuis le démarrage, tous containers ajoutés.
    let counted = |pick: fn(&Stat) -> Option<(f64, f64)>| {
        members.iter().filter_map(|c| pick(app.history.latest(&c.name)?)).reduce(|sum, each| (sum.0 + each.0, sum.1 + each.1))
    };
    // Un container seul a sa courbe, pleine. Un projet en a une par
    // container, chacune dans la teinte du sien.
    let each = |tracks: Vec<Vec<Option<f64>>>, color: Color| -> Vec<Drawn> {
        tracks.into_iter().enumerate().map(|(at, values)| (values, if single { color } else { tint(at) }, single)).collect()
    };
    let shade = |color: Color| if single { color } else { Color::Reset };
    let mut panels = Vec::new();

    let cpu = track(&|point| Some(point.cpu));
    let Some(sum) = total(&cpu) else { return (panels, None) };
    let mut panel = Panel::new("CPU", 3, each(cpu, CPU), (1.0, 1000.0, round_percent));
    panel.now = vec![(present(sum.now, percent), shade(CPU))];
    panel.said = vec![format!("max {}", percent(sum.max)), format!("avg {}", percent(sum.avg))];
    panels.push(panel);

    let mem = track(&|point| Some(point.mem));
    if let Some(sum) = total(&mem) {
        let mut panel = Panel::new("MEMORY", 3, each(mem, MEM), (MIB, 1024.0, human));
        panel.now = vec![(present(sum.now, human), shade(MEM))];
        // Ce qu'un container seul peut prendre au plus, et la part qu'il en a prise.
        let limit = members.first().filter(|_| single).and_then(|c| app.history.latest(&c.name)?.limit).filter(|limit| *limit > 0.0);
        if let (Some(used), Some(limit)) = (sum.now, limit) {
            panel.now.push((format!("of {} · {:.1}%", human(limit), used / limit * 100.0), DIM));
        }
        panel.said = vec![format!("max {}", human(sum.max)), format!("avg {}", human(sum.avg))];
        panels.push(panel);
    }

    // Le réseau et le disque : ce qui entre, ce qui sort. Un container seul a
    // une courbe pour chacun ; dans un projet, chaque container a la sienne,
    // qui les ajoute.
    type Flow = (&'static str, (&'static str, &'static str), fn(&Point) -> Option<(f64, f64)>, fn(&Stat) -> Option<(f64, f64)>);
    let flows: [Flow; 2] = [("NETWORK", ("↓", "↑"), |point| point.net, |stat| stat.net), ("DISK", ("read", "write"), |point| point.disk, |stat| stat.disk)];
    for (name, (into, out), rates, totals) in flows {
        let (entered, left) = (track(&|point| rates(point).map(|(entered, _)| entered)), track(&|point| rates(point).map(|(_, left)| left)));
        let (Some(sum_in), Some(sum_out)) = (total(&entered), total(&left)) else { continue };
        let curves: Vec<Drawn> = match single {
            true => entered.iter().map(|values| (values.clone(), IN, false)).chain(left.iter().map(|values| (values.clone(), OUT, false))).collect(),
            false => entered.iter().zip(&left).enumerate().map(|(at, (entered, left))| (stats::sum(&[entered.clone(), left.clone()]), tint(at), false)).collect(),
        };
        let mut panel = Panel::new(name, 2, curves, (1024.0, 1024.0, rate));
        panel.now = vec![(format!("{into} {}", present(sum_in.now, rate)), shade(IN)), (format!("{out} {}", present(sum_out.now, rate)), shade(OUT))];
        panel.said = vec![format!("max {into} {} {out} {}", rate(sum_in.max), rate(sum_out.max))];
        if let Some((entered, left)) = counted(totals) {
            panel.said.push(format!("total {into} {} {out} {}", human(entered), human(left)));
        }
        panels.push(panel);
    }

    // Les processus n'ont pas de courbe : une ligne suffit à les dire.
    let pids = total(&track(&|point| point.pids)).map(|sum| {
        let mut line = Panel::new("PIDS", 0, Vec::new(), (1.0, 1000.0, count));
        line.now = vec![(present(sum.now, count), Color::Reset)];
        line.said = vec![format!("max {}", count(sum.max)), format!("avg {}", count(sum.avg))];
        line
    });
    (panels, pids)
}

/// Une entrée de la légende d'un projet : la pastille d'un container, dans la
/// teinte de ses courbes, et ce qu'il consomme à présent.
type Entry = (&'static str, Color, String);

/// La légende d'un projet, rangée sur deux lignes au plus.
fn legend(app: &App, members: &[&Container], room: u16) -> Vec<Vec<Entry>> {
    let mut lines: Vec<Vec<Entry>> = Vec::new();
    let mut used = 0;
    for (at, container) in members.iter().enumerate() {
        let entry: Entry = match app.history.latest(&container.name) {
            Some(stat) => ("●", tint(at), format!("{} {} · {}", container.short_name(), percent(stat.cpu), human(stat.mem))),
            None => ("○", DIM, container.short_name().to_string()),
        };
        let wide = 2 + width(&entry.2);
        let full = lines.len() == 2;
        match lines.last_mut() {
            Some(line) if used + 3 + wide <= room => {
                line.push(entry);
                used += 3 + wide;
            }
            _ if !full => {
                lines.push(vec![entry]);
                used = wide;
            }
            _ => break,
        }
    }
    lines
}

/// La ligne de titre d'un volet : son nom, ce qu'il vaut, et à droite ce
/// qu'on en dit, tant que ça tient.
fn draw_title(buf: &mut Buffer, (x, y, end): (u16, u16, u16), panel: &Panel) {
    let mut x = put(buf, x, y, end, panel.name, Style::new().add_modifier(Modifier::BOLD));
    for (text, color) in &panel.now {
        x = put(buf, x + 2, y, end, text, Style::new().fg(*color));
    }
    let room = end.saturating_sub(x + 3);
    let mut kept = String::new();
    for piece in &panel.said {
        let longer = if kept.is_empty() { piece.clone() } else { format!("{kept} · {piece}") };
        if width(&longer) > room {
            break;
        }
        kept = longer;
    }
    put_right(buf, x, y, end, &kept, Style::new().fg(DIM));
}

pub fn draw(buf: &mut Buffer, app: &App, area: Rect) {
    let Some(detail) = &app.detail else { return };
    let (seconds, span) = SPANS[app.span.min(SPANS.len() - 1)];
    let window = app.history.window(Duration::from_secs(seconds));
    let members = app.members(&detail.target);
    let single = matches!(detail.target, Target::Container(_));
    let (mut panels, mut pids) = panels(app, &members, single, &window);
    if panels.is_empty() {
        let text = match members.iter().any(|c| c.is_up()) {
            true => "Waiting for the first measures…".to_string(),
            false => format!("{} is not running: nothing measured in the last {span}.", detail.target.name()),
        };
        return say(buf, area, &text);
    }
    let end = area.right().saturating_sub(1);
    let plot_x = area.x + GUTTER;
    if end < plot_x + 8 || area.height < 3 {
        return say(buf, area, "No room for the curves.");
    }
    let mut legend = if single { Vec::new() } else { legend(app, &members, end.saturating_sub(area.x + 1)) };

    // Ce qui ne tient pas en hauteur s'en va, du moins utile au plus utile :
    // le disque et le réseau, la ligne des processus, la légende, la mémoire,
    // puis l'axe du temps.
    let height = area.height as usize;
    let mut axis = 1;
    let short = |panels: usize, pids: bool, legend: usize, axis: usize| height < panels * 3 + axis + usize::from(pids) + legend;
    while panels.len() > 2 && short(panels.len(), pids.is_some(), legend.len(), axis) {
        panels.pop();
    }
    if short(panels.len(), pids.is_some(), legend.len(), axis) {
        pids = None;
    }
    if short(panels.len(), false, legend.len(), axis) {
        legend.clear();
    }
    while panels.len() > 1 && short(panels.len(), false, 0, axis) {
        panels.pop();
    }
    if short(panels.len(), false, 0, axis) {
        axis = 0;
    }
    // Chaque volet a son titre et deux lignes de courbes au moins ; le reste
    // de la hauteur se partage selon la part de chacun.
    let fixed = axis + usize::from(pids.is_some()) + legend.len() + panels.len();
    let spare = height - fixed - panels.len() * 2;
    let weights: usize = panels.iter().map(|panel| panel.weight).sum();
    let mut rows: Vec<usize> = panels.iter().map(|panel| 2 + spare * panel.weight / weights.max(1)).collect();
    let rest = height - fixed - rows.iter().sum::<usize>();
    rows.iter_mut().take(rest).for_each(|rows| *rows += 1);

    let dim = Style::new().fg(DIM);
    let mut y = area.y;
    for (panel, rows) in panels.iter().zip(rows) {
        draw_title(buf, (area.x + 1, y, end), panel);
        let plot = Rect::new(plot_x, y + 1, end - plot_x, rows as u16);
        put_right(buf, area.x, plot.y, plot_x - 1, &panel.scale, dim);
        put_right(buf, area.x, plot.bottom() - 1, plot_x - 1, "0", dim);
        let curves: Vec<Curve> = panel.curves.iter().map(|(values, color, fill)| Curve { values, color: *color, fill: *fill }).collect();
        chart::draw(buf, plot, &window.xs, &curves, panel.top);
        y = plot.bottom();
    }
    if axis == 1 {
        put(buf, plot_x, y, end, &format!("{span} ago"), dim);
        put_right(buf, plot_x, y, end, "now", dim);
        y += 1;
    }
    if let Some(pids) = &pids {
        draw_title(buf, (area.x + 1, y, end), pids);
        y += 1;
    }
    for line in &legend {
        let mut x = area.x + 1;
        for (glyph, color, text) in line {
            x = put(buf, x, y, end, glyph, Style::new().fg(*color));
            x = put(buf, x + 1, y, end, text, Style::new()) + 3;
        }
        y += 1;
    }
}
