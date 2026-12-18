//! Courbes en points braille : chaque case du terminal en porte deux de large
//! et quatre de haut, ce qui donne à une courbe huit fois la finesse du texte.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

/// Le point de chaque rang d'une case braille, de haut en bas, à gauche puis à
/// droite.
const DOTS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];

/// Une courbe : ses valeurs, mesure par mesure, un blanc là où il n'y en a pas.
pub struct Curve<'a> {
    pub values: &'a [Option<f64>],
    pub color: Color,
    /// L'aire sous la courbe est pleine : pour une courbe seule, qui se lit
    /// alors d'un coup d'œil.
    pub fill: bool,
}

/// Trace des courbes dans `area`. `xs` place chaque mesure en largeur, de 0 (le
/// bord gauche) à 1 (le bord droit) ; le bord bas vaut zéro, le haut `top`. Là
/// où deux courbes passent par la même case, elle prend la teinte de la
/// dernière.
pub fn draw(buf: &mut Buffer, area: Rect, xs: &[f64], curves: &[Curve], top: f64) {
    let (width, height) = (area.width as usize, area.height as usize);
    let (cols, rows) = (width * 2, height * 4);
    if cols == 0 || rows == 0 || top.is_nan() || top <= 0.0 {
        return;
    }
    let mut cells: Vec<(u8, Color)> = vec![(0, Color::Reset); width * height];
    let level = |value: f64| ((value / top).clamp(0.0, 1.0) * (rows - 1) as f64).round() as usize;
    for curve in curves {
        let mut before: Option<usize> = None;
        for (col, height) in heights(xs, curve.values, cols).into_iter().enumerate() {
            let Some(at) = height.map(level) else {
                before = None;
                continue;
            };
            // Pleine, la courbe descend jusqu'en bas. Sinon elle rejoint le
            // point d'avant : elle reste d'un seul trait quand elle monte ou
            // descend de plus d'un rang.
            let (low, high) = match (curve.fill, before) {
                (true, _) => (0, at),
                (false, Some(before)) if before + 1 < at => (before + 1, at),
                (false, Some(before)) if at + 1 < before => (at, before - 1),
                _ => (at, at),
            };
            for row in low..=high {
                let cell = &mut cells[(rows - 1 - row) / 4 * width + col / 2];
                *cell = (cell.0 | DOTS[(rows - 1 - row) % 4][col % 2], curve.color);
            }
            before = Some(at);
        }
    }
    for (at, (dots, color)) in cells.into_iter().enumerate().filter(|(_, (dots, _))| *dots != 0) {
        let symbol = char::from_u32(0x2800 + u32::from(dots)).unwrap_or(' ');
        buf[(area.x + (at % width) as u16, area.y + (at / width) as u16)].set_char(symbol).set_fg(color);
    }
}

/// La hauteur d'une courbe sur chaque colonne de points. Entre deux mesures
/// qui se suivent, elle va droit de l'une à l'autre ; de plusieurs mesures sur
/// une même colonne, la plus haute l'emporte, pour qu'aucun pic ne se perde ;
/// un blanc dans les mesures en laisse un dans la courbe.
fn heights(xs: &[f64], values: &[Option<f64>], cols: usize) -> Vec<Option<f64>> {
    let mut heights: Vec<Option<f64>> = vec![None; cols];
    let last = (cols - 1) as f64;
    let mut raise = |col: usize, value: f64| heights[col] = Some(heights[col].map_or(value, |height| height.max(value)));
    let mut before: Option<(f64, f64)> = None;
    for (x, value) in xs.iter().zip(values) {
        let Some(value) = *value else {
            before = None;
            continue;
        };
        let x = (x * last).clamp(0.0, last);
        raise(x.round() as usize, value);
        if let Some((x0, v0)) = before.filter(|(x0, _)| x > *x0) {
            for col in x0.ceil() as usize..=x.floor() as usize {
                raise(col, v0 + (value - v0) * (col as f64 - x0) / (x - x0));
            }
        }
        before = Some((x, value));
    }
    heights
}

/// Le haut d'une échelle : la première valeur ronde à partir de `max`. `base`
/// vaut 1000, ou 1024 pour des octets, dont les unités vont de 1024 en 1024.
pub fn ceiling(max: f64, base: f64) -> f64 {
    const STEPS: [f64; 9] = [1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0];
    if max.is_nan() || max <= 0.0 {
        return 1.0;
    }
    // L'unité où `max` s'écrit, puis sa décade dans cette unité.
    let unit = base.powf((max.ln() / base.ln()).floor());
    let scaled = max / unit;
    let decade = 10f64.powf(scaled.log10().floor());
    let step = STEPS.iter().copied().find(|step| step * decade >= scaled * (1.0 - 1e-9)).unwrap_or(10.0);
    step * decade * unit
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trace des courbes et rend les lignes de l'écran.
    fn plot(width: u16, height: u16, xs: &[f64], curves: &[Curve], top: f64) -> Vec<String> {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        draw(&mut buf, area, xs, curves, top);
        (0..height).map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect()).collect()
    }

    fn curve(values: &[Option<f64>], fill: bool) -> Curve<'_> {
        Curve { values, color: Color::Green, fill }
    }

    #[test]
    fn a_curve_goes_straight_from_one_measure_to_the_next() {
        // Deux mesures, de zéro au plus haut : une diagonale d'un bord à l'autre.
        let xs = [0.0, 1.0];
        assert_eq!(plot(4, 2, &xs, &[curve(&[Some(0.0), Some(8.0)], false)], 8.0), ["  ⡠⠊", "⡠⠊  "]);
        // Pleine, elle porte tout ce qu'il y a dessous.
        assert_eq!(plot(4, 2, &xs, &[curve(&[Some(0.0), Some(8.0)], true)], 8.0), ["  ⣠⣾", "⣠⣾⣿⣿"]);
    }

    #[test]
    fn a_flat_line_at_zero_still_shows() {
        assert_eq!(plot(3, 2, &[0.0, 1.0], &[curve(&[Some(0.0), Some(0.0)], false)], 5.0), ["   ", "⣀⣀⣀"]);
        // Sans mesure, il n'y a rien à tracer.
        assert_eq!(plot(3, 2, &[0.0, 1.0], &[curve(&[None, None], false)], 5.0), ["   ", "   "]);
    }

    #[test]
    fn a_gap_in_the_measures_is_a_gap_in_the_curve() {
        let xs = [0.0, 0.25, 0.5, 0.75, 1.0];
        let values = [Some(4.0), Some(4.0), None, Some(4.0), Some(4.0)];
        assert_eq!(plot(4, 1, &xs, &[curve(&values, false)], 4.0), ["⠉⠁⠈⠉"]);
    }

    #[test]
    fn of_several_measures_on_one_column_the_highest_wins() {
        // Cent mesures sur quatre colonnes de points : le pic d'une seule
        // reste, sur la deuxième colonne, où elle tombe.
        let xs: Vec<f64> = (0..100).map(|at| at as f64 / 99.0).collect();
        let values: Vec<Option<f64>> = (0..100).map(|at| Some(if at == 40 { 4.0 } else { 0.0 })).collect();
        assert_eq!(plot(2, 1, &xs, &[curve(&values, true)], 4.0), ["⣸⣀"]);
    }

    #[test]
    fn a_cell_shared_by_two_curves_takes_the_colour_of_the_last() {
        let area = Rect::new(0, 0, 2, 1);
        let mut buf = Buffer::empty(area);
        let (low, high) = ([Some(0.0), Some(0.0)], [Some(4.0), Some(4.0)]);
        let curves = [Curve { values: &low, color: Color::Green, fill: false }, Curve { values: &high, color: Color::Red, fill: false }];
        draw(&mut buf, area, &[0.0, 1.0], &curves, 4.0);
        assert_eq!((buf[(0, 0)].symbol(), buf[(0, 0)].fg), ("⣉", Color::Red));
    }

    #[test]
    fn the_top_of_a_scale_is_a_round_value() {
        let close = |value: f64, expected: f64| assert!((value / expected - 1.0).abs() < 1e-9, "{value} is not {expected}");
        assert_eq!(ceiling(0.0, 1000.0), 1.0);
        close(ceiling(0.7, 1000.0), 0.8);
        close(ceiling(12.4, 1000.0), 15.0);
        close(ceiling(100.0, 1000.0), 100.0);
        close(ceiling(101.0, 1000.0), 150.0);
        close(ceiling(999.0, 1000.0), 1000.0);
        // Des octets : rond dans leur unité, pas en milliers.
        let mib = 1024.0 * 1024.0;
        close(ceiling(190.0 * mib, 1024.0), 200.0 * mib);
        close(ceiling(1.2 * 1024.0 * mib, 1024.0), 1.5 * 1024.0 * mib);
    }
}
