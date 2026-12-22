//! Where every icon sits. Plain arithmetic, so it can be tested without Windows.
//!
//! `x` runs along the dock with 0 at its resting centre. The cursor is always
//! measured against the resting layout and the magnified one is pinned to it, so
//! whatever is under the cursor at rest is still under it when icons swell.

use std::f32::consts::FRAC_PI_2;

/// How many icons either side of the cursor get enlarged. Keep it a whole
/// number: that is what makes the cos² weights add up to a constant, so the
/// ends of the dock hold still while the cursor travels along the middle.
const REACH: f32 = 3.0;

#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub size: f32,
    pub zoomed: f32,
    pub gap: f32,
    pub separator: f32,
    pub pad: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Slot {
    pub separator: bool,
    /// 0 while an icon is absent, 1 once it has fully arrived.
    pub presence: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub center: f32,
    pub size: f32,
}

#[derive(Debug, Default)]
pub struct Layout {
    pub items: Vec<Placed>,
    pub left: f32,
    pub right: f32,
}

impl Metrics {
    fn pitch(&self) -> f32 {
        self.size + self.gap
    }

    fn rest_width(&self, s: &Slot) -> f32 {
        s.presence * if s.separator { self.separator } else { self.pitch() }
    }
}

/// Icon size that lets the whole dock fit in `available`, never above `wanted`.
pub fn fit(wanted: f32, gap_ratio: f32, icons: usize, fixed: f32, available: f32) -> f32 {
    if icons == 0 {
        return wanted;
    }
    let room = (available - fixed) / (icons as f32 * (1.0 + gap_ratio));
    wanted.min(room).max(16.0)
}

/// Slot under `x` in the resting layout.
pub fn hit(m: &Metrics, slots: &[Slot], x: f32) -> Option<usize> {
    let mut left = -slots.iter().map(|s| m.rest_width(s)).sum::<f32>() / 2.0;
    for (i, s) in slots.iter().enumerate() {
        let w = m.rest_width(s);
        if x >= left && x < left + w {
            return Some(i);
        }
        left += w;
    }
    None
}

/// `amount` fades magnification in and out as the cursor arrives and leaves.
pub fn arrange(m: &Metrics, slots: &[Slot], cursor: f32, amount: f32) -> Layout {
    let widths: Vec<f32> = slots.iter().map(|s| m.rest_width(s)).collect();
    let total: f32 = widths.iter().sum();
    let start = -total / 2.0;
    if slots.is_empty() {
        return Layout { items: vec![], left: -m.pad, right: m.pad };
    }

    let cursor = cursor.clamp(start, -start);
    let mut sizes = Vec::with_capacity(slots.len());
    let mut grown = Vec::with_capacity(slots.len());
    let (mut anchor, mut anchor_shift) = (0, 0.0);
    let mut left = start;
    for (i, s) in slots.iter().enumerate() {
        let w = widths[i];
        let distance = (cursor - (left + w / 2.0)).abs() / (REACH * m.pitch());
        let pull = if distance < 1.0 { (distance * FRAC_PI_2).cos().powi(2) } else { 0.0 };
        let size = if s.separator { m.size } else { m.size + (m.zoomed - m.size) * pull * amount };
        let g = if s.separator { w } else { s.presence * (size + m.gap) };
        if cursor >= left && w > 0.0 {
            anchor = i;
            anchor_shift = ((cursor - left) / w).min(1.0) * g;
        }
        sizes.push(size);
        grown.push(g);
        left += w;
    }

    let mut x = cursor - anchor_shift - grown[..anchor].iter().sum::<f32>();
    let bar_left = x - m.pad;
    let items = sizes
        .iter()
        .zip(&grown)
        .map(|(&size, &g)| {
            let center = x + g / 2.0;
            x += g;
            Placed { center, size }
        })
        .collect();
    Layout { items, left: bar_left, right: x + m.pad }
}

/// Sizes for the pictures of an app's windows, side by side: all equally high,
/// each as wide as its window's shape asks, and small enough together to fit.
pub fn previews(windows: &[(f32, f32)], height: f32, gap: f32, available: f32) -> Vec<(f32, f32)> {
    let width = |(w, h): (f32, f32)| (w.max(1.0) / h.max(1.0)).clamp(0.7, 1.9);
    let shapes: Vec<f32> = windows.iter().map(|&w| width(w)).collect();
    let gaps = gap * windows.len() as f32;
    let k = ((available - gaps) / (shapes.iter().sum::<f32>() * height).max(1.0)).min(1.0);
    shapes.iter().map(|s| ((s * height * k).round(), (height * k).round())).collect()
}

pub fn overlap(a: [i32; 4], b: [i32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

#[cfg(test)]
mod tests {
    #[test]
    fn previews_fit() {
        assert_eq!(previews(&[(1600.0, 1000.0)], 100.0, 10.0, 900.0), [(160.0, 100.0)]);
        assert_eq!(previews(&[(100.0, 1000.0), (5000.0, 100.0)], 100.0, 10.0, 900.0), [(70.0, 100.0), (190.0, 100.0)]);
        let many = previews(&[(1600.0, 1000.0); 12], 100.0, 10.0, 900.0);
        assert!(many.iter().map(|m| m.0 + 10.0).sum::<f32>() <= 906.0);
        assert!(previews(&[], 100.0, 10.0, 900.0).is_empty());
    }

    #[test]
    fn overlapping() {
        assert!(overlap([0, 0, 10, 10], [9, 9, 20, 20]));
        assert!(!overlap([0, 0, 10, 10], [10, 0, 20, 10]));
    }

    use super::*;

    const M: Metrics = Metrics { size: 50.0, zoomed: 90.0, gap: 8.0, separator: 14.0, pad: 8.0 };

    fn icons(n: usize) -> Vec<Slot> {
        vec![Slot { separator: false, presence: 1.0 }; n]
    }

    #[test]
    fn rests_centred_and_even() {
        let l = arrange(&M, &icons(5), 0.0, 0.0);
        assert!((l.left + l.right).abs() < 1e-3);
        assert!((l.right - l.left - (5.0 * 58.0 + 16.0)).abs() < 1e-3);
        assert!(l.items.iter().all(|p| p.size == 50.0));
        assert!((l.items[2].center).abs() < 1e-3);
    }

    #[test]
    fn hovered_icon_reaches_full_zoom_and_stays_under_the_cursor() {
        let s = icons(9);
        let l = arrange(&M, &s, 58.0, 1.0);
        assert!((l.items[5].size - 90.0).abs() < 1e-3);
        assert!((l.items[5].center - 58.0).abs() < 1e-3);
        let mut x = -9.0 * 29.0 + 0.5;
        while x < 9.0 * 29.0 {
            let i = hit(&M, &s, x).unwrap();
            let p = arrange(&M, &s, x, 1.0).items[i];
            assert!((x - p.center).abs() <= (p.size + M.gap) / 2.0 + 1e-2, "lost the icon at {x}");
            x += 1.0;
        }
    }

    #[test]
    fn ends_hold_still_in_the_middle() {
        let s = icons(12);
        let w = |x| {
            let l = arrange(&M, &s, x, 1.0);
            l.right - l.left
        };
        for i in 0..58 {
            assert!((w(i as f32) - w(0.0)).abs() < 0.05);
        }
    }

    #[test]
    fn moves_without_jumps() {
        let mut s = icons(8);
        s.insert(6, Slot { separator: true, presence: 1.0 });
        s[2].presence = 0.4;
        let mut last: Option<Layout> = None;
        for step in -500..500 {
            let l = arrange(&M, &s, step as f32 * 0.5, 1.0);
            if let Some(p) = last {
                for (a, b) in p.items.iter().zip(&l.items) {
                    assert!((a.center - b.center).abs() < 3.0);
                }
            }
            last = Some(l);
        }
    }

    #[test]
    fn separator_never_grows_and_absent_icons_take_no_room() {
        let s = [
            Slot { separator: false, presence: 1.0 },
            Slot { separator: true, presence: 1.0 },
            Slot { separator: false, presence: 0.0 },
        ];
        let l = arrange(&M, &s, 0.0, 1.0);
        assert_eq!(l.items[1].size, 50.0);
        assert_eq!(hit(&M, &s, 58.0 / 2.0 + 14.0), None);
        assert!(arrange(&M, &[], 3.0, 1.0).items.is_empty());
    }

    #[test]
    fn shrinks_to_fit() {
        assert_eq!(fit(52.0, 0.15, 5, 40.0, 1900.0), 52.0);
        let s = fit(52.0, 0.15, 40, 40.0, 1000.0);
        assert!(s < 52.0 && 40.0 * s * 1.15 + 40.0 <= 1000.1);
        assert_eq!(fit(52.0, 0.15, 400, 40.0, 1000.0), 16.0);
    }
}
