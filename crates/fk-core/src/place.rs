//! Расстановка: создать, сдвинуть, скопировать, удалить объект; ячейки под ними.
//!
//! Правила проверены по всем 931 тысяче объектов игры: временный объект лежит в ячейке, в которой стоит; постоянный
//! объект внешнего мира — в постоянной ячейке мира; всё, на что ссылаются другие записи, постоянно.
use crate::plugin::{Rec, RecHeader, Sub, F_DELETED, F_PERSISTENT};
use crate::session::{key, key_plugin, EOp, EVal, Key, Session, WORLD_SIGS};
use crate::tree::Val;
use crate::world::{Placed, Spot, Volume, F_DISABLED, PERSISTENT, TEMPORARY};
use crate::{plugin, Sig};
use anyhow::{bail, ensure, Context, Result};
use rustc_hash::{FxHashMap, FxHashSet};

/// Куда ставить: внутренняя ячейка или мир — в нём ячейку определяет место.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Site {
    Cell(Key),
    World(Key),
}

/// Что стало с удалёнными объектами.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Erased {
    /// Свои: удалены совсем.
    pub gone: usize,
    /// Чужие: отключены и убраны под землю.
    pub off: usize,
}

/// Поля, где может стоять ссылка на другой объект: при его удалении они убираются.
/// Флаг «Don't Havok Settle»: игра не даёт предмету осесть при загрузке.
const NO_SETTLE: u32 = 1 << 29;
/// Что будет с предметом, если включить физику.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Poise {
    /// Свой или переставленный: падает.
    Free,
    /// Стоит там, где его поставили авторы: спит, пока не заденут. Так же он ведёт себя в игре.
    Asleep,
    /// Его держит стойка, полка или флаг записи.
    Held,
}
/// Чем правка мира отличается от CK. Каждое отличие можно выключить, тогда программа поступает как CK.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rules {
    /// Объект другого плагина при удалении отключается и уходит под землю. Иначе получает пометку «удалён».
    pub bury: bool,
    /// Объект, на который сослались, сам становится постоянным.
    pub keep_targets: bool,
    /// Внешняя ячейка, опустевшая после переноса или удаления, не остаётся в плагине.
    pub tidy_cells: bool,
    /// Копия двери никуда не ведёт. Иначе ведёт туда же, куда оригинал.
    pub cut_doors: bool,
}
impl Default for Rules {
    fn default() -> Rules {
        Rules { bury: true, keep_targets: true, tidy_cells: true, cut_doors: true }
    }
}
/// В списках локаций, миров и навмеша игра держит и временные объекты.
pub(crate) fn may_be_temporary(from: crate::Sig) -> bool {
    matches!(&from, b"LCTN" | b"WRLD" | b"NAVM" | b"NAVI")
}
const TIES: &[&str] = &["TeleportDestination", "EnableParent", "LinkedReferences", "ActivateParentRefs", "AttachRef", "MultiBoundReference", "SpawnContainer"];
/// Игрок в мире.
const PLAYER_REF: u32 = 0x14;

/// Служебные объекты движка: их номера одинаковы во всех версиях игры.
pub mod builtin {
    pub const MAP_MARKER: u64 = 0x10;
    pub const PLANE: u64 = 0x17;
    pub const ROOM: u64 = 0x1F;
    pub const PORTAL: u64 = 0x20;
    pub const COLLISION: u64 = 0x21;
}
/// Номер слоя столкновений `L_NAVCUT`.
pub const NAVCUT: u32 = 49;
/// Объёмы, которые ставит панель CK.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Solid {
    /// Триггер: нужен активатор без модели.
    Trigger,
    /// Область звука: нужна запись акустики.
    Acoustic,
    Collision,
    CollisionPlane,
    /// Не преграда, а вырез в навмеше: NPC обходят это место.
    NavCut,
    Room,
    Portal,
    Plane,
    PlaneBox,
}
impl Solid {
    pub const ALL: [Solid; 9] = [Solid::Trigger, Solid::Acoustic, Solid::Collision, Solid::CollisionPlane, Solid::NavCut, Solid::Room, Solid::Portal, Solid::Plane, Solid::PlaneBox];
    pub fn title(self) -> &'static str {
        match self {
            Solid::Trigger => t!("Триггер…"),
            Solid::Acoustic => t!("Область звука…"),
            Solid::Collision => t!("Невидимая преграда"),
            Solid::CollisionPlane => t!("Невидимая стенка"),
            Solid::NavCut => t!("Вырез в навмеше (NavCut)"),
            Solid::Room => t!("Комната (Room Bound)"),
            Solid::Portal => t!("Портал между комнатами"),
            Solid::Plane => t!("Плоскость окклюзии"),
            Solid::PlaneBox => t!("Ящик окклюзии"),
        }
    }
    /// Базовый объект, если он зашит в движок.
    pub fn base(self) -> Option<Key> {
        match self {
            Solid::Trigger | Solid::Acoustic => None,
            Solid::Collision | Solid::CollisionPlane | Solid::NavCut => Some(builtin::COLLISION),
            Solid::Room => Some(builtin::ROOM),
            Solid::Portal => Some(builtin::PORTAL),
            Solid::Plane | Solid::PlaneBox => Some(builtin::PLANE),
        }
    }
    /// Вид и цвет — самые частые в игре; размер — примерно середина того, что в ней стоит.
    pub fn volume(self) -> Volume {
        let v = |half: [f32; 3], color: [f32; 4], kind: u32| Volume { half, color, kind };
        match self {
            Solid::Trigger => v([128.0; 3], [0.8, 0.3, 0.2, 0.15], 1),
            Solid::Acoustic => v([512.0, 512.0, 256.0], [1.0, 0.2, 0.9, 0.15], 1),
            Solid::Collision | Solid::NavCut => v([64.0; 3], [1.0, 1.0, 0.0, 0.15], 1),
            Solid::CollisionPlane => v([128.0, 1.0, 128.0], [1.0, 1.0, 0.0, 0.15], 3),
            Solid::Room => v([512.0, 512.0, 256.0], [0.0, 0.5, 1.0, 0.2], 1),
            Solid::Portal => v([128.0, 1.0, 160.0], [0.0, 0.0, 0.0, 0.25], 3),
            Solid::Plane => v([512.0, 1.0, 512.0], [1.0, 1.0, 1.0, 0.15], 3),
            Solid::PlaneBox => v([256.0; 3], [1.0, 1.0, 1.0, 0.15], 1),
        }
    }
}

/// Каким видом записи размещается этот базовый объект; `None` — разместить нельзя.
pub fn placed_as(base: Sig) -> Option<Sig> {
    Some(match &base {
        b"NPC_" => *b"ACHR",
        b"HAZD" => *b"PHZD",
        b"ACTI" | b"ADDN" | b"ALCH" | b"AMMO" | b"APPA" | b"ARMO" | b"ARTO" | b"ASPC" | b"BOOK" | b"CONT" | b"DOOR" | b"FLOR" | b"FURN" | b"IDLM" | b"INGR" | b"KEYM" | b"LIGH" | b"MISC" | b"MSTT" | b"SCRL" | b"SLGM" | b"SOUN" | b"STAT" | b"TACT" | b"TREE" | b"TXST" | b"WEAP" => *b"REFR",
        _ => return None,
    })
}

/// Матрица поворота объекта: сначала Z, затем Y, затем X, все по часовой стрелке. Столбцы — оси объекта в мире.
pub fn matrix(r: [f32; 3]) -> [[f32; 3]; 3] {
    let [(sx, cx), (sy, cy), (sz, cz)] = r.map(f32::sin_cos);
    [[cy * cz, cy * sz, -sy], [sx * sy * cz - cx * sz, sx * sy * sz + cx * cz, sx * cy], [cx * sy * cz + sx * sz, cx * sy * sz - sx * cz, cx * cy]]
}
/// Углы по матрице поворота.
pub fn angles(m: [[f32; 3]; 3]) -> [f32; 3] {
    let y = (-m[0][2]).clamp(-1.0, 1.0).asin();
    let r = if m[0][2].abs() < 0.999_999 {
        [m[1][2].atan2(m[2][2]), y, m[0][1].atan2(m[0][0])]
    } else {
        // Ось Y на ±90°: X и Z крутят вокруг одной прямой, весь поворот отдаётся Z.
        [0.0, y, (-m[1][0]).atan2(m[1][1])]
    };
    // Углы в файлах игры лежат от 0 до полного оборота.
    r.map(|a| if a < -1e-6 { a + std::f32::consts::TAU } else { a.max(0.0) })
}

impl Session {
    fn place_label(&self, what: &str, keys: &[Key]) -> String {
        match keys {
            [k] => format!("{what}: {}", self.describe_nested(*k)),
            _ => format!("{what} ({})", keys.len()),
        }
    }
    /// Мир, которому принадлежит ячейка; у внутренней его нет.
    pub fn world_of(&self, cell: Key) -> Option<Key> {
        self.parent(cell).map(|p| p.0).filter(|w| self.sig_of(*w) == Some(*b"WRLD"))
    }
    /// Внешняя ячейка с этими координатами.
    pub fn grid_cell(&self, world: Key, (x, y): (i32, i32)) -> Option<Key> {
        // Новые ячейки есть только у активного плагина, их немного.
        for k in self.active.own_cells.iter().filter(|k| self.active.records.contains_key(k) && self.active_parent(**k).is_some_and(|p| p.0 == world)) {
            if self.cell_at(*k).is_some_and(|(g, h)| g == Some((x, y)) && h.flags & F_PERSISTENT == 0) {
                return Some(*k);
            }
        }
        let all = self.base.grid.get_or_init(|| {
            self.base.entries.iter().filter(|e| e.sig == *b"CELL" && e.parent != crate::session::NO_PARENT).filter_map(|e| {
                let (h, d) = self.base.payload(e);
                if h.flags & F_PERSISTENT != 0 {
                    return None;
                }
                let subs = plugin::decode_subs(&h, d).ok()?;
                let c = subs.iter().find(|s| s.sig == *b"XCLC" && s.data.len() >= 8)?;
                Some(((e.parent, plugin::u32at(&c.data, 0) as i32, plugin::u32at(&c.data, 4) as i32), e.key))
            }).collect()
        });
        all.get(&(world, x, y)).copied()
    }
    /// Постоянная ячейка мира.
    pub fn home_cell(&self, world: Key) -> Option<Key> {
        self.children(world).into_iter().find(|k| self.sig_of(*k) == Some(*b"CELL") && self.cell_at(*k).is_some_and(|c| c.1.flags & F_PERSISTENT != 0))
    }
    fn new_cell(&mut self, world: Key, at: Option<(i32, i32)>) -> Result<Key> {
        self.ensure_active(world)?;
        let id = self.alloc_id()?;
        let k = key(self.active.idx, id);
        let subs = blank_cell(at.unwrap_or_default());
        let h = RecHeader { sig: *b"CELL", flags: if at.is_none() { F_PERSISTENT } else { 0 }, form_id: self.local(k).unwrap(), vcs: 0, version: 44, unk: 0 };
        self.set_parent(k, Some((world, 1)));
        self.put(k, Some(Rec { h, payload: plugin::encode_subs(&subs).into() }));
        Ok(k)
    }
    /// Ячейка и группа для объекта; недостающая внешняя ячейка создаётся.
    pub(crate) fn owner_for(&mut self, to: Site, spot: &Spot, persistent: bool) -> Result<(Key, u8)> {
        ensure!(spot.pos.iter().chain(&spot.rot).all(|x| x.is_finite()) && spot.scale.is_finite(), t!("место объекта должно быть числом"));
        let kind = if persistent { PERSISTENT } else { TEMPORARY };
        let cell = match to {
            Site::Cell(c) => match self.world_of(c) {
                // Внешняя ячейка: решает место, а не то, какая ячейка была выбрана.
                Some(w) => return self.owner_for(Site::World(w), spot, persistent),
                None => c,
            },
            Site::World(w) if persistent => match self.home_cell(w) {
                Some(c) => c,
                None => self.new_cell(w, None)?,
            },
            Site::World(w) => {
                let (x, y) = spot.grid();
                ensure!(x.abs() < 0x4000 && y.abs() < 0x4000, t!("объект слишком далеко от начала координат"));
                match self.grid_cell(w, (x, y)) {
                    Some(c) => c,
                    None => self.new_cell(w, Some((x, y)))?,
                }
            }
        };
        ensure!(self.sig_of(cell) == Some(*b"CELL"), tf!("{} — не ячейка", self.describe(cell)));
        self.ensure_active(cell)?;
        Ok((cell, kind))
    }
    fn put_spot(&mut self, k: Key, spot: &Spot) -> Result<()> {
        ensure!((0.01..=10.0).contains(&spot.scale), t!("масштаб может быть от 0,01 до 10"));
        let r = self.ensure_active(k)?;
        let mut subs = r.subs()?;
        let d = subs.iter_mut().find(|s| s.sig == *b"DATA").with_context(|| tf!("{}: в записи нет места", self.describe(k)))?;
        d.data = spot.pos.iter().chain(&spot.rot).flat_map(|x| x.to_le_bytes()).collect();
        let one = (spot.scale - 1.0).abs() < 1e-6;
        let at = subs.iter().position(|s| s.sig == *b"XSCL");
        match at {
            Some(i) if one => drop(subs.remove(i)),
            Some(i) => subs[i].data = spot.scale.to_le_bytes().to_vec(),
            None => {}
        }
        self.put(k, Some(r.with_subs(&subs)));
        if at.is_none() && !one {
            self.apply_ops(k, &[EOp::Add("Scale".into()), EOp::Set("Scale".into(), EVal::Val(Val::F32(spot.scale)))])?;
        }
        Ok(())
    }

    /// Поставить новый объект.
    pub fn place(&mut self, base: Key, to: Site, spot: Spot) -> Result<Key> {
        // Активатор без модели и область звука без объёма в игре ничего бы не делали.
        let solid = match self.sig_of(base).as_ref() {
            Some(b"ASPC") => Some(Solid::Acoustic),
            Some(b"ACTI") if self.look(base).path.is_empty() => Some(Solid::Trigger),
            _ => Solid::ALL.into_iter().find(|s| s.base() == Some(base)),
        };
        self.txn(tf!("Поставить {}", self.describe(base)), None, |s| s.place_in(base, to, spot, solid))
    }
    /// Поставить объём: преграду, комнату, портал.
    pub fn place_solid(&mut self, solid: Solid, base: Key, to: Site, spot: Spot) -> Result<Key> {
        ensure!(solid.base().is_none_or(|b| b == base), t!("для этого объёма нужен другой базовый объект"));
        self.txn(tf!("Поставить: {}", solid.title().trim_end_matches('…')), None, |s| s.place_in(base, to, spot, Some(solid)))
    }
    pub(crate) fn place_in(&mut self, base: Key, to: Site, spot: Spot, solid: Option<Solid>) -> Result<Key> {
        let bs = self.sig_of(base).context(t!("запись не найдена"))?;
        let sig = placed_as(bs).with_context(|| tf!("{}: такие записи в мире не размещаются", self.describe(base)))?;
        let up = self.owner_for(to, &spot, false)?;
        let k = self.create_in(sig, "", Some(up))?;
        self.apply_ops(k, &[EOp::Set("Base".into(), EVal::Form(Some(base)))])?;
        self.put_spot(k, &spot)?;
        if let Some(v) = solid.map(|s| s.volume()) {
            let mut ops = vec![EOp::Add("Primitive".into())];
            let mut f = |p: &str, x: f32| ops.push(EOp::Set(format!("Primitive.{p}"), EVal::Val(Val::F32(x))));
            ["Bounds.X", "Bounds.Y", "Bounds.Z"].iter().zip(v.half).for_each(|(p, x)| f(p, x));
            ["Color.Red", "Color.Green", "Color.Blue", "Color.Alpha"].iter().zip(v.color).for_each(|(p, x)| f(p, x));
            ops.push(EOp::Set("Primitive.Type".into(), EVal::Val(Val::Int(v.kind as i64))));
            if solid == Some(Solid::Room) {
                ops.push(EOp::Add("BoundHalfExtents".into()));
                ops.extend(["X", "Y", "Z"].iter().zip(v.half).map(|(p, x)| EOp::Set(format!("BoundHalfExtents.{p}"), EVal::Val(Val::F32(x)))));
            }
            // У обычной преграды слой не указан, как у большинства преград игры.
            if solid == Some(Solid::NavCut) {
                ops.extend([EOp::Add("CollisionLayer".into()), EOp::Set("CollisionLayer".into(), EVal::Val(Val::Int(NAVCUT as i64)))]);
            }
            self.apply_ops(k, &ops)?;
        }
        if base == builtin::MAP_MARKER {
            let ops = [EOp::Add("MapMarkerData".into()), EOp::Add("MapFlags".into()), EOp::Add("Name".into()), EOp::Set("Name".into(), EVal::Val(Val::Str(t!("Новое место").into()))), EOp::Add("TNAM".into()), EOp::Set("TNAM.Type".into(), EVal::Val(Val::Int(4)))];
            self.apply_ops(k, &ops)?;
        }
        // Комнаты и маркеры карты в игре постоянны все до одного.
        if solid == Some(Solid::Room) || base == builtin::MAP_MARKER {
            self.persist(k, true)?;
        }
        Ok(k)
    }

    /// Изменить размеры объёма: половины сторон.
    pub fn resize(&mut self, k: Key, half: [f32; 3]) -> Result<()> {
        ensure!(half.iter().all(|x| x.is_finite() && *x >= 0.0), t!("размер должен быть положительным"));
        let p = self.placed(k).filter(|p| p.volume.is_some()).context(t!("у этого объекта нет объёма"))?;
        self.txn(self.place_label(t!("Размер"), &[k]), None, |s| {
            let set = |f: &str| ["X", "Y", "Z"].iter().zip(half).map(|(a, x)| EOp::Set(format!("{f}.{a}"), EVal::Val(Val::F32(x)))).collect::<Vec<_>>();
            s.apply_ops(k, &set("Primitive.Bounds"))?;
            // У комнат размер записан дважды.
            if p.bound.is_some() { s.apply_ops(k, &set("BoundHalfExtents")) } else { Ok(()) }
        })
    }
    /// Слои столкновений: номер и имя.
    pub fn collision_layers(&self) -> Vec<(u32, String)> {
        let mut v: Vec<(u32, String)> = self.rows.iter().filter(|r| r.alive && r.sig == *b"COLL").filter_map(|r| {
            let mut n = None;
            self.peek(r.key, &mut |s, d| {
                if s == *b"BNAM" && d.len() >= 4 {
                    n = Some(plugin::u32at(d, 0));
                }
                n.is_none()
            });
            Some((n?, r.edid.to_string()))
        }).collect();
        v.sort();
        v
    }
    /// Слой столкновений объёма; `None` — как у базового объекта.
    pub fn set_layer(&mut self, k: Key, layer: Option<u32>) -> Result<()> {
        let has = self.placed(k).context(t!("это не размещённый объект"))?.layer.is_some();
        self.txn(self.place_label(t!("Слой столкновений"), &[k]), None, |s| {
            s.ensure_active(k)?;
            let mut ops = vec![];
            match layer {
                Some(n) => {
                    if !has {
                        ops.push(EOp::Add("CollisionLayer".into()));
                    }
                    ops.push(EOp::Set("CollisionLayer".into(), EVal::Val(Val::Int(n as i64))));
                }
                None if has => ops.push(EOp::Remove("CollisionLayer".into())),
                None => {}
            }
            s.apply_ops(k, &ops)
        })
    }
    /// Новый мир с постоянной ячейкой. Обычные ячейки появляются сами, когда в них что-то ставят.
    pub fn create_world(&mut self, edid: &str) -> Result<Key> {
        self.check_edid(edid)?;
        self.txn(tf!("Создать мир {edid}"), None, |s| {
            let k = s.create_in(*b"WRLD", edid, None)?;
            s.apply_ops(k, &[EOp::Add("LandData".into())])?;
            s.new_cell(k, None)?;
            Ok(k)
        })
    }
    /// Радиус света или звука у объекта; у лампы он прибавляется к радиусу записи.
    pub fn set_radius(&mut self, k: Key, radius: f32) -> Result<()> {
        ensure!(radius.is_finite(), t!("радиус должен быть числом"));
        let has = self.placed(k).context(t!("это не размещённый объект"))?.radius.is_some();
        self.txn(self.place_label(t!("Радиус"), &[k]), None, |s| {
            s.ensure_active(k)?;
            let set = EOp::Set("Radius".into(), EVal::Val(Val::F32(radius)));
            s.apply_ops(k, &if has { vec![set] } else { vec![EOp::Add("Radius".into()), set] })
        })
    }
    /// Связать объекты цепочкой: каждый со следующим (Linked Ref). Так задаются пути патрулей.
    pub fn link(&mut self, chain: &[Key], word: Option<Key>) -> Result<()> {
        ensure!(chain.len() > 1, t!("для связи нужны хотя бы два объекта"));
        self.txn(tf!("Связать ({})", chain.len()), None, |s| {
            for w in chain.windows(2) {
                let have = s.placed(w[0]).context(t!("это не размещённый объект"))?.links;
                s.ensure_active(w[0])?;
                // Связь с тем же ключевым словом у объекта одна: новая цель заменяет прежнюю.
                let i = have.iter().position(|l| l.0 == word);
                let n = i.unwrap_or(have.len());
                let mut ops = if i.is_none() { vec![EOp::Add("LinkedReferences".into())] } else { vec![] };
                if word.is_some() {
                    ops.push(EOp::Set(format!("LinkedReferences[{n}].KeywordRef"), EVal::Form(word)));
                }
                ops.push(EOp::Set(format!("LinkedReferences[{n}].Ref"), EVal::Form(Some(w[1]))));
                s.apply_ops(w[0], &ops)?;
            }
            Ok(())
        })
    }
    /// Включать объекты вместе с `parent` или, наоборот, когда он выключен.
    pub fn set_enable_parent(&mut self, keys: &[Key], parent: Key, opposite: bool) -> Result<()> {
        ensure!(!keys.contains(&parent), t!("объект не может включаться вместе с самим собой"));
        self.txn(self.place_label(t!("Включать вместе с другим"), keys), None, |s| {
            for k in keys {
                s.ensure_active(*k)?;
                if s.placed(*k).context(t!("это не размещённый объект"))?.enable.is_none() {
                    s.apply_ops(*k, &[EOp::Add("EnableParent".into())])?;
                }
                s.apply_ops(*k, &[EOp::Set("EnableParent.Reference".into(), EVal::Form(Some(parent))), EOp::Set("EnableParent.Flags".into(), EVal::Val(Val::Int(opposite as i64)))])?;
            }
            Ok(())
        })
    }
    /// Активация `parent` будет активировать и эти объекты.
    pub fn add_activate_parent(&mut self, keys: &[Key], parent: Key) -> Result<()> {
        ensure!(!keys.contains(&parent), t!("объект не может активировать сам себя"));
        self.txn(self.place_label(t!("Активировать вместе с другим"), keys), None, |s| {
            for k in keys {
                s.ensure_active(*k)?;
                let (_, _, d) = s.decode(*k, s.active.idx)?;
                let n = crate::tree::find(&d.nodes, "ActivateParentRefs").map_or(0, |n| n.children.len());
                s.apply_ops(*k, &[EOp::Add("ActivateParentRefs".into()), EOp::Set(format!("ActivateParentRefs[{n}].Reference"), EVal::Form(Some(parent)))])?;
            }
            Ok(())
        })
    }
    /// Связать портал с двумя комнатами по сторонам от него.
    pub fn join_rooms(&mut self, portal: Key) -> Result<()> {
        let p = self.placed(portal).filter(|p| p.base == Some(builtin::PORTAL)).context(t!("это не портал"))?;
        let rooms: Vec<Placed> = self.placed_in(p.cell).into_iter().filter(|r| r.base == Some(builtin::ROOM) && !r.deleted()).collect();
        let m = matrix(p.spot.rot);
        // Комната с этой стороны: в ней лежит точка чуть в стороне от портала. Из вложенных берётся меньшая.
        let at = |by: f32| {
            let q: [f32; 3] = std::array::from_fn(|i| p.spot.pos[i] + m[i][1] * by);
            rooms.iter().filter(|r| r.holds(q)).min_by(|a, b| a.size().total_cmp(&b.size())).map(|r| r.key)
        };
        let find = |k: f32| [8.0, 32.0, 96.0].into_iter().find_map(|d| at(d * k));
        let (Some(a), Some(b)) = (find(1.0), find(-1.0)) else { bail!(t!("портал должен стоять между двумя комнатами: с одной из сторон комнаты нет")) };
        ensure!(a != b, t!("по обе стороны портала одна и та же комната"));
        self.txn(self.place_label(t!("Связать портал с комнатами"), &[portal]), None, |s| {
            s.ensure_active(portal)?;
            let (_, _, d) = s.decode(portal, s.active.idx)?;
            let has = crate::tree::find(&d.nodes, "PortalData").is_some_and(|n| !n.children.is_empty());
            let mut ops = if has { vec![] } else { vec![EOp::Add("PortalData".into())] };
            ops.extend([EOp::Set("PortalData[0].Origin".into(), EVal::Form(Some(a))), EOp::Set("PortalData[0].Destination".into(), EVal::Form(Some(b)))]);
            s.apply_ops(portal, &ops)
        })
    }
    /// Где появится вошедший в эту дверь: место хранит парная ей дверь.
    pub fn set_arrival(&mut self, door: Key, spot: &Spot) -> Result<()> {
        let far = self.placed(door).and_then(|p| p.door).context(t!("эта дверь никуда не ведёт"))?.0;
        ensure!(self.placed(far).is_some_and(|p| p.door.is_some_and(|d| d.0 == door)), t!("парная дверь ведёт в другое место"));
        self.txn(self.place_label(t!("Место появления"), &[door]), None, |s| {
            s.ensure_active(far)?;
            s.apply_ops(far, &spot_ops("TeleportDestination.PositionRotation", spot))?;
            s.tie_door(door).map(drop)
        })
    }

    /// Убрать внешние ячейки, которые остались пустыми: созданные ради объекта, если в них ничего не меняли, и копии
    /// чужих, ничем не отличающиеся от оригинала. CK оставляет такие в плагине.
    fn tidy(&mut self, cells: &[Key]) -> Result<()> {
        let mut cells: Vec<Key> = if self.rules.tidy_cells { cells.to_vec() } else { vec![] };
        cells.sort_unstable();
        cells.dedup();
        for c in cells {
            let Some(r) = self.active.records.get(&c).cloned() else { continue };
            let used = self.active.records.keys().any(|k| self.active_parent(*k).is_some_and(|p| p.0 == c));
            if used || self.world_of(c).is_none() || r.h.flags & F_PERSISTENT != 0 {
                continue;
            }
            let plain = if key_plugin(c) == self.active.idx {
                self.cell_at(c).and_then(|x| x.0).is_some_and(|g| r.subs().is_ok_and(|s| s == blank_cell(g)))
            } else {
                match self.base.versions(c).last().map(|e| e.plugin) {
                    Some(src) => { let was = self.import(c, src)?; was.h.flags == r.h.flags && was.subs()? == r.subs()? }
                    None => false,
                }
            };
            if plain {
                self.put(c, None);
                self.set_parent(c, None);
            }
        }
        Ok(())
    }
    /// Ячейки, в которых сейчас лежат эти объекты.
    fn cells_of(&self, keys: &[Key]) -> Vec<Key> {
        keys.iter().filter_map(|k| self.parent(*k)).map(|p| p.0).collect()
    }

    /// Переставить объекты. Временный объект внешнего мира переходит в ячейку, в которой оказался.
    pub fn move_to(&mut self, moves: &[(Key, Spot)]) -> Result<()> {
        let keys: Vec<Key> = moves.iter().map(|m| m.0).collect();
        let left = self.cells_of(&keys);
        self.txn(self.place_label(t!("Переставить"), &keys), None, |s| {
            for (k, spot) in moves {
                s.put_spot(*k, spot)?;
                let (cell, kind) = s.parent(*k).context(t!("у объекта нет ячейки"))?;
                if let (Some(w), true) = (s.world_of(cell), kind != PERSISTENT) {
                    let up = s.owner_for(Site::World(w), spot, false)?;
                    s.set_parent(*k, Some((up.0, kind)));
                }
            }
            // Обычно ячейка прежняя, и проверять нечего.
            let now = s.cells_of(&keys);
            s.tidy(&left.into_iter().filter(|c| !now.contains(c)).collect::<Vec<_>>())
        })
    }
    /// Перенести объекты в другую ячейку или мир, не создавая новых.
    pub fn carry(&mut self, moves: &[(Key, Spot)], to: Site) -> Result<()> {
        let keys: Vec<Key> = moves.iter().map(|m| m.0).collect();
        let left = self.cells_of(&keys);
        self.txn(self.place_label(t!("Перенести"), &keys), None, |s| {
            for (k, spot) in moves {
                s.put_spot(*k, spot)?;
                let kept = s.active.records[k].h.flags & F_PERSISTENT != 0;
                let up = s.owner_for(to, spot, kept)?;
                s.set_parent(*k, Some(up));
            }
            s.tidy(&left)
        })
    }

    /// Сделать объекты постоянными или временными.
    pub fn set_persistent(&mut self, keys: &[Key], on: bool) -> Result<()> {
        self.txn(self.place_label(if on { t!("Сделать постоянным") } else { t!("Сделать временным") }, keys), None, |s| keys.iter().try_for_each(|k| s.persist(*k, on)))
    }
    /// Постоянные объекты лежат в другой группе, а во внешнем мире — и в другой ячейке.
    pub(crate) fn persist(&mut self, k: Key, on: bool) -> Result<()> {
        let mut r = (*self.ensure_active(k)?).clone();
        if (r.h.flags & F_PERSISTENT != 0) == on {
            return Ok(());
        }
        let (cell, _) = self.parent(k).context(t!("у объекта нет ячейки"))?;
        let spot = self.placed(k).context(t!("это не размещённый объект"))?.spot;
        r.h.flags ^= F_PERSISTENT;
        self.put(k, Some(r));
        let up = self.owner_for(Site::Cell(cell), &spot, on)?;
        self.set_parent(k, Some(up));
        Ok(())
    }
    /// Объект, на который ссылается запись `from`, обязан быть постоянным.
    pub(crate) fn keep_target(&mut self, from: Key, path: &str, target: Key) -> Result<()> {
        let list = !self.rules.keep_targets || self.sig_of(from).is_some_and(may_be_temporary);
        if !self.sig_of(target).is_some_and(|s| WORLD_SIGS.contains(&&s) && s != *b"WRLD") || list {
            return Ok(());
        }
        if path.starts_with("TeleportDestination") {
            self.persist(from, true)?;
        }
        let mut kept = false;
        self.peek(target, &mut |_, _| false).inspect(|x| kept = x.1.flags & F_PERSISTENT != 0);
        if kept { Ok(()) } else { self.persist(target, true) }
    }

    /// Как предмет ведёт себя, когда в сцене включают физику.
    pub fn poise(&self, keys: &[Key]) -> Vec<Poise> {
        let mut cells = self.cells_of(keys);
        cells.sort_unstable();
        cells.dedup();
        // Стойки для оружия и книжные полки ссылаются на то, что на них лежит: в игре его держит их скрипт.
        let held: FxHashSet<Key> = cells.iter().flat_map(|c| self.placed_in(*c)).filter(|p| p.base.and_then(|b| self.sig_of(b)).is_some_and(|g| matches!(&g, b"ACTI" | b"CONT"))).flat_map(|p| p.links.into_iter().map(|l| l.1)).collect();
        keys.iter().map(|k| {
            let Some(p) = self.placed(*k) else { return Poise::Held };
            if held.contains(k) || p.flags & NO_SETTLE != 0 {
                return Poise::Held;
            }
            let was = self.base.versions(*k).last().and_then(|e| {
                let (h, d) = self.base.payload(e);
                let mut spot = None;
                let whole = if h.flags & crate::plugin::F_COMPRESSED != 0 { crate::plugin::inflate(d).ok()? } else { d.to_vec() };
                let _ = crate::plugin::walk_subs(&whole, |s, d| {
                    if s == *b"DATA" && d.len() >= 24 {
                        spot = Some(d[..24].to_vec());
                    }
                    true
                });
                spot
            });
            let now: Vec<u8> = p.spot.pos.iter().chain(&p.spot.rot).flat_map(|x| x.to_le_bytes()).collect();
            if was.is_some_and(|w| w == now) { Poise::Asleep } else { Poise::Free }
        }).collect()
    }
    /// Кто ссылается на эти объекты из активного плагина, кроме них самих.
    pub fn dependents(&self, keys: &[Key]) -> Vec<Key> {
        let mine: FxHashSet<Key> = keys.iter().copied().collect();
        let mut v: Vec<Key> = keys.iter().flat_map(|k| self.active_refs(*k)).filter(|k| !mine.contains(k)).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
    /// Удалить объекты. Свой удаляется совсем, и ссылки на него в соседних объектах убираются. С объектом другого
    /// плагина поступают по правилу `Rules::bury`: отключить и убрать под землю, как делает xEdit, или пометить
    /// удалённым, как делает CK.
    pub fn erase(&mut self, keys: &[Key]) -> Result<Erased> {
        ensure!(keys.iter().all(|k| self.placed(*k).is_some()), t!("удалять так можно только размещённые объекты"));
        let me = self.active.idx;
        let (own, other): (Vec<Key>, Vec<Key>) = keys.iter().partition(|k| key_plugin(**k) == me);
        let near: Vec<Key> = self.dependents(&own).into_iter().filter(|k| self.sig_of(*k).is_some_and(|s| WORLD_SIGS.contains(&&s))).collect();
        let left = self.cells_of(&own);
        self.txn(self.place_label(t!("Удалить"), keys), None, |s| {
            for k in near {
                s.untie(k, &own)?;
            }
            for k in &own {
                s.forget_door(*k)?;
            }
            for k in &own {
                s.put(*k, None);
                s.set_parent(*k, None);
            }
            for k in &other {
                let mut r = (*s.ensure_active(*k)?).clone();
                if !s.rules.bury {
                    // Так записаны удалённые объекты в файлах самой игры: пометка и базовый объект, места уже нет.
                    let base: Vec<Sub> = r.subs()?.into_iter().filter(|x| x.sig == *b"NAME").collect();
                    r = r.with_subs(&base);
                    r.h.flags |= F_DELETED;
                    s.put(*k, Some(r));
                    continue;
                }
                // Помеченный раньше лежит в плагине без места: берём его заново из исходного файла.
                if let (true, Some(src)) = (r.h.flags & F_DELETED != 0, s.base.versions(*k).last().map(|e| e.plugin)) {
                    r = s.import(*k, src)?;
                }
                r.h.flags = r.h.flags & !F_DELETED | F_DISABLED;
                s.put(*k, Some(r));
                let mut p = s.placed(*k).unwrap().spot;
                p.pos[2] = -30_000.0;
                p.scale = p.scale.clamp(0.01, 10.0);
                s.put_spot(*k, &p)?;
                if s.exists(key(0, PLAYER_REF)) {
                    if s.placed(*k).unwrap().enable.is_none() {
                        s.apply_ops(*k, &[EOp::Add("EnableParent".into())])?;
                    }
                    s.apply_ops(*k, &[EOp::Set("EnableParent.Reference".into(), EVal::Form(Some(key(0, PLAYER_REF)))), EOp::Set("EnableParent.Flags".into(), EVal::Val(Val::Int(1)))])?;
                }
            }
            s.tidy(&left)?;
            Ok(Erased { gone: own.len(), off: other.len() })
        })
    }
    /// Убрать из объекта ссылки на эти объекты.
    fn untie(&mut self, k: Key, gone: &[Key]) -> Result<()> {
        loop {
            let (_, _, d) = self.decode(k, self.active.idx)?;
            let mut hit = None;
            crate::tree::leaves(&d.nodes, &mut |path, n| {
                if let (Some(Val::Form(f)), None) = (n.val(), &hit) {
                    // «LinkedReferences[2].Ref» → «LinkedReferences[2]».
                    let field = path.split('.').next().unwrap();
                    if TIES.contains(&field.split('[').next().unwrap()) && self.global(self.active.idx, *f).is_some_and(|g| gone.contains(&g)) {
                        hit = Some(field.to_string());
                    }
                }
            });
            match hit {
                Some(p) => self.apply_ops(k, &[EOp::Remove(p)])?,
                None => return Ok(()),
            }
        }
    }

    /// Поставить копии объектов. `from` — снимок сессии на момент копирования: после «вырезать» оригиналов уже нет.
    /// Ссылки между самими копиями ведут на копии, а не на оригиналы.
    pub fn paste(&mut self, from: &Session, items: &[(Key, Spot)], to: Site) -> Result<Vec<Key>> {
        self.txn(tf!("Вставить ({})", items.len()), None, |s| s.paste_in(from, items, to))
    }
    fn paste_in(&mut self, from: &Session, items: &[(Key, Spot)], to: Site) -> Result<Vec<Key>> {
        ensure!(std::sync::Arc::ptr_eq(&from.base, &self.base) && from.same_numbers(self), t!("после копирования сменились номера записей: скопируйте объекты заново"));
        let mut new: FxHashMap<Key, Key> = FxHashMap::default();
        let mut taken: FxHashSet<String> = FxHashSet::default();
        for (k, spot) in items {
            let was = from.placed(*k).with_context(|| tf!("{}: это не размещённый объект", from.describe(*k)))?;
            let r = self.import_from(Some(from), *k, from.winner(*k).unwrap())?;
            let mut subs = r.subs()?;
            // Дверь ведёт туда, откуда должна вести обратно, поэтому копия обычно никуда не ведёт. Связь с навмешем
            // принадлежит оригиналу.
            subs.retain(|x| x.sig != *b"XNDP" && (x.sig != *b"XTEL" || !self.rules.cut_doors));
            if !was.edid.is_empty() {
                let e = (1..100_000).map(|i| format!("{}Copy{i:02}", was.edid)).find(|e| !taken.contains(&e.to_lowercase()) && !self.edid_taken(e)).unwrap();
                taken.insert(e.to_lowercase());
                subs.iter_mut().filter(|x| x.sig == *b"EDID").for_each(|x| x.data = [e.as_bytes(), b"\0"].concat());
            }
            let mut r = r.with_subs(&subs);
            let id = self.alloc_id()?;
            let nk = key(self.active.idx, id);
            r.h.form_id = self.local(nk).unwrap();
            // На копию пока никто не ссылается: постоянной она станет, когда понадобится.
            r.h.flags &= !(F_DELETED | F_PERSISTENT);
            let up = self.owner_for(to, spot, false)?;
            self.set_parent(nk, Some(up));
            self.put(nk, Some(r));
            self.put_spot(nk, spot)?;
            new.insert(*k, nk);
        }
        for nk in new.values().copied().collect::<Vec<_>>() {
            let (_, _, d) = self.decode(nk, self.active.idx)?;
            let mut ops = vec![];
            crate::tree::leaves(&d.nodes, &mut |path, n| {
                if let Some(Val::Form(f)) = n.val() {
                    if let Some(t) = self.global(self.active.idx, *f).and_then(|g| new.get(&g)) {
                        ops.push(EOp::Set(path.to_string(), EVal::Form(Some(*t))));
                    }
                }
            });
            self.apply_ops(nk, &ops)?;
            if self.rules.keep_targets && self.placed(nk).is_some_and(|p| p.door.is_some()) {
                self.persist(nk, true)?;
            }
        }
        Ok(items.iter().map(|i| new[&i.0]).collect())
    }

    /// Соединить две двери: каждая ведёт к другой. Вошедший появляется перед дверью, лицом от неё.
    pub fn join_doors(&mut self, a: Key, b: Key) -> Result<()> {
        ensure!(a != b, t!("дверь не может вести сама в себя"));
        let spots = [a, b].map(|k| self.placed(k).filter(|p| p.base.and_then(|b| self.sig_of(b)) == Some(*b"DOOR")).map(|p| p.spot));
        let [Some(pa), Some(pb)] = spots else { bail!(t!("соединить можно только две двери")) };
        self.txn(tf!("Соединить двери: {} и {}", self.form_id(a), self.form_id(b)), None, |s| {
            for (k, to, at) in [(a, b, pb), (b, a, pa)] {
                // Прежняя пара двери остаётся без неё.
                if let Some((old, _)) = s.placed(k).unwrap().door {
                    if old != to && s.placed(old).is_some_and(|p| p.door.is_some_and(|d| d.0 == k)) {
                        s.ensure_active(old)?;
                        s.apply_ops(old, &[EOp::Remove("TeleportDestination".into())])?;
                        s.tie_door(old)?;
                    }
                }
                s.ensure_active(k)?;
                if s.placed(k).unwrap().door.is_none() {
                    s.apply_ops(k, &[EOp::Add("TeleportDestination".into())])?;
                }
                let r = arrival(&at);
                let mut ops = vec![EOp::Set("TeleportDestination.Door".into(), EVal::Form(Some(to)))];
                ops.extend(spot_ops("TeleportDestination.PositionRotation", &r));
                s.apply_ops(k, &ops)?;
            }
            // Без этого NPC не знают, что здесь можно пройти.
            for k in [a, b] {
                s.tie_door(k)?;
            }
            Ok(())
        })
    }

    /// Заменить базовый объект, сохранив место и всё остальное.
    pub fn swap_base(&mut self, keys: &[Key], base: Key) -> Result<()> {
        let sig = self.sig_of(base).and_then(placed_as).with_context(|| tf!("{}: такие записи в мире не размещаются", self.describe(base)))?;
        for k in keys {
            ensure!(self.sig_of(*k) == Some(sig), tf!("{}: заменить объект можно только на объект того же рода", self.describe_nested(*k)));
        }
        self.txn(tf!("Заменить на {} ({})", self.describe(base), keys.len()), None, |s| {
            keys.iter().try_for_each(|k| s.ensure_active(*k).and_then(|_| s.apply_ops(*k, &[EOp::Set("Base".into(), EVal::Form(Some(base)))])))
        })
    }

    /// Новая внутренняя ячейка. Свет в ней нейтральный: у пустой записи в игре была бы полная темнота.
    pub fn create_cell(&mut self, edid: &str) -> Result<Key> {
        self.check_edid(edid)?;
        self.txn(tf!("Создать ячейку {edid}"), None, |s| {
            let k = s.create_in(*b"CELL", edid, None)?;
            let r = s.active.records[&k].clone();
            let mut subs = r.subs()?;
            subs.retain(|x| !matches!(&x.sig, b"XCLL" | b"XCLW"));
            let i = subs.iter().position(|x| x.sig == *b"DATA").map_or(subs.len(), |i| i + 1);
            subs.insert(i, Sub::new(b"XCLL", plain_light()));
            let i = subs.iter().position(|x| x.sig == *b"LTMP").map_or(subs.len(), |i| i + 1);
            // Так в игре записано «воды нет».
            subs.insert(i, Sub::new(b"XCLW", (-2_147_483_648f32).to_le_bytes().to_vec()));
            s.put(k, Some(r.with_subs(&subs)));
            Ok(k)
        })
    }
    /// Копия внутренней ячейки со всеми объектами и навмешем.
    pub fn copy_cell(&mut self, cell: Key, edid: &str) -> Result<Key> {
        ensure!(self.sig_of(cell) == Some(*b"CELL") && self.world_of(cell).is_none(), t!("копировать можно только внутреннюю ячейку"));
        self.check_edid(edid)?;
        let from = self.share();
        let items: Vec<(Key, Spot)> = self.placed_in(cell).into_iter().filter(|p| !p.deleted()).map(|p| (p.key, Spot { scale: p.spot.scale.clamp(0.01, 10.0), ..p.spot })).collect();
        self.txn(tf!("Копия ячейки {}", self.describe(cell)), None, |s| {
            let r = s.import_from(Some(&from), cell, from.winner(cell).unwrap())?;
            let mut subs = r.subs()?;
            subs.retain(|x| x.sig != *b"EDID");
            subs.insert(0, Sub::new(b"EDID", [edid.as_bytes(), b"\0"].concat()));
            let mut r = r.with_subs(&subs);
            let id = s.alloc_id()?;
            let k = key(s.active.idx, id);
            r.h.form_id = s.local(k).unwrap();
            s.put(k, Some(r));
            let new = s.paste_in(&from, &items, Site::Cell(k))?;
            let refs = items.iter().map(|i| i.0).zip(new).collect();
            s.copy_navs(&from, cell, k, &refs)?;
            Ok(k)
        })
    }
    /// Объекты, у которых этот базовый: в ячейках `cells`.
    pub fn uses_in(&self, cells: &[Key], base: Key) -> Vec<Placed> {
        cells.iter().flat_map(|c| self.placed_in(*c)).filter(|p| p.base == Some(base)).collect()
    }
}

/// Так записаны почти все внешние ячейки игры: есть вода, её высота — общая для мира.
fn blank_cell((x, y): (i32, i32)) -> [Sub; 4] {
    [Sub::new(b"DATA", vec![2, 0]), Sub::new(b"XCLC", [x.to_le_bytes(), y.to_le_bytes(), [0; 4]].concat()), Sub::new(b"LTMP", vec![0; 4]), Sub::new(b"XCLW", f32::MAX.to_le_bytes().to_vec())]
}
/// Правки шести чисел места в поле `path`.
pub fn spot_ops(path: &str, s: &Spot) -> Vec<EOp> {
    ["Position.X", "Position.Y", "Position.Z", "Rotation.X", "Rotation.Y", "Rotation.Z"].iter().zip(s.pos.iter().chain(&s.rot)).map(|(p, v)| EOp::Set(format!("{path}.{p}"), EVal::Val(Val::F32(*v)))).collect()
}
/// Где появляется вошедший: перед дверью, со стороны −Y, лицом от неё. Так стоят больше половины меток игры.
pub fn arrival(door: &Spot) -> Spot {
    let m = matrix([0.0, 0.0, door.rot[2]]);
    let back = 64.0;
    Spot { pos: std::array::from_fn(|i| door.pos[i] - m[i][1] * back), rot: [0.0, 0.0, (door.rot[2] + std::f32::consts::PI) % std::f32::consts::TAU], scale: 1.0 }
}
/// Освещение новой ячейки: ровный серый свет без тумана и без шаблона.
fn plain_light() -> Vec<u8> {
    let mut b = vec![0u8; 92];
    let gray = |b: &mut [u8], at: usize, v: u8| b[at..at + 3].fill(v);
    gray(&mut b, 0, 60);
    gray(&mut b, 4, 90);
    for i in 0..6 {
        gray(&mut b, 40 + i * 4, 60);
    }
    let mut f = |at: usize, v: f32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    // Туман начинается и кончается далеко за пределами любой комнаты.
    f(12, 100_000.0);
    f(16, 200_000.0);
    f(28, 1.0);
    f(36, 1.0);
    f(68, 1.0);
    f(76, 0.0);
    f(80, 3500.0);
    f(84, 5000.0);
    b
}
