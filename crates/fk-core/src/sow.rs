//! Трава: какая растёт на земле ячейки и где стоит каждый куст.
//!
//! Записи `GRAS` и их связь с текстурами земли — из файлов игры. Предположение — сама расстановка: игра выбирает места
//! случайно, и повторить её кусты один в один нельзя. Здесь те же доля, склон, расстояние до воды и разброс.
use crate::land::{Land, SIDE, STEP};
use crate::plugin::{cut, u32at};
use crate::session::{Key, Session};
use crate::strings::decode;
use crate::world::CELL;
use rustc_hash::FxHashMap;
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grass {
    pub key: Key,
    pub model: String,
    /// Доля мест, где трава выросла, в процентах.
    pub density: f32,
    /// Склон в градусах, от и до.
    pub slope: [f32; 2],
    pub water: (f32, u32),
    pub spread: f32,
    pub height: f32,
    pub color: f32,
    /// 2 — одинаковый масштаб по всем осям, 4 — наклонять по склону.
    pub flags: u8,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blade {
    pub kind: u16,
    pub pos: [f32; 3],
    pub yaw: f32,
    pub scale: f32,
    /// Множитель яркости.
    pub shade: f32,
    pub up: [f32; 3],
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sown {
    pub kinds: Vec<Grass>,
    pub blades: Vec<Blade>,
}
/// Расстояние между местами, где может вырасти куст.
const GAP: f32 = 56.0;

/// Ровное случайное число от 0 до 1, одно и то же для одного места.
pub(crate) fn dice(x: i32, y: i32, n: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ n.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ h >> 15).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ h >> 12).wrapping_mul(0x297A_2D39);
    ((h ^ h >> 15) >> 8) as f32 / 16_777_216.0
}
fn wet(g: &Grass, z: f32, water: Option<f32>) -> bool {
    let Some(w) = water else { return true };
    let (d, need) = (z - w, g.water.0);
    match g.water.1 {
        // Обычная трава под водой не растёт.
        0 => d >= need.max(0.0),
        1 => (0.0..=need).contains(&d),
        2 => -d >= need,
        3 => (0.0..=need).contains(&-d),
        4 => d.abs() >= need,
        5 => d.abs() <= need,
        6 => d <= need,
        7 => -d <= need,
        _ => true,
    }
}
/// Посеять траву на земле ячейки. `kinds` — какая трава растёт на этой текстуре.
pub fn sow(l: &Land, water: Option<f32>, kinds: &dyn Fn(Key) -> Arc<Vec<Grass>>) -> Sown {
    let mut out = Sown::default();
    // Трава каждого слоя каждой четверти: номера в общем списке.
    let of: Vec<Vec<Vec<u16>>> = l.quads.iter().map(|q| q.layers.iter().map(|x| {
        x.texture.map(kinds).iter().flat_map(|v| v.iter()).filter(|g| !g.model.is_empty() && g.density > 0.0).map(|g| {
            let i = out.kinds.iter().position(|k| k.key == g.key).unwrap_or_else(|| { out.kinds.push(g.clone()); out.kinds.len() - 1 });
            i as u16
        }).collect()
    }).collect()).collect();
    if out.kinds.is_empty() {
        return out;
    }
    let n = (CELL / GAP) as i32;
    let corner = [l.grid.0 as f32 * CELL, l.grid.1 as f32 * CELL];
    for j in 0..n {
        for i in 0..n {
            // Номер места по всему миру: у соседних ячеек места не повторяются.
            let id = (l.grid.0 * n + i, l.grid.1 * n + j);
            let p = [(i as f32 + 0.5) * GAP, (j as f32 + 0.5) * GAP];
            let (sx, sy) = ((p[0] / STEP).round() as usize, (p[1] / STEP).round() as usize);
            let q = (sy.min(31) / 16) * 2 + sx.min(31) / 16;
            if l.quads[q].hidden {
                continue;
            }
            let at = (sy - (q / 2) * 16) * 17 + (sx - (q % 2) * 16);
            for (k, layer) in l.quads[q].layers.iter().enumerate() {
                let w = layer.weight[at];
                for (s, &g) in of[q][k].iter().enumerate() {
                    let g_ = &out.kinds[g as usize];
                    let r = |x: u32| dice(id.0, id.1, x + 16 * (s as u32 + 8 * k as u32));
                    if r(0) * 100.0 >= g_.density * w {
                        continue;
                    }
                    let side = |x: u32| (r(x) - 0.5) * 2.0;
                    let (x, y) = (corner[0] + (p[0] + side(1) * g_.spread).clamp(0.0, CELL - 0.1), corner[1] + (p[1] + side(2) * g_.spread).clamp(0.0, CELL - 0.1));
                    let z = l.height(x, y);
                    let up = l.normals[sy.min(SIDE - 1) * SIDE + sx.min(SIDE - 1)];
                    let steep = up[2].clamp(-1.0, 1.0).acos().to_degrees();
                    if steep < g_.slope[0] || steep > g_.slope[1] || !wet(g_, z, water) {
                        continue;
                    }
                    let b = Blade { kind: g, pos: [x, y, z], yaw: r(3) * std::f32::consts::TAU, scale: 1.0 + side(4) * g_.height, shade: 1.0 + side(5) * g_.color, up: if g_.flags & 4 != 0 { up } else { [0.0, 0.0, 1.0] } };
                    out.blades.push(b);
                }
            }
        }
    }
    out
}

/// Засеянные ячейки: пересевать их при каждой правке расстановки незачем.
#[derive(Clone, Default)]
pub struct Field {
    kinds: FxHashMap<Key, Arc<Vec<Grass>>>,
    ready: FxHashMap<Key, (usize, u32, Arc<Sown>)>,
}
impl Session {
    pub fn grass(&self, k: Key) -> Option<Grass> {
        let mut g = Grass { key: k, ..Default::default() };
        let f = |d: &[u8], at: usize| f32::from_bits(u32at(d, at));
        let (_, h) = self.peek(k, &mut |s, d| {
            match &s {
                b"MODL" => g.model = decode(cut(d)),
                b"DATA" if d.len() >= 29 => {
                    g.density = d[0] as f32;
                    g.slope = [d[1] as f32, d[2] as f32];
                    g.water = (u16::from_le_bytes([d[4], d[5]]) as f32, u32at(d, 8));
                    (g.spread, g.height, g.color, g.flags) = (f(d, 12), f(d, 16), f(d, 20), d[28]);
                }
                _ => {}
            }
            true
        })?;
        (h.sig == *b"GRAS").then_some(g)
    }
    /// Трава на ячейках рядом с серединой. `water` — высота воды ячейки.
    pub fn sown(&self, lands: &[Arc<Land>], center: (i32, i32), water: &dyn Fn((i32, i32)) -> Option<f32>, field: &mut Field) -> Vec<Arc<Sown>> {
        // Дальше соседних ячеек игра траву не показывает.
        let near: Vec<&Arc<Land>> = lands.iter().filter(|l| (l.grid.0 - center.0).abs() <= 1 && (l.grid.1 - center.1).abs() <= 1).collect();
        for t in near.iter().flat_map(|l| &l.quads).flat_map(|q| &q.layers).filter_map(|x| x.texture) {
            field.kinds.entry(t).or_insert_with(|| {
                let mut v = vec![];
                let p = self.peek(t, &mut |s, d| {
                    if s == *b"GNAM" && d.len() >= 4 {
                        v.push(u32at(d, 0));
                    }
                    true
                });
                Arc::new(p.map_or(vec![], |(p, _)| v.into_iter().filter_map(|f| self.grass(self.global(p, f)?)).collect()))
            });
        }
        let none = Arc::new(vec![]);
        near.into_iter().map(|l| {
            let (at, w) = (Arc::as_ptr(l) as usize, water(l.grid));
            let mark = w.unwrap_or(f32::MIN).to_bits();
            if let Some(r) = field.ready.get(&l.key).filter(|r| r.0 == at && r.1 == mark) {
                return r.2.clone();
            }
            let s = Arc::new(sow(l, w, &|t| field.kinds.get(&t).unwrap_or(&none).clone()));
            field.ready.insert(l.key, (at, mark, s.clone()));
            s
        }).collect()
    }
    /// Как называется папка дальней земли мира: свою может заменять родительская.
    pub fn far_name(&self, world: Key) -> Option<String> {
        let mut n = String::new();
        self.peek(self.lender(world, 1), &mut |s, d| {
            if s == *b"EDID" {
                n = decode(cut(d)).to_lowercase();
            }
            n.is_empty()
        });
        (!n.is_empty()).then_some(n)
    }
}

/// Кусок дальней земли: подробность (4, 8, 16, 32 ячейки в стороне) и угол.
pub type Block = (i32, i32, i32);
/// Какие куски показать вокруг ячейки `at`: ближе — подробнее. `has` — какие есть в файлах.
pub fn far_blocks(at: (i32, i32), has: &rustc_hash::FxHashSet<Block>) -> Vec<Block> {
    /// До скольких ячеек виден каждый уровень: 35, 70 и 250 тысяч единиц. Предположение: такие числа называют обычными.
    const REACH: [(i32, f32); 4] = [(4, 8.5), (8, 17.0), (16, 61.0), (32, 1000.0)];
    let far = |(l, x, y): Block| {
        let d = |a: i32, p: i32| (a - p).max(p + 1 - (a + l)).max(0) as f32;
        (d(x, at.0).powi(2) + d(y, at.1).powi(2)).sqrt()
    };
    let reach = |l: i32| REACH.iter().find(|r| r.0 == l).map_or(0.0, |r| r.1);
    let mut out = vec![];
    let mut todo: Vec<Block> = has.iter().filter(|b| !has.contains(&(b.0 * 2, b.1.div_euclid(b.0 * 2) * b.0 * 2, b.2.div_euclid(b.0 * 2) * b.0 * 2)) || b.0 == 32).copied().collect();
    todo.sort_unstable();
    while let Some(b) = todo.pop() {
        let (l, x, y) = b;
        let h = l / 2;
        let parts: Vec<Block> = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().map(|(i, j)| (h, x + i * h, y + j * h)).filter(|p| has.contains(p)).collect();
        if l > 4 && far(b) < reach(h) && !parts.is_empty() {
            todo.extend(parts);
        } else if far(b) < 61.0 {
            out.push(b);
        }
    }
    out.sort_by(|a, b| far(*a).total_cmp(&far(*b)).then(a.cmp(b)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::land::{Layer, Quad, HALF};
    fn field(weight: f32) -> Land {
        let layer = |t: Option<Key>, w: f32| Layer { textures: Default::default(), texture: t, gloss: 0.0, weight: vec![w; HALF * HALF] };
        let quads = std::array::from_fn(|i| Quad { hidden: i == 3, layers: vec![layer(None, 1.0 - weight), layer(Some(5), weight)] });
        Land { key: 1, grid: (-1, 2), heights: (0..SIDE * SIDE).map(|i| (i % SIDE) as f32 * 32.0).collect(), normals: vec![[-0.2425, 0.0, 0.9701]; SIDE * SIDE], colors: vec![[1.0; 3]; SIDE * SIDE], quads }
    }
    #[test]
    fn grass_grows_where_its_texture_lies() {
        let g = Grass { key: 9, model: "g.nif".into(), density: 50.0, slope: [0.0, 40.0], spread: 20.0, height: 0.2, color: 0.1, flags: 4, ..Default::default() };
        let one = |g: Grass| move |_: Key| Arc::new(vec![g.clone()]);
        let full = sow(&field(1.0), None, &one(g.clone()));
        let n = full.blades.len();
        // Три четверти ячейки, половина мест.
        assert!((1700..2300).contains(&n), "{n}");
        assert!(full.blades.iter().all(|b| b.pos[0] < 0.0 && b.pos[1] >= 8192.0 && !(b.pos[0] > -2028.0 + 100.0 && b.pos[1] > 10_240.0 + 100.0)));
        assert!(full.blades.iter().all(|b| (0.8..=1.2).contains(&b.scale) && b.up[2] < 1.0));
        assert_eq!(full, sow(&field(1.0), None, &one(g.clone())), "каждый раз одинаково");
        let half = sow(&field(0.5), None, &one(g.clone())).blades.len();
        assert!((half as f32 / n as f32 - 0.5).abs() < 0.07);
        assert!(sow(&field(1.0), None, &one(Grass { slope: [0.0, 10.0], ..g.clone() })).blades.is_empty(), "склон 14°");
        // Вода на высоте 512: трава только на сухой половине.
        assert!(sow(&field(1.0), Some(512.0), &one(g)).blades.iter().all(|b| b.pos[2] >= 512.0));
    }
    #[test]
    fn far_land_covers_everything_once() {
        let has: rustc_hash::FxHashSet<Block> = [4, 8, 16, 32].iter().flat_map(|l| (-64..64).step_by(*l as usize).flat_map(move |y| (-64..64).step_by(*l as usize).map(move |x| (*l, x, y)))).collect();
        let v = far_blocks((5, -4), &has);
        let mut seen = rustc_hash::FxHashSet::default();
        for (l, x, y) in &v {
            for j in 0..*l {
                for i in 0..*l {
                    assert!(seen.insert((x + i, y + j)), "ячейка {} {} дважды", x + i, y + j);
                }
            }
        }
        assert!(v.contains(&(4, 4, -4)) && v.iter().any(|b| b.0 == 16) && v[0].0 == 4);
        assert!((-38..48).all(|x| (-46..38).all(|y| seen.contains(&(x, y)))));
        // Мир, у которого есть только мелкие куски.
        let has: rustc_hash::FxHashSet<Block> = [(4, 0, 0), (4, 4, 0)].into_iter().collect();
        assert_eq!(far_blocks((0, 0), &has).len(), 2);
    }
}
