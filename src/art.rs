//! What each icon on the dock is a picture of, and how it looks once the user's
//! settings have been applied. The dock and its settings window share this.

use crate::{
    pixels::Image,
    tiles::{self, Choice, Look, Own, Sky, Style},
};

#[derive(Clone)]
pub enum Art {
    App(Image),
    Own(Own),
    Calendar { month: String, day: String },
    Weather { sky: Sky, degrees: String },
    /// Looks right as it is, so it only gets a tile when asked for one.
    Bin(Image),
}

pub struct Painted {
    pub image: Image,
    pub text: Vec<Text>,
}

/// A centred line on a tile. Measures are shares of the tile's side.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub text: String,
    pub size: f32,
    pub weight: i32,
    /// Middle of the line, from the tile's top.
    pub y: f32,
    pub ink: [u8; 3],
    /// There is no tile behind it, so it brings some shade along.
    pub halo: bool,
}

/// `picture` is one the user chose to replace the icon.
pub fn paint(art: &Art, picture: Option<&Image>, side: u32, look: Look, choice: Choice) -> Painted {
    let mut text = vec![];
    let halo = look.style == Style::Bare && !matches!(choice, Choice::Color(_));
    let mut write = |t: &str, size, weight, y, ink| text.push(Text { text: t.into(), size, weight, y, ink, halo });
    let image = match (picture, art) {
        (Some(p), _) => {
            // Chosen for how it looks, so it keeps its colours.
            let style = if look.style == Style::Vivid { Style::Light } else { look.style };
            tiles::icon(p, side, Look { style, ..look }, choice)
        }
        (_, Art::App(i)) => tiles::icon(i, side, look, choice),
        (_, Art::Own(o)) => tiles::own(*o, side, look, choice).0,
        (_, Art::Bin(i)) => {
            let choice = if choice == Choice::Auto { Choice::None } else { choice };
            tiles::icon(i, side, look, choice)
        }
        (_, Art::Weather { sky, degrees }) => {
            let (image, light) = tiles::own(Own::Weather(*sky), side, look, choice);
            write(degrees, if halo { 0.31 } else { 0.27 }, 600, if halo { 0.82 } else { 0.77 }, if light { [255; 3] } else { [28, 28, 30] });
            image
        }
        (_, Art::Calendar { month, day }) => {
            let (image, light) = tiles::blank(side, look, choice);
            let (red, ink) = if light { ([255, 105, 97], [255; 3]) } else { ([255, 59, 48], [28, 28, 30]) };
            write(month, if halo { 0.24 } else { 0.19 }, 700, if halo { 0.16 } else { 0.22 }, red);
            write(day, if halo { 0.68 } else { 0.54 }, if halo { 400 } else { 300 }, 0.6, ink);
            image
        }
    };
    Painted { image, text }
}

/// Runs `job` on every item at once, on as many cores as there are.
pub fn in_parallel<T: Sync, R: Send>(items: &[T], job: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    let chunk = items.len().div_ceil(cores).max(1);
    std::thread::scope(|s| {
        let threads: Vec<_> =
            items.chunks(chunk).map(|c| s.spawn(|| c.iter().map(&job).collect::<Vec<_>>())).collect();
        threads.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_keeps_the_order() {
        let n: Vec<u32> = (0..97).collect();
        assert_eq!(in_parallel(&n, |x| x * 2), n.iter().map(|x| x * 2).collect::<Vec<_>>());
        assert!(in_parallel(&[] as &[u32], |x| *x).is_empty());
    }

    #[test]
    fn the_bin_gets_a_tile_only_on_request() {
        let red = Image { width: 2, height: 2, data: [0, 0, 255, 255].repeat(4) };
        let look = Look { style: Style::Dark, scale: 100 };
        let corner = |c| paint(&Art::Bin(red.clone()), None, 60, look, c).image.data[(30 * 60 + 7) * 4 + 1];
        assert_eq!(corner(Choice::Auto), 0);
        assert!(paint(&Art::Calendar { month: "M".into(), day: "1".into() }, None, 60, look, Choice::Auto)
            .text
            .iter()
            .any(|t| t.ink == [255; 3]));
        let weather = Art::Weather { sky: Sky::Rain, degrees: "7°".into() };
        assert_eq!(paint(&weather, None, 60, look, Choice::Auto).text[0].text, "7°");
        assert!(paint(&weather, Some(&red), 60, look, Choice::Auto).text.is_empty());
    }

    #[test]
    fn logos_only_means_no_tile_anywhere() {
        let look = Look { style: Style::Bare, scale: 100 };
        // Just inside where a tile's left edge would be, halfway up.
        let edge = |a: &Art| paint(a, None, 96, look, Choice::Auto).image.data[(48 * 96 + 13) * 4 + 3];
        for own in [Own::Start, Own::Controls, Own::Weather(Sky::Moon)] {
            assert!(edge(&Art::Own(own)) < 90, "{own:?} {}", edge(&Art::Own(own)));
        }
        let day = paint(&Art::Calendar { month: "M".into(), day: "1".into() }, None, 96, look, Choice::Auto);
        assert!(day.image.data.iter().all(|&b| b == 0) && day.text.iter().all(|t| t.halo));
        // Unless one was asked for.
        assert_eq!(paint(&Art::Own(Own::Start), None, 96, look, Choice::Color([9, 9, 9])).image.data[(48 * 96 + 13) * 4 + 3], 255);
    }
}
