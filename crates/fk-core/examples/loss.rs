//! Где теряется связность: клетки до построения сетки против готового навмеша, на случайных подземельях.
use fk_core::grow::{columns, grow, Recipe, Terrain};
use fk_core::nav::{height, Home};
use rayon::prelude::*;
type V3 = [f32; 3];

/// Простой повторяемый случай: одно и то же зерно даёт одну и ту же сцену.
struct Dice(u64);
impl Dice {
    fn f(&mut self, a: f32, b: f32) -> f32 {
        self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17;
        a + (b - a) * ((self.0 >> 40) as f32 / (1u64 << 24) as f32)
    }
}
fn block(t: &mut Terrain, lo: V3, hi: V3, at: &dyn Fn(V3) -> V3) {
    let c: Vec<V3> = (0..8).map(|i| at(std::array::from_fn(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] }))).collect();
    t.add(&c, &[[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]]);
}
fn turned(a: f32, x: f32, y: f32, z: f32) -> impl Fn(V3) -> V3 {
    let (s, c) = a.sin_cos();
    move |p| [p[0] * c - p[1] * s + x, p[0] * s + p[1] * c + y, p[2] + z]
}
/// Камень: шестиугольная глыба с неровным верхом.
fn rock(t: &mut Terrain, d: &mut Dice, x: f32, y: f32, z: f32, r: f32, h: f32) {
    let n = 7;
    let low: Vec<V3> = (0..n).map(|i| { let a = i as f32 / n as f32 * 6.283; let k = r * d.f(0.7, 1.2); [x + a.cos() * k, y + a.sin() * k, z - 10.0] }).collect();
    let mut v = low.clone();
    v.extend(low.iter().map(|p| [x + (p[0] - x) * 0.7, y + (p[1] - y) * 0.7, z + h * d.f(0.5, 1.0)]));
    v.push([x, y, z + h]);
    let n = n as u32;
    let mut k = vec![];
    for i in 0..n { let j = (i + 1) % n; k.extend([[i, j, n + i], [j, n + j, n + i], [n + i, n + j, 2 * n]]) }
    t.add(&v, &k);
}
fn scene(kind: usize, seed: u64) -> Terrain {
    let mut d = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    for _ in 0..20 { d.f(0.0, 1.0); }
    let mut t = Terrain::default();
    let turn = d.f(0.0, 6.28);
    let g = turned(turn, d.f(0.0, 60.0), d.f(0.0, 60.0), d.f(0.0, 20.0));
    match kind {
        // Зал с завалами.
        0 => {
            block(&mut t, [-700.0, -500.0, -20.0], [700.0, 500.0, 0.0], &g);
            for _ in 0..60 { let p = g([d.f(-680.0, 680.0), d.f(-480.0, 480.0), 0.0]); let (r, h) = (d.f(15.0, 90.0), d.f(10.0, 110.0)); rock(&mut t, &mut d, p[0], p[1], p[2], r, h) }
        }
        // Коридоры решёткой: проход 100–130, с колоннами у стен.
        1 => {
            block(&mut t, [-700.0, -700.0, -20.0], [700.0, 700.0, 0.0], &g);
            for i in 0..5 { for j in 0..5 {
                let (x, y) = (-560.0 + i as f32 * 280.0, -560.0 + j as f32 * 280.0);
                let (a, b) = (d.f(70.0, 90.0), d.f(70.0, 90.0));
                block(&mut t, [x - a, y - b, 0.0], [x + a, y + b, 250.0], &g);
                for _ in 0..3 { let (px, py) = (x + d.f(-a, a), y + if d.f(0.0, 1.0) > 0.5 { b } else { -b }); block(&mut t, [px - 14.0, py - 14.0, 0.0], [px + 14.0, py + 14.0, 250.0], &g) }
            } }
        }
        // Винтовая лестница вокруг столба: два с половиной оборота.
        2 => {
            let (inner, outer) = (40.0, d.f(140.0, 180.0));
            let n = 60;
            let p = |a: f32, r: f32, z: f32| g([a.cos() * r, a.sin() * r, z]);
            for i in 0..n {
                let (a, b) = (i as f32 * 0.2618, (i + 1) as f32 * 0.2618);
                let (z0, z1) = (i as f32 * 14.0, i as f32 * 14.0 + 14.0);
                let v = [p(a, inner, z0 - 10.0), p(a, outer, z0 - 10.0), p(b, outer, z0 - 10.0), p(b, inner, z0 - 10.0), p(a, inner, z1), p(a, outer, z1), p(b, outer, z1), p(b, inner, z1)];
                t.add(&v, &[[4, 5, 6], [4, 6, 7], [0, 2, 1], [0, 3, 2], [0, 1, 5], [0, 5, 4], [3, 7, 6], [3, 6, 2]]);
            }
            block(&mut t, [-inner, -inner, -20.0], [inner, inner, 900.0], &g);
            block(&mut t, [outer - 60.0, -400.0, -20.0], [outer + 500.0, 200.0, 0.0], &g);
        }
        // Этажи с лестницами и балконом.
        3 => {
            block(&mut t, [-600.0, -400.0, -20.0], [600.0, 400.0, 0.0], &g);
            let w = d.f(70.0, 120.0);
            for i in 0..12 { let x = -300.0 + i as f32 * 26.0; block(&mut t, [x, 380.0 - w, 0.0], [x + 26.0, 380.0, 18.0 * (i + 1) as f32], &g) }
            block(&mut t, [12.0, 200.0, 196.0], [600.0, 400.0, 216.0], &g);
            block(&mut t, [500.0, -400.0, 196.0], [600.0, 200.0, 216.0], &g);
            for _ in 0..14 { let q = g([d.f(-580.0, 580.0), d.f(-380.0, 380.0), 0.0]); let r = d.f(12.0, 50.0); rock(&mut t, &mut d, q[0], q[1], q[2], r, 60.0) }
            for i in 0..8 { let x = 30.0 + i as f32 * 70.0; block(&mut t, [x, 205.0, 216.0], [x + 8.0, 213.0, 280.0], &g) }
        }
        // Пол из плит с перепадами и трещинами.
        _ => {
            for i in 0..12 { for j in 0..9 { let (x, y, z) = (-720.0 + i as f32 * 120.0, -540.0 + j as f32 * 120.0, d.f(-9.0, 9.0)); let k = d.f(0.0, 3.0); block(&mut t, [x + k, y + k, -30.0], [x + 120.0 - k, y + 120.0 - k, z], &g) } }
            for _ in 0..25 { let p = g([d.f(-700.0, 700.0), d.f(-520.0, 520.0), 0.0]); let (r, h) = (d.f(20.0, 60.0), d.f(30.0, 120.0)); rock(&mut t, &mut d, p[0], p[1], p[2], r, h) }
        }
    }
    t
}
/// Доля клеток, попавших в навмеш, и доля клеток каждого куска, оставшихся вместе.
fn judge(t: &Terrain, r: &Recipe) -> Option<(f32, f32, usize, usize)> {
    let c = columns(t, r, None).ok()?;
    let (w, h) = (c.open.width as i32, c.open.height as i32);
    let n = c.open.spans.len();
    let mut id = vec![usize::MAX; n];
    let mut at = vec![(0i32, 0i32); n];
    for z in 0..h { for x in 0..w { for i in c.open.cell_at(x as u16, z as u16).index_range() { at[i] = (x, z) } } }
    let mut parts: Vec<Vec<usize>> = vec![];
    for i in 0..n {
        if id[i] != usize::MAX || !c.open.areas[i].is_walkable() { continue }
        let k = parts.len();
        id[i] = k;
        let mut p = vec![i];
        let mut j = 0;
        while j < p.len() {
            let a = p[j];
            j += 1;
            for dir in 0..4 { if let Some(con) = c.open.spans[a].con(dir) { let (_, _, b) = c.open.con_indices(at[a].0, at[a].1, dir, con); if id[b] == usize::MAX && c.open.areas[b].is_walkable() { id[b] = k; p.push(b) } } }
        }
        parts.push(p);
    }
    let g = grow(t, &Recipe { islands: true, least: 0.0, ..*r }, None, Home::Cell(None)).ok()?;
    let mut part = vec![0usize; g.draft.faces.len()];
    g.draft.parts().into_iter().enumerate().for_each(|(i, p)| p.into_iter().for_each(|f| part[f] = i));
    // Быстрый поиск треугольника под клеткой.
    let mut grid: std::collections::HashMap<(i32, i32), Vec<usize>> = Default::default();
    for f in 0..g.draft.faces.len() {
        let c = g.draft.corners(f);
        let e = |k: usize, m: fn(f32, f32) -> f32| (c.iter().map(|p| p[k]).reduce(m).unwrap() / 64.0).floor() as i32;
        for y in e(1, f32::min)..=e(1, f32::max) { for x in e(0, f32::min)..=e(0, f32::max) { grid.entry((x, y)).or_default().push(f) } }
    }
    let (mut all, mut met, mut kept, mut split) = (0usize, 0usize, 0usize, 0usize);
    for p in parts.iter().filter(|p| p.len() > 40) {
        let mut by: std::collections::HashMap<usize, usize> = Default::default();
        for i in p.iter().step_by(3) {
            all += 1;
            let q = [c.lo[0] + (at[*i].0 as f32 + 0.5) * c.cell, c.hi[1] - (at[*i].1 as f32 + 0.5) * c.cell, c.lo[2] + c.open.spans[*i].y as f32 * c.tall];
            if let Some(f) = grid.get(&((q[0] / 64.0).floor() as i32, (q[1] / 64.0).floor() as i32)).into_iter().flatten().filter_map(|f| Some(((height(g.draft.corners(*f), q)? - q[2]).abs(), *f))).filter(|x| x.0 < 48.0).min_by(|a, b| a.0.total_cmp(&b.0)) { met += 1; *by.entry(part[f.1]).or_default() += 1 }
        }
        kept += by.values().max().copied().unwrap_or(0);
        split += by.values().filter(|n| **n > 12).count().saturating_sub(1);
    }
    Some((met as f32 / all.max(1) as f32, kept as f32 / met.max(1) as f32, split, g.draft.faces.len()))
}
fn main() {
    let n: u64 = std::env::args().nth(1).and_then(|x| x.parse().ok()).unwrap_or(60);
    let r = Recipe::default();
    for (k, name) in ["завалы", "решётка коридоров", "винтовая лестница", "этажи", "плиты"].iter().enumerate() {
        let x = std::time::Instant::now();
        let v: Vec<_> = (0..n).into_par_iter().filter_map(|i| judge(&scene(k, i + 1), &r).map(|x| (x, i))).collect();
        let m = v.len().max(1) as f32;
        let mut worst: Vec<_> = v.iter().map(|x| (x.0 .1, x.1)).collect();
        worst.sort_by(|a, b| a.0.total_cmp(&b.0));
        println!("{name:<20} сцен {}: накрыто {:.1}%, вместе осталось {:.1}%, сцен с разрывом {}, лишних кусков {}, треугольников {:.0}; {:.1} с; хуже всех {:?}", v.len(), v.iter().map(|x| x.0 .0).sum::<f32>() / m * 100.0, v.iter().map(|x| x.0 .1).sum::<f32>() / m * 100.0, v.iter().filter(|x| x.0 .2 > 0).count(), v.iter().map(|x| x.0 .2).sum::<usize>(), v.iter().map(|x| x.0 .3 as f32).sum::<f32>() / m, x.elapsed().as_secs_f32(), worst.iter().take(3).map(|x| format!("{}: {:.0}%", x.1, x.0 * 100.0)).collect::<Vec<_>>());
    }
}
