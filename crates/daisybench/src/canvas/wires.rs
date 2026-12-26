//! Shapes of wires. A board only says which pins belong together; how they are
//! joined is worked out here.

use board_core::{Net, PinRef};
use eframe::egui::{Align2, Color32, Painter, Pos2, Stroke, Vec2, vec2};

use super::View;
use crate::document::PinId;
use crate::theme;

const STEPS: usize = 24;

pub struct Wire {
    pub net: String,
    pub names: [PinRef; 2],
    /// The pins on one side of this wire, for cutting it.
    pub side: Vec<PinId>,
    /// On the grid.
    pub path: Vec<Pos2>,
}

impl Wire {
    pub fn distance(&self, point: Pos2) -> f32 {
        let segments = self.path.windows(2);
        let distances = segments.map(|s| distance_to_segment(point, s[0], s[1]));
        distances.fold(f32::INFINITY, f32::min)
    }
}

fn distance_to_segment(point: Pos2, a: Pos2, b: Pos2) -> f32 {
    let along = b - a;
    let share = (point - a).dot(along) / along.length_sq().max(1e-9);
    point.distance(a + share.clamp(0.0, 1.0) * along)
}

/// Joins the pins of a net with as little wire as possible. `end` tells where a
/// pin is and in which direction a wire leaves it.
pub fn connect(
    net: &Net,
    pins: &[PinId],
    names: impl Fn(PinId) -> PinRef,
    end: impl Fn(PinId) -> Option<(Pos2, Vec2)>,
) -> Vec<Wire> {
    let ends: Vec<(PinId, Pos2, Vec2)> = pins
        .iter()
        .filter_map(|&pin| end(pin).map(|(at, out)| (pin, at, out)))
        .collect();
    let edges = spanning_tree(&ends.iter().map(|e| e.1).collect::<Vec<_>>());
    let wires = edges.iter().map(|&(a, b)| {
        let side = side_of(&edges, ends.len(), (a, b));
        Wire {
            net: net.name.clone(),
            names: [names(ends[a].0), names(ends[b].0)],
            side: side.into_iter().map(|i| ends[i].0).collect(),
            path: curve((ends[a].1, ends[a].2), (ends[b].1, ends[b].2)),
        }
    });
    wires.collect()
}

/// Pairs of points that connect all of them with the least total distance.
fn spanning_tree(points: &[Pos2]) -> Vec<(usize, usize)> {
    let mut edges = Vec::new();
    // For each point outside of the tree, the nearest one inside.
    let mut nearest: Vec<Option<usize>> = vec![Some(0); points.len()];
    if let Some(first) = nearest.first_mut() {
        *first = None;
    }
    let distance = |a: usize, b: usize| points[a].distance_sq(points[b]);
    while let Some((next, from)) = nearest
        .iter()
        .enumerate()
        .filter_map(|(point, from)| Some((point, (*from)?)))
        .min_by(|a, b| distance(a.0, a.1).total_cmp(&distance(b.0, b.1)))
    {
        edges.push((from, next));
        nearest[next] = None;
        for (point, from) in nearest.iter_mut().enumerate() {
            if from.is_some_and(|f| distance(point, next) < distance(point, f)) {
                *from = Some(next);
            }
        }
    }
    edges
}

/// The points that can still be reached from `cut.0` without the edge `cut`.
fn side_of(edges: &[(usize, usize)], count: usize, cut: (usize, usize)) -> Vec<usize> {
    let mut reached = vec![false; count];
    let mut open = vec![cut.0];
    while let Some(point) = open.pop() {
        reached[point] = true;
        for &edge in edges.iter().filter(|e| **e != cut) {
            for (from, to) in [edge, (edge.1, edge.0)] {
                if from == point && !reached[to] {
                    open.push(to);
                }
            }
        }
    }
    (0..count).filter(|&i| reached[i]).collect()
}

/// A smooth line that leaves both pins in their direction.
fn curve((a, out_a): (Pos2, Vec2), (b, out_b): (Pos2, Vec2)) -> Vec<Pos2> {
    let reach = (0.45 * a.distance(b)).clamp(0.6, 7.0);
    let (c, d) = (a + reach * out_a, b + reach * out_b);
    (0..=STEPS)
        .map(|i| {
            let t = i as f32 / STEPS as f32;
            let s = 1.0 - t;
            let weights = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
            let points = [a, b, c, d].map(Pos2::to_vec2);
            let [a, b, c, d] = points;
            (weights[0] * a + weights[1] * c + weights[2] * d + weights[3] * b).to_pos2()
        })
        .collect()
}

/// Shows that a pin is on a supply net, without a wire.
pub fn supply_symbol(painter: &Painter, view: &View, at: Pos2, out: Vec2, net: &Net) {
    let (start, end) = (view.screen(at), view.screen(at + 0.75 * out));
    let width = (0.1 * view.zoom).clamp(1.0, 3.0);
    let line = |a, b, color: Color32| painter.line_segment([a, b], Stroke::new(width, color));
    if net.rail_volts == Some(0.0) {
        line(start, end, theme::DIM);
        let across = vec2(out.y, out.x);
        for (step, half) in [(0.0, 0.42), (0.18, 0.26), (0.36, 0.1)] {
            let middle = end + view.zoom * step * out;
            let half = view.zoom * half * across;
            line(middle - half, middle + half, theme::DIM);
        }
        return;
    }
    line(start, end, theme::SUPPLY);
    let Some(font) = view.font(0.55) else {
        return;
    };
    let align = if out.x > 0.0 {
        Align2::LEFT_CENTER
    } else if out.x < 0.0 {
        Align2::RIGHT_CENTER
    } else if out.y > 0.0 {
        Align2::CENTER_TOP
    } else {
        Align2::CENTER_BOTTOM
    };
    let at = end + 0.12 * view.zoom * out;
    painter.text(at, align, &net.name, font, theme::SUPPLY);
}

#[cfg(test)]
mod tests {
    use board_core::resolve::Owner;
    use eframe::egui::pos2;

    use super::*;

    fn wires(points: &[(f32, f32)]) -> Vec<Wire> {
        let net = Net {
            name: "N".to_owned(),
            rail_volts: None,
            pins: Vec::new(),
        };
        let pins: Vec<PinId> = (0..points.len()).map(|i| (Owner::Mcu, i)).collect();
        connect(
            &net,
            &pins,
            |pin| PinRef::new("U1", pin.1.to_string()),
            |pin| Some((points[pin.1].into(), vec2(1.0, 0.0))),
        )
    }

    #[test]
    fn a_net_is_joined_the_short_way() {
        let wires = wires(&[(0.0, 0.0), (10.0, 0.0), (2.0, 0.0), (9.0, 0.0)]);
        let ends = |w: &Wire| format!("{} {}", w.names[0].pin, w.names[1].pin);
        assert_eq!(
            wires.iter().map(ends).collect::<Vec<_>>(),
            ["0 2", "2 3", "3 1"]
        );
        // Cutting the middle wire leaves two pins on each side.
        let side: Vec<usize> = wires[1].side.iter().map(|p| p.1).collect();
        assert_eq!(side, [0, 2]);
        assert_eq!(wires[0].path[0], pos2(0.0, 0.0));
        assert_eq!(wires[0].path[STEPS], pos2(2.0, 0.0));
        assert!(wires[1].distance(pos2(2.5, 0.0)) < 0.3);
        assert!(wires[1].distance(pos2(5.0, 9.0)) > 5.0);
    }

    #[test]
    fn small_nets_need_no_wires() {
        assert!(wires(&[]).is_empty());
        assert!(wires(&[(1.0, 1.0)]).is_empty());
    }
}
