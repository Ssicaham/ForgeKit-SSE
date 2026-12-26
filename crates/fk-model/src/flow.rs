//! Течение воды: картинка 64 × 64 на внешнюю ячейку, `Textures\Water\<плагин>\Flow.<x>.<y>.dds`. В CK это «Water Flow Mode»
//! правки земли.
//!
//! Верхняя строка — северный край. Красный и зелёный — направление на восток и на север от −1 до 1, синий — размер ряби,
//! прозрачность — скорость. Сверено с 641 картинкой игры: в 93 % мест на границе ячеек с разной водой течение идёт вниз.
//! Вид воды должен разрешать течение: флаг `Enable Flowmap` в записи `WATR`. Имя папки — плагин, который создал мир
//! (предположение: в игре картинки есть только у Тамриэля).
use crate::dds::Texture;
use anyhow::{ensure, Result};
use fk_core::world::CELL;
use rustc_hash::FxHashMap;

pub const SIDE: usize = 64;
/// Уровней у картинок игры: от 64 до 2.
const LEVELS: usize = 6;
const STEP: f32 = CELL / SIDE as f32;
type Grid = (i32, i32);

/// Течение одной ячейки: строки с севера на юг.
#[derive(Clone, PartialEq, Debug)]
pub struct Flow(pub Vec<[u8; 4]>);
impl Default for Flow {
    /// Стоячая вода: рябь как у игры, скорость ноль.
    fn default() -> Flow {
        Flow(vec![[120, 0, 255, 0]; SIDE * SIDE])
    }
}
/// Так CK заливает места, где воды нет.
const DRY: [u8; 4] = [120, 0, 255, 255];
/// Течёт ли вода в этой точке картинки.
fn runs(c: [u8; 4]) -> bool {
    c[3] > 0 && c != DRY
}
pub fn path(plugin: &str, g: Grid) -> String {
    format!("textures\\water\\{}\\flow.{}.{}.dds", plugin.to_lowercase(), g.0, g.1)
}
fn byte(x: f32) -> u8 {
    (x.clamp(0.0, 1.0) * 255.0).round() as u8
}
impl Flow {
    pub fn read(b: &[u8]) -> Result<Flow> {
        let t = Texture::read(b)?;
        ensure!((t.width, t.height) == (SIDE, SIDE), tf!("картинка течения должна быть 64×64, а эта {}×{}", t.width, t.height));
        Ok(Flow(t.pixels()?))
    }
    /// Несжатая картинка со всеми уровнями, как у файлов игры.
    pub fn write(&self) -> Vec<u8> {
        let mut o = b"DDS ".to_vec();
        let mut u = |v: u32| o.extend(v.to_le_bytes());
        for v in [124, 0x2_100F, SIDE as u32, SIDE as u32, SIDE as u32 * 4, 1, LEVELS as u32] { u(v) }
        (0..11).for_each(|_| u(0));
        for v in [32, 0x41, 0, 32, 0xFF_0000, 0xFF00, 0xFF, 0xFF00_0000] { u(v) }
        for v in [0x40_1008, 0, 0, 0, 0] { u(v) }
        let (mut side, mut p) = (SIDE, self.0.clone());
        loop {
            p.iter().for_each(|c| o.extend([c[2], c[1], c[0], c[3]]));
            if side == SIDE >> (LEVELS - 1) { return o }
            let half = side / 2;
            p = (0..half * half).map(|i| {
                let (x, y) = (i % half * 2, i / half * 2);
                std::array::from_fn(|a| (([(0, 0), (1, 0), (0, 1), (1, 1)].iter().map(|(i, j)| p[(y + j) * side + x + i][a] as u32).sum::<u32>() + 2) / 4) as u8)
            }).collect();
            side = half;
        }
    }
    /// Направление (восток, север) и скорость в этой точке ячейки.
    pub fn at(&self, x: f32, y: f32) -> ([f32; 2], f32) {
        let (i, j) = (((x / STEP) as usize).min(SIDE - 1), ((y / STEP) as usize).min(SIDE - 1));
        let c = self.0[(SIDE - 1 - j) * SIDE + i];
        let d = [0, 1].map(|k| c[k] as f32 / 127.5 - 1.0);
        let l = d[0].hypot(d[1]).max(1e-3);
        (d.map(|v| v / l), if runs(c) { c[3] as f32 / 255.0 } else { 0.0 })
    }
}

/// Мазок кистью.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub at: [f32; 2],
    /// Куда течёт: восток, север.
    pub to: [f32; 2],
    pub radius: f32,
    pub falloff: f32,
    /// Доля, на которую мазок меняет прежнее.
    pub power: f32,
    pub speed: f32,
    pub ripple: f32,
}
/// Провести кистью по картинкам ячеек. Возвращает ячейки, которые изменились; недостающие картинки создаются.
pub fn paint(all: &mut FxHashMap<Grid, Flow>, s: &Stroke, open: impl Fn(Grid) -> bool) -> Vec<Grid> {
    let l = s.to[0].hypot(s.to[1]);
    if l < 1e-3 || s.radius <= 0.0 { return vec![] }
    let to = s.to.map(|x| x / l);
    let g = |v: f32| (v / CELL).floor() as i32;
    let mut hit = vec![];
    for cy in g(s.at[1] - s.radius)..=g(s.at[1] + s.radius) {
        for cx in g(s.at[0] - s.radius)..=g(s.at[0] + s.radius) {
            if !open((cx, cy)) { continue }
            let was = all.get(&(cx, cy)).cloned().unwrap_or_default();
            let mut f = was.clone();
            for (i, c) in f.0.iter_mut().enumerate() {
                let p = [cx as f32 * CELL + (i % SIDE) as f32 * STEP + STEP / 2.0, cy as f32 * CELL + (SIDE - 1 - i / SIDE) as f32 * STEP + STEP / 2.0];
                let far = (p[0] - s.at[0]).hypot(p[1] - s.at[1]) / s.radius;
                if far >= 1.0 { continue }
                let k = ((1.0 - far) / s.falloff.max(1e-3)).min(1.0) * s.power;
                let mix = |a: u8, b: f32| a as f32 / 255.0 * (1.0 - k) + b * k;
                // У стоячей воды своего направления нет: оно берётся от мазка сразу.
                let d = if !runs(*c) { to } else { [0, 1].map(|j| (c[j] as f32 / 127.5 - 1.0) * (1.0 - k) + to[j] * k) };
                let l = d[0].hypot(d[1]);
                let d = if l < 1e-2 { to } else { d.map(|x| x / l) };
                *c = [byte(d[0] * 0.5 + 0.5), byte(d[1] * 0.5 + 0.5), byte(mix(c[2], s.ripple)), byte(mix(c[3], s.speed))];
            }
            if f != was {
                all.insert((cx, cy), f);
                hit.push((cx, cy));
            }
        }
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_picture_survives_its_file() {
        let mut f = Flow::default();
        f.0[0] = [10, 20, 30, 40];
        f.0[SIDE * SIDE - 1] = [200, 100, 50, 255];
        let b = f.write();
        assert_eq!(b.len(), 128 + 4 * (4096 + 1024 + 256 + 64 + 16 + 4));
        let t = Texture::read(&b).unwrap();
        assert_eq!((t.mips, t.width), (6, 64));
        assert_eq!(Flow::read(&b).unwrap(), f);
        assert!(Flow::read(&crate::dds::write(vec![[0; 4]; 1024], 32, 3, true)).is_err());
        assert_eq!(path("My.ESP", (-3, 7)), "textures\\water\\my.esp\\flow.-3.7.dds");
    }
    /// Уменьшенные картинки — среднее, а не мусор от переполнения.
    #[test]
    fn small_levels_are_averages() {
        let b = Flow(vec![[255, 255, 200, 100]; SIDE * SIDE]).write();
        assert_eq!(&b[b.len() - 4..], [200, 255, 255, 100]);
    }
    #[test]
    fn a_stroke_crosses_cells_and_turns_the_water() {
        let mut all = FxHashMap::default();
        let s = Stroke { at: [4096.0, 2048.0], to: [0.0, -3.0], radius: 600.0, falloff: 0.5, power: 1.0, speed: 0.8, ripple: 0.3 };
        let mut hit = paint(&mut all, &s, |g| g.0 < 2);
        hit.sort_unstable();
        assert_eq!(hit, [(0, 0), (1, 0)]);
        let (d, v) = all[&(1, 0)].at(40.0, 2048.0);
        assert!((d[1] + 1.0).abs() < 0.02 && (v - 0.8).abs() < 0.01, "{d:?} {v}");
        assert_eq!(all[&(1, 0)].at(40.0, 100.0).1, 0.0, "вдали вода стоит");
        // Второй мазок поперёк на половину силы поворачивает на 45°.
        paint(&mut all, &Stroke { to: [1.0, 0.0], power: 0.5, ..s }, |_| true);
        let d = all[&(1, 0)].at(40.0, 2048.0).0;
        assert!((d[0] - 0.707).abs() < 0.03 && (d[1] + 0.707).abs() < 0.03, "{d:?}");
        assert!(paint(&mut all, &Stroke { to: [0.0, 0.0], ..s }, |_| true).is_empty());
        assert!(paint(&mut all, &s, |_| false).is_empty());
    }
}
