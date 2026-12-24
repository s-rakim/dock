//! Line drawings for the menu bar, on a grid of 16 by 16. They are written the
//! way SVG writes paths, as far as needed: M, L, H, V, A and Z, all absolute.

use crate::tiles::Sky;

/// Drawn with a line this wide, or filled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ink {
    Line(f32),
    Fill,
}

pub type Drawing = &'static [(Ink, &'static str)];

pub const SEARCH: Drawing = &[(Ink::Line(1.5), "M11.5 6.9 A4.6 4.6 0 1 1 2.3 6.9 A4.6 4.6 0 1 1 11.5 6.9 Z M10.3 10.3 L14 14")];

pub const CONTROLS: Drawing = &[
    (Ink::Fill, "M4.4 1.9 H11.6 A2.7 2.7 0 0 1 11.6 7.3 H4.4 A2.7 2.7 0 0 1 4.4 1.9 Z M13 4.6 A1.5 1.5 0 1 0 10 4.6 A1.5 1.5 0 1 0 13 4.6 Z"),
    (Ink::Line(1.2), "M4.4 9.3 H11.6 A2.1 2.1 0 0 1 11.6 13.5 H4.4 A2.1 2.1 0 0 1 4.4 9.3 Z"),
    (Ink::Fill, "M5.9 11.4 A1.5 1.5 0 1 1 2.9 11.4 A1.5 1.5 0 1 1 5.9 11.4 Z"),
];

/// A socket for a network cable.
pub const CABLE: Drawing = &[
    (Ink::Line(1.3), "M4.4 2 H11.6 A2.4 2.4 0 0 1 14 4.4 V11.6 A2.4 2.4 0 0 1 11.6 14 H4.4 A2.4 2.4 0 0 1 2 11.6 V4.4 A2.4 2.4 0 0 1 4.4 2 Z"),
    (Ink::Line(1.1), "M5.2 5 V7.2 M7.1 5 V7.2 M8.9 5 V7.2 M10.8 5 V7.2"),
    (Ink::Fill, "M5 14 V11.4 H6.4 V10 H9.6 V11.4 H11 V14 Z"),
];

/// From the dot outwards. As many as there are bars are drawn in full.
pub const WIFI: [Drawing; 4] = [
    &[(Ink::Fill, "M9.4 12.5 A1.4 1.4 0 1 1 6.6 12.5 A1.4 1.4 0 1 1 9.4 12.5 Z")],
    &[(Ink::Line(1.6), "M5.2 9.7 A4 4 0 0 1 10.8 9.7")],
    &[(Ink::Line(1.6), "M2.9 7.4 A7.2 7.2 0 0 1 13.1 7.4")],
    &[(Ink::Line(1.6), "M0.7 5.2 A10.3 10.3 0 0 1 15.3 5.2")],
];

/// Across a network that isn't there.
pub const NONE: Drawing = &[(Ink::Line(1.5), "M2.2 2.4 L13.6 13.8")];

const CLOUD: &str = "M4.6 13 H11.8 A2.7 2.7 0 0 0 12.3 7.65 A3.9 3.9 0 0 0 4.9 6.8 A3.15 3.15 0 0 0 4.6 13 Z";
const HIGH_CLOUD: &str = "M4.6 10.6 H11.8 A2.7 2.7 0 0 0 12.3 5.25 A3.9 3.9 0 0 0 4.9 4.4 A3.15 3.15 0 0 0 4.6 10.6 Z";
const LOW_CLOUD: &str = "M6.2 13.6 H12.6 A2.35 2.35 0 0 0 13 8.95 A3.4 3.4 0 0 0 6.6 8.2 A2.72 2.72 0 0 0 6.2 13.6 Z";

pub fn weather(sky: Sky) -> Drawing {
    match sky {
        Sky::Sun => &[
            (Ink::Line(1.4), "M11 8 A3 3 0 1 1 5 8 A3 3 0 1 1 11 8 Z"),
            (Ink::Line(1.4), "M8 1.4 V2.9 M8 13.1 V14.6 M1.4 8 H2.9 M13.1 8 H14.6 M3.3 3.3 L4.4 4.4 M11.6 11.6 L12.7 12.7 M3.3 12.7 L4.4 11.6 M11.6 4.4 L12.7 3.3"),
        ],
        Sky::Moon => &[(Ink::Line(1.4), "M13.6 9.7 A6 6 0 1 1 6.3 2.4 A4.9 4.9 0 0 0 13.6 9.7 Z")],
        Sky::MoonCloud => &[(Ink::Line(1.3), "M3.4 8.9 A4 4 0 0 1 6 1.9 A3.5 3.5 0 0 0 9.7 5.5"), (Ink::Line(1.4), LOW_CLOUD)],
        Sky::Cloud => &[(Ink::Line(1.4), CLOUD)],
        Sky::Fog => &[(Ink::Line(1.4), HIGH_CLOUD), (Ink::Line(1.3), "M3.4 12.9 H12.6 M5 15 H11")],
        Sky::Rain => &[(Ink::Line(1.4), HIGH_CLOUD), (Ink::Line(1.3), "M5.6 12.3 L4.8 14.8 M8.4 12.3 L7.6 14.8 M11.2 12.3 L10.4 14.8")],
        Sky::Snow => &[
            (Ink::Line(1.4), HIGH_CLOUD),
            (Ink::Fill, "M5.9 13.4 A0.9 0.9 0 1 1 4.1 13.4 A0.9 0.9 0 1 1 5.9 13.4 Z M8.9 14.4 A0.9 0.9 0 1 1 7.1 14.4 A0.9 0.9 0 1 1 8.9 14.4 Z M11.9 13.4 A0.9 0.9 0 1 1 10.1 13.4 A0.9 0.9 0 1 1 11.9 13.4 Z"),
        ],
        Sky::Storm => &[(Ink::Line(1.4), HIGH_CLOUD), (Ink::Line(1.3), "M8.9 11.6 L6.9 13.5 H9.1 L7.3 15.5")],
        Sky::SunCloud | Sky::Unknown => &[
            (Ink::Line(1.3), "M4 7.5 A2.7 2.7 0 1 1 8.2 4.6"),
            (Ink::Line(1.2), "M5.6 0.8 V1.7 M1.2 5.2 H2.1 M2.5 2.1 L3.2 2.8 M8.7 2.1 L8 2.8"),
            (Ink::Line(1.4), LOW_CLOUD),
        ],
    }
}

/// One step of a path. Arcs carry radius, whether the long way round, and
/// whether clockwise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Move(f32, f32),
    Line(f32, f32),
    Arc(f32, bool, bool, f32, f32),
    Close,
}

pub fn steps(path: &str) -> Vec<Step> {
    let mut out = vec![];
    let (mut x, mut y) = (0.0, 0.0);
    let mut rest = path;
    while let Some(at) = rest.find(|c: char| c.is_ascii_uppercase()) {
        let name = rest.as_bytes()[at];
        let after = &rest[at + 1..];
        let end = after.find(|c: char| c.is_ascii_uppercase()).unwrap_or(after.len());
        let n: Vec<f32> = after[..end].split_whitespace().filter_map(|n| n.parse().ok()).collect();
        rest = &after[end..];
        let step = match (name, n[..].as_ref()) {
            (b'M', &[a, b]) => Step::Move(a, b),
            (b'L', &[a, b]) => Step::Line(a, b),
            (b'H', &[a]) => Step::Line(a, y),
            (b'V', &[b]) => Step::Line(x, b),
            (b'A', &[r, _, _, long, clockwise, a, b]) => Step::Arc(r, long == 1.0, clockwise == 1.0, a, b),
            (b'Z', &[]) => Step::Close,
            _ => continue,
        };
        if let Step::Move(a, b) | Step::Line(a, b) | Step::Arc(_, _, _, a, b) = step {
            (x, y) = (a, b);
        }
        out.push(step);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_path() {
        use Sky::*;
        let skies = [Unknown, Sun, Moon, SunCloud, MoonCloud, Cloud, Fog, Rain, Snow, Storm];
        let all = skies.into_iter().map(weather).chain(WIFI).chain([SEARCH, CONTROLS, CABLE, NONE]);
        for (_, path) in all.flatten() {
            let letters = path.chars().filter(|c| c.is_ascii_uppercase()).count();
            let steps = steps(path);
            assert_eq!(steps.len(), letters, "{path}");
            assert!(matches!(steps[0], Step::Move(..)));
            for s in steps {
                if let Step::Move(x, y) | Step::Line(x, y) | Step::Arc(_, _, _, x, y) = s {
                    assert!((0.0..=16.0).contains(&x) && (0.0..=16.0).contains(&y), "{path}");
                }
            }
        }
    }

    #[test]
    fn keeps_track_of_where_it_is() {
        assert_eq!(steps("M1 2 H5 V7 Z"), [Step::Move(1.0, 2.0), Step::Line(5.0, 2.0), Step::Line(5.0, 7.0), Step::Close]);
    }
}
