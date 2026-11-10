//! `UiGrid`: children in a grid filled row by row, as Godot's GridContainer.

use luna_ecs::{Entity, Registry, component};

use super::{Kid, Me};
use crate::style::{DATA_CONSTANT, value};
use crate::*;

component! {
    /// Lays children out in a grid of `columns` (at least 1), filled row by row, the theme's
    /// `h_separation` and `v_separation` apart.
    pub struct UiGrid { pub columns: i32 }
}

impl Default for UiGrid {
    fn default() -> Self {
        UiGrid { columns: 1 }
    }
}

/// A grid with its resolved separations (horizontal, vertical).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub columns: i32,
    pub sep: [i32; 2],
}

/// One axis of a sort: columns (or rows) and the space they share.
struct Lines {
    min: Vec<i32>,
    /// The largest maximum of the line's children; none for empty columns.
    max: Vec<Option<i32>>,
    expanded: Vec<bool>,
    fixed: Vec<Option<i32>>,
    remaining: f32,
}

impl Lines {
    fn new(n: usize) -> Lines {
        Lines {
            min: vec![0; n],
            max: vec![None; n],
            expanded: vec![false; n],
            fixed: vec![None; n],
            remaining: 0.0,
        }
    }

    fn expanded(&self) -> Vec<usize> {
        (0..self.min.len()).filter(|&i| self.expanded[i]).collect()
    }

    fn freeze(&mut self, i: usize, size: i32) {
        self.expanded[i] = false;
        self.remaining -= size as f32;
        self.fixed[i] = Some(size);
    }

    /// Stops expanding the line with the largest minimum while the share is below some
    /// expanded line's minimum, then the first line whose maximum is below the share.
    fn fit(&mut self) {
        loop {
            let exp = self.expanded();
            let Some(&first) = exp.first() else { return };
            let share = self.remaining / exp.len() as f32;
            let mut widest = first;
            for &e in &exp {
                if self.min[e] > self.min[widest] {
                    widest = e;
                }
            }
            if exp.iter().all(|&e| share >= self.min[e] as f32) {
                break;
            }
            self.freeze(widest, self.min[widest]);
        }
        loop {
            let exp = self.expanded();
            let share = self.remaining / exp.len() as f32;
            let capped = exp
                .iter()
                .find_map(|&e| self.max[e].filter(|&m| share > m as f32).map(|m| (e, m)));
            match capped {
                Some((e, m)) => self.freeze(e, m),
                None => return,
            }
        }
    }

    /// The share of each expanded line and the index below which expanded lines get one more
    /// pixel, among the first `used` lines.
    fn share(&self, used: usize) -> (i32, usize) {
        let n = self.expanded().len() as i32;
        if n == 0 {
            return (0, 0);
        }
        let expand = (self.remaining / n as f32) as i32;
        let mut rem = (self.remaining - (n * expand) as f32) as i32;
        let mut until = 0;
        for i in 0..used {
            if rem == 0 {
                break;
            }
            if self.expanded[i] {
                until = i + 1;
                rem -= 1;
            }
        }
        (expand, until)
    }

    /// The size of line `i`, as Godot's sort gives it.
    fn size(&self, i: usize, expand: i32, until: usize) -> i32 {
        if self.expanded[i] {
            expand + (i < until) as i32
        } else {
            self.fixed[i].unwrap_or(self.min[i])
        }
    }
}

impl Grid {
    pub fn of(registry: &Registry, e: Entity, g: &UiGrid) -> Grid {
        let sep = |n| value(registry, e, DATA_CONSTANT, n).int();
        Grid {
            columns: g.columns.max(1),
            sep: [sep("h_separation"), sep("v_separation")],
        }
    }

    fn cols(&self) -> usize {
        self.columns as usize
    }

    /// Column widths and row heights of the truncated `size` of each child, plus separations.
    pub fn measure(&self, kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        let cols = self.cols();
        let total = |size: &dyn Fn(&Kid) -> [f32; 2]| {
            let rows = kids.len().div_ceil(cols);
            let (mut w, mut h) = (vec![0i32; cols.min(kids.len())], vec![0i32; rows]);
            for (i, k) in kids.iter().enumerate() {
                let s = size(k).map(|v| v as i32);
                w[i % cols] = w[i % cols].max(s[0]);
                h[i / cols] = h[i / cols].max(s[1]);
            }
            let seps = |n: usize, sep: i32| n.saturating_sub(1) as i32 * sep;
            [
                (w.iter().sum::<i32>() + seps(w.len(), self.sep[0])) as f32,
                (h.iter().sum::<i32>() + seps(h.len(), self.sep[1])) as f32,
            ]
        };
        (total(&|k| k.bound_min()), total(&|k| k.measure.desired))
    }

    /// Godot's sort: non-expanded columns and rows take their widest child; expanded ones share
    /// what is left, those whose minimum does not fit (or whose maximum is reached) stop
    /// expanding, and the first expanded ones take the leftover pixels.
    pub fn slots(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<UiRect> {
        let (cols, n) = (self.cols(), kids.len());
        let rows = n.div_ceil(cols);
        let max_size = me.max.map(|v| v as i32);
        let mut col = Lines::new(cols);
        let mut row = Lines::new(rows);
        for (i, k) in kids.iter().enumerate() {
            let (c, r) = (i % cols, i / cols);
            let ms = k.bound_min().map(|v| v as i32);
            let mx: [i32; 2] = std::array::from_fn(|a| match k.measure.max[a] as i32 {
                m if m >= 0 => m,
                _ if max_size[a] >= 0 => max_size[a],
                _ => size[a] as i32,
            });
            for (lines, at, a) in [(&mut col, c, 0), (&mut row, r, 1)] {
                lines.min[at] = lines.min[at].max(ms[a]);
                lines.max[at] = Some(lines.max[at].map_or(mx[a], |m| m.max(mx[a])));
                lines.expanded[at] |= k.place.size_flags[a] & SIZE_EXPAND != 0;
            }
        }
        for lines in [&mut col, &mut row] {
            for i in 0..lines.min.len() {
                lines.max[i] = lines.max[i].map(|m| m.max(lines.min[i]));
            }
        }
        let used = [n.min(cols), rows];
        // Columns without children expand.
        for c in n..cols {
            col.expanded[c] = true;
        }
        for (a, lines) in [&mut col, &mut row].into_iter().enumerate() {
            let fixed: i32 = (0..used[a])
                .filter(|&i| !lines.expanded[i])
                .map(|i| lines.min[i])
                .sum();
            let seps = self.sep[a] * (used[a] as i32 - 1).max(0);
            lines.remaining = size[a] - fixed as f32 - seps as f32;
            lines.fit();
        }
        let (col_expand, col_until) = col.share(used[0]);
        let (row_expand, row_until) = row.share(used[1]);
        let mut out = Vec::with_capacity(n);
        let (mut col_ofs, mut row_ofs) = (0i32, 0i32);
        for i in 0..n {
            let (c, r) = (i % cols, i / cols);
            if c == 0 {
                col_ofs = if me.rtl { size[0] as i32 } else { 0 };
                if r > 0 {
                    let p = r - 1;
                    // A frozen row still advances by its minimum, as in Godot.
                    row_ofs += if row.expanded[p] {
                        row_expand
                    } else {
                        row.min[p]
                    } + self.sep[1];
                    if row.expanded[p] && p < row_until {
                        row_ofs += 1;
                    }
                }
            }
            let s = [
                col.size(c, col_expand, col_until),
                row.size(r, row_expand, row_until),
            ];
            let x = if me.rtl { col_ofs - s[0] } else { col_ofs };
            out.push(UiRect {
                position: [x as f32, row_ofs as f32],
                size: s.map(|v| v as f32),
            });
            let step = s[0] + self.sep[0];
            col_ofs += if me.rtl { -step } else { step };
        }
        out
    }
}
