//! Мир: ячейки, миры и размещённые в них объекты. Чтение быстрое, без разбора по схеме: объектов сотни тысяч.
use crate::plugin::{cut, inflate, u32at, walk_subs, RecHeader, F_COMPRESSED, F_DELETED, F_PERSISTENT};
use crate::session::{Key, Session, WORLD_SIGS};
use crate::Sig;
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::collections::BTreeMap;

/// Сторона внешней ячейки в единицах игры.
pub const CELL: f32 = 4096.0;
/// Бит записи «изначально отключён».
pub const F_DISABLED: u32 = 1 << 11;
/// Вид группы: содержимое ячейки — постоянное и временное.
pub const PERSISTENT: u8 = 8;
pub const TEMPORARY: u8 = 9;

/// Место объекта. Углы — в радианах, как в файле.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub pos: [f32; 3],
    pub rot: [f32; 3],
    pub scale: f32,
}
impl Default for Spot {
    fn default() -> Self {
        Spot { pos: [0.0; 3], rot: [0.0; 3], scale: 1.0 }
    }
}
impl Spot {
    /// Координаты внешней ячейки, в которой стоит объект.
    pub fn grid(&self) -> (i32, i32) {
        ((self.pos[0] / CELL).floor() as i32, (self.pos[1] / CELL).floor() as i32)
    }
}

/// Невидимый объём: триггер, область звука, граница комнаты, плоскость.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    /// Половины сторон.
    pub half: [f32; 3],
    pub color: [f32; 4],
    /// 1 — ящик, 2 — шар, 3 — портал или плоскость, 4 — линия.
    pub kind: u32,
}

/// Размещённый объект: всё, что нужно списку и окну мира.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placed {
    pub key: Key,
    pub sig: Sig,
    pub edid: String,
    pub base: Option<Key>,
    /// Ячейка, в группе которой лежит запись. У постоянных объектов внешнего мира это постоянная ячейка мира.
    pub cell: Key,
    pub flags: u32,
    pub spot: Spot,
    pub volume: Option<Volume>,
    /// Свой радиус света или звука.
    pub radius: Option<f32>,
    /// Поправки к свету из записи: угол, затухание, дальность, смещение тени.
    pub light: Option<[f32; 4]>,
    /// Дверь на другой стороне и место, где появится вошедший.
    pub door: Option<(Key, Spot)>,
    /// Объект, вместе с которым включается этот, и флаги (1 — наоборот).
    pub enable: Option<(Key, u8)>,
    /// Связанные ссылки: ключевое слово и цель.
    pub links: Vec<(Option<Key>, Key)>,
    /// Маркер карты: его вид.
    pub map: Option<u8>,
    pub lock: Option<u8>,
    pub owner: Option<Key>,
    /// Размер комнаты или области, записанный отдельно от объёма.
    pub bound: Option<[f32; 3]>,
    /// Слой столкновений.
    pub layer: Option<u32>,
}
impl Placed {
    pub fn persistent(&self) -> bool {
        self.flags & F_PERSISTENT != 0
    }
    pub fn disabled(&self) -> bool {
        self.flags & F_DISABLED != 0
    }
    pub fn deleted(&self) -> bool {
        self.flags & F_DELETED != 0
    }
    /// Лежит ли точка мира внутри объёма.
    pub fn holds(&self, q: [f32; 3]) -> bool {
        let Some(v) = self.volume else { return false };
        let m = crate::place::matrix(self.spot.rot);
        let d: [f32; 3] = std::array::from_fn(|i| q[i] - self.spot.pos[i]);
        (0..3).all(|i| ((0..3).map(|j| m[j][i] * d[j]).sum::<f32>()).abs() <= v.half[i] * self.spot.scale + 0.01)
    }
    pub fn size(&self) -> f32 {
        self.volume.map_or(0.0, |v| v.half.iter().product())
    }
}

/// Мир и его ячейки.
#[derive(Clone, Debug, Default)]
pub struct World {
    pub key: Key,
    /// Постоянная ячейка: в ней лежат постоянные объекты всего мира.
    pub home: Option<Key>,
    pub grid: BTreeMap<(i32, i32), Key>,
}
/// Все ячейки загруженных плагинов.
#[derive(Clone, Debug, Default)]
pub struct Map {
    pub inside: Vec<Key>,
    pub worlds: Vec<World>,
}
impl Map {
    pub fn world(&self, k: Key) -> Option<&World> {
        self.worlds.iter().find(|w| w.key == k)
    }
}

fn floats<const N: usize>(d: &[u8], at: usize) -> Option<[f32; N]> {
    let d = d.get(at..at + N * 4)?;
    Some(std::array::from_fn(|i| f32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap())))
}
fn spot(d: &[u8], at: usize) -> Option<Spot> {
    let v = floats::<6>(d, at)?;
    Some(Spot { pos: [v[0], v[1], v[2]], rot: [v[3], v[4], v[5]], scale: 1.0 })
}

impl Session {
    /// Обойти подзаписи действующей версии записи. Возвращает номер её плагина и заголовок.
    pub fn peek(&self, k: Key, f: &mut dyn FnMut(Sig, &[u8]) -> bool) -> Option<(u16, RecHeader)> {
        let hold;
        let (p, h, d) = match self.active.records.get(&k) {
            Some(r) => (self.active.idx, r.h, &r.payload[..]),
            None => {
                let e = self.base.versions(k).last()?;
                let (h, d) = self.base.payload(e);
                (e.plugin, h, d)
            }
        };
        let d = if h.flags & F_COMPRESSED != 0 {
            hold = inflate(d).unwrap_or_default();
            &hold[..]
        } else {
            d
        };
        let _ = walk_subs(d, |s, d| f(s, d));
        Some((p, h))
    }

    /// Меняется, когда в активном плагине появляется или исчезает ячейка либо мир.
    pub fn cells_stamp(&self) -> u64 {
        self.active.records.iter().filter(|(_, r)| matches!(&r.h.sig, b"CELL" | b"WRLD")).fold(1, |a, (k, _)| a.wrapping_add((k + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)))
    }
    /// Все ячейки по мирам.
    pub fn map(&self) -> Map {
        let cells: Vec<(Key, Option<Key>, Option<(i32, i32)>)> = self
            .rows
            .par_iter()
            .filter(|r| r.alive && r.sig == *b"CELL")
            .filter_map(|r| {
                let (grid, h) = self.cell_at(r.key)?;
                let world = self.parent(r.key).map(|p| p.0);
                Some((r.key, world, if h.flags & F_PERSISTENT != 0 { None } else { grid }))
            })
            .collect();
        let mut m = Map { inside: vec![], worlds: self.rows.iter().filter(|r| r.alive && r.sig == *b"WRLD").map(|r| World { key: r.key, ..Default::default() }).collect() };
        let at: FxHashMap<Key, usize> = m.worlds.iter().enumerate().map(|(i, w)| (w.key, i)).collect();
        for (k, world, grid) in cells {
            match world {
                None => m.inside.push(k),
                Some(w) => {
                    let Some(w) = at.get(&w).map(|i| &mut m.worlds[*i]) else { continue };
                    match grid {
                        None => w.home = Some(k),
                        Some(g) => drop(w.grid.insert(g, k)),
                    }
                }
            }
        }
        m
    }
    /// Координаты ячейки (у внутренней их нет) и заголовок её записи.
    pub fn cell_at(&self, k: Key) -> Option<(Option<(i32, i32)>, RecHeader)> {
        let mut grid = None;
        let (_, h) = self.peek(k, &mut |s, d| {
            if s == *b"XCLC" && d.len() >= 8 {
                grid = Some((u32at(d, 0) as i32, u32at(d, 4) as i32));
            }
            grid.is_none()
        })?;
        Some((grid, h))
    }

    /// Прочитать размещённый объект.
    pub fn placed(&self, k: Key) -> Option<Placed> {
        let (cell, _) = self.parent(k)?;
        // Номер плагина нужен раньше подзаписей: ссылки в них даны в его нумерации.
        let plugin = if self.active.records.contains_key(&k) { self.active.idx } else { self.base.versions(k).last()?.plugin };
        let form = |d: &[u8], at: usize| if d.len() >= at + 4 { self.global(plugin, u32at(d, at)) } else { None };
        let mut p = Placed { key: k, sig: *b"REFR", edid: String::new(), base: None, cell, flags: 0, spot: Spot::default(), volume: None, radius: None, light: None, door: None, enable: None, links: vec![], map: None, lock: None, owner: None, bound: None, layer: None };
        let (mut scale, mut marker) = (1.0, false);
        let (_, h) = self.peek(k, &mut |s, d| {
            match &s {
                b"EDID" => p.edid = crate::strings::decode(cut(d)),
                b"NAME" => p.base = form(d, 0),
                b"DATA" => p.spot = spot(d, 0).unwrap_or_default(),
                b"XSCL" => scale = floats::<1>(d, 0).map_or(1.0, |v| v[0]),
                b"XPRM" => p.volume = floats::<7>(d, 0).filter(|_| d.len() >= 32).map(|v| Volume { half: [v[0], v[1], v[2]], color: [v[3], v[4], v[5], v[6]], kind: u32at(d, 28) }),
                b"XMBO" => p.bound = floats(d, 0),
                b"XTRI" if d.len() >= 4 => p.layer = Some(u32at(d, 0)),
                b"XRDS" => p.radius = floats::<1>(d, 0).map(|v| v[0]),
                b"XLIG" => p.light = floats(d, 0),
                b"XTEL" => p.door = form(d, 0).zip(spot(d, 4)),
                b"XESP" => p.enable = form(d, 0).map(|k| (k, d.get(4).copied().unwrap_or(0))),
                // Старые записи хранят только цель, без ключевого слова.
                b"XLKR" => p.links.extend(if d.len() >= 8 { form(d, 4).map(|t| (form(d, 0), t)) } else { form(d, 0).map(|t| (None, t)) }),
                b"XMRK" => marker = true,
                b"TNAM" => p.map = d.first().copied(),
                b"XLOC" => p.lock = d.first().copied(),
                b"XOWN" => p.owner = form(d, 0),
                _ => {}
            }
            true
        })?;
        (p.sig, p.flags, p.spot.scale) = (h.sig, h.flags, scale);
        p.map = p.map.filter(|_| marker);
        WORLD_SIGS.contains(&&h.sig).then_some(p)
    }
    /// Включён ли объект в начале игры. У зависимого состояние берётся у того, за кем он следует.
    pub fn starts_on(&self, p: &Placed) -> bool {
        let (mut on, mut now) = (!p.disabled(), p.enable);
        let mut flip = false;
        // Дольше тянется только цепочка, замкнутая сама на себя.
        for _ in 0..16 {
            let Some((k, f)) = now else { break };
            let Some(up) = self.placed(k) else { break };
            flip ^= f & 1 != 0;
            (on, now) = (!up.disabled(), up.enable);
        }
        on ^ flip
    }
    /// Размещённые объекты, у которых есть EditorID, по алфавиту.
    pub fn named_refs(&self) -> Vec<(String, Key)> {
        let mut keys: Vec<Key> = self.base.entries.par_iter().filter(|e| WORLD_SIGS.contains(&&e.sig) && e.sig != *b"WRLD").map(|e| e.key).collect();
        keys.extend(self.active.records.iter().filter(|(_, r)| WORLD_SIGS.contains(&&r.h.sig) && r.h.sig != *b"WRLD").map(|x| *x.0));
        keys.par_sort_unstable();
        keys.dedup();
        let mut v: Vec<(String, Key)> = keys.into_par_iter().filter_map(|k| {
            let mut n = None;
            // Имя стоит в записи первым.
            self.peek(k, &mut |s, d| {
                if s == *b"EDID" {
                    n = Some(crate::strings::decode(cut(d)));
                }
                false
            });
            n.filter(|n| !n.is_empty()).map(|n| (n, k))
        }).collect();
        v.par_sort_by_cached_key(|x| (x.0.to_lowercase(), x.1));
        v
    }
    /// Объекты, записанные внутри ячейки.
    pub fn placed_in(&self, cell: Key) -> Vec<Placed> {
        // Другой плагин мог перенести объект в другую ячейку: действует последнее место.
        self.children(cell).into_par_iter().filter_map(|k| self.placed(k)).filter(|p| p.cell == cell).collect()
    }
}
