//! То, что окружает расставленные объекты: небо, трава, дальняя земля и деревья, декали.
//! Вычисления работают везде, видеокарта нужна только [`Scenery`].
#![cfg_attr(not(windows), allow(unused_imports))]
use crate::preview::open;
use crate::worldview::{stand, Shapes, Sight};
use fk_core::place::matrix;
use fk_core::session::Key;
use fk_core::sow::{far_blocks, Block, Sown};
use fk_core::stage::{Area, Class, Decal, Stage, Thing};
use fk_core::world::{Spot, CELL};
use fk_model::assets::Assets;
use fk_model::far::{crossed, kinds, trees, Kind};
use fk_model::nif::{Lighting, Transform, Verts};
use fk_model::particles::inverse;
use fk_model::scene::{Material, Mesh, Scene};
use fk_physics::pick::Shape;
#[cfg(windows)]
use fk_render::{Flora, Heaven, Item, Model, Renderer, Shelf};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

type V3 = [f32; 3];
type Vert = (V3, [f32; 2], [f32; 4]);
/// Кусков дальней земли за один раз: между частями рисуется кадр.
const PORTION: usize = 4;
/// Дальше этого, в ячейках, деревья не рисуются: 75 тысяч единиц.
const TREES: f32 = 18.0;

/// Что ещё не готово.
#[derive(Clone, Debug, PartialEq)]
enum Job {
    Sky,
    Grass(usize),
    Far(Block, Option<Hole>),
    Trees(Block, Option<Hole>),
    Decal(Key, u64),
}
#[cfg(windows)]
#[derive(Default)]
pub struct Scenery {
    stage: Option<Arc<Stage>>,
    /// Небо и погода, для которой оно собрано.
    sky: Option<(usize, Option<Arc<Heaven>>)>,
    grass: FxHashMap<usize, Option<Flora>>,
    tufts: HashMap<String, Arc<Vec<(String, Vec<Vert>)>>>,
    /// Какие куски дальней земли есть у этого мира: с вырезанной серединой и без.
    folder: Option<String>,
    blocks: FxHashSet<Block>,
    show: Vec<(Block, Option<Hole>)>,
    far: FxHashMap<(Block, Option<Hole>), Vec<(Model, Transform)>>,
    trees: FxHashMap<(Block, Option<Hole>), Option<Flora>>,
    kinds: HashMap<u32, Kind>,
    decals: FxHashMap<Key, (u64, Option<Model>)>,
    near: Vec<(Key, u64)>,
    ground: FxHashMap<usize, Arc<Shape>>,
}

fn sew(name: &str, world: Transform, verts: Verts, tris: Vec<[u16; 3]>, material: Material, alpha: Option<(u16, u8)>) -> Mesh {
    Mesh { name: name.into(), world, verts, tris, material, alpha, bones: vec![], parts: vec![], billboard: None, hang: None, at: Default::default() }
}
fn unit(v: V3) -> V3 {
    let l = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    v.map(|x| x / l)
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Кусты травы: треугольники модели на каждом месте.
pub fn plant(s: &Sown, tufts: &HashMap<String, Arc<Vec<(String, Vec<Vert>)>>>) -> Vec<(String, Vec<Vert>)> {
    let mut out: Vec<(String, Vec<Vert>)> = vec![];
    for (i, k) in s.kinds.iter().enumerate() {
        let Some(model) = tufts.get(&k.model.to_lowercase()) else { continue };
        for (path, verts) in model.iter() {
            let at = out.iter().position(|o| o.0 == *path).unwrap_or_else(|| { out.push((path.clone(), vec![])); out.len() - 1 });
            for b in s.blades.iter().filter(|b| b.kind as usize == i) {
                let (sn, c) = b.yaw.sin_cos();
                let up = unit(b.up);
                let x = unit(cross([-sn, c, 0.0], up));
                let y = cross(up, x);
                let wide = if k.flags & 2 != 0 { b.scale } else { 1.0 };
                out[at].1.extend(verts.iter().map(|(p, uv, col)| {
                    let q = [p[0] * wide, p[1] * wide, p[2] * b.scale];
                    (std::array::from_fn(|i| b.pos[i] + x[i] * q[0] + y[i] * q[1] + up[i] * q[2]), *uv, [col[0] * b.shade, col[1] * b.shade, col[2] * b.shade, col[3]])
                }));
            }
        }
    }
    out.retain(|o| !o.1.is_empty());
    out
}
/// Треугольники модели травы по текстурам.
fn tuft(s: &Scene) -> Vec<(String, Vec<Vert>)> {
    s.meshes.iter().filter_map(|m| {
        let Material::Lighting { textures, .. } = &m.material else { return None };
        let path = Assets::normal(textures.first()?, "textures");
        let top = m.verts.pos.iter().map(|p| m.world.point(*p)[2]).fold(1.0, f32::max);
        let v = m.tris.iter().flatten().map(|i| {
            let i = *i as usize;
            let p = m.world.point(m.verts.pos[i]);
            let c = m.verts.color.get(i).copied().unwrap_or([1.0; 4]);
            // Качаются верхушки: корни стоят на месте.
            (p, m.verts.uv.get(i).copied().unwrap_or_default(), [c[0], c[1], c[2], (p[2] / top).clamp(0.0, 1.0)])
        }).collect();
        Some((path, v))
    }).collect()
}
/// Загруженный квадрат: средняя ячейка и сколько их в каждую сторону.
type Hole = ((i32, i32), i32);
/// Лежит ли точка в загруженном квадрате ячеек.
fn open_there(g: Option<Hole>, x: f32, y: f32) -> bool {
    let Some((g, r)) = g else { return false };
    let c = ((x / CELL).floor() as i32, (y / CELL).floor() as i32);
    (c.0 - g.0).abs() <= r && (c.1 - g.1).abs() <= r
}
fn touches((l, x, y): Block, (g, r): Hole) -> bool {
    x <= g.0 + r && x + l > g.0 - r && y <= g.1 + r && y + l > g.1 - r
}
/// Прямоугольник, который декаль накрывает: место его середины и половины сторон.
pub fn decal_box(d: &Decal, at: &Spot) -> (Transform, V3) {
    let half = [(d.wide[0] + d.wide[1]) / 4.0, d.deep.max(8.0) * 1.5, (d.high[0] + d.high[1]) / 4.0].map(|x| x * at.scale);
    let m = matrix(at.rot);
    // Рисунок ложится вперёд, вдоль оси Y: у большинства декалей игры поверхность именно там, в 12–60 единицах.
    let shift = half[1] * 0.6;
    (Transform { t: std::array::from_fn(|i| at.pos[i] + m[i][1] * shift), r: m, s: 1.0 }, half)
}
/// Рисунок декали на поверхностях рядом с ней.
pub fn paste(d: &Decal, key: Key, at: &Spot, near: &[(Arc<Shape>, Transform)]) -> Option<Mesh> {
    let (place, half) = decal_box(d, at);
    let back = inverse(&place);
    let mut v = Verts::default();
    let mut tris = vec![];
    // Без пометки «текстура целая» в ней четыре рисунка; какой достанется, решает номер объекта.
    let part = if d.flags & 8 == 0 { Some(((key & 1) as f32, (key >> 1 & 1) as f32)) } else { None };
    for (s, t) in near {
        for p in s.within(t, &back, half) {
            let n = unit(cross(std::array::from_fn(|i| p[1][i] - p[0][i]), std::array::from_fn(|i| p[2][i] - p[0][i])));
            // Только поверхности лицом к декали.
            if n[1] > -0.2 || v.pos.len() + p.len() > 60_000 {
                continue;
            }
            let first = v.pos.len() as u16;
            let x = unit(cross([0.0, 0.0, 1.0], n).map(|k| if k.is_finite() { k } else { 0.0 }));
            let x = if x.iter().all(|k| k.abs() < 1e-3) { [1.0, 0.0, 0.0] } else { x.map(|k| -k) };
            for q in &p {
                v.pos.push(std::array::from_fn(|i| q[i] + n[i] * 0.6));
                v.normal.push(n);
                v.tangent.push(x);
                v.bitangent.push(cross(n, x));
                let uv = [q[0] / half[0] / 2.0 + 0.5, 0.5 - q[2] / half[2] / 2.0];
                v.uv.push(part.map_or(uv, |(a, b)| [(uv[0] + a) / 2.0, (uv[1] + b) / 2.0]));
            }
            tris.extend((1..p.len() as u16 - 1).map(|i| [first, first + i, first + i + 1]));
        }
    }
    if tris.is_empty() {
        return None;
    }
    // Бит 31 — проверять глубину; писать её незачем. Смешивание по прозрачности текстуры.
    let look = Lighting { flags: [1 << 31, 0], alpha: 1.0, uv_scale: [1.0; 2], ..Default::default() };
    let alpha = (0xED | if d.flags & 4 != 0 { 0x1200 } else { 0 }, 128);
    Some(sew(t!("Декаль"), place, v, tris, Material::Lighting { p: look, textures: d.textures.clone() }, Some(alpha)))
}

#[cfg(windows)]
impl Scenery {
    pub fn stage(&mut self, s: &Arc<Stage>, assets: &Assets) {
        let old = self.stage.replace(s.clone());
        let used: FxHashSet<usize> = s.grass.iter().map(|g| Arc::as_ptr(g) as usize).collect();
        self.grass.retain(|k, _| used.contains(k));
        if self.folder != s.far {
            self.folder = s.far.clone();
            self.blocks.clear();
            self.far.clear();
            self.trees.clear();
            self.kinds.clear();
            if let Some(w) = &s.far {
                let dir = format!("meshes\\terrain\\{w}\\");
                self.blocks = assets.list(&dir, ".btr").iter().filter_map(|p| {
                    let v: Vec<&str> = p.rsplit('\\').next()?.split('.').collect();
                    let [_, l, x, y, _] = v[..] else { return None };
                    Some((l.parse().ok()?, x.parse().ok()?, y.parse().ok()?))
                }).collect();
                if let Ok(Some(b)) = assets.read(&format!("{dir}trees\\{w}.lst")) {
                    self.kinds = kinds(&b);
                }
            }
        }
        if let Area::Outside(_, g) = s.area {
            if old.is_none_or(|o| o.area != s.area || o.around != s.around) || self.show.is_empty() {
                self.show = far_blocks(g, &self.blocks).into_iter().map(|b| (b, touches(b, (g, s.around)).then_some((g, s.around)))).collect();
                let used: FxHashSet<_> = self.show.iter().copied().collect();
                self.far.retain(|k, _| used.contains(k));
                self.trees.retain(|k, _| used.contains(k));
            }
        } else {
            self.show.clear();
            self.far.clear();
            self.trees.clear();
        }
        // Декали: рисунок меняется вместе с тем, что рядом.
        let places: Vec<(&Thing, V3, f32)> = s.things.iter().filter(|t| solid(t)).map(|t| {
            let r = t.look.bounds.iter().map(|b| b.iter().map(|x| x * x).sum::<f32>().sqrt()).fold(64.0, f32::max) * t.at.spot.scale;
            (t, t.at.spot.pos, r)
        }).collect();
        self.near = s.things.iter().filter_map(|t| Some((t, t.look.decal.as_ref()?))).filter(|(t, _)| !t.at.deleted()).map(|(t, d)| {
            let (b, half) = decal_box(d, &t.at.spot);
            let r = half.iter().map(|x| x * x).sum::<f32>().sqrt();
            let mut h = rustc_hash::FxHasher::default();
            format!("{:?}{:?}", t.at.spot, t.look.key).hash(&mut h);
            for (o, p, q) in &places {
                if (0..3).map(|i| (p[i] - b.t[i]).powi(2)).sum::<f32>().sqrt() < r + q {
                    (o.at.key, o.look.id, format!("{:?}", o.at.spot)).hash(&mut h);
                }
            }
            s.land.iter().filter(|l| l.grid == t.at.spot.grid()).for_each(|l| (Arc::as_ptr(l) as usize).hash(&mut h));
            (t.at.key, h.finish())
        }).collect();
        let used: FxHashSet<Key> = self.near.iter().map(|n| n.0).collect();
        self.decals.retain(|k, _| used.contains(k));
        let lands: FxHashSet<usize> = s.land.iter().map(|l| Arc::as_ptr(l) as usize).collect();
        self.ground.retain(|k, _| lands.contains(k));
    }
    fn todo(&self, v: &Sight) -> Vec<Job> {
        let Some(s) = &self.stage else { return vec![] };
        let mut out = vec![];
        let outside = matches!(s.area, Area::Outside(..));
        if let (true, true, Some(w)) = (outside, v.sky, &v.weather) {
            if self.sky.as_ref().is_none_or(|x| x.0 != Arc::as_ptr(w) as usize) { out.push(Job::Sky) }
        }
        if v.decals { out.extend(self.near.iter().filter(|(k, h)| self.decals.get(k).is_none_or(|d| d.0 != *h)).map(|(k, h)| Job::Decal(*k, *h))) }
        if v.grass { out.extend(s.grass.iter().enumerate().filter(|(_, g)| !self.grass.contains_key(&(Arc::as_ptr(g) as usize))).map(|g| Job::Grass(g.0))) }
        if let (true, Area::Outside(_, g)) = (v.far, s.area) {
            out.extend(self.show.iter().filter(|k| !self.far.contains_key(k)).map(|k| Job::Far(k.0, k.1)));
            let near = |b: &Block| { let d = |a: i32, p: i32| (a - p).max(p + 1 - (a + b.0)).max(0) as f32; (d(b.1, g.0).powi(2) + d(b.2, g.1).powi(2)).sqrt() < TREES };
            out.extend(self.show.iter().filter(|k| k.0 .0 <= 8 && near(&k.0) && !self.trees.contains_key(k)).map(|k| Job::Trees(k.0, k.1)));
        }
        out
    }
    pub fn pending(&self, v: &Sight) -> usize {
        self.todo(v).len()
    }
    /// Сделать очередную часть. `false` — всё готово.
    pub fn load(&mut self, v: &Sight, r: &Renderer, shelf: &mut Shelf, assets: &Assets, shapes: &Shapes, notes: &mut BTreeSet<String>) -> bool {
        let todo = self.todo(v);
        let Some(first) = todo.first().cloned() else { return false };
        let Some(s) = self.stage.clone() else { return false };
        let read = |p: &str| assets.read(&Assets::normal(p, "textures")).ok().flatten();
        match first {
            Job::Sky => {
                let w = v.weather.as_ref().unwrap();
                let scene = |p: &str| open(assets, p).map(|n| Scene::new(&n)).ok();
                let air: Vec<(usize, String)> = w.0.layers();
                let stars = if w.1.stars.is_empty() { None } else { scene(&Assets::normal(&w.1.stars, "meshes")) };
                let h = r.heaven(scene("meshes\\sky\\atmosphere.nif").as_ref(), scene("meshes\\sky\\clouds.nif").as_ref(), stars.as_ref(), &air, [&w.1.sun, &w.1.glare], shelf, read);
                let h = match h {
                    Ok(h) => { notes.extend(h.missing.iter().map(|m| tf!("Небо: {m}"))); Some(Arc::new(h)) }
                    Err(e) => { notes.insert(tf!("Небо: {e:#}")); None }
                };
                self.sky = Some((Arc::as_ptr(w) as usize, h));
            }
            Job::Grass(i) => {
                let g = s.grass[i].clone();
                for k in &g.kinds {
                    let name = k.model.to_lowercase();
                    if self.tufts.contains_key(&name) { continue }
                    let t = match open(assets, &Assets::normal(&k.model, "meshes")) { Ok(n) => tuft(&Scene::new(&n)), Err(e) => { notes.insert(tf!("Трава {}: {e}", k.model)); vec![] } };
                    self.tufts.insert(name, Arc::new(t));
                }
                let parts = plant(&g, &self.tufts);
                let f = r.flora(&parts, 0.4, 5.0, shelf, read).map_err(|e| { notes.insert(tf!("Трава: {e:#}")); }).ok();
                self.grass.insert(Arc::as_ptr(&g) as usize, f);
            }
            Job::Far(..) => {
                let all: Vec<(Block, Option<Hole>)> = todo.iter().filter_map(|j| if let Job::Far(b, g) = j { Some((*b, *g)) } else { None }).take(PORTION).collect();
                let w = self.folder.clone().unwrap_or_default();
                let water = s.water.first().map(|w| w.2.clone()).unwrap_or_default();
                let scenes: Vec<Vec<(Scene, Transform)>> = all.par_iter().map(|((l, x, y), hole)| {
                    let at = Transform { t: [*x as f32 * CELL, *y as f32 * CELL, 0.0], ..Default::default() };
                    let land = open(assets, &format!("meshes\\terrain\\{w}\\{w}.{l}.{x}.{y}.btr")).map(|n| (Scene::flooded(&n, Some(&water)), at));
                    let things = open(assets, &format!("meshes\\terrain\\{w}\\objects\\{w}.{l}.{x}.{y}.bto")).map(|n| (Scene::new(&n), Transform::default()));
                    [land, things].into_iter().flatten().map(|(mut s, at)| {
                        // Там, где стоят настоящие объекты, дальних быть не должно.
                        for m in &mut s.meshes {
                            let p: Vec<V3> = m.verts.pos.iter().map(|v| at.point(m.world.point(*v))).collect();
                            m.tris.retain(|t| { let c: V3 = std::array::from_fn(|i| t.iter().map(|k| p[*k as usize][i]).sum::<f32>() / 3.0); !open_there(*hole, c[0], c[1]) });
                        }
                        s.meshes.retain(|m| !m.tris.is_empty());
                        (s, at)
                    }).filter(|s| !s.0.meshes.is_empty()).collect()
                }).collect();
                for (k, v) in all.into_iter().zip(scenes) {
                    let v = v.into_iter().filter_map(|(s, at)| Some((r.load_with(&s, shelf, read).map_err(|e| { notes.insert(tf!("Дальняя земля {:?}: {e:#}", k.0)); }).ok()?, at))).collect();
                    self.far.insert(k, v);
                }
            }
            Job::Trees(b, hole) => {
                let w = self.folder.clone().unwrap_or_default();
                // Деревья лежат только у самых подробных кусков.
                let mut all = vec![];
                for y in (b.2..b.2 + b.0).step_by(4) {
                    for x in (b.1..b.1 + b.0).step_by(4) {
                        if let Ok(Some(d)) = assets.read(&format!("meshes\\terrain\\{w}\\trees\\{w}.4.{x}.{y}.btt")) { all.extend(trees(&d)) }
                    }
                }
                all.retain(|t| !open_there(hole, t.pos[0], t.pos[1]));
                let v = crossed(&all, &self.kinds);
                let f = if v.is_empty() { None } else { r.flora(&[(format!("textures\\terrain\\{w}\\trees\\{w}treelod.dds"), v)], 0.5, 0.0, shelf, read).ok() };
                self.trees.insert((b, hole), f);
            }
            Job::Decal(..) => {
                let jobs: Vec<(Key, u64)> = todo.iter().filter_map(|j| if let Job::Decal(k, h) = j { Some((*k, *h)) } else { None }).take(PORTION * 8).collect();
                for l in &s.land {
                    self.ground.entry(Arc::as_ptr(l) as usize).or_insert_with(|| Arc::new(Shape::mesh((0..l.heights.len()).map(|i| l.point(i % fk_core::land::SIDE, i / fk_core::land::SIDE)).collect(), l.triangles(false))));
                }
                let forms = shapes.read().unwrap_or_else(|e| e.into_inner());
                let all: Vec<(Arc<Shape>, Transform, V3, f32)> = s.things.iter().filter(|t| solid(t)).filter_map(|t| {
                    let f = forms.get(&t.look.id)?.clone();
                    let at = stand(&t.at.spot, t.look.class);
                    let r = (0..3).map(|i| f.lo[i].abs().max(f.hi[i].abs()).powi(2)).sum::<f32>().sqrt() * at.s;
                    Some((f, at, at.t, r))
                }).collect();
                drop(forms);
                let meshes: Vec<Option<Mesh>> = jobs.par_iter().map(|(k, _)| {
                    let t = s.thing(*k)?;
                    let d = t.look.decal.as_ref()?;
                    let (b, half) = decal_box(d, &t.at.spot);
                    let r = half.iter().map(|x| x * x).sum::<f32>().sqrt();
                    let mut near: Vec<(Arc<Shape>, Transform)> = all.iter().filter(|a| (0..3).map(|i| (a.2[i] - b.t[i]).powi(2)).sum::<f32>().sqrt() < r + a.3).map(|a| (a.0.clone(), a.1)).collect();
                    near.extend(s.land.iter().filter(|l| (l.grid.0 - t.at.spot.grid().0).abs() <= 1 && (l.grid.1 - t.at.spot.grid().1).abs() <= 1).filter_map(|l| Some((self.ground.get(&(Arc::as_ptr(l) as usize))?.clone(), Transform::default()))));
                    paste(d, *k, &t.at.spot, &near)
                }).collect();
                for ((k, h), m) in jobs.into_iter().zip(meshes) {
                    let m = m.and_then(|m| r.load_with(&Scene { meshes: vec![m], ..Default::default() }, shelf, read).map_err(|e| { notes.insert(tf!("Декаль: {e:#}")); }).ok());
                    self.decals.insert(k, (h, m));
                }
            }
        }
        true
    }
    pub fn heaven(&self, v: &Sight) -> Option<Arc<Heaven>> {
        let w = v.weather.as_ref().filter(|_| v.sky && self.outside())?;
        self.sky.as_ref().filter(|s| s.0 == Arc::as_ptr(w) as usize)?.1.clone()
    }
    pub fn outside(&self) -> bool {
        self.stage.as_ref().is_some_and(|s| matches!(s.area, Area::Outside(..)))
    }
    pub fn flora(&self, v: &Sight) -> Vec<&Flora> {
        let grass = self.stage.iter().filter(|_| v.grass).flat_map(|s| &s.grass).filter_map(|g| self.grass.get(&(Arc::as_ptr(g) as usize))?.as_ref());
        grass.chain(self.show.iter().filter(|_| v.far).filter_map(|k| self.trees.get(k)?.as_ref())).collect()
    }
    pub fn items(&self, v: &Sight, hidden: &FxHashSet<Key>, busy: &FxHashSet<Key>) -> Vec<Item<'_>> {
        let far = self.show.iter().filter(|_| v.far).filter_map(|k| self.far.get(k)).flatten().map(|(m, at)| Item { model: m, at: *at, fade: 1.0, signs: true });
        // Пока декаль тащат, рисунок остался бы на прежнем месте.
        let decals = self.near.iter().filter(|(k, _)| v.decals && !hidden.contains(k) && !busy.contains(k)).filter_map(|(k, _)| self.decals.get(k)?.1.as_ref()).map(|m| Item { model: m, at: Transform::default(), fade: 1.0, signs: true });
        far.chain(decals).collect()
    }
}
/// На что ложатся декали.
fn solid(t: &Thing) -> bool {
    !t.look.class.marker() && !matches!(t.look.class, Class::Actor | Class::Item) && !t.look.path.is_empty() && !t.at.deleted() && !t.at.disabled()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn decal(flags: u8) -> Decal {
        Decal { textures: vec!["a.dds".into()], wide: [40.0; 2], high: [20.0; 2], deep: 32.0, shine: 0.0, flags, color: [1.0; 3] }
    }
    #[test]
    fn a_decal_lies_on_the_floor_under_it() {
        // Ось Y смотрит вниз: декаль на полу в 30 единицах под собой.
        let at = Spot { pos: [100.0, 50.0, 30.0], rot: [std::f32::consts::FRAC_PI_2, 0.0, 0.0], scale: 1.0 };
        let y = matrix(at.rot);
        let at = if y[2][1] < 0.0 { at } else { Spot { rot: [-std::f32::consts::FRAC_PI_2, 0.0, 0.0], ..at } };
        let floor = Arc::new(Shape::mesh(vec![[0.0, 0.0, 0.0], [300.0, 0.0, 0.0], [300.0, 300.0, 0.0], [0.0, 300.0, 0.0]], vec![[0, 1, 2], [0, 2, 3]]));
        let m = paste(&decal(8), 5, &at, &[(floor.clone(), Transform::default())]).unwrap();
        let p: Vec<V3> = m.verts.pos.iter().map(|v| m.world.point(*v)).collect();
        assert!(p.iter().all(|p| (p[2] - 0.6).abs() < 0.01), "{p:?}");
        let ends = |i: usize| (p.iter().map(|p| p[i]).fold(f32::MAX, f32::min), p.iter().map(|p| p[i]).fold(f32::MIN, f32::max));
        assert!((ends(0).0 - 80.0).abs() < 0.01 && (ends(0).1 - 120.0).abs() < 0.01 && (ends(1).1 - ends(1).0 - 20.0).abs() < 0.01);
        let uv = |k: usize| (m.verts.uv.iter().map(|v| v[k]).fold(f32::MAX, f32::min), m.verts.uv.iter().map(|v| v[k]).fold(f32::MIN, f32::max));
        assert!(uv(0).0.abs() < 1e-3 && (uv(0).1 - 1.0).abs() < 1e-3);
        // Четыре рисунка в одной текстуре: достаётся четверть.
        let m = paste(&decal(0), 5, &at, &[(floor.clone(), Transform::default())]).unwrap();
        assert!(m.verts.uv.iter().all(|v| (0.499..=1.001).contains(&v[0]) && (-0.001..=0.501).contains(&v[1])));
        // Снизу пол не виден, и рисунка на нём нет.
        assert!(paste(&decal(8), 5, &Spot { pos: [100.0, 50.0, -30.0], rot: at.rot.map(|x| -x), scale: 1.0 }, &[(floor, Transform::default())]).is_none());
    }
    #[test]
    fn grass_stands_along_the_slope() {
        use fk_core::sow::{Blade, Grass};
        let tufts = HashMap::from([("g.nif".to_string(), Arc::new(vec![("t.dds".to_string(), vec![([0.0, 0.0, 10.0], [0.0; 2], [1.0, 1.0, 1.0, 1.0])])]))]);
        let s = Sown { kinds: vec![Grass { model: "G.nif".into(), ..Default::default() }], blades: vec![Blade { kind: 0, pos: [5.0, 6.0, 7.0], yaw: 1.0, scale: 2.0, shade: 0.5, up: [0.6, 0.0, 0.8] }] };
        let v = plant(&s, &tufts);
        let (p, _, c) = v[0].1[0];
        assert!((0..3).all(|i| (p[i] - [17.0, 6.0, 23.0][i]).abs() < 1e-3) && c == [0.5, 0.5, 0.5, 1.0], "{p:?}");
    }
    #[test]
    fn the_open_square_is_cut_out() {
        assert!(open_there(Some(((5, -4), 2)), 5.5 * CELL, -3.5 * CELL) && open_there(Some(((5, -4), 2)), 7.9 * CELL, -5.9 * CELL));
        assert!(!open_there(Some(((5, -4), 2)), 8.1 * CELL, -4.0 * CELL) && !open_there(None, 0.0, 0.0));
        assert!(open_there(Some(((0, 0), 0)), 10.0, 10.0) && !open_there(Some(((0, 0), 0)), -10.0, 10.0), "одна ячейка без соседей");
        assert!(touches((4, 0, -8), ((5, -4), 2)) && touches((4, 4, -4), ((5, -4), 2)) && !touches((4, 8, -4), ((5, -4), 2)) && !touches((4, -4, -4), ((5, -4), 2)));
    }
}
