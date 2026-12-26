//! Что стоит в открытой ячейке и как это показывать. Файлы моделей здесь не читаются: это дело того, кто рисует.
use crate::actor::{self, Actor, Swap};
use crate::land::{Land, Lands};
use crate::plugin::{cut, u32at};
use crate::session::{Key, Session, WORLD_SIGS};
use crate::sky::Grade;
use crate::sow::{Field, Sown};
use crate::water::{self, Water};
use crate::world::{Placed, CELL};
use crate::{sig_str, Sig};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Что открыто: внутренняя ячейка или квадрат внешнего мира вокруг этой.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Area {
    Inside(Key),
    Outside(Key, (i32, i32)),
}
/// Сколько внешних ячеек видно в каждую сторону: у CK `uGridsToLoad=5`, то есть по две.
pub const AROUND: i32 = 2;

/// Род объекта: по нему CK показывает и прячет сразу всех.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Class {
    Static,
    Movable,
    Plant,
    Item,
    Furniture,
    Container,
    Door,
    Activator,
    Actor,
    Light,
    Sound,
    Decal,
    Marker,
    Idle,
    Trigger,
    Collision,
    Room,
    Portal,
    Occlusion,
    Hazard,
}
impl Class {
    pub const ALL: [Class; 20] = [Class::Static, Class::Movable, Class::Plant, Class::Item, Class::Furniture, Class::Container, Class::Door, Class::Activator, Class::Actor, Class::Light, Class::Sound, Class::Decal, Class::Marker, Class::Idle, Class::Trigger, Class::Collision, Class::Room, Class::Portal, Class::Occlusion, Class::Hazard];
    pub fn title(self) -> &'static str {
        match self {
            Class::Static => t!("Статика"),
            Class::Movable => t!("Движущаяся статика"),
            Class::Plant => t!("Деревья и растения"),
            Class::Item => t!("Предметы"),
            Class::Furniture => t!("Мебель"),
            Class::Container => t!("Контейнеры"),
            Class::Door => t!("Двери"),
            Class::Activator => t!("Активаторы"),
            Class::Actor => "NPC",
            Class::Light => t!("Свет"),
            Class::Sound => t!("Звук"),
            Class::Decal => t!("Декали"),
            Class::Marker => t!("Маркеры"),
            Class::Idle => t!("Маркеры простоя"),
            Class::Trigger => t!("Триггеры и области"),
            Class::Collision => t!("Столкновения"),
            Class::Room => t!("Комнаты"),
            Class::Portal => t!("Порталы"),
            Class::Occlusion => t!("Окклюзия"),
            Class::Hazard => t!("Опасные зоны"),
        }
    }
    /// В игре этого не видно: клавиша M прячет всё такое сразу.
    pub fn marker(self) -> bool {
        matches!(self, Class::Light | Class::Sound | Class::Decal | Class::Marker | Class::Idle | Class::Trigger | Class::Collision | Class::Room | Class::Portal | Class::Occlusion | Class::Hazard)
    }
}

/// Свет лампы из записи.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bulb {
    pub radius: f32,
    pub color: [f32; 3],
    pub fade: f32,
    pub fov: f32,
    pub flags: u32,
}
impl Bulb {
    pub fn spot(&self) -> bool {
        self.flags & 0x400 != 0
    }
    pub fn half(&self) -> bool {
        self.flags & 0x800 != 0
    }
    pub fn shadow(&self) -> bool {
        self.flags & 0x1C00 != 0
    }
}

/// Декаль: рисунок, который ложится на поверхность впереди, вдоль оси Y объекта.
#[derive(Clone, Debug, PartialEq)]
pub struct Decal {
    pub textures: Vec<String>,
    /// Наименьшая и наибольшая ширина и высота.
    pub wide: [f32; 2],
    pub high: [f32; 2],
    pub deep: f32,
    pub shine: f32,
    /// 2 — смешивать по прозрачности, 4 — вырезать по ней, 8 — текстура целая, а не четыре рисунка.
    pub flags: u8,
    pub color: [f32; 3],
}

/// Базовый объект глазами того, кто рисует. Одинаковый `id` — одинаковая картинка.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub id: u64,
    pub key: Key,
    pub sig: Sig,
    pub name: String,
    /// Пусто — рисовать нечего, есть только объём.
    pub path: String,
    pub swaps: Vec<Swap>,
    pub actor: Option<Arc<Actor>>,
    pub water: Option<Arc<Water>>,
    pub bulb: Option<Bulb>,
    pub class: Class,
    pub decal: Option<Arc<Decal>>,
    /// Модель показывает не сам объект, а его значок.
    pub sign: bool,
    /// Границы из записи: ими пользуются, пока модель не прочитана.
    pub bounds: [[f32; 3]; 2],
    /// Ломается от ударов: паутина, хрупкая стена.
    pub breaks: bool,
    /// Как этот предмет входит в построение навмеша.
    pub rule: Rule,
}
/// «NavMesh Generation Import Option» в записи статики, мебели, сундука и подобных: чем предмет считается для навмеша.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Rule {
    /// Своими столкновениями.
    #[default]
    Shape,
    /// Ящиком по габаритам записи.
    Box,
    /// Ничем: навмеш его не замечает.
    Skip,
}

#[derive(Clone, Debug)]
pub struct Thing {
    pub at: Placed,
    /// Есть ли объект в мире, когда игра начинается: у зависимого это решает тот, за кем он следует.
    pub on: bool,
    pub look: Arc<Look>,
}

/// Освещение ячейки.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellLight {
    pub ambient: [f32; 3],
    /// Рассеянный свет с шести сторон: X+, X−, Y+, Y−, Z+, Z−.
    pub sides: [[f32; 3]; 6],
    pub sun: [f32; 3],
    /// Повороты направленного света в градусах.
    pub turn: [f32; 2],
    pub fade: f32,
    pub fog: [[f32; 3]; 2],
    /// Начало, конец, степень и предел тумана.
    pub fog_range: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct Stage {
    pub area: Area,
    /// Сколько ячеек загружено в каждую сторону от средней.
    pub around: i32,
    /// Изменение сессии, по которому сцена собрана.
    pub revision: u64,
    pub things: Vec<Thing>,
    /// Ячейки, попавшие в сцену: координаты и запись; у внутренней координат нет.
    pub cells: Vec<(Option<(i32, i32)>, Key)>,
    pub light: Option<CellLight>,
    /// Вода по ячейкам: высота и вид.
    pub water: Vec<(Option<(i32, i32)>, f32, Arc<Water>)>,
    pub land: Vec<Arc<Land>>,
    /// Трава средней ячейки и её соседей.
    pub grass: Vec<Arc<Sown>>,
    /// Папка дальней земли этого мира.
    pub far: Option<String>,
    /// Погода, которая здесь бывает чаще всего.
    pub weather: Option<Key>,
    /// Цветокоррекция внутренней ячейки.
    pub grade: Option<Grade>,
}
impl Stage {
    pub fn thing(&self, k: Key) -> Option<&Thing> {
        self.things.iter().find(|t| t.at.key == k)
    }
}

/// Объекты многих ячеек мира, разложенные по клеткам: постоянные лежат в одной общей ячейке, и искать их каждый раз долго.
#[derive(Default)]
pub struct Crowd {
    pub world: Key,
    pub cells: FxHashMap<(i32, i32), Key>,
    placed: FxHashMap<(i32, i32), Vec<Placed>>,
}
impl Crowd {
    pub fn at(&self, g: (i32, i32)) -> &[Placed] {
        self.placed.get(&g).map_or(&[], |v| v)
    }
    pub fn all(&self) -> impl Iterator<Item = &Placed> {
        self.placed.values().flatten()
    }
}

/// Готовые описания базовых объектов: они меняются намного реже, чем расстановка.
#[derive(Clone, Default)]
pub struct Looks {
    stamp: u64,
    all: FxHashMap<Key, Arc<Look>>,
    land: Lands,
    grass: Field,
    /// Погода мест: искать регионы при каждой правке незачем.
    weather: Option<(Area, Option<Key>)>,
}

fn rgb(d: &[u8], at: usize) -> [f32; 3] {
    std::array::from_fn(|i| d.get(at + i).copied().unwrap_or(0) as f32 / 255.0)
}
fn f(d: &[u8], at: usize) -> f32 {
    if d.len() >= at + 4 { f32::from_bits(u32at(d, at)) } else { 0.0 }
}

impl Session {
    /// Всё, кроме расстановки: меняется, когда правят базовые записи.
    fn base_stamp(&self) -> u64 {
        self.active.records.par_iter().filter(|(_, r)| !WORLD_SIGS.contains(&&r.h.sig) && r.h.sig != *b"CELL").map(|(k, r)| {
            let mut h = rustc_hash::FxHasher::default();
            (k, Arc::as_ptr(r) as usize).hash(&mut h);
            h.finish()
        }).reduce(|| 1, u64::wrapping_add)
    }

    /// Как показывать этот базовый объект.
    pub fn look(&self, k: Key) -> Look {
        let mut l = Look { id: 0, key: k, sig: *b"NONE", name: self.row(k).map(|r| r.edid.to_string()).unwrap_or_default(), path: String::new(), swaps: vec![], actor: None, water: None, bulb: None, class: Class::Static, decal: None, sign: false, bounds: [[0.0; 3]; 2], breaks: false, rule: Rule::Shape };
        let (mut swapped, mut bulb, mut fade, mut second, mut decal) = (false, None, 1.0, String::new(), None);
        let Some((_, h)) = self.peek(k, &mut |s, d| {
            let text = |d: &[u8]| crate::strings::decode(cut(d));
            match &s {
                b"MODL" if l.path.is_empty() => l.path = text(d),
                // У брони модель для мира стоит отдельно для мужчин и женщин.
                b"MOD2" => l.path = text(d),
                b"MOD4" => second = text(d),
                b"MODS" | b"MO2S" => swapped = true,
                b"DEST" => l.breaks = true,
                b"OBND" if d.len() >= 12 => l.bounds = [0, 6].map(|a| std::array::from_fn(|i| i16::from_le_bytes([d[a + i * 2], d[a + i * 2 + 1]]) as f32)),
                b"DATA" if d.len() >= 24 => bulb = Some(Bulb { radius: u32at(d, 4) as f32, color: rgb(d, 8), flags: u32at(d, 12), fov: f(d, 20), fade: 1.0 }),
                b"DODT" if d.len() >= 36 => decal = Some(Decal { textures: vec![], wide: [f(d, 0), f(d, 4)], high: [f(d, 8), f(d, 12)], deep: f(d, 16), shine: f(d, 20), flags: d[29], color: rgb(d, 32) }),
                b"FNAM" if d.len() == 4 => fade = f(d, 0),
                _ => {}
            }
            true
        }) else {
            return Look { path: "marker_error.nif".into(), sign: true, ..l };
        };
        l.sig = h.sig;
        if l.path.is_empty() {
            l.path = second;
        }
        if h.sig == *b"TXST" {
            l.decal = decal.zip(actor::textures(self, k)).map(|(d, t)| Arc::new(Decal { textures: t.to_vec(), ..d }));
        }
        let marker = h.flags & 1 << 23 != 0;
        if matches!(&h.sig, b"STAT" | b"SCOL" | b"MSTT" | b"ACTI" | b"FURN" | b"CONT" | b"TREE" | b"FLOR") {
            l.rule = if h.flags >> 26 & 1 != 0 { Rule::Skip } else if h.flags >> 27 & 1 != 0 { Rule::Box } else { Rule::Shape };
        }
        let id = crate::session::key_id(k);
        l.class = match &h.sig {
            // Служебные объекты зашиты в движок под своими номерами.
            b"STAT" if k < 0x800 => match id {
                0x1F => Class::Room,
                0x20 => Class::Portal,
                0x15 | 0x17 => Class::Occlusion,
                0x21 => Class::Collision,
                _ => Class::Marker,
            },
            b"STAT" | b"SCOL" if marker => Class::Marker,
            b"MSTT" | b"ADDN" => Class::Movable,
            b"TREE" | b"FLOR" => Class::Plant,
            b"FURN" => Class::Furniture,
            b"CONT" => Class::Container,
            b"DOOR" if marker => Class::Marker,
            b"DOOR" => Class::Door,
            b"ACTI" if marker => Class::Marker,
            b"ACTI" if l.path.is_empty() => Class::Trigger,
            b"ACTI" | b"TACT" => Class::Activator,
            b"NPC_" => Class::Actor,
            b"LIGH" => Class::Light,
            b"SOUN" => Class::Sound,
            b"ASPC" => Class::Trigger,
            b"TXST" => Class::Decal,
            b"IDLM" => Class::Idle,
            b"HAZD" | b"PROJ" => Class::Hazard,
            b"ALCH" | b"AMMO" | b"APPA" | b"ARMO" | b"BOOK" | b"INGR" | b"KEYM" | b"MISC" | b"SCRL" | b"SLGM" | b"WEAP" => Class::Item,
            _ => Class::Static,
        };
        if h.sig == *b"LIGH" {
            l.bulb = bulb.map(|b| Bulb { fade, ..b });
        }
        if h.sig == *b"NPC_" {
            l.actor = actor::look(self, k).filter(|a| !a.skeleton.is_empty()).map(Arc::new);
            l.path = l.actor.as_ref().map_or("marker_creature.nif".into(), |a| a.skeleton.clone());
            l.sign = l.actor.is_none();
        }
        if l.path.is_empty() {
            let sign = match (&h.sig, l.bulb) {
                (b"LIGH", Some(b)) if b.spot() => "marker_spotlight.nif",
                (b"LIGH", Some(b)) if b.half() => "marker_halfomni.nif",
                (b"LIGH", Some(b)) if b.shadow() => "marker_lightshadow.nif",
                (b"LIGH", _) => "marker_light.nif",
                (b"SOUN", _) => "marker_sound.nif",
                (b"IDLM", _) => "marker_idle.nif",
                (b"TXST", _) => "marker_decal.nif",
                (b"HAZD" | b"PROJ", _) => "effects\\hazardmarker01.nif",
                _ => "",
            };
            (l.path, l.sign) = (sign.into(), true);
        }
        l.sign |= l.class == Class::Marker;
        if swapped || h.sig == *b"ACTI" {
            if let Ok((p, d)) = self.decode_winner(k) {
                l.swaps = actor::swaps(self, p, &d.nodes);
                if let Some(crate::tree::Val::Form(f)) = crate::tree::find(&d.nodes, "WaterType").and_then(|n| n.val()) {
                    l.water = self.global(p, *f).and_then(|w| water::water(self, w)).map(Arc::new);
                }
            }
        }
        let mut h = rustc_hash::FxHasher::default();
        l.path.to_lowercase().hash(&mut h);
        if l.actor.is_some() || l.water.is_some() || !l.swaps.is_empty() {
            format!("{:?}{:?}{:?}", l.actor, l.water, l.swaps).hash(&mut h);
        }
        l.id = h.finish();
        l
    }

    /// Собрать сцену. `looks` переживает сборки: заново описывается только то, что изменилось.
    pub fn stage(&self, area: Area, looks: &mut Looks) -> Stage {
        self.stage_around(area, AROUND, looks)
    }
    /// То же, но снаружи берётся по `around` ячеек в каждую сторону от средней; ноль — одна она.
    pub fn stage_around(&self, area: Area, around: i32, looks: &mut Looks) -> Stage {
        let stamp = self.base_stamp();
        if looks.stamp != stamp {
            // Текстуры земли тоже лежат в базовых записях.
            *looks = Looks { stamp, ..Default::default() };
        }
        let mut cells: Vec<(Option<(i32, i32)>, Key)> = vec![];
        let mut placed: Vec<Placed> = vec![];
        match area {
            Area::Inside(c) => {
                cells.push((None, c));
                placed = self.placed_in(c);
            }
            Area::Outside(w, (x, y)) => {
                for gy in y - around..=y + around {
                    for gx in x - around..=x + around {
                        if let Some(c) = self.grid_cell(w, (gx, gy)) {
                            cells.push((Some((gx, gy)), c));
                            placed.extend(self.placed_in(c));
                        }
                    }
                }
                // Постоянные объекты всего мира лежат вместе: берём те, что стоят здесь.
                if let Some(h) = self.home_cell(w) {
                    placed.extend(self.placed_in(h).into_iter().filter(|p| {
                        let g = p.spot.grid();
                        (g.0 - x).abs() <= around && (g.1 - y).abs() <= around
                    }));
                }
            }
        }
        self.assemble(area, around, cells, placed, looks, true)
    }
    /// Разложить объекты этих клеток и всех, что рядом с ними.
    pub fn crowd(&self, world: Key, grids: &[(i32, i32)]) -> Crowd {
        let mut near: Vec<(i32, i32)> = grids.iter().flat_map(|g| (-1..=1).flat_map(move |y| (-1..=1).map(move |x| (g.0 + x, g.1 + y)))).collect();
        near.sort_unstable();
        near.dedup();
        let cells: FxHashMap<(i32, i32), Key> = near.par_iter().filter_map(|g| Some((*g, self.grid_cell(world, *g)?))).collect();
        let mut placed: FxHashMap<(i32, i32), Vec<Placed>> = cells.par_iter().map(|(g, c)| (*g, self.placed_in(*c))).collect();
        let near: FxHashSet<(i32, i32)> = near.into_iter().collect();
        for p in self.home_cell(world).map(|h| self.placed_in(h)).unwrap_or_default() {
            let g = p.spot.grid();
            if near.contains(&g) { placed.entry(g).or_default().push(p) }
        }
        Crowd { world, cells, placed }
    }
    /// Описания всего, что стоит в этих клетках, — один раз на всю работу.
    pub fn crowd_looks(&self, c: &Crowd) -> Looks {
        let mut looks = Looks { stamp: self.base_stamp(), ..Default::default() };
        self.learn(c.placed.values().flatten(), &mut looks);
        looks
    }
    /// Сцена из уже разложенных объектов, без травы, погоды и дальней земли: для расчётов, а не для показа.
    pub fn plain_stage(&self, c: &Crowd, at: (i32, i32), around: i32, looks: &mut Looks) -> Stage {
        let grids: Vec<(i32, i32)> = (at.1 - around..=at.1 + around).flat_map(|y| (at.0 - around..=at.0 + around).map(move |x| (x, y))).collect();
        let cells = grids.iter().filter_map(|g| Some((Some(*g), *c.cells.get(g)?))).collect();
        let placed = grids.iter().flat_map(|g| c.at(*g).iter().cloned()).collect();
        self.assemble(Area::Outside(c.world, at), around, cells, placed, looks, false)
    }
    fn learn<'a>(&self, placed: impl Iterator<Item = &'a Placed>, looks: &mut Looks) {
        let mut need: Vec<Key> = placed.filter_map(|p| p.base).filter(|b| !looks.all.contains_key(b)).collect();
        need.sort_unstable();
        need.dedup();
        looks.all.extend(need.par_iter().map(|b| (*b, Arc::new(self.look(*b)))).collect::<Vec<_>>());
    }
    fn assemble(&self, area: Area, around: i32, cells: Vec<(Option<(i32, i32)>, Key)>, placed: Vec<Placed>, looks: &mut Looks, dress: bool) -> Stage {
        self.learn(placed.iter(), looks);
        let none = Arc::new(Look { path: "marker_error.nif".into(), sign: true, ..self.look(u64::MAX) });
        let land = if let Area::Outside(w, (x, y)) = area {
            let near: Vec<(i32, i32)> = (y - around..=y + around).flat_map(|j| (x - around..=x + around).map(move |i| (i, j))).collect();
            self.lands(w, &near, &mut looks.land)
        } else {
            vec![]
        };
        let things = placed.into_iter().map(|at| {
            let look = at.base.and_then(|b| looks.all.get(&b)).unwrap_or(&none).clone();
            Thing { on: self.starts_on(&at), at, look }
        }).collect();
        let water = self.cell_water(area, &cells);
        let (mut grass, mut far, mut weather) = (vec![], None, None);
        if let (Area::Outside(w, g), true) = (area, dress) {
            grass = self.sown(&land, g, &|g| water.iter().find(|x| x.0 == Some(g)).map(|x| x.1), &mut looks.grass);
            far = self.far_name(w);
            if looks.weather.as_ref().is_none_or(|x| x.0 != area) {
                looks.weather = Some((area, self.weather_at(w, middle(g))));
            }
            weather = looks.weather.as_ref().and_then(|x| x.1);
        }
        let grade = if let Area::Inside(c) = area { self.cell_grade(c) } else { None };
        Stage { grade, area, around, revision: self.revision, things, land, light: cells.first().filter(|c| c.0.is_none()).and_then(|c| self.cell_light(c.1)), water, cells, grass, far, weather }
    }

    /// Освещение внутренней ячейки вместе с тем, что она берёт из шаблона.
    pub fn cell_light(&self, cell: Key) -> Option<CellLight> {
        let (mut own, mut template) = (vec![], None);
        let (plugin, _) = self.peek(cell, &mut |s, d| {
            match &s {
                b"XCLL" => own = d.to_vec(),
                b"LTMP" if d.len() >= 4 => template = Some(u32at(d, 0)),
                _ => {}
            }
            true
        })?;
        let from = template.and_then(|t| self.global(plugin, t));
        let (mut base, mut sides) = (vec![], None);
        if let Some(t) = from {
            self.peek(t, &mut |s, d| {
                match &s {
                    b"DATA" => base = d.to_vec(),
                    b"DALC" => sides = Some(std::array::from_fn(|i| rgb(d, i * 4))),
                    _ => {}
                }
                true
            });
        }
        if own.is_empty() && base.is_empty() {
            return None;
        }
        // Бит поля означает «взять из шаблона»; без шаблона всё своё.
        let inherits = if base.is_empty() { 0 } else if own.len() >= 92 { u32at(&own, 88) } else { u32::MAX };
        let pick = |bit: u32| if inherits >> bit & 1 != 0 { &base } else { &own };
        let int = |d: &[u8], at: usize| if d.len() >= at + 4 { u32at(d, at) as i32 as f32 } else { 0.0 };
        let near = |bit: u32, at: usize| f(pick(bit), at);
        let own_sides = |d: &[u8]| std::array::from_fn(|i| if d.len() >= 64 { rgb(d, 40 + i * 4) } else { rgb(d, 0) });
        Some(CellLight {
            ambient: rgb(pick(0), 0),
            sides: if inherits & 1 != 0 { sides.unwrap_or_else(|| own_sides(&base)) } else { own_sides(&own) },
            sun: rgb(pick(1), 4),
            turn: [int(pick(5), 20), int(pick(5), 24)],
            fade: near(6, 28),
            fog: [rgb(pick(2), 8), rgb(pick(2), 72)],
            fog_range: [near(3, 12), near(4, 16), near(8, 36), near(9, 76)],
        })
    }

    /// Мир, у которого этот берёт воду (бит 3) или землю (бит 0).
    pub fn lender(&self, world: Key, bit: u32) -> Key {
        let mut w = world;
        for _ in 0..8 {
            let (mut up, mut flags) = (None, 0);
            let Some((p, _)) = self.peek(w, &mut |s, d| {
                match &s {
                    b"WNAM" if d.len() >= 4 => up = Some(u32at(d, 0)),
                    b"PNAM" if !d.is_empty() => flags = d[0] as u32,
                    _ => {}
                }
                true
            }) else { return w };
            match up.and_then(|u| self.global(p, u)).filter(|_| flags >> bit & 1 != 0) {
                Some(u) => w = u,
                None => return w,
            }
        }
        w
    }
    /// Высота воды в ячейках мира; без воды ячейки в ответе нет.
    pub fn wet(&self, world: Key, grids: &[(i32, i32)]) -> FxHashMap<(i32, i32), f32> {
        let from = self.lender(world, 3);
        let cells: Vec<_> = grids.iter().filter_map(|g| Some((Some(*g), self.grid_cell(from, *g)?))).collect();
        self.cell_water(Area::Outside(world, (0, 0)), &cells).into_iter().filter_map(|(g, h, _)| Some((g?, h))).collect()
    }
    /// Высота земли там, где у мира нет ячеек.
    pub fn bare_height(&self, world: Key) -> f32 {
        let mut h = -2048.0;
        self.peek(self.lender(world, 0), &mut |s, d| {
            if s == *b"DNAM" && d.len() >= 8 { h = f(d, 0) }
            true
        });
        h
    }
    fn cell_water(&self, area: Area, cells: &[(Option<(i32, i32)>, Key)]) -> Vec<(Option<(i32, i32)>, f32, Arc<Water>)> {
        let look = |k: Option<Key>| Arc::new(k.or_else(|| self.resolve("DefaultWater").ok()).and_then(|k| water::water(self, k)).unwrap_or_default());
        // Высота и вид воды мира; их может задавать мир-родитель.
        let (mut height, mut kind) = (0.0, None);
        if let Area::Outside(w, _) = area {
            let mut form = None;
            if let Some((p, _)) = self.peek(self.lender(w, 3), &mut |s, d| {
                match &s {
                    b"DNAM" if d.len() >= 8 => height = f(d, 4),
                    b"NAM2" if d.len() >= 4 => form = Some(u32at(d, 0)),
                    _ => {}
                }
                true
            }) {
                kind = form.and_then(|x| self.global(p, x));
            }
        }
        let mut known: FxHashMap<Option<Key>, Arc<Water>> = FxHashMap::default();
        cells.iter().filter_map(|(g, c)| {
            let (mut on, mut h, mut form) = (false, None, None);
            let (p, _) = self.peek(*c, &mut |s, d| {
                match &s {
                    b"DATA" => on = d.first().is_some_and(|x| x & 2 != 0),
                    b"XCLW" if d.len() >= 4 => h = Some(f(d, 0)),
                    b"XCWT" if d.len() >= 4 => form = Some(u32at(d, 0)),
                    _ => {}
                }
                true
            })?;
            // Самое большое число означает «как у всего мира», самое низкое — «воды нет». Ноль у внутренней ячейки — «не
            // задано»: с флагом воды и нулём в игре 158 помещений, но под водой у них лежит меньше 3% навмеша ниже нуля.
            let h = match h {
                Some(0.0) | None if g.is_none() => return None,
                Some(h) if h > 1e8 => if g.is_some() { height } else { return None },
                Some(h) if h < -1e8 => return None,
                Some(h) => h,
                None => height,
            };
            let k = form.and_then(|x| self.global(p, x)).or(kind);
            (on && h.is_finite()).then(|| (*g, h, known.entry(k).or_insert_with(|| look(k)).clone()))
        }).collect()
    }
}

impl Look {
    /// Подпись для списков: имя и вид.
    pub fn label(&self) -> String {
        if self.name.is_empty() { sig_str(self.sig) } else { self.name.clone() }
    }
}
/// Середина внешней ячейки.
pub fn middle((x, y): (i32, i32)) -> [f32; 2] {
    [(x as f32 + 0.5) * CELL, (y as f32 + 0.5) * CELL]
}
