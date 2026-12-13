//! Reference F0 solver: nearest-neighbour construction followed by 2-opt over neighbour lists.
//! It is a starting point for players, not a competitive solver.
use rime_core::puzzle::Instance;
use std::time::Instant;

/// Neighbours considered per point by 2-opt.
const K: usize = 10;

/// Buckets points on a square grid with about two points per cell.
struct Grid {
    side: usize,
    shift: u32,
    cells: Vec<Vec<u32>>,
}

impl Grid {
    fn new(inst: &Instance) -> Grid {
        let n = inst.points.len();
        let side = ((n / 2).max(1) as f64).sqrt().ceil().max(1.0) as usize;
        let shift = (65_536usize.div_ceil(side)).next_power_of_two().trailing_zeros();
        let side = 65_536usize.div_ceil(1 << shift);
        let mut cells = vec![vec![]; side * side];
        for (i, &(x, y)) in inst.points.iter().enumerate() {
            cells[(y as usize >> shift) * side + (x as usize >> shift)].push(i as u32);
        }
        Grid { side, shift, cells }
    }

    fn cell(&self, p: (u16, u16)) -> (isize, isize) {
        ((p.0 as usize >> self.shift) as isize, (p.1 as usize >> self.shift) as isize)
    }

    /// Visits cells in square rings around `c`, stopping when `f` returns true after a full ring.
    fn rings(&self, c: (isize, isize), mut f: impl FnMut(u32, &[u32]) -> bool) {
        for r in 0..self.side as isize {
            for y in c.1 - r..=c.1 + r {
                for x in c.0 - r..=c.0 + r {
                    let edge = (y - c.1).abs() == r || (x - c.0).abs() == r;
                    if edge && (0..self.side as isize).contains(&x) && (0..self.side as isize).contains(&y) {
                        f(r as u32, &self.cells[y as usize * self.side + x as usize]);
                    }
                }
            }
            if f(r as u32, &[]) {
                return;
            }
        }
    }
}

fn neighbours(inst: &Instance, grid: &Grid) -> Vec<[u32; K]> {
    let n = inst.points.len();
    (0..n).map(|i| {
        let mut found: Vec<u32> = vec![];
        let mut extra = None;
        grid.rings(grid.cell(inst.points[i]), |r, cell| {
            found.extend(cell.iter().filter(|&&j| j as usize != i));
            // One ring beyond the first that fills the list catches closer points in diagonal cells.
            if cell.is_empty() && found.len() >= K.min(n - 1) {
                *extra.get_or_insert(r + 1) <= r
            } else {
                false
            }
        });
        found.sort_by_key(|&j| inst.dist(i, j as usize));
        let mut out = [found[0]; K];
        for (o, f) in out.iter_mut().zip(found.iter().cycle()) {
            *o = *f;
        }
        out
    }).collect()
}

fn nearest_neighbour(inst: &Instance, grid: &mut Grid) -> Vec<u32> {
    let n = inst.points.len();
    for cell in &mut grid.cells {
        cell.retain(|&j| j != 0);
    }
    let (mut tour, mut cur, mut left) = (vec![0u32], 0usize, n - 1);
    while left > 0 {
        let mut best: Option<(u64, u32)> = None;
        let mut stop = None;
        grid.rings(grid.cell(inst.points[cur]), |r, cell| {
            for &j in cell {
                let d = inst.dist(cur, j as usize);
                if best.is_none_or(|b| (d, j) < b) {
                    best = Some((d, j));
                }
            }
            if cell.is_empty() && best.is_some() {
                *stop.get_or_insert(r + 1) <= r
            } else {
                false
            }
        });
        let next = best.expect("points remain").1;
        let c = grid.cell(inst.points[next as usize]);
        grid.cells[c.1 as usize * grid.side + c.0 as usize].retain(|&j| j != next);
        tour.push(next);
        (cur, left) = (next as usize, left - 1);
    }
    tour
}

struct Tour {
    order: Vec<u32>,
    pos: Vec<u32>,
}

impl Tour {
    fn succ(&self, a: u32) -> u32 {
        self.order[(self.pos[a as usize] as usize + 1) % self.order.len()]
    }

    fn pred(&self, a: u32) -> u32 {
        let n = self.order.len();
        self.order[(self.pos[a as usize] as usize + n - 1) % n]
    }

    /// Reverses the path from `a` forward to `b`, or the complementary path if it is shorter.
    fn reverse(&mut self, a: u32, b: u32) {
        let n = self.order.len();
        let (mut i, mut j) = (self.pos[a as usize] as usize, self.pos[b as usize] as usize);
        let len = (j + n - i) % n + 1;
        if 2 * len > n {
            (i, j) = ((j + 1) % n, (i + n - 1) % n);
        }
        let len = (j + n - i) % n + 1;
        for _ in 0..len / 2 {
            self.order.swap(i, j);
            self.pos[self.order[i] as usize] = i as u32;
            self.pos[self.order[j] as usize] = j as u32;
            (i, j) = ((i + 1) % n, (j + n - 1) % n);
        }
    }
}

/// Returns a tour, improving it until no 2-opt move helps or `deadline` passes.
pub fn solve(inst: &Instance, deadline: Instant) -> Vec<u16> {
    let n = inst.points.len();
    if n < 5 {
        return (0..n as u16).collect();
    }
    let mut grid = Grid::new(inst);
    let near = neighbours(inst, &grid);
    let order = nearest_neighbour(inst, &mut grid);
    let mut pos = vec![0u32; n];
    for (i, &c) in order.iter().enumerate() {
        pos[c as usize] = i as u32;
    }
    let mut t = Tour { order, pos };
    let d = |a: u32, b: u32| inst.dist(a as usize, b as usize);
    let mut queue: Vec<u32> = (0..n as u32).collect();
    let mut queued = vec![true; n];
    let mut steps = 0u32;
    while let Some(a) = queue.pop() {
        queued[a as usize] = false;
        steps = steps.wrapping_add(1);
        if steps.is_multiple_of(256) && Instant::now() >= deadline {
            break;
        }
        'search: for forward in [true, false] {
            let b = if forward { t.succ(a) } else { t.pred(a) };
            let ab = d(a, b);
            for &c in &near[a as usize] {
                let ac = d(a, c);
                if ac >= ab {
                    break;
                }
                let e = if forward { t.succ(c) } else { t.pred(c) };
                if c == b || e == a {
                    continue;
                }
                if ab + d(c, e) > ac + d(b, e) {
                    // Replace edges a-b and c-e with a-c and b-e.
                    if forward { t.reverse(b, c) } else { t.reverse(c, b) }
                    for x in [a, b, c, e] {
                        if !std::mem::replace(&mut queued[x as usize], true) {
                            queue.push(x);
                        }
                    }
                    break 'search;
                }
            }
        }
    }
    t.order.iter().map(|&c| c as u16).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn beats_the_baseline() {
        for n in [8, 64, 1024, 16_384] {
            let inst = Instance::generate(&[n as u8; 48], n);
            let tour = solve(&inst, Instant::now() + Duration::from_secs(20));
            let mut seen = tour.clone();
            seen.sort_unstable();
            assert_eq!(seen, (0..n as u16).collect::<Vec<_>>());
            if n >= 64 {
                let (len, base) = (inst.length(&tour), inst.baseline());
                assert!(len < base * 9 / 10, "n {n}: {len} vs baseline {base}");
            }
        }
    }
}
