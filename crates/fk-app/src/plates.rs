//! Карты ячеек: ровный вид сверху, по картинке на ячейку. В CK это «Create Local Maps»; сама игра таких файлов не читает,
//! карту местности она рисует на ходу.
use crate::worldview::{Sight, View, WorldStart};
use anyhow::{ensure, Result};
use fk_core::session::{Key, Session};
use fk_core::stage::{Area, Class, Looks, Stage};
use fk_core::world::CELL;
use fk_model::making::Course;
use fk_render::camera::Camera;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    pub areas: Vec<Area>,
    /// Точек по длинной стороне картинки.
    pub side: u32,
    /// Оставить служебные объекты: триггеры, маркеры, свет.
    pub signs: bool,
    pub water: bool,
    pub to: PathBuf,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Made {
    pub files: usize,
    pub bad: Vec<String>,
    pub stopped: bool,
}
/// Камера прямо над местом: север вверху, без перспективы. Возвращает и размер картинки.
fn above(lo: [f32; 3], hi: [f32; 3], side: u32) -> (Camera, (u32, u32)) {
    let (w, h) = ((hi[0] - lo[0]).max(64.0), (hi[1] - lo[1]).max(64.0));
    let k = side as f32 / w.max(h);
    let size = (((w * k).round() as u32).clamp(16, 8192), ((h * k).round() as u32).clamp(16, 8192));
    let mut c = Camera { target: [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0], distance: 1.0, yaw: 0.0, pitch: std::f32::consts::FRAC_PI_2, fov: 0.0, radius: fk_render::camera::FAR };
    c.distance = h / c.span();
    (c, size)
}
/// Место в мире, которое попадёт на картинку.
fn frame(s: &Stage) -> ([f32; 3], [f32; 3]) {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for t in s.things.iter().filter(|t| !t.look.class.marker() && !t.look.path.is_empty()) {
        let r = t.look.bounds.iter().flatten().fold(0.0f32, |a, x| a.max(x.abs())) * t.at.spot.scale;
        for i in 0..3 { (lo[i], hi[i]) = (lo[i].min(t.at.spot.pos[i] - r), hi[i].max(t.at.spot.pos[i] + r)) }
    }
    for h in s.land.iter().flat_map(|l| &l.heights) { (lo[2], hi[2]) = (lo[2].min(*h), hi[2].max(*h)) }
    if let Area::Outside(_, (x, y)) = s.area {
        // Снаружи картинка — ровно ячейка: соседние стыкуются без зазора.
        (lo[0], lo[1], hi[0], hi[1]) = (x as f32 * CELL, y as f32 * CELL, (x + 1) as f32 * CELL, (y + 1) as f32 * CELL);
    }
    if lo[0] > hi[0] || lo[2] > hi[2] { ([-512.0; 3], [512.0; 3]) } else { (lo, hi) }
}
fn name(s: &Session, a: Area) -> String {
    let id = |k: Key| s.row(k).map(|r| r.edid.to_string()).filter(|t| !t.is_empty()).unwrap_or_else(|| s.form_id(k));
    let t = match a { Area::Outside(w, (x, y)) => format!("{}.{x}.{y}", id(w)), Area::Inside(c) => id(c) };
    t.chars().map(|c| if c.is_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect::<String>() + ".png"
}
fn save(to: &Path, (w, h): (u32, u32), rgba: &[u8]) -> Result<()> {
    ensure!(rgba.len() == (w * h * 4) as usize, t!("кадр другого размера"));
    let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    fk_core::plugin::write_atomic(to, &fk_model::chart::picture(w, h, &rgb)?)
}
/// Снять все ячейки. Уже готовые картинки в папке заменяются.
pub fn shoot(s: &Session, start: WorldStart, o: &Order, c: &Course) -> Result<Made> {
    std::fs::create_dir_all(&o.to)?;
    let mut p = start(Default::default()).map_err(|e| anyhow::anyhow!(e))?;
    c.all.store(o.areas.len(), Relaxed);
    let mut looks = Looks::default();
    let mut r = Made::default();
    let classes = Class::ALL.into_iter().filter(|c| o.signs || !c.marker()).fold(0, |b, c| b | 1 << c as u32);
    for a in &o.areas {
        if c.stop.load(Relaxed) { r.stopped = true; break }
        let n = name(s, *a);
        *c.what.lock().unwrap_or_else(|e| e.into_inner()) = n.clone();
        let stage = Arc::new(s.stage_around(*a, 0, &mut looks));
        let (lo, hi) = frame(&stage);
        let (cam, size) = above(lo, hi, o.side);
        let sight = Sight { sky: false, fog: false, far: false, film: false, ..Default::default() };
        let v = View { cam, size, time: None, moved: vec![], hidden: Default::default(), ghosts: Default::default(), classes, even: true, wire: false, backs: false, collisions: false, water: o.water, land: true, strokes: Default::default(), sheet: None, fresh: None, sight };
        p.stage(&stage);
        let made = (|| {
            // Первый кадр говорит рисовальщику, что показывать: трава и декали грузятся только после него.
            while p.load(cam.target) > 0 { if c.stop.load(Relaxed) { return Ok(None) } }
            p.frame(&v)?;
            while p.load(cam.target).max(p.pending()) > 0 { if c.stop.load(Relaxed) { return Ok(None) } }
            p.frame(&v).map(Some)
        })().map_err(|e: String| anyhow::anyhow!(e)).and_then(|px| px.map(|px| save(&o.to.join(&n), size, &px)).transpose());
        match made { Ok(Some(())) => r.files += 1, Ok(None) => { r.stopped = true; break } Err(e) => r.bad.push(format!("{n}: {e:#}")) }
        c.done.fetch_add(1, Relaxed);
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_picture_covers_the_cell_exactly_with_north_up() {
        let (c, size) = above([4096.0, -4096.0, 0.0], [8192.0, 0.0, 900.0], 1024);
        assert_eq!(size, (1024, 1024));
        let at = |p: [f32; 3]| c.project(p, 1.0).unwrap();
        let near = |p: [f32; 3], x: f32, y: f32| { let q = at(p).0; assert!((q[0] - x).abs() < 0.001 && (q[1] - y).abs() < 0.001, "{p:?}: {q:?}, а нужно {x} {y}") };
        near([4096.0, 0.0, 0.0], 0.0, 0.0);
        near([8192.0, -4096.0, 900.0], 1.0, 1.0);
        // Длинная комната: картинка тоже длинная.
        assert_eq!(above([0.0; 3], [2000.0, 500.0, 300.0], 800).1, (800, 200));
    }
}
