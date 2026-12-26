//! Дальняя земля мира целиком: что в нём стоит, какие плитки нужны и файлы каждой плитки.
//!
//! Предметы CK складывает в одну общую картинку. Здесь у каждой пары текстур своя форма с теми же текстурами, что в
//! моделях для дали: игра рисует и такие (`objHD` в её плитках), а повторяющиеся координаты не портятся.
use crate::assets::Assets;
use crate::dds::{self, Texture};
use crate::far::{self, Kind, Tree};
use crate::lodland::{cage, fk_half, floats, holder, Ground, Tile};
use crate::nif::raw::Raw;
use crate::nif::Nif;
use crate::scene::{Material, Mesh, Scene};
use fk_core::land::Lands;
use fk_core::place::matrix;
use fk_core::sight::Quads;
use fk_core::session::{key_plugin, Key, Session};
use fk_core::tree::{find, Val};
use fk_core::world::{Placed, Spot, CELL};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

type Grid = (i32, i32);

/// Картинка дерева: размер в мире и точки.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub size: [f32; 2],
    pub wide: usize,
    pub high: usize,
    pub dots: Vec<[u8; 4]>,
}
/// Всё, что нужно плиткам мира.
pub struct Plan {
    pub world: Key,
    pub name: String,
    /// Юго-западный угол и сторона в ячейках: из файла настроек мира, если он есть.
    pub corner: Grid,
    pub size: i32,
    pub ground: Ground,
    /// Модели для дали: по одной на 4, 8 и 16 ячеек.
    models: Vec<[String; 3]>,
    /// Чья это модель.
    owners: Vec<Key>,
    things: FxHashMap<Grid, Vec<(usize, Spot)>>,
    trees: FxHashMap<Grid, Vec<(Key, Spot, u32)>>,
    /// Ячейки, которые правит активный плагин.
    pub touched: FxHashSet<Grid>,
    pub notes: Vec<String>,
}

/// Ниже этого дерево — куст. В плитках игры самое низкое дерево — 396 единиц, самый высокий из не попавших туда кустов — 392.
const SHRUB: i32 = 394;
/// Готовые плитки деревьев мира: где они лежат и какие деревья в них попали.
struct Ready {
    corner: Grid,
    tiles: FxHashSet<Grid>,
    drawn: FxHashSet<Key>,
}
impl Ready {
    fn new(s: &Session, a: &Assets, world: Key, name: &str) -> Option<Ready> {
        let (mut tiles, mut drawn) = (FxHashSet::default(), FxHashSet::default());
        for p in a.list(&format!("meshes\\terrain\\{}\\trees\\", name.to_lowercase()), ".btt") {
            let v: Vec<i32> = p.rsplit('\\').next()?.split('.').filter_map(|x| x.parse().ok()).collect();
            if let [4, x, y] = v[..] { tiles.insert((x, y)); }
            drawn.extend(a.read(&p).ok().flatten().map(|b| far::trees(&b)).unwrap_or_default().iter().filter_map(|t| s.global(key_plugin(world), t.form)));
        }
        let c = tiles.iter().next()?;
        Some(Ready { corner: (c.0.rem_euclid(4), c.1.rem_euclid(4)), tiles, drawn })
    }
    fn covers(&self, g: Grid) -> bool {
        let f = |v: i32, c: i32| (v - c).div_euclid(4) * 4 + c;
        self.tiles.contains(&(f(g.0, self.corner.0), f(g.1, self.corner.1)))
    }
}

/// Вес одного предмета в дальней земле.
#[derive(Clone, Debug, PartialEq)]
pub struct Weight {
    pub base: Key,
    pub refs: usize,
    /// Треугольников в модели на 4, 8 и 16 ячеек; `None` — модель не указана.
    pub tris: [Option<usize>; 3],
    pub models: [String; 3],
}
impl Weight {
    pub fn total(&self, level: usize) -> usize {
        self.refs * self.tris[level].unwrap_or(0)
    }
}
/// Угол и сторона дальней земли: готовый файл настроек мира или прямоугольник всех ячеек с землёй.
pub fn frame(a: &Assets, world: &str, land: impl Iterator<Item = Grid>) -> Option<Quads> {
    if let Ok(Some(b)) = a.read_any(&format!("lodsettings\\{}.lod", world.to_lowercase())) {
        if b.len() >= 16 {
            let i = |o: usize| i16::from_le_bytes([b[o], b[o + 1]]) as i32;
            return Some(Quads { corner: (i(0), i(2)), size: i32::from_le_bytes(b[4..8].try_into().unwrap()).clamp(4, 1024) });
        }
    }
    let (lo, hi) = land.fold(None, |a: Option<(Grid, Grid)>, g| Some(a.map_or((g, g), |(l, h)| ((l.0.min(g.0), l.1.min(g.1)), (h.0.max(g.0), h.1.max(g.1))))))?;
    let corner = (lo.0.div_euclid(4) * 4, lo.1.div_euclid(4) * 4);
    let mut size = 32;
    while corner.0 + size <= hi.0 || corner.1 + size <= hi.1 { size *= 2 }
    Some(Quads { corner, size })
}
/// Дерево плиток, которое видно из этого мира.
pub fn quads(s: &Session, a: &Assets, world: Key) -> Option<Quads> {
    let w = lender(s, world);
    let land = s.lender(w, 0);
    let grid = s.map().world(land)?.grid.clone();
    frame(a, &s.row(w)?.edid.to_string(), grid.into_iter().filter(|(_, c)| s.land_of(*c).is_some()).map(|x| x.0))
}
/// Мир, у которого этот берёт дальнюю землю.
pub fn lender(s: &Session, world: Key) -> Key {
    s.lender(world, 1)
}

impl Plan {
    /// Осмотреть мир. `tick` может остановить работу.
    pub fn new(s: &Session, a: &Assets, world: Key, tick: &dyn Fn() -> bool) -> Option<Plan> {
        let name = s.row(world).map(|r| r.edid.to_string()).unwrap_or_default();
        let w = s.map().world(world)?.clone();
        let cells: Vec<Grid> = w.grid.keys().copied().collect();
        let mut p = Plan { world, name, corner: (0, 0), size: 0, ground: Ground { land: Default::default(), water: s.wet(world, &cells), bare: s.bare_height(world) }, models: vec![], owners: vec![], things: Default::default(), trees: Default::default(), touched: Default::default(), notes: vec![] };
        let mut ready = Lands::default();
        for part in cells.chunks(256) {
            if !tick() { return None }
            p.ground.land.extend(s.lands(world, part, &mut ready).into_iter().map(|l| (l.grid, l)));
        }
        p.frame(a);
        // Какая модель у записи и дерево ли это.
        let mut kinds: HashMap<Key, Option<Result<usize, ()>>> = HashMap::new();
        let ready = Ready::new(s, a, world, &p.name);
        // Вид дерева → есть ли он в готовых плитках. Судим по деревьям, которые поставил сам мир: чужие появились позже.
        let mut known: BTreeMap<Key, bool> = BTreeMap::new();
        let homes: Vec<Key> = w.home.into_iter().chain(w.grid.values().copied()).collect();
        for c in homes {
            if !tick() { return None }
            for r in s.placed_in(c) {
                let Some(base) = r.base.filter(|_| stands(&r)) else { continue };
                let k = *kinds.entry(base).or_insert_with(|| match s.sig_of(base).as_ref() {
                    Some(b"TREE") => Some(Err(())),
                    Some(b"STAT") => far_models(s, base).map(|m| {
                        p.models.push(m);
                        p.owners.push(base);
                        Ok(p.models.len() - 1)
                    }),
                    _ => None,
                });
                match k {
                    Some(Ok(i)) => p.things.entry(r.spot.grid()).or_default().push((i, r.spot)),
                    Some(Err(())) => {
                        p.trees.entry(r.spot.grid()).or_default().push((base, r.spot, s.file_id(r.key)));
                        if let Some(d) = ready.as_ref().filter(|d| key_plugin(r.key) == key_plugin(world) && d.covers(r.spot.grid())) { *known.entry(base).or_default() |= d.drawn.contains(&r.key) }
                    }
                    None => {}
                }
            }
        }
        p.thin(s, &known);
        for (g, c) in &w.grid {
            // Сама ячейка, её земля или хоть один объект — из активного плагина.
            if s.active.records.contains_key(c) || s.children(*c).iter().any(|k| s.active.records.contains_key(k)) {
                p.touched.insert(*g);
            }
        }
        Some(p)
    }
    /// Убрать то, чего издалека не видно. Мир с готовыми плитками показывает сам, каких видов в них нет; у остальных
    /// видов решает рост.
    fn thin(&mut self, s: &Session, known: &BTreeMap<Key, bool>) {
        let keep: HashMap<Key, bool> = self.tree_kinds().into_iter().map(|k| {
            (k, known.get(&k).copied().unwrap_or_else(|| {
                let mut tall = 0;
                s.peek(k, &mut |x, d| {
                    if &x == b"OBND" && d.len() >= 12 { let z = |o: usize| i16::from_le_bytes([d[o], d[o + 1]]) as i32; tall = z(10) - z(4) }
                    &x != b"OBND"
                });
                // Рост не записан — судить не по чему.
                tall <= 0 || tall > SHRUB
            }))
        }).collect();
        for v in self.trees.values_mut() { v.retain(|t| keep[&t.0]) }
        self.trees.retain(|_, v| !v.is_empty());
        let mut low: Vec<Key> = keep.iter().filter(|x| !x.1).map(|x| *x.0).collect();
        if !low.is_empty() {
            low.sort_unstable();
            self.notes.push(tf!("Не видны издалека, как в игре ({}): {}", low.len(), low.iter().take(8).map(|k| s.describe(*k)).collect::<Vec<_>>().join(", ")));
        }
    }
    /// Границы: готовый файл настроек мира или прямоугольник всех ячеек с землёй.
    fn frame(&mut self, a: &Assets) {
        if let Some(q) = frame(a, &self.name, self.ground.land.keys().copied()) { (self.corner, self.size) = (q.corner, q.size) }
    }
    /// Плитка этого размера, в которую входит ячейка. `None` — она вне дальней земли мира.
    pub fn tile_of(&self, level: i32, g: Grid) -> Option<Tile> {
        let n = self.size / level.max(1);
        let (i, j) = ((g.0 - self.corner.0).div_euclid(level), (g.1 - self.corner.1).div_euclid(level));
        ((0..n).contains(&i) && (0..n).contains(&j)).then(|| Tile { level, x: self.corner.0 + i * level, y: self.corner.1 + j * level })
    }
    pub fn land_path(&self, t: Tile) -> String {
        format!("{}{}.btr", self.folder("meshes"), t.name(&self.name).to_lowercase())
    }
    /// Сколько каждый предмет добавляет к дальней земле: «LOD Object Stats».
    pub fn stats(&self, shelf: &Shelf) -> Vec<Weight> {
        let mut refs = vec![0; self.models.len()];
        self.things.values().flatten().for_each(|t| refs[t.0] += 1);
        let mut v: Vec<Weight> = self.models.iter().zip(&self.owners).zip(refs).map(|((m, k), refs)| Weight { base: *k, refs, tris: std::array::from_fn(|i| (!m[i].is_empty()).then(|| shelf.get(&m[i]).iter().map(|x| x.tris.len()).sum())), models: m.clone() }).collect();
        v.sort_by_key(|w| (std::cmp::Reverse(w.total(0)), w.base));
        v
    }
    pub fn settings_path(&self) -> String {
        format!("lodsettings\\{}.lod", self.name.to_lowercase())
    }
    pub fn settings(&self) -> Vec<u8> {
        let mut o = (self.corner.0 as i16).to_le_bytes().to_vec();
        o.extend((self.corner.1 as i16).to_le_bytes());
        for v in [self.size, 4, 32.min(self.size)] { o.extend(v.to_le_bytes()) }
        o
    }
    /// Плитки этих уровней; `mine` — только те, где активный плагин что-то менял.
    pub fn tiles(&self, levels: &[i32], mine: bool) -> Vec<Tile> {
        let mut v: Vec<Tile> = vec![];
        for &level in levels.iter().filter(|l| **l <= self.size) {
            let n = self.size / level;
            let place = |c: &Grid| { let (i, j) = ((c.0 - self.corner.0).div_euclid(level), (c.1 - self.corner.1).div_euclid(level)); ((0..n).contains(&i) && (0..n).contains(&j)).then(|| Tile { level, x: self.corner.0 + i * level, y: self.corner.1 + j * level }) };
            let set: std::collections::BTreeSet<Tile> = if mine { self.touched.iter().filter_map(place).collect() } else { self.ground.land.keys().chain(self.things.keys()).chain(self.trees.keys()).filter_map(place).collect() };
            v.extend(set);
        }
        v
    }
    /// Папка сеток мира.
    fn folder(&self, top: &str) -> String {
        format!("{top}\\terrain\\{}\\", self.name.to_lowercase())
    }
    pub fn land_files(&self, t: Tile, mean: &dyn Fn(&str) -> Option<[f32; 4]>) -> Vec<(String, Vec<u8>)> {
        let Some(m) = self.ground.model(t, &self.name) else { return vec![] };
        let n = t.name(&self.name).to_lowercase();
        let [c, r] = self.ground.pictures(t, mean);
        vec![(format!("{}{n}.btr", self.folder("meshes")), m), (format!("{}{n}.dds", self.folder("textures")), c), (format!("{}{n}_n.dds", self.folder("textures")), r)]
    }
    /// Предметы плитки. Файла нет, если в ней нечего показать.
    pub fn object_file(&self, t: Tile, shelf: &Shelf) -> Option<(String, Vec<u8>)> {
        let level = match t.level { 4 => 0, 8 => 1, 16 => 2, _ => return None };
        let mut heaps: BTreeMap<Look, Vec<Heap>> = BTreeMap::new();
        for c in t.cells() {
            for (m, spot) in self.things.get(&c).into_iter().flatten() {
                let path = &self.models[*m][level];
                if path.is_empty() { continue }
                for mesh in shelf.get(path).iter() {
                    let Some(look) = Look::of(mesh) else { continue };
                    let v = heaps.entry(look).or_default();
                    // Номер вершины — 16 бит: переполненная куча продолжается следующей.
                    if v.last().is_none_or(|h| h.v.len() + mesh.verts.pos.len() > 65_000 || h.tris.len() + mesh.tris.len() > 65_000) { v.push(Heap::default()) }
                    v.last_mut().unwrap().add(mesh, spot, t, ((c.0 - t.x) * 4 + c.1 - t.y) as u32, &self.ground);
                }
            }
        }
        if heaps.is_empty() {
            return None;
        }
        let list: Vec<(Look, Heap)> = heaps.into_iter().flat_map(|(k, v)| v.into_iter().map(move |h| (k.clone(), h))).filter(|x| !x.1.tris.is_empty()).collect();
        let mut o = Raw { bs: 100, marks: std::array::from_fn(|_| vec![0]), strings: vec![b"Obj".to_vec()], roots: vec![0], ..Default::default() };
        o.blocks.push((String::new(), vec![]));
        let mut kids = vec![];
        for (look, h) in list {
            let n = o.blocks.len() as i32;
            kids.push(n);
            let clear = look.alpha.is_some() as i32;
            let whole = h.world(t);
            o.blocks.push(("BSMultiBoundNode".into(), holder(u32::MAX, &[n + 1], n + 4 + clear)));
            o.blocks.push(("BSSubIndexTriShape".into(), h.write(t, &look, n + 2, if clear == 1 { n + 4 } else { -1 })));
            o.blocks.push(("BSLightingShaderProperty".into(), look.shader(n + 3)));
            o.blocks.push(("BSShaderTextureSet".into(), look.set()));
            if let Some((flags, cut)) = look.alpha {
                let mut b = vec![];
                for v in [u32::MAX, 0, u32::MAX] { b.extend(v.to_le_bytes()) }
                b.extend(flags.to_le_bytes());
                b.push(cut);
                o.blocks.push(("NiAlphaProperty".into(), b));
            }
            cage(&mut o, &whole);
        }
        // Обычный узел: у него нет ссылки на границы.
        let mut top = holder(0, &kids, 0);
        top.truncate(top.len() - 8);
        o.blocks[0] = ("NiNode".into(), top);
        let n = t.name(&self.name).to_lowercase();
        Some((format!("{}objects\\{n}.bto", self.folder("meshes")), o.write()))
    }
    /// Какие виды деревьев стоят в мире.
    pub fn tree_kinds(&self) -> Vec<Key> {
        let mut v: Vec<Key> = self.trees.values().flatten().map(|t| t.0).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
    /// Картинки всех видов деревьев мира: сначала виды готового списка в прежнем порядке — на их номера ссылаются
    /// плитки, которые не создаются заново, — потом из других миров игры, потом нарисованные `paint`.
    pub fn tree_pictures(&self, s: &Session, a: &Assets, paint: &mut dyn FnMut(Key) -> Option<Picture>) -> (Vec<(Option<Key>, Picture)>, Vec<Key>) {
        let mut list = sheet(s, a, &self.name.to_lowercase()).unwrap_or_default();
        let missing = |list: &[(Option<Key>, Picture)]| -> Vec<Key> { self.tree_kinds().into_iter().filter(|k| list.iter().all(|x| x.0 != Some(*k))).collect() };
        for other in a.list("meshes\\terrain\\", ".lst") {
            let want = missing(&list);
            if want.is_empty() { break }
            let Some(w) = other.split('\\').nth(2).filter(|w| !w.eq_ignore_ascii_case(&self.name)) else { continue };
            for (k, p) in sheet(s, a, w).unwrap_or_default() {
                if k.is_some_and(|k| want.contains(&k)) && list.iter().all(|x| x.0 != k) { list.push((k, p)) }
            }
        }
        let mut lost = vec![];
        for k in missing(&list) {
            match paint(k) { Some(p) => list.push((Some(k), p)), None => lost.push(k) }
        }
        (list, lost)
    }
    /// Общая картинка деревьев, список видов и номер каждого вида.
    pub fn tree_sheet(&self, pictures: &[(Option<Key>, Picture)]) -> (Vec<(String, Vec<u8>)>, HashMap<Key, u32>) {
        let w = self.name.to_lowercase();
        let (side, places) = arrange(&pictures.iter().map(|p| (p.1.wide, p.1.high)).collect::<Vec<_>>());
        let mut dots = vec![[0u8; 4]; side * side];
        let mut kinds = vec![];
        for ((_, p), (x, y)) in pictures.iter().zip(&places) {
            for j in 0..p.high { dots[(y + j) * side + x..][..p.wide].copy_from_slice(&p.dots[j * p.wide..][..p.wide]) }
            let k = side as f32;
            kinds.push(Kind { size: p.size, from: [*x as f32 / k, *y as f32 / k], to: [(x + p.wide) as f32 / k, (y + p.high) as f32 / k] });
        }
        let levels = (side.trailing_zeros() as usize).saturating_sub(2).max(1);
        let files = vec![(format!("meshes\\terrain\\{w}\\trees\\{w}.lst"), far::write_kinds(&kinds)), (format!("textures\\terrain\\{w}\\trees\\{w}treelod.dds"), dds::write(dots, side, levels, true))];
        (files, pictures.iter().enumerate().filter_map(|(i, p)| Some((p.0?, i as u32))).collect())
    }
    pub fn tree_file(&self, t: Tile, index: &HashMap<Key, u32>) -> Option<(String, Vec<u8>)> {
        if t.level != 4 {
            return None;
        }
        let v: Vec<Tree> = t.cells().flat_map(|c| self.trees.get(&c).into_iter().flatten()).filter_map(|(k, s, form)| Some(Tree { kind: *index.get(k)?, pos: s.pos, yaw: s.rot[2], scale: s.scale, form: *form })).collect();
        let n = t.name(&self.name).to_lowercase();
        (!v.is_empty()).then(|| (format!("{}trees\\{n}.btt", self.folder("meshes")), far::write_trees(&v)))
    }
}
/// Виден ли объект издалека: удалённые, выключенные и зависимые от других не в счёт.
fn stands(r: &Placed) -> bool {
    !r.deleted() && !r.disabled() && r.enable.is_none()
}
/// Модели статики для дали: на 4, 8 и 16 ячеек. `None` — их нет.
fn far_models(s: &Session, k: Key) -> Option<[String; 3]> {
    let (_, d) = s.decode_winner(k).ok()?;
    let get = |i: usize| match find(&d.nodes, &format!("DistantLOD.Level{i}"))?.val()? {
        Val::Bytes(b) => Some(String::from_utf8_lossy(b.split(|c| *c == 0).next()?).to_string()),
        _ => None,
    };
    let m = [0, 1, 2].map(|i| get(i).unwrap_or_default());
    m.iter().any(|m| !m.is_empty()).then_some(m)
}

/// Чем отличаются формы плитки.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Look {
    textures: [String; 2],
    alpha: Option<(u16, u8)>,
    both: bool,
    colors: bool,
}
impl Look {
    fn of(m: &Mesh) -> Option<Look> {
        let Material::Lighting { p, textures } = &m.material else { return None };
        let get = |i: usize| textures.get(i).filter(|t| !t.is_empty()).map(|t| Assets::normal(t, "textures")).unwrap_or_default();
        Some(Look { textures: [get(0), get(1)], alpha: m.alpha, both: p.flags[1] & 0x10 != 0, colors: m.verts.color.len() == m.verts.pos.len() && !m.verts.pos.is_empty() })
    }
    fn shader(&self, set: i32) -> Vec<u8> {
        let mut b = vec![];
        // Как у предметов в плитках игры; к ним — двусторонность и цвет вершин.
        let more = if self.both { 0x10 } else { 0 } | if self.colors { 0x20 } else { 0 };
        for v in [0, u32::MAX, 0, u32::MAX, 0x8040_0000, 5 | more] { b.extend(v.to_le_bytes()) }
        floats(&mut b, &[0.0, 0.0, 1.0, 1.0]);
        b.extend(set.to_le_bytes());
        floats(&mut b, &[0.0, 0.0, 0.0, 1.0]);
        b.extend(3u32.to_le_bytes());
        floats(&mut b, &[1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0]);
        b
    }
    fn set(&self) -> Vec<u8> {
        let mut b = 9u32.to_le_bytes().to_vec();
        for i in 0..9 {
            let t = self.textures.get(i).filter(|t| !t.is_empty()).map(|t| format!("data\\{t}")).unwrap_or_default();
            b.extend((t.len() as u32).to_le_bytes());
            b.extend(t.as_bytes());
        }
        b
    }
}
#[derive(Default)]
struct Heap {
    v: Vec<[f32; 3]>,
    /// Остальные байты вершины: бикасательная, координаты, нормаль, касательная, цвет.
    rest: Vec<(f32, [u8; 16])>,
    /// Ячейка и треугольник.
    tris: Vec<(u32, [u16; 3])>,
}
impl Heap {
    fn add(&mut self, m: &Mesh, s: &Spot, t: Tile, cell: u32, land: &Ground) {
        let turn = matrix(s.rot);
        let place = |p: [f32; 3], k: f32| -> [f32; 3] { std::array::from_fn(|i| (0..3).map(|j| turn[i][j] * p[j]).sum::<f32>() * k) };
        let unit = |v: [f32; 3]| { let k = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6); v.map(|x| x / k) };
        let corner = [t.x as f32 * CELL, t.y as f32 * CELL, 0.0];
        let first = self.v.len() as u16;
        let byte = |x: f32| ((x * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
        for (i, p) in m.verts.pos.iter().enumerate() {
            let w = place(m.world.point(*p), s.scale);
            self.v.push(std::array::from_fn(|a| (w[a] + s.pos[a] - corner[a]) / t.level as f32));
            let dir = |v: &Vec<[f32; 3]>, or: [f32; 3]| unit(place(m.world.rot(v.get(i).copied().unwrap_or(or)), 1.0));
            let (n, tan, bi) = (dir(&m.verts.normal, [0.0, 0.0, 1.0]), dir(&m.verts.tangent, [1.0, 0.0, 0.0]), dir(&m.verts.bitangent, [0.0, 1.0, 0.0]));
            let uv = m.verts.uv.get(i).copied().unwrap_or_default().map(|x| fk_half(x).to_le_bytes());
            let c = m.verts.color.get(i).copied().unwrap_or([1.0; 4]).map(|x| (x * 255.0).round().clamp(0.0, 255.0) as u8);
            self.rest.push((bi[0], [uv[0][0], uv[0][1], uv[1][0], uv[1][1], byte(n[0]), byte(n[1]), byte(n[2]), byte(bi[1]), byte(tan[0]), byte(tan[1]), byte(tan[2]), byte(bi[2]), c[0], c[1], c[2], c[3]]));
        }
        let far = m.verts.pos.len();
        // Треугольник, который весь под землёй, никто не увидит. Запас нужен потому, что дальняя сетка земли грубее.
        let deep = 24.0 * t.level as f32;
        let world = |i: u16| -> [f32; 3] { let p = self.v[(first + i) as usize]; std::array::from_fn(|a| p[a] * t.level as f32 + corner[a]) };
        let under = |p: [f32; 3]| land.height(p[0], p[1]).is_some_and(|h| p[2] < h - deep);
        let seen: Vec<(u32, [u16; 3])> = m.tris.iter().filter(|t| t.iter().all(|i| (*i as usize) < far)).filter(|t| {
            let v = t.map(world);
            let mid = std::array::from_fn(|a| (v[0][a] + v[1][a] + v[2][a]) / 3.0);
            !(v.iter().all(|p| under(*p)) && under(mid))
        }).map(|t| (cell, t.map(|i| first + i))).collect();
        self.tris.extend(seen);
    }
    /// Вершины в единицах мира.
    fn world(&self, t: Tile) -> Vec<[f32; 3]> {
        self.v.iter().map(|p| [p[0] * t.level as f32 + t.x as f32 * CELL, p[1] * t.level as f32 + t.y as f32 * CELL, p[2] * t.level as f32]).collect()
    }
    fn write(mut self, t: Tile, look: &Look, shader: i32, alpha: i32) -> Vec<u8> {
        // Рядом треугольники разложены по ячейкам, чтобы игра прятала их по одной; дальше отрезок один.
        let n = if t.level == 4 { 16 } else { 1 };
        if n == 16 { self.tris.sort_by_key(|t| t.0) }
        let (size, desc) = if look.colors { (16, 0x0003_B000_0765_0408u64) } else { (12, 0x0001_B000_0065_0407) };
        let mut body = Vec::with_capacity(self.v.len() * 32);
        for (p, (bi, r)) in self.v.iter().zip(&self.rest) {
            floats(&mut body, &[p[0], p[1], p[2], *bi]);
            body.extend(&r[..size]);
        }
        let tris: Vec<[u16; 3]> = self.tris.iter().map(|t| t.1).collect();
        let mut b = crate::lodland::shape(0, t.level as f32, &self.v, shader, desc, &body, &tris);
        // Форма стоит в углу плитки; прозрачность — третья ссылка.
        for (i, x) in [t.x as f32 * CELL, t.y as f32 * CELL, 0.0].iter().enumerate() { b[16 + i * 4..20 + i * 4].copy_from_slice(&x.to_le_bytes()) }
        b[96..100].copy_from_slice(&alpha.to_le_bytes());
        b.extend((n as u32).to_le_bytes());
        let mut at = 0u32;
        for c in 0..n as u32 {
            let k = if n == 1 { self.tris.len() } else { self.tris.iter().filter(|t| t.0 == c).count() } as u32;
            b.push(0);
            b.extend(if k == 0 { 0 } else { at * 3 }.to_le_bytes());
            b.extend(k.to_le_bytes());
            at += k;
        }
        b
    }
}
/// Прочитанные модели для дали.
pub struct Shelf<'a> {
    a: &'a Assets,
    kept: Mutex<HashMap<String, Arc<Vec<Mesh>>>>,
    pub lost: Mutex<std::collections::BTreeSet<String>>,
}
impl<'a> Shelf<'a> {
    pub fn new(a: &'a Assets) -> Shelf<'a> {
        Shelf { a, kept: Default::default(), lost: Default::default() }
    }
    fn get(&self, path: &str) -> Arc<Vec<Mesh>> {
        let p = Assets::normal(path, "meshes");
        if let Some(m) = self.kept.lock().unwrap().get(&p) {
            return m.clone();
        }
        let m = match self.a.read(&p).ok().flatten().and_then(|b| Nif::read(&b).ok()) {
            Some(n) => Scene::new(&n).meshes,
            None => {
                self.lost.lock().unwrap().insert(p.clone());
                vec![]
            }
        };
        let m = Arc::new(m);
        self.kept.lock().unwrap().insert(p, m.clone());
        m
    }
}

/// Разложить картинки по квадрату со стороной — степенью двойки. Возвращает сторону и углы.
fn arrange(sizes: &[(usize, usize)]) -> (usize, Vec<(usize, usize)>) {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse(sizes[*i].1));
    let mut side = 64;
    loop {
        let (mut x, mut y, mut row) = (0, 0, 0);
        let mut at = vec![(0, 0); sizes.len()];
        let fits = order.iter().all(|&i| {
            let (w, h) = sizes[i];
            if x + w > side { (x, y, row) = (0, y + row, 0) }
            at[i] = (x, y);
            x += w;
            row = row.max(h);
            w <= side && y + h <= side
        });
        if fits { return (side, at) }
        side *= 2;
    }
}

/// Готовые картинки деревьев мира по порядку номеров. Какому дереву принадлежит номер, видно по размещённым деревьям в
/// плитках; если ни одного не нашлось, картинка остаётся безымянной.
pub fn sheet(s: &Session, a: &Assets, world: &str) -> Option<Vec<(Option<Key>, Picture)>> {
    let kinds = far::kinds(&a.read(&format!("meshes\\terrain\\{world}\\trees\\{world}.lst")).ok()??);
    if kinds.is_empty() || !(0..kinds.len() as u32).all(|i| kinds.contains_key(&i)) {
        return None;
    }
    let t = Texture::read(&a.read(&format!("textures\\terrain\\{world}\\trees\\{world}treelod.dds")).ok()??).ok()?;
    let dots = t.pixels().ok()?;
    // Номера деревьев — в нумерации плагина, который описал мир.
    let plugin = s.rows.iter().find(|r| r.sig == *b"WRLD" && r.edid.eq_ignore_ascii_case(world)).map(|r| key_plugin(r.key))?;
    // Дерево могли заменить уже после создания плиток, поэтому решает большинство: до сорока деревьев каждого вида.
    let mut votes: HashMap<u32, HashMap<Key, usize>> = HashMap::new();
    let mut asked: HashMap<u32, usize> = HashMap::new();
    for p in a.list(&format!("meshes\\terrain\\{world}\\trees\\"), ".btt") {
        for t in a.read(&p).ok().flatten().map(|b| far::trees(&b)).unwrap_or_default() {
            let n = asked.entry(t.kind).or_default();
            if *n >= 40 { continue }
            *n += 1;
            if let Some(b) = s.global(plugin, t.form).and_then(|k| s.placed(k)).and_then(|r| r.base).filter(|b| s.sig_of(*b) == Some(*b"TREE")) {
                *votes.entry(t.kind).or_default().entry(b).or_default() += 1;
            }
        }
    }
    // Одно дерево — одна картинка: спорное достаётся тому номеру, где голосов больше.
    let mut all: Vec<(usize, u32, Key)> = votes.into_iter().flat_map(|(i, v)| v.into_iter().map(move |(k, n)| (n, i, k))).collect();
    all.sort_by_key(|x| (std::cmp::Reverse(x.0), x.1, x.2));
    let mut names: HashMap<u32, Key> = HashMap::new();
    for (_, i, k) in all {
        if !names.contains_key(&i) && names.values().all(|x| *x != k) { names.insert(i, k); }
    }
    Some((0..kinds.len() as u32).map(|i| {
        let k = kinds[&i];
        let px = |v: f32, n: usize| ((v * n as f32).round().max(0.0) as usize).min(n);
        let (x0, y0, x1, y1) = (px(k.from[0], t.width), px(k.from[1], t.height), px(k.to[0], t.width), px(k.to[1], t.height));
        let (x1, y1) = (x1.max(x0 + 1).min(t.width), y1.max(y0 + 1).min(t.height));
        (names.get(&i).copied(), Picture { size: k.size, wide: x1 - x0, high: y1 - y0, dots: (y0..y1).flat_map(|y| dots[y * t.width + x0..y * t.width + x1].iter().copied()).collect() })
    }).collect())
}
/// Средний цвет текстур, прочитанный один раз.
pub struct Means<'a>(&'a Assets, Mutex<HashMap<String, Option<[f32; 4]>>>);
impl<'a> Means<'a> {
    pub fn new(a: &'a Assets) -> Means<'a> {
        Means(a, Default::default())
    }
    pub fn get(&self, p: &str) -> Option<[f32; 4]> {
        let p = Assets::normal(p, "textures");
        if let Some(v) = self.1.lock().unwrap().get(&p) {
            return *v;
        }
        let v = self.0.read(&p).ok().flatten().and_then(|b| Texture::read(&b).ok()).and_then(|t| t.mean().ok());
        self.1.lock().unwrap().insert(p, v);
        v
    }
}
