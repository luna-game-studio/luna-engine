//! `UiFlow`: children in lines that wrap at the node's edge, as Godot's FlowContainer.

use luna_ecs::{Entity, Registry, component};

use super::{ALIGN_BEGIN, ALIGN_CENTER, ALIGN_END, Arranger, Kid, Me, arranged, kid};
use crate::style::{DATA_CONSTANT, value};
use crate::*;

/// `UiFlow::last_wrap_alignment` values.
pub const LAST_WRAP_INHERIT: u8 = 0;
pub const LAST_WRAP_BEGIN: u8 = 1;
pub const LAST_WRAP_CENTER: u8 = 2;
pub const LAST_WRAP_END: u8 = 3;

component! {
    /// Lays children out in rows (columns when `vertical`) that wrap at the node's edge, the
    /// theme's `h_separation` and `v_separation` apart. `alignment` (`ALIGN_*`) places each
    /// line's children, `last_wrap_alignment` (`LAST_WRAP_*`) lines the last line up with the
    /// one above, and `reverse_fill` stacks the lines from the bottom (the right when vertical).
    #[derive(Default)]
    pub struct UiFlow {
        pub vertical: bool,
        pub alignment: u8,
        pub last_wrap_alignment: u8,
        pub reverse_fill: bool,
    }
}

/// A flow with its resolved separations (horizontal, vertical).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flow {
    pub flow: UiFlow,
    pub sep: [i32; 2],
}

/// One line of a sort.
#[derive(Clone, Copy, Debug)]
struct Line {
    count: usize,
    height: i32,
    /// Free space along the line.
    avail: i32,
    filled: bool,
}

impl Flow {
    pub fn of(registry: &Registry, e: Entity, f: &UiFlow) -> Flow {
        let sep = |n| value(registry, e, DATA_CONSTANT, n).int();
        Flow {
            flow: *f,
            sep: [sep("h_separation"), sep("v_separation")],
        }
    }

    /// The flow axis.
    pub fn axis(&self) -> usize {
        self.flow.vertical as usize
    }

    /// Godot's line breaking at length `len`: the lines and the size across them.
    fn lines(&self, len: i32, mins: &[[i32; 2]], kids: &[Kid]) -> (Vec<Line>, i32) {
        let (main, cross) = (self.axis(), 1 - self.axis());
        let (sep, sep_cross) = (self.sep[main], self.sep[cross]);
        let mut lines = Vec::new();
        let (mut ofs, mut across, mut height, mut count) = (0, 0, 0, 0);
        for m in mins {
            if count > 0 {
                ofs += sep;
            }
            if ofs + m[main] > len {
                let length = ofs - sep;
                lines.push(Line {
                    count,
                    height,
                    avail: len - length,
                    filled: true,
                });
                across += height + sep_cross;
                (ofs, height, count) = (0, 0, 0);
            }
            height = height.max(m[cross]);
            ofs += m[main];
            count += 1;
        }
        // Godot's guess at whether the last line is full.
        let filled = kids
            .last()
            .is_some_and(|k| ofs as f32 + k.bound_min()[main] > len as f32);
        lines.push(Line {
            count,
            height,
            avail: len - ofs,
            filled,
        });
        (lines, across + height)
    }

    fn mins(kids: &[Kid]) -> Vec<[i32; 2]> {
        kids.iter()
            .map(|k| k.bound_min().map(|v| v as i32))
            .collect()
    }

    /// Along the flow, the widest child (truncated); across it, the lines at the node's size.
    pub fn measure(&self, size: [f32; 2], kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        if kids.is_empty() {
            return ([0.0; 2], [0.0; 2]);
        }
        let main = self.axis();
        let (_, across) = self.lines(size[main] as i32, &Self::mins(kids), kids);
        let widest = |size: &dyn Fn(&Kid) -> [f32; 2]| {
            let mut out = [across as f32; 2];
            out[main] = kids.iter().map(|k| size(k)[main] as i32).max().unwrap() as f32;
            out
        };
        (widest(&|k| k.bound_min()), widest(&|k| k.measure.desired))
    }

    /// Godot's sort: lines broken at the node's length, each line's expanding children share
    /// its free space by stretch ratio (truncated, no remainder pass), what is left aligns the
    /// line, and the rects are mirrored for RTL and reverse fill.
    pub fn slots(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<UiRect> {
        let (main, cross) = (self.axis(), 1 - self.axis());
        let (sep, sep_cross) = (self.sep[main], self.sep[cross]);
        let mins = Self::mins(kids);
        let (mut lines, _) = self.lines(size[main] as i32, &mins, kids);
        let expands = |k: &Kid| k.place.size_flags[main] & SIZE_EXPAND != 0;
        let mut stretch = vec![0i32; kids.len()];
        let (mut line, mut in_line) = (0, 0);
        let mut ofs = [0i32; 2];
        let mut out = Vec::with_capacity(kids.len());
        for (i, k) in kids.iter().enumerate() {
            if in_line >= lines[line].count {
                ofs[cross] += lines[line].height + sep_cross;
                ofs[main] = 0;
                (line, in_line) = (line + 1, 0);
            }
            if in_line == 0 {
                let span = i..i + lines[line].count;
                let mut remain = lines[line].avail;
                let mut active: Vec<usize> = span.clone().filter(|&j| expands(&kids[j])).collect();
                let mut total: f32 = active.iter().map(|&j| kids[j].place.stretch_ratio).sum();
                while total > 0.0 {
                    let share =
                        |j: usize| (remain as f32 * kids[j].place.stretch_ratio / total) as i32;
                    let capped = active.iter().position(|&j| {
                        let max = kids[j].measure.max[main] as i32;
                        let room = if max >= 0 {
                            (max - mins[j][main]).max(0)
                        } else {
                            i32::MAX
                        };
                        share(j) > room
                    });
                    let Some(p) = capped else {
                        for &j in &active {
                            stretch[j] = share(j);
                        }
                        break;
                    };
                    let j = active.remove(p);
                    let room = (kids[j].measure.max[main] as i32 - mins[j][main]).max(0);
                    stretch[j] = room;
                    total -= kids[j].place.stretch_ratio;
                    remain -= room;
                }
                let used: i32 = span.map(|j| stretch[j]).sum();
                lines[line].avail = (lines[line].avail - used).max(0);
                if lines[line].avail > 0 {
                    ofs[main] += self.align(&lines, line);
                }
            }
            let mut s = mins[i];
            if k.place.size_flags[cross] & (SIZE_FILL | SIZE_SHRINK_CENTER | SIZE_SHRINK_END) != 0 {
                s[cross] = lines[line].height;
            }
            if expands(k) {
                s[main] += stretch[i];
            }
            let mut r = UiRect {
                position: ofs.map(|v| v as f32),
                size: s.map(|v| v as f32),
            };
            let v = self.flow.vertical;
            if self.flow.reverse_fill && !v {
                r.position[1] = size[1] - r.position[1] - r.size[1];
            }
            if (me.rtl && !v) || (me.rtl != self.flow.reverse_fill && v) {
                r.position[0] = size[0] - r.position[0] - r.size[0];
            }
            out.push(r);
            ofs[main] += s[main] + sep;
            in_line += 1;
        }
        out
    }

    /// Where line `i` starts along the flow, from its free space and (for a last line that is
    /// not full, with `last_wrap_alignment` set) the free space of the line above.
    fn align(&self, lines: &[Line], i: usize) -> i32 {
        let a = lines[i].avail as f32;
        let last = i != 0 && !lines[i].filled;
        let p = if last { lines[i - 1].avail as f32 } else { 0.0 };
        let lw = self.flow.last_wrap_alignment;
        let ofs = match self.flow.alignment {
            ALIGN_BEGIN if lw != LAST_WRAP_INHERIT && last => match lw {
                LAST_WRAP_END => a - p,
                LAST_WRAP_CENTER => (a - p) * 0.5,
                _ => 0.0,
            },
            ALIGN_CENTER if lw != LAST_WRAP_INHERIT && lw != LAST_WRAP_CENTER && last => {
                if lw == LAST_WRAP_END {
                    a - p * 0.5
                } else {
                    p * 0.5
                }
            }
            ALIGN_CENTER => a * 0.5,
            ALIGN_END if lw != LAST_WRAP_INHERIT && lw != LAST_WRAP_END && last => {
                if lw == LAST_WRAP_BEGIN {
                    p
                } else {
                    p + (a - p) * 0.5
                }
            }
            ALIGN_END => a,
            _ => 0.0,
        };
        ofs as i32
    }
}

/// The number of lines of flow node `e` as last laid out, and the number of children in the
/// first one; `None` when `e` is not a flow node.
pub fn flow_lines(registry: &Registry, e: Entity) -> Option<(usize, usize)> {
    let Some(Arranger::Flow(f)) = Arranger::of(registry, e) else {
        return None;
    };
    let kids: Vec<Kid> = arranged(registry, e)
        .iter()
        .map(|&k| kid(registry, k))
        .collect();
    let len = registry.get::<UiRect>(e).map_or(0.0, |r| r.size[f.axis()]);
    let (lines, _) = f.lines(len as i32, &Flow::mins(&kids), &kids);
    Some((lines.len(), lines[0].count))
}
