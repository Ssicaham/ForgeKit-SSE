//! Навмеш: по каким треугольникам ходят NPC. Чтение и запись поля `NVNM`.
use crate::plugin::u32at;
use crate::session::Key;
use anyhow::{ensure, Context, Result};
use rustc_hash::{FxHashMap, FxHashSet};

/// Виды переходов: по ровному, запрыгнуть и спрыгнуть.
pub mod link {
    pub const PORTAL: u32 = 0;
    pub const UP: u32 = 1;
    pub const DOWN: u32 = 2;
}

/// Свойства треугольника. Первые три бита: соседа по этой стороне нужно искать среди связей с другими навмешами.
pub mod flag {
    pub const LINK: [u16; 3] = [1, 2, 4];
    pub const NO_LARGE: u16 = 0x10;
    pub const OVERLAPPING: u16 = 0x20;
    pub const PREFERRED: u16 = 0x40;
    pub const WATER: u16 = 0x200;
    pub const DOOR: u16 = 0x400;
    pub const FOUND: u16 = 0x800;
}
/// Какие ячейки и двери записаны в навмеше: игра хранит имя своего класса числом.
pub const CELL_CRC: u32 = 0xA5E9_A03C;
pub const DOOR_CRC: u32 = 0xE48B_73F3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tri {
    pub v: [u16; 3],
    /// Сосед по сторонам 0–1, 1–2, 2–0: треугольник, −1 — никого, а с битом `LINK` — номер связи.
    pub edge: [i16; 3],
    pub flags: u16,
    /// Укрытия вдоль сторон.
    pub cover: u16,
}
/// Переход в другой навмеш.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub kind: u32,
    pub mesh: Option<Key>,
    pub tri: i16,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Door {
    pub tri: i16,
    pub crc: u32,
    pub door: Option<Key>,
}
/// Где лежит навмеш: ячейка или квадрат мира.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Home {
    Cell(Option<Key>),
    World(Key, (i16, i16)),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Nav {
    pub version: u32,
    pub crc: u32,
    pub home: Home,
    pub verts: Vec<[f32; 3]>,
    pub tris: Vec<Tri>,
    pub links: Vec<Link>,
    pub doors: Vec<Door>,
    /// Треугольники, у которых есть укрытие.
    pub cover: Vec<u16>,
    /// Решётка для быстрого поиска: сколько клеток вдоль стороны, их размер, границы и треугольники каждой клетки.
    pub divisor: u32,
    pub step: [f32; 2],
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub cells: Vec<Vec<i16>>,
}

struct R<'a>(&'a [u8], usize);
impl R<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let b = self.0.get(self.1..self.1 + n).context(t!("навмеш обрывается"))?;
        self.1 += n;
        Ok(b)
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32at(self.take(4)?, 0))
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn u16(&mut self) -> Result<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn v3(&mut self) -> Result<[f32; 3]> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    /// Число элементов: каждый занимает не меньше `size` байт, иначе число испорчено.
    fn count(&mut self, size: usize) -> Result<usize> {
        let n = self.u32()? as usize;
        ensure!(n * size <= self.0.len() - self.1, tf!("в навмеше неверное число элементов: {n}"));
        Ok(n)
    }
}

impl Nav {
    /// `global` переводит номер записи плагина в общий.
    pub fn read(d: &[u8], global: &dyn Fn(u32) -> Option<Key>) -> Result<Nav> {
        let mut r = R(d, 0);
        let (version, crc, world) = (r.u32()?, r.u32()?, r.u32()?);
        let home = match global(world) {
            Some(w) => {
                let (y, x) = (r.u16()? as i16, r.u16()? as i16);
                Home::World(w, (x, y))
            }
            None => Home::Cell(global(r.u32()?)),
        };
        let verts = (0..r.count(12)?).map(|_| r.v3()).collect::<Result<Vec<_>>>()?;
        let tris = (0..r.count(16)?).map(|_| Ok(Tri { v: [r.u16()?, r.u16()?, r.u16()?], edge: [r.u16()? as i16, r.u16()? as i16, r.u16()? as i16], flags: r.u16()?, cover: r.u16()? })).collect::<Result<Vec<_>>>()?;
        let links = (0..r.count(10)?).map(|_| Ok(Link { kind: r.u32()?, mesh: global(r.u32()?), tri: r.u16()? as i16 })).collect::<Result<Vec<_>>>()?;
        let doors = (0..r.count(10)?).map(|_| Ok(Door { tri: r.u16()? as i16, crc: r.u32()?, door: global(r.u32()?) })).collect::<Result<Vec<_>>>()?;
        let cover = (0..r.count(2)?).map(|_| r.u16()).collect::<Result<Vec<_>>>()?;
        let divisor = r.u32()?;
        ensure!(divisor <= 255, tf!("в навмеше неверный размер решётки: {divisor}"));
        let step = [r.f32()?, r.f32()?];
        let (min, max) = (r.v3()?, r.v3()?);
        let cells = (0..divisor * divisor).map(|_| (0..r.count(2)?).map(|_| Ok(r.u16()? as i16)).collect()).collect::<Result<Vec<_>>>()?;
        ensure!(r.1 == d.len(), tf!("в навмеше лишние байты: {}", d.len() - r.1));
        Ok(Nav { version, crc, home, verts, tris, links, doors, cover, divisor, step, min, max, cells })
    }
    /// `local` переводит общий номер в номер плагина.
    pub fn write(&self, local: &mut dyn FnMut(Key) -> Result<u32>) -> Result<Vec<u8>> {
        let mut o = vec![];
        let mut form = |k: Option<Key>| k.map_or(Ok(0), &mut *local);
        let n = |o: &mut Vec<u8>, n: usize| o.extend((n as u32).to_le_bytes());
        o.extend([self.version, self.crc].iter().flat_map(|x| x.to_le_bytes()));
        match self.home {
            Home::World(w, (x, y)) => {
                o.extend(form(Some(w))?.to_le_bytes());
                o.extend([y, x].iter().flat_map(|v| v.to_le_bytes()));
            }
            Home::Cell(c) => {
                o.extend([0; 4]);
                o.extend(form(c)?.to_le_bytes());
            }
        }
        n(&mut o, self.verts.len());
        o.extend(self.verts.iter().flatten().flat_map(|x| x.to_le_bytes()));
        n(&mut o, self.tris.len());
        for t in &self.tris {
            o.extend(t.v.iter().flat_map(|x| x.to_le_bytes()));
            o.extend(t.edge.iter().flat_map(|x| x.to_le_bytes()));
            o.extend([t.flags, t.cover].iter().flat_map(|x| x.to_le_bytes()));
        }
        n(&mut o, self.links.len());
        for l in &self.links {
            o.extend(l.kind.to_le_bytes());
            o.extend(form(l.mesh)?.to_le_bytes());
            o.extend(l.tri.to_le_bytes());
        }
        n(&mut o, self.doors.len());
        for d in &self.doors {
            o.extend(d.tri.to_le_bytes());
            o.extend(d.crc.to_le_bytes());
            o.extend(form(d.door)?.to_le_bytes());
        }
        n(&mut o, self.cover.len());
        o.extend(self.cover.iter().flat_map(|x| x.to_le_bytes()));
        n(&mut o, self.divisor as usize);
        o.extend(self.step.iter().chain(&self.min).chain(&self.max).flat_map(|x| x.to_le_bytes()));
        for c in &self.cells {
            n(&mut o, c.len());
            o.extend(c.iter().flat_map(|x| x.to_le_bytes()));
        }
        Ok(o)
    }
    /// Все записи, на которые ссылается навмеш.
    pub fn keys(&self) -> Vec<Key> {
        let home = match self.home { Home::Cell(c) => c, Home::World(w, _) => Some(w) };
        home.into_iter().chain(self.links.iter().filter_map(|l| l.mesh)).chain(self.doors.iter().filter_map(|d| d.door)).collect()
    }
    /// Углы треугольника.
    pub fn corners(&self, t: usize) -> Option<[[f32; 3]; 3]> {
        let v = self.tris.get(t)?.v;
        Some([*self.verts.get(v[0] as usize)?, *self.verts.get(v[1] as usize)?, *self.verts.get(v[2] as usize)?])
    }
}

/// Навмеш на время правки: связи записаны у самих сторон, поэтому номера можно менять как угодно.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub verts: Vec<[f32; 3]>,
    pub faces: Vec<Face>,
    crc: u32,
    version: u32,
    pub(crate) home: Home,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Face {
    pub v: [u16; 3],
    /// Без битов `LINK`: они получаются из `out`.
    pub flags: u16,
    pub cover: u16,
    /// Переходы через стороны в другие навмеши или к другому месту этого же.
    pub out: [Option<Out>; 3],
    pub doors: Vec<Door>,
    /// Номер треугольника до правки.
    pub was: Option<u16>,
}
/// Куда ведёт сторона.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Out {
    pub kind: u32,
    pub mesh: Option<Key>,
    /// Номер треугольника; у перехода внутри этого же навмеша (`own`) — номер в черновике.
    pub tri: i16,
    pub own: bool,
}

/// Удвоенная площадь сверху: больше нуля — обход против часовой стрелки.
pub fn turn(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}
fn mix(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
}
/// Сторона без направления.
fn side(a: u16, b: u16) -> (u16, u16) {
    (a.min(b), a.max(b))
}
/// Делитель решётки по числу треугольников: так у всех 19 393 навмешей игры.
pub fn divisor(n: usize) -> u32 {
    if n <= 16 { 1 } else { (n as u32 / 50 + 2).min(12) }
}

impl Draft {
    pub fn new(home: Home) -> Draft {
        Draft { verts: vec![], faces: vec![], crc: CELL_CRC, version: 12, home }
    }
    /// `me` — ключ этого навмеша: по нему узнаются переходы внутри него же.
    pub fn of(n: &Nav, me: Key) -> Draft {
        let faces = n.tris.iter().enumerate().map(|(i, t)| Face {
            v: t.v,
            flags: t.flags & !7,
            cover: t.cover,
            out: std::array::from_fn(|e| (t.flags & flag::LINK[e] != 0).then(|| n.links.get(t.edge[e] as usize)).flatten().map(|l| Out { kind: l.kind, mesh: l.mesh, tri: l.tri, own: l.mesh == Some(me) })),
            doors: n.doors.iter().filter(|d| d.tri as usize == i).copied().collect(),
            was: Some(i as u16),
        }).collect();
        Draft { verts: n.verts.clone(), faces, crc: n.crc, version: n.version, home: n.home }
    }
    /// Тот же черновик в другой ячейке.
    pub(crate) fn at_home(mut self, home: Home) -> Draft {
        self.home = home;
        self
    }
    /// Чей это навмеш.
    pub fn home(&self) -> Home {
        self.home
    }
    /// Готовый навмеш и новые номера прежних треугольников.
    pub fn finish(&self, me: Key) -> (Nav, Vec<(u16, u16)>) {
        let (mut links, mut doors, mut cover) = (vec![], vec![], vec![]);
        let mut by: FxHashMap<(u16, u16), Vec<(usize, usize)>> = FxHashMap::default();
        for (i, f) in self.faces.iter().enumerate() {
            (0..3).for_each(|e| by.entry(side(f.v[e], f.v[(e + 1) % 3])).or_default().push((i, e)));
        }
        let tris: Vec<Tri> = self.faces.iter().enumerate().map(|(i, f)| {
            let mut t = Tri { v: f.v, edge: [-1; 3], flags: f.flags & !7, cover: f.cover };
            for e in 0..3 {
                let all = &by[&side(f.v[e], f.v[(e + 1) % 3])];
                if let Some(o) = f.out[e] {
                    t.flags |= flag::LINK[e];
                    t.edge[e] = links.len() as i16;
                    links.push(Link { kind: o.kind, mesh: if o.own { Some(me) } else { o.mesh }, tri: o.tri });
                } else if let Some(o) = all.iter().find(|o| o.0 != i).filter(|_| all.len() == 2) {
                    t.edge[e] = o.0 as i16;
                }
            }
            doors.extend(f.doors.iter().map(|d| Door { tri: i as i16, ..*d }));
            if f.cover != 0 {
                cover.push(i as u16);
            }
            t
        }).collect();
        let mut n = Nav { version: self.version, crc: self.crc, home: self.home, verts: self.verts.clone(), tris, links, doors, cover, divisor: 0, step: [0.0; 2], min: [0.0; 3], max: [0.0; 3], cells: vec![] };
        n.sort_into_cells();
        (n, self.faces.iter().enumerate().filter_map(|(i, f)| Some((f.was?, i as u16))).collect())
    }

    pub fn corners(&self, f: usize) -> [[f32; 3]; 3] {
        self.faces[f].v.map(|v| self.verts[v as usize])
    }
    pub fn middle(&self, f: usize) -> [f32; 3] {
        let c = self.corners(f);
        std::array::from_fn(|i| (c[0][i] + c[1][i] + c[2][i]) / 3.0)
    }
    /// Добавить точки и треугольники другого навмеша этой же ячейки. Возвращает, с какого треугольника они начинаются.
    pub fn absorb(&mut self, o: &Draft) -> Result<usize> {
        ensure!(self.verts.len() + o.verts.len() < 65_535 && self.faces.len() + o.faces.len() < 32_767, t!("вместе навмеши слишком большие"));
        let (v, f) = (self.verts.len() as u16, self.faces.len());
        self.verts.extend(&o.verts);
        self.faces.extend(o.faces.iter().map(|x| {
            let mut x = Face { v: x.v.map(|i| i + v), was: None, ..x.clone() };
            x.out.iter_mut().flatten().filter(|o| o.own).for_each(|o| o.tri += f as i16);
            x
        }));
        Ok(f)
    }
    /// Несвязанные части, от большей к меньшей.
    pub fn parts(&self) -> Vec<Vec<usize>> {
        let mut by: FxHashMap<(u16, u16), Vec<usize>> = FxHashMap::default();
        self.faces.iter().enumerate().for_each(|(i, f)| (0..3).for_each(|e| by.entry(side(f.v[e], f.v[(e + 1) % 3])).or_default().push(i)));
        let mut seen = vec![false; self.faces.len()];
        let mut v = vec![];
        for i in 0..self.faces.len() {
            if std::mem::replace(&mut seen[i], true) {
                continue;
            }
            let mut p = vec![i];
            let mut at = 0;
            while at < p.len() {
                let f = self.faces[p[at]].v;
                for e in 0..3 {
                    by[&side(f[e], f[(e + 1) % 3])].iter().for_each(|j| if !std::mem::replace(&mut seen[*j], true) { p.push(*j) });
                }
                at += 1;
            }
            p.sort_unstable();
            v.push(p);
        }
        v.sort_by_key(|p| std::cmp::Reverse(p.len()));
        v
    }
    /// Только эти треугольники, в этом порядке, со своими точками.
    fn only(&self, faces: &[usize]) -> Draft {
        let mut d = Draft { verts: vec![], faces: vec![], ..*self };
        let mut at: FxHashMap<u16, u16> = FxHashMap::default();
        for f in faces {
            let mut x = self.faces[*f].clone();
            for v in &mut x.v {
                let n = at.len() as u16;
                *v = *at.entry(*v).or_insert_with(|| {
                    d.verts.push(self.verts[*v as usize]);
                    n
                });
            }
            d.faces.push(x);
        }
        d
    }
    /// Разделить на части. `keys` — навмеши частей. Возвращает черновики и новое место каждого прежнего треугольника.
    pub(crate) fn divide(&self, parts: &[Vec<usize>], keys: &[Key]) -> (Vec<Draft>, FxHashMap<usize, (Key, i16)>) {
        let at: FxHashMap<usize, (Key, i16)> = parts.iter().zip(keys).flat_map(|(p, k)| p.iter().enumerate().map(move |(i, f)| (*f, (*k, i as i16)))).collect();
        let v = parts.iter().zip(keys).map(|(p, k)| {
            let mut d = self.only(p);
            for o in d.faces.iter_mut().flat_map(|f| f.out.iter_mut()).flatten().filter(|o| o.own) {
                let (m, t) = at[&(o.tri as usize)];
                *o = Out { kind: o.kind, mesh: Some(m), tri: t, own: m == *k };
            }
            d
        }).collect();
        (v, at)
    }
    /// Кто по другую сторону каждой стороны внутри этого навмеша. Сторона трёх и более треугольников соседей не даёт.
    pub(crate) fn beyond(&self) -> Vec<[Option<usize>; 3]> {
        let mut by: FxHashMap<(u16, u16), Vec<usize>> = FxHashMap::default();
        self.faces.iter().enumerate().for_each(|(i, f)| (0..3).for_each(|e| by.entry(side(f.v[e], f.v[(e + 1) % 3])).or_default().push(i)));
        self.faces.iter().enumerate().map(|(i, f)| std::array::from_fn(|e| {
            let all = &by[&side(f.v[e], f.v[(e + 1) % 3])];
            all.iter().copied().find(|j| *j != i).filter(|_| all.len() == 2 && f.out[e].is_none())
        })).collect()
    }
    /// Треугольник под точкой: из нескольких — ближайший по высоте.
    pub fn under(&self, p: [f32; 3]) -> Option<usize> {
        (0..self.faces.len()).filter_map(|i| Some((i, (height(self.corners(i), p)? - p[2]).abs()))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0)
    }
    /// Стороны, у которых есть только один треугольник: край навмеша.
    pub fn rim(&self) -> Vec<(usize, usize)> {
        let mut n: FxHashMap<(u16, u16), usize> = FxHashMap::default();
        self.faces.iter().for_each(|f| (0..3).for_each(|e| *n.entry(side(f.v[e], f.v[(e + 1) % 3])).or_default() += 1));
        self.faces.iter().enumerate().flat_map(|(i, f)| (0..3).map(move |e| (i, e, side(f.v[e], f.v[(e + 1) % 3])))).filter(|x| n[&x.2] == 1).map(|x| (x.0, x.1)).collect()
    }
    /// Треугольники, до которых можно дойти от этих по общим сторонам.
    pub fn connected(&self, from: &[usize]) -> Vec<usize> {
        let mut by: FxHashMap<(u16, u16), Vec<usize>> = FxHashMap::default();
        self.faces.iter().enumerate().for_each(|(i, f)| (0..3).for_each(|e| by.entry(side(f.v[e], f.v[(e + 1) % 3])).or_default().push(i)));
        let mut seen: FxHashSet<usize> = from.iter().copied().collect();
        let mut todo: Vec<usize> = from.to_vec();
        while let Some(i) = todo.pop() {
            let f = &self.faces[i];
            for e in 0..3 {
                by[&side(f.v[e], f.v[(e + 1) % 3])].iter().for_each(|j| if seen.insert(*j) { todo.push(*j) });
            }
        }
        let mut v: Vec<usize> = seen.into_iter().collect();
        v.sort_unstable();
        v
    }

    pub fn add_vertex(&mut self, p: [f32; 3]) -> Result<u16> {
        ensure!(self.verts.len() < 65_535, t!("в навмеше слишком много точек"));
        self.verts.push(p);
        Ok(self.verts.len() as u16 - 1)
    }
    pub fn add_face(&mut self, v: [u16; 3]) -> Result<usize> {
        ensure!(self.faces.len() < 32_767, t!("в навмеше не может быть больше 32 767 треугольников"));
        let p = v.map(|i| self.verts[i as usize]);
        let a = turn(p[0], p[1], p[2]);
        ensure!(a.abs() > 1.0, t!("точки лежат на одной линии: треугольника не получится"));
        // Лицом вверх, в каком бы порядке ни выбрали точки.
        let v = if a < 0.0 { [v[0], v[2], v[1]] } else { v };
        for e in 0..3 {
            let (a, b) = (v[e], v[(e + 1) % 3]);
            for f in &self.faces {
                ensure!((0..3).any(|i| !v.contains(&f.v[i])), t!("такой треугольник уже есть"));
                ensure!(!(0..3).any(|i| (f.v[i], f.v[(i + 1) % 3]) == (a, b)), t!("у этой стороны треугольник с этой же стороны уже есть"));
            }
        }
        self.faces.push(Face { v, flags: flag::FOUND, ..Default::default() });
        Ok(self.faces.len() - 1)
    }
    /// Место удалённого занимает последний: тогда меняется как можно меньше номеров, на которые ссылаются соседи.
    pub fn remove_faces(&mut self, gone: &[usize]) {
        let mut gone = gone.to_vec();
        gone.sort_unstable();
        gone.dedup();
        let loops = self.faces.iter().flat_map(|f| &f.out).flatten().any(|o| o.own);
        for i in gone.into_iter().rev() {
            let last = self.faces.len() - 1;
            self.faces.swap_remove(i);
            if !loops {
                continue;
            }
            for f in &mut self.faces {
                for o in &mut f.out {
                    match o {
                        Some(x) if x.own && x.tri as usize == i => *o = None,
                        Some(x) if x.own && x.tri as usize == last => x.tri = i as i16,
                        _ => {}
                    }
                }
            }
        }
        self.drop_loose();
    }
    /// Убрать точки, которых не касается ни один треугольник.
    fn drop_loose(&mut self) {
        let mut used = vec![false; self.verts.len()];
        self.faces.iter().for_each(|f| f.v.iter().for_each(|v| used[*v as usize] = true));
        // Кто куда переехал, запоминаем и правим треугольники один раз.
        let mut at: Vec<u16> = (0..self.verts.len()).map(|i| i as u16).collect();
        let mut who = at.clone();
        for i in (0..self.verts.len()).rev().filter(|i| !used[*i]) {
            self.verts.swap_remove(i);
            let moved = who.swap_remove(i);
            if i < who.len() { at[who[i] as usize] = i as u16 }
            let _ = moved;
        }
        self.faces.iter_mut().flat_map(|f| f.v.iter_mut()).for_each(|v| *v = at[*v as usize]);
    }
    pub fn remove_verts(&mut self, gone: &[u16]) {
        let f: Vec<usize> = (0..self.faces.len()).filter(|i| self.faces[*i].v.iter().any(|v| gone.contains(v))).collect();
        self.remove_faces(&f);
    }
    /// Слить точки в одну; она встаёт посередине. Треугольники, у которых сошлись углы, исчезают.
    pub fn weld(&mut self, v: &[u16]) -> Result<()> {
        ensure!(v.len() > 1, t!("чтобы слить, нужно хотя бы две точки"));
        let n = v.len() as f32;
        let mid = std::array::from_fn(|i| v.iter().map(|k| self.verts[*k as usize][i]).sum::<f32>() / n);
        self.verts[v[0] as usize] = mid;
        self.faces.iter_mut().flat_map(|f| f.v.iter_mut()).for_each(|x| if v.contains(x) { *x = v[0] });
        let bad: Vec<usize> = (0..self.faces.len()).filter(|i| { let f = self.faces[*i].v; f[0] == f[1] || f[1] == f[2] || f[2] == f[0] }).collect();
        self.remove_faces(&bad);
        Ok(())
    }
    /// Разрезать сторону посередине вместе с треугольниками по обе её стороны.
    pub fn split(&mut self, a: u16, b: u16) -> Result<u16> {
        let near: Vec<usize> = (0..self.faces.len()).filter(|i| self.faces[*i].v.contains(&a) && self.faces[*i].v.contains(&b)).collect();
        ensure!(!near.is_empty(), t!("между этими точками нет стороны"));
        let m = self.add_vertex(mix(self.verts[a as usize], self.verts[b as usize], 0.5))?;
        for i in near {
            let f = self.faces[i].clone();
            let e = (0..3).find(|e| side(f.v[*e], f.v[(e + 1) % 3]) == side(a, b)).unwrap();
            let (p, q, r) = (f.v[e], f.v[(e + 1) % 3], f.v[(e + 2) % 3]);
            // Первая половина остаётся на месте прежнего треугольника и сохраняет его дверь.
            self.faces[i] = Face { v: [p, m, r], out: [f.out[e], None, f.out[(e + 2) % 3]], ..f.clone() };
            self.faces.push(Face { v: [m, q, r], out: [None, f.out[(e + 1) % 3], None], doors: vec![], was: None, flags: f.flags & !flag::DOOR, cover: 0 });
        }
        Ok(m)
    }
    /// Провести диагональ четырёхугольника между другими его углами.
    pub fn flip(&mut self, a: u16, b: u16) -> Result<()> {
        let near: Vec<usize> = (0..self.faces.len()).filter(|i| self.faces[*i].v.contains(&a) && self.faces[*i].v.contains(&b)).collect();
        let [x, y] = near[..] else { anyhow::bail!(t!("повернуть можно только сторону между двумя треугольниками")) };
        let far = |i: usize| self.faces[i].v.into_iter().find(|v| *v != a && *v != b).unwrap();
        let (c, d) = (far(x), far(y));
        let p = |v: u16| self.verts[v as usize];
        // Из каждой половины берём свой угол прежней диагонали.
        let (one, two) = ([c, a, d], [d, b, c]);
        let k = [turn(p(one[0]), p(one[1]), p(one[2])), turn(p(two[0]), p(two[1]), p(two[2]))];
        ensure!(k[0] * k[1] > 0.0 && k[0].abs() > 1.0 && k[1].abs() > 1.0, t!("четырёхугольник вогнутый: вторая диагональ выходит за него"));
        let outs = |i: usize, s: &Self| (0..3).filter_map(|e| Some((side(s.faces[i].v[e], s.faces[i].v[(e + 1) % 3]), s.faces[i].out[e]?))).collect::<Vec<_>>();
        let out: Vec<_> = outs(x, self).into_iter().chain(outs(y, self)).collect();
        for (i, v) in [(x, one), (y, two)] {
            let v = if k[0] < 0.0 { [v[0], v[2], v[1]] } else { v };
            let f = &mut self.faces[i];
            f.v = v;
            f.cover = 0;
            f.out = std::array::from_fn(|e| out.iter().find(|o| o.0 == side(v[e], v[(e + 1) % 3])).map(|o| o.1));
        }
        Ok(())
    }
    /// Вытянуть сторону края: появляется четырёхугольник из двух треугольников. Возвращает новые точки.
    pub fn extrude(&mut self, a: u16, b: u16, by: [f32; 3]) -> Result<[u16; 2]> {
        let (f, e) = self.rim().into_iter().find(|(f, e)| side(self.faces[*f].v[*e], self.faces[*f].v[(e + 1) % 3]) == side(a, b)).context(t!("вытянуть можно только сторону на краю навмеша"))?;
        let (p, q) = (self.faces[f].v[e], self.faces[f].v[(e + 1) % 3]);
        let at = |v: u16| std::array::from_fn(|i| self.verts[v as usize][i] + by[i]);
        let (np, nq) = (at(p), at(q));
        ensure!(turn(self.verts[q as usize], self.verts[p as usize], np) > 1.0, t!("сторону можно вытянуть только наружу"));
        let (np, nq) = (self.add_vertex(np)?, self.add_vertex(nq)?);
        let r = self.add_face([q, p, np]).and_then(|_| self.add_face([q, np, nq]));
        if let Err(e) = r {
            // Лишнее не остаётся.
            self.faces.retain(|f| !f.v.contains(&np) && !f.v.contains(&nq));
            self.verts.truncate(np as usize);
            return Err(e);
        }
        Ok([np, nq])
    }
    pub fn set_flag(&mut self, faces: &[usize], bit: u16, on: bool) {
        faces.iter().for_each(|i| { let f = &mut self.faces[*i].flags; *f = if on { *f | bit } else { *f & !bit } });
    }
    /// Убрать переходы через стороны, которые больше не на краю: там уже есть свой сосед.
    pub fn drop_covered_links(&mut self) {
        let rim: FxHashSet<(usize, usize)> = self.rim().into_iter().collect();
        for i in 0..self.faces.len() {
            for e in 0..3 {
                if self.faces[i].out[e].is_some_and(|o| o.kind == 0) && !rim.contains(&(i, e)) {
                    self.faces[i].out[e] = None;
                }
            }
        }
    }
}

/// Высота треугольника в точке; `None` — точка мимо него.
pub fn height(c: [[f32; 3]; 3], p: [f32; 3]) -> Option<f32> {
    let all = turn(c[0], c[1], c[2]);
    if all.abs() < 1e-3 {
        return None;
    }
    let w = [turn(c[1], c[2], p) / all, turn(c[2], c[0], p) / all, turn(c[0], c[1], p) / all];
    // Допуск в тысячную доли: точка на общей стороне не должна провалиться между соседями.
    w.iter().all(|x| *x >= -1e-3).then(|| (0..3).map(|i| w[i] * c[i][2]).sum())
}

impl Nav {
    /// Границы и решётка для быстрого поиска.
    pub fn sort_into_cells(&mut self) {
        if self.verts.is_empty() {
            (self.divisor, self.step, self.min, self.max, self.cells) = (0, [0.0; 2], [0.0; 3], [0.0; 3], vec![]);
            return;
        }
        self.min = std::array::from_fn(|i| self.verts.iter().map(|v| v[i]).fold(f32::MAX, f32::min));
        self.max = std::array::from_fn(|i| self.verts.iter().map(|v| v[i]).fold(f32::MIN, f32::max));
        self.divisor = divisor(self.tris.len());
        let d = self.divisor as usize;
        self.step = std::array::from_fn(|i| (self.max[i] - self.min[i]) / d as f32);
        let mut cells = vec![vec![]; d * d];
        for t in 0..self.tris.len() {
            let Some(c) = self.corners(t) else { continue };
            // Треугольник записывается во все клетки, которых касается: лишняя запись безвредна, а без нужной игра его не найдёт.
            let range = |i: usize| {
                let (lo, hi) = (c.iter().map(|v| v[i]).fold(f32::MAX, f32::min), c.iter().map(|v| v[i]).fold(f32::MIN, f32::max));
                let k = |x: f32| if self.step[i] > 0.0 { (((x - self.min[i]) / self.step[i]).floor().max(0.0) as usize).min(d - 1) } else { 0 };
                (k(lo - 0.01), k(hi + 0.01))
            };
            let ((x0, x1), (y0, y1)) = (range(0), range(1));
            let s = turn(c[0], c[1], c[2]).signum();
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (a, b) = ([self.min[0] + x as f32 * self.step[0], self.min[1] + y as f32 * self.step[1]], [self.min[0] + (x + 1) as f32 * self.step[0], self.min[1] + (y + 1) as f32 * self.step[1]]);
                    let q = [[a[0], a[1], 0.0], [b[0], a[1], 0.0], [b[0], b[1], 0.0], [a[0], b[1], 0.0]];
                    if (0..3).all(|e| q.iter().any(|p| turn(c[e], c[(e + 1) % 3], *p) * s >= -1.0)) {
                        cells[y * d + x].push(t as i16);
                    }
                }
            }
        }
        self.cells = cells;
    }
    /// Треугольник под точкой по решётке — так его ищет игра.
    pub fn find(&self, p: [f32; 3]) -> Option<usize> {
        let d = self.divisor as usize;
        if d == 0 || (0..2).any(|i| p[i] < self.min[i] - 0.01 || p[i] > self.max[i] + 0.01) {
            return None;
        }
        let k = |i: usize| if self.step[i] > 0.0 { (((p[i] - self.min[i]) / self.step[i]).max(0.0) as usize).min(d - 1) } else { 0 };
        self.cells[k(1) * d + k(0)].iter().filter_map(|t| Some((*t as usize, (height(self.corners(*t as usize)?, p)? - p[2]).abs()))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0)
    }
    /// Соседние навмеши: через обычные стороны и с учётом спрыгиваний.
    pub fn neighbours(&self) -> Vec<Key> {
        let mut v: Vec<Key> = self.links.iter().filter_map(|l| l.mesh).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// Найти пары сторон на общей границе двух навмешей: (треугольник и сторона первого, то же у второго).
/// Стороны берутся с края и без переходов; каждая входит только в одну пару.
pub fn seams(a: &Draft, b: &Draft) -> Vec<((usize, usize), (usize, usize))> {
    /// Насколько стороны соседей могут расходиться: у 99% переходов игры концы ближе 52 единиц.
    const NEAR: f32 = 52.0;
    let free = |d: &Draft| -> Vec<(usize, usize, [f32; 3], [f32; 3])> {
        d.rim().into_iter().filter(|(f, e)| d.faces[*f].out[*e].is_none()).map(|(f, e)| (f, e, d.verts[d.faces[f].v[e] as usize], d.verts[d.faces[f].v[(e + 1) % 3] as usize])).collect()
    };
    let (x, y) = (free(a), free(b));
    let mut all = vec![];
    for (i, p) in x.iter().enumerate() {
        let d = [p.3[0] - p.2[0], p.3[1] - p.2[1]];
        let long = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if long < 1.0 {
            continue;
        }
        let u = d.map(|v| v / long);
        for (j, q) in y.iter().enumerate() {
            // Место точки вдоль стороны и поперёк неё.
            let on = |v: [f32; 3]| { let w = [v[0] - p.2[0], v[1] - p.2[1]]; (w[0] * u[0] + w[1] * u[1], w[0] * -u[1] + w[1] * u[0]) };
            // У соседа обход тот же, поэтому его сторона идёт навстречу.
            let (e, s) = (on(q.2), on(q.3));
            let (lo, hi) = (s.0.max(0.0), e.0.min(long));
            if e.0 <= s.0 || hi - lo < 1.0 || s.1.abs() > NEAR || e.1.abs() > NEAR {
                continue;
            }
            let (z, w) = (mix(p.2, p.3, (lo + hi) / 2.0 / long)[2], mix(q.3, q.2, ((lo + hi) / 2.0 - s.0) / (e.0 - s.0))[2]);
            if (z - w).abs() > NEAR {
                continue;
            }
            // Насколько стороны накрывают друг друга.
            all.push(((hi - lo) / long.max(e.0 - s.0) - (s.1.abs() + e.1.abs()) / 1000.0, i, j));
        }
    }
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut one, mut two) = (FxHashSet::default(), FxHashSet::default());
    all.into_iter().filter(|(_, i, j)| !one.contains(i) && !two.contains(j) && { one.insert(*i); two.insert(*j); true }).map(|(_, i, j)| ((x[i].0, x[i].1), (y[j].0, y[j].1))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    const ME: Key = 7;
    /// Полоса из `n` квадратов со стороной 100, начиная с `x`.
    fn strip(n: usize, x: f32) -> Draft {
        let mut d = Draft::new(Home::Cell(Some(1)));
        for i in 0..=n {
            d.add_vertex([x + i as f32 * 100.0, 0.0, 0.0]).unwrap();
            d.add_vertex([x + i as f32 * 100.0, 100.0, 0.0]).unwrap();
        }
        for i in 0..n as u16 {
            let v = i * 2;
            // Порядок точек нарочно разный: лицом вверх треугольник повернёт сам черновик.
            d.add_face([v, v + 1, v + 2]).unwrap();
            d.add_face([v + 1, v + 2, v + 3]).unwrap();
        }
        d
    }
    fn sound(d: &Draft) {
        for (i, f) in d.faces.iter().enumerate() {
            let c = d.corners(i);
            assert!(turn(c[0], c[1], c[2]) > 0.0, "треугольник {i} лицом вниз: {f:?}");
        }
        let (n, _) = d.finish(ME);
        for (i, t) in n.tris.iter().enumerate() {
            for e in 0..3 {
                if t.edge[e] >= 0 && t.flags & flag::LINK[e] == 0 {
                    let o = &n.tris[t.edge[e] as usize];
                    assert!((0..3).any(|j| o.edge[j] == i as i16), "сосед {i} о нём не знает");
                }
            }
        }
        let form = |k: Key| Ok(k as u32);
        let b = n.write(&mut { form }).unwrap();
        assert_eq!(Nav::read(&b, &|f| (f != 0).then_some(f as Key)).unwrap(), n);
    }

    #[test]
    fn triangles_know_their_neighbours() {
        let d = strip(3, 0.0);
        sound(&d);
        let (n, _) = d.finish(ME);
        assert_eq!((n.tris.len(), n.verts.len(), n.divisor, n.max), (6, 8, 1, [300.0, 100.0, 0.0]));
        assert_eq!(n.tris.iter().flat_map(|t| t.edge).filter(|e| *e < 0).count(), 8, "по краю восемь сторон");
        assert_eq!(d.rim().len(), 8);
        assert!(strip(1, 0.0).add_face([0, 1, 2]).is_err(), "второй такой же");
        let mut d = strip(1, 0.0);
        let v = d.add_vertex([50.0, 0.0, 0.0]).unwrap();
        assert!(d.add_face([0, v, 2]).is_err(), "на одной линии");
    }
    #[test]
    fn edits_keep_the_mesh_whole() {
        let mut d = strip(3, 0.0);
        let m = d.split(2, 3).unwrap();
        sound(&d);
        assert_eq!((d.faces.len(), d.verts[m as usize]), (8, [100.0, 50.0, 0.0]));
        let mut d = strip(1, 0.0);
        d.flip(1, 2).unwrap();
        sound(&d);
        assert!(d.faces.iter().all(|f| f.v.contains(&0) && f.v.contains(&3)));
        assert!(d.flip(0, 1).is_err());
        let [p, q] = d.extrude(2, 3, [80.0, 0.0, 10.0]).unwrap();
        sound(&d);
        assert_eq!((d.faces.len(), d.verts[p as usize][2], d.verts[q as usize][2]), (4, 10.0, 10.0));
        assert!(d.extrude(0, 1, [80.0, 0.0, 0.0]).is_err(), "внутрь навмеша");
        assert_eq!((d.faces.len(), d.verts.len()), (4, 6));
        d.weld(&[p, q]).unwrap();
        sound(&d);
        assert_eq!((d.faces.len(), d.verts.len()), (3, 5));
        d.remove_verts(&[0]);
        sound(&d);
        assert!(d.faces.len() == 1 && d.verts.len() == 3);
    }
    #[test]
    fn removing_changes_few_numbers() {
        let mut d = Draft::of(&strip(4, 0.0).finish(ME).0, ME);
        // Спрыгивание внутри навмеша: с последнего треугольника на второй.
        d.faces[7].out[1] = Some(Out { kind: 1, mesh: Some(ME), tri: 2, own: true });
        d.faces[2].out[0] = Some(Out { kind: 2, mesh: Some(ME), tri: 7, own: true });
        d.remove_faces(&[0]);
        let (n, map) = d.finish(ME);
        assert_eq!(map.iter().filter(|m| m.0 != m.1).collect::<Vec<_>>(), [&(7, 0)], "переехал только последний");
        assert_eq!(n.links.iter().map(|l| (l.kind, l.tri)).collect::<Vec<_>>(), [(1, 2), (2, 0)]);
        assert_eq!(n.verts.len(), 9, "точка удалённого угла исчезла");
    }
    #[test]
    fn neighbours_meet_at_the_border() {
        // Соседний навмеш разбит иначе, чуть сдвинут и чуть выше.
        let a = strip(2, 0.0);
        let mut b = strip(1, 203.0);
        b.verts.iter_mut().for_each(|v| v[2] = 5.0);
        let s = seams(&a, &b);
        assert_eq!(s.len(), 1);
        let ends = |d: &Draft, (f, e): (usize, usize)| [d.verts[d.faces[f].v[e] as usize][0], d.verts[d.faces[f].v[(e + 1) % 3] as usize][0]];
        assert_eq!((ends(&a, s[0].0), ends(&b, s[0].1)), ([200.0; 2], [203.0; 2]));
        // Половины стороны: в пару входит только одна.
        b.split(0, 1).unwrap();
        assert_eq!(seams(&a, &b).len(), 1);
        b.verts.iter_mut().for_each(|v| v[2] = 300.0);
        assert!(seams(&a, &b).is_empty(), "другой этаж");
    }
    #[test]
    fn a_point_finds_its_triangle_through_the_grid() {
        let mut d = strip(30, 0.0);
        d.verts.iter_mut().for_each(|v| v[2] = v[0] / 10.0);
        let (n, _) = d.finish(ME);
        assert_eq!(n.divisor, 3);
        for i in 0..n.tris.len() {
            let mid = d.middle(i);
            assert_eq!((n.find(mid), d.under(mid)), (Some(i), Some(i)));
        }
        assert_eq!((n.find([-5.0, 50.0, 0.0]), [16, 17, 49, 50, 499, 500, 3901].map(divisor)), (None, [1, 2, 2, 3, 11, 12, 12]));
    }
}
