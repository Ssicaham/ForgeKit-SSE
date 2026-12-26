//! Навмеш в плагине: правка вместе с соседями, дверями и общей картой `NAVI`.
//!
//! Правила сверены со всеми навмешами игры (`fk-audit ground … nav navi`): связь двух навмешей всегда взаимна; дверь
//! связана с треугольником, на котором появляется вошедший через неё; в карте место навмеша — среднее его точек, а
//! «предпочтительное» — доля таких треугольников; в ячейке один навмеш главный, остальные помечены островами.
use crate::nav::{flag, seams, Draft, Home, Nav, Out, DOOR_CRC};
use crate::place::Site;
use crate::plugin::{u32at, Rec, RecHeader, Sub, F_COMPRESSED, F_DELETED};
use crate::session::{key, key_plugin, Key, Session};
use crate::world::{CELL, TEMPORARY};
use anyhow::{bail, ensure, Context, Result};
use rustc_hash::{FxHashMap, FxHashSet};

/// Карта навмеша лежит в главном файле игры, каждый плагин дополняет её своими сведениями.
pub const NAVI: Key = 0x1_2FB4;
/// Глубина, на которой лежат ненужные чужие навмеши.
const DEEP: f32 = -30_000.0;
/// «Остров» — не главный навмеш ячейки.
const ISLAND: u32 = 0x20;
/// Дальше по высоте от места появления дверной треугольник не ищется.
const DOOR_REACH: f32 = 128.0;

/// Что сделала сборка границ и дверей.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Joined {
    /// Новых переходов между навмешами.
    pub links: usize,
    /// Убрано переходов, которые больше никуда не ведут.
    pub gone: usize,
    /// Двери: связанные заново и те, рядом с которыми навмеша нет.
    pub doors: usize,
    pub lost: usize,
    /// Отделено несвязанных кусков.
    pub split: usize,
}
pub use crate::navcheck::Flaw;
use crate::navcheck::Kind;

/// Сведения об одном навмеше в карте.
fn info(n: &Nav, me: Key, island: bool, local: &mut dyn FnMut(Key) -> Result<u32>) -> Result<Vec<u8>> {
    let mut o = local(me)?.to_le_bytes().to_vec();
    o.extend((if island { ISLAND } else { 0 }).to_le_bytes());
    let count = n.verts.len().max(1) as f32;
    // Складываем в удвоенной точности: у навмеша тысячи точек вдали от начала мира.
    let mid: [f32; 3] = std::array::from_fn(|i| (n.verts.iter().map(|v| v[i] as f64).sum::<f64>() / count as f64) as f32);
    let liked = |t: &crate::nav::Tri| t.flags & flag::PREFERRED != 0;
    let share = n.tris.iter().filter(|t| liked(t)).count() as f32 / n.tris.len().max(1) as f32;
    o.extend(mid.iter().chain([&share]).flat_map(|x| x.to_le_bytes()));
    let mut near: Vec<Key> = n.links.iter().filter_map(|l| l.mesh).filter(|m| *m != me).collect();
    near.sort_unstable();
    near.dedup();
    let mut path: Vec<Key> = n.tris.iter().filter(|t| liked(t)).flat_map(|t| (0..3).filter(|e| t.flags & flag::LINK[*e] != 0).filter_map(|e| n.links.get(t.edge[e] as usize)?.mesh)).filter(|m| *m != me).collect();
    path.sort_unstable();
    path.dedup();
    for v in [near, path] {
        o.extend((v.len() as u32).to_le_bytes());
        for m in v {
            o.extend(local(m)?.to_le_bytes());
        }
    }
    let doors: Vec<_> = n.doors.iter().filter_map(|d| Some((d.crc, d.door?))).collect();
    o.extend((doors.len() as u32).to_le_bytes());
    for (crc, d) in doors {
        o.extend(crc.to_le_bytes());
        o.extend(local(d)?.to_le_bytes());
    }
    o.push(island as u8);
    if island {
        // CK кладёт сюда упрощённую сетку. Полная описывает то же место, у части навмешей игры она такая же.
        o.extend(n.min.iter().chain(&n.max).flat_map(|x| x.to_le_bytes()));
        o.extend((n.tris.len() as u32).to_le_bytes());
        o.extend(n.tris.iter().flat_map(|t| t.v).flat_map(|v| v.to_le_bytes()));
        o.extend((n.verts.len() as u32).to_le_bytes());
        o.extend(n.verts.iter().flatten().flat_map(|x| x.to_le_bytes()));
    }
    o.extend(n.crc.to_le_bytes());
    match n.home {
        Home::World(w, (x, y)) => {
            o.extend(local(w)?.to_le_bytes());
            o.extend([y, x].iter().flat_map(|v| v.to_le_bytes()));
        }
        Home::Cell(c) => {
            o.extend([0; 4]);
            o.extend(c.map_or(Ok(0), local)?.to_le_bytes());
        }
    }
    Ok(o)
}
/// Места номеров записей в готовых путях карты и навмеши её указателя.
fn path_forms(d: &[u8]) -> Option<(Vec<usize>, Vec<u32>)> {
    let u = |o: usize| (o + 4 <= d.len()).then(|| u32at(d, o));
    let (mut at, mut o) = (vec![], 4);
    for _ in 0..u(0)? {
        let n = u(o)? as usize;
        at.extend((0..n).map(|i| o + 4 + i * 4));
        o += 4 + n * 4;
        u(o)?;
    }
    let n = u(o)? as usize;
    (o + 4 + n * 8 == d.len()).then_some(())?;
    let index: Vec<usize> = (0..n).map(|i| o + 4 + i * 8).collect();
    let forms = index.iter().map(|o| u32at(d, *o)).collect();
    at.extend(index);
    Some((at, forms))
}
/// Места номеров записей в сведениях о навмеше.
/// Какие навмеши карта называет главными: `true` — главный, `false` — остров.
fn mains(subs: &[Sub], global: impl Fn(u32) -> Option<Key>) -> FxHashMap<Key, bool> {
    subs.iter().filter(|x| x.sig == *b"NVMI" && x.data.len() > 28).filter_map(|x| {
        let d = &x.data;
        let mut o = 24;
        for wide in [4, 4, 8] {
            o += 4 + (*d.get(o..o + 4)?).iter().rev().fold(0usize, |a, b| a << 8 | *b as usize) * wide;
        }
        Some((global(u32at(d, 0))?, *d.get(o)? == 0))
    }).collect()
}
impl crate::session::Base {
    /// Главные навмеши по картам открытых плагинов. Карта игры велика, поэтому читается один раз.
    fn main_navs(&self) -> &FxHashMap<Key, bool> {
        self.mains.get_or_init(|| {
            let mut all = FxHashMap::default();
            for e in self.versions(NAVI) {
                if let Ok(v) = self.rec(e).subs() {
                    all.extend(mains(&v, |f| self.global(e.plugin, f)));
                }
            }
            all
        })
    }
}
fn info_forms(d: &[u8]) -> Option<Vec<usize>> {
    let u = |o: usize| (o + 4 <= d.len()).then(|| u32at(d, o) as usize);
    let (mut at, mut o) = (vec![0], 24);
    for wide in [4, 4, 8] {
        let n = u(o)?;
        at.extend((0..n).map(|i| o + 4 + i * wide + wide - 4));
        o += 4 + n * wide;
    }
    if *d.get(o)? != 0 {
        let t = u(o + 25)?;
        let v = u(o + 29 + t * 6)?;
        o += 32 + t * 6 + v * 12;
    }
    // Метка класса, мир и либо квадрат мира, либо ячейка.
    at.push(o + 5);
    if u(o + 5)? == 0 {
        at.push(o + 9);
    }
    (o + 13 == d.len()).then_some(at)
}

impl Session {
    pub fn nav(&self, k: Key) -> Result<Nav> {
        let p = self.versions(k).last().copied().context(t!("навмеш не найден"))?;
        let mut r = None;
        self.peek(k, &mut |s, d| {
            if s == *b"NVNM" {
                r = Some(Nav::read(d, &|f| self.global(p, f)));
            }
            r.is_none()
        });
        r.context(t!("в записи навмеша нет сетки"))?
    }
    pub fn draft(&self, k: Key) -> Result<Draft> {
        Ok(Draft::of(&self.nav(k)?, k))
    }
    /// Навмеши, которые есть в этом плагине: свои и изменённые им.
    pub fn navs_from(&self, plugin: &str) -> Vec<Key> {
        let Some(me) = self.base.plugins.iter().position(|p| p.name.eq_ignore_ascii_case(plugin)) else { return vec![] };
        let mut v: Vec<Key> = self.base.entries.iter().filter(|e| e.sig == *b"NAVM").map(|e| e.key).filter(|k| self.versions(*k).iter().any(|p| *p as usize == me)).collect();
        v.dedup();
        v
    }
    /// Навмеши ячейки, кроме удалённых и спрятанных под землю.
    pub fn navs_in(&self, cell: Key) -> Vec<Key> {
        self.navs_of(cell).into_iter().filter(|k| !self.nav_buried(*k)).collect()
    }
    fn navs_of(&self, cell: Key) -> Vec<Key> {
        self.children(cell).into_iter().filter(|k| self.sig_of(*k) == Some(*b"NAVM")).filter(|k| {
            let (mut deleted, mut any) = (false, false);
            self.peek(*k, &mut |s, _| { any |= s == *b"NVNM"; !any }).inspect(|h| deleted = h.1.flags & F_DELETED != 0);
            any && !deleted
        }).collect()
    }
    fn nav_home(&self, cell: Key) -> Home {
        match (self.world_of(cell), self.cell_at(cell).and_then(|c| c.0)) {
            (Some(w), Some((x, y))) => Home::World(w, (x as i16, y as i16)),
            _ => Home::Cell(Some(cell)),
        }
    }
    /// Пустой черновик навмеша этой ячейки.
    pub fn blank_nav(&self, cell: Key) -> Draft {
        Draft::new(self.nav_home(cell))
    }

    /// Записать правку навмеша. Соседи и двери, которые ссылались на изменившиеся треугольники, правятся вместе с ним.
    pub fn set_nav(&mut self, k: Key, d: &Draft, what: &str) -> Result<()> {
        self.txn(tf!("Навмеш: {what}"), None, |s| {
            if d.faces.is_empty() { s.drop_nav(k) } else { s.store_nav(k, d) }
        })
    }
    /// Одна правка сразу нескольких навмешей.
    pub fn edit_navs(&mut self, keys: &[Key], what: &str, mut f: impl FnMut(Key, &mut Draft) -> Result<()>) -> Result<()> {
        self.txn(tf!("Навмеш: {what}"), None, |s| {
            for &k in keys {
                // Правка прошлого могла сменить в этом номера переходов: берём его заново.
                let mut d = s.draft(k)?;
                f(k, &mut d)?;
                if d.faces.is_empty() { s.drop_nav(k)? } else { s.store_nav(k, &d)? }
            }
            Ok(())
        })
    }
    /// Связать две стороны переходом: `kinds` — вид перехода у первой и у второй.
    pub fn join_edges(&mut self, a: (Key, u16, u16), b: (Key, u16, u16), kinds: [u32; 2]) -> Result<()> {
        ensure!(a != b, t!("нужны две разные стороны"));
        self.txn(t!("Навмеш: связать стороны").into(), None, |s| {
            let (mut x, mut y) = (s.draft(a.0)?, s.draft(b.0)?);
            let find = |d: &Draft, (_, p, q): (Key, u16, u16)| {
                let all: Vec<(usize, usize)> = d.faces.iter().enumerate().flat_map(|(i, f)| (0..3).map(move |e| (i, e, f.v[e], f.v[(e + 1) % 3]))).filter(|t| (t.2, t.3) == (p, q) || (t.3, t.2) == (p, q)).map(|t| (t.0, t.1)).collect();
                ensure!(all.len() == 1, t!("связать можно только стороны на краю навмеша"));
                Ok(all[0])
            };
            let ((f, e), (g, h)) = (find(&x, a)?, find(&y, b)?);
            let own = a.0 == b.0;
            ensure!(!own || f != g, t!("это стороны одного треугольника"));
            let to = |kind, mesh, tri: usize| Some(Out { kind, mesh: Some(mesh), tri: tri as i16, own });
            x.faces[f].out[e] = to(kinds[0], b.0, g);
            if own {
                x.faces[g].out[h] = to(kinds[1], a.0, f);
            } else {
                y.faces[g].out[h] = to(kinds[1], a.0, f);
                // Сначала вторая: записывая первую, проверяем, что ей есть кому ответить.
                let n = y.finish(b.0).0;
                s.write_nav(b.0, &n)?;
            }
            s.store_nav(a.0, &x)?;
            s.map_navs(&[b.0])
        })
    }
    /// Влить навмеш `b` в `a`: оба из одной ячейки. Точки не сливаются. Возвращает, на сколько сдвинулись номера его
    /// точек и треугольников.
    pub fn merge_navs(&mut self, a: Key, b: Key) -> Result<(u16, usize)> {
        ensure!(a != b && self.parent(a).map(|p| p.0) == self.parent(b).map(|p| p.0), t!("слить можно только навмеши одной ячейки"));
        self.txn(t!("Навмеш: слить").into(), None, |s| {
            let (mut d, o) = (s.draft(a)?, s.draft(b)?);
            let v = d.verts.len() as u16;
            let f = d.absorb(&o)?;
            for (i, x) in d.faces.iter_mut().enumerate() {
                for l in x.out.iter_mut().flatten().filter(|l| !l.own) {
                    if l.mesh == Some(if i < f { b } else { a }) {
                        *l = Out { mesh: Some(a), own: true, tri: if i < f { l.tri + f as i16 } else { l.tri }, ..*l };
                    }
                }
            }
            // Соседи второго теперь связаны с первым.
            for m in s.nav(b)?.neighbours().into_iter().filter(|m| *m != a && *m != b) {
                let Ok(mut n) = s.draft(m) else { continue };
                n.faces.iter_mut().flat_map(|x| x.out.iter_mut()).flatten().filter(|l| l.mesh == Some(b)).for_each(|l| (l.mesh, l.tri) = (Some(a), l.tri + f as i16));
                let n = n.finish(m).0;
                s.write_nav(m, &n)?;
                s.map_navs(&[m])?;
            }
            let n = d.finish(a).0;
            s.write_nav(a, &n)?;
            for x in &n.doors {
                if let Some(r) = x.door { s.point_door(r, a, Some(x.tri))? }
            }
            s.drop_nav(b)?;
            s.map_navs(&[a])?;
            Ok((v, f))
        })
    }
    /// Каждый несвязанный кусок — отдельным навмешем, как это делает CK. Возвращает новые навмеши.
    fn split_nav(&mut self, k: Key) -> Result<Vec<Key>> {
        let d = self.draft(k)?;
        let parts = d.parts();
        if parts.len() < 2 {
            return Ok(vec![]);
        }
        self.split_by(k, &d, &parts)
    }
    /// Разложить навмеш по нескольким записям: первая часть остаётся в прежней.
    pub(crate) fn split_by(&mut self, k: Key, d: &Draft, parts: &[Vec<usize>]) -> Result<Vec<Key>> {
        let (cell, _) = self.parent(k).context(t!("у навмеша нет ячейки"))?;
        let mut keys = vec![k];
        for _ in 1..parts.len() {
            let id = self.alloc_id()?;
            let n = key(self.active.idx, id);
            self.set_parent(n, Some((cell, TEMPORARY)));
            let h = RecHeader { sig: *b"NAVM", flags: F_COMPRESSED, form_id: self.local(n).unwrap(), vcs: 0, version: 44, unk: 0 };
            self.put(n, Some(Rec { h, payload: Default::default() }.with_subs(&[])));
            keys.push(n);
        }
        let near = self.nav(k)?.neighbours();
        let (all, at) = d.divide(parts, &keys);
        for m in near.into_iter().filter(|m| *m != k) {
            let Ok(mut n) = self.draft(m) else { continue };
            for l in n.faces.iter_mut().flat_map(|x| x.out.iter_mut()).flatten().filter(|l| l.mesh == Some(k)) {
                if let Some((m, t)) = at.get(&(l.tri as usize)) {
                    (l.mesh, l.tri) = (Some(*m), *t);
                }
            }
            let n = n.finish(m).0;
            self.write_nav(m, &n)?;
            self.map_navs(&[m])?;
        }
        for (k, d) in keys.iter().zip(&all) {
            let n = d.finish(*k).0;
            self.write_nav(*k, &n)?;
            for x in &n.doors {
                if let Some(r) = x.door { self.point_door(r, *k, Some(x.tri))? }
            }
        }
        self.map_navs(&keys)?;
        Ok(keys.split_off(1))
    }

    /// Новый навмеш ячейки или квадрата мира.
    pub fn create_nav(&mut self, to: Site, d: &Draft) -> Result<Key> {
        ensure!(!d.faces.is_empty(), t!("в навмеше нет ни одного треугольника"));
        self.txn(t!("Навмеш: создать").into(), None, |s| {
            let at = d.middle(0);
            let (cell, _) = s.owner_for(to, &crate::world::Spot { pos: at, ..Default::default() }, false)?;
            let mut d = d.clone();
            d.home = s.nav_home(cell);
            s.new_nav(cell, &d)
        })
    }
    /// Записать навмеш в только что созданную запись: соседи с нею ещё не связаны.
    pub(crate) fn write_new_nav(&mut self, k: Key, d: &Draft) -> Result<()> {
        let n = d.finish(k).0;
        self.write_nav(k, &n)?;
        for x in &n.doors {
            if let Some(r) = x.door { self.point_door(r, k, Some(x.tri))? }
        }
        self.map_navs(&[k])
    }
    fn new_nav(&mut self, cell: Key, d: &Draft) -> Result<Key> {
        let k = self.blank_navm(cell)?;
        self.store_nav(k, d)?;
        Ok(k)
    }
    pub(crate) fn blank_navm(&mut self, cell: Key) -> Result<Key> {
        let id = self.alloc_id()?;
        let k = key(self.active.idx, id);
        self.set_parent(k, Some((cell, TEMPORARY)));
        let h = RecHeader { sig: *b"NAVM", flags: F_COMPRESSED, form_id: self.local(k).unwrap(), vcs: 0, version: 44, unk: 0 };
        self.put(k, Some(Rec { h, payload: Default::default() }.with_subs(&[])));
        Ok(k)
    }
    pub fn erase_nav(&mut self, k: Key) -> Result<()> {
        self.txn(t!("Навмеш: удалить").into(), None, |s| s.drop_nav(k))
    }
    /// Свой навмеш исчезает. Чужой удалить нельзя без вреда: он помечается удалённым, как это делает CK.
    pub(crate) fn drop_nav(&mut self, k: Key) -> Result<()> {
        let old = self.nav(k)?;
        self.fix_neighbours(k, &old, None, &[])?;
        for d in old.doors.iter().filter_map(|d| d.door) {
            self.point_door(d, k, None)?;
        }
        if key_plugin(k) == self.active.idx {
            self.put(k, None);
            self.set_parent(k, None);
        } else if self.rules.bury {
            return self.bury_nav(k);
        } else {
            let mut r = (*self.grab(k)?).clone().with_subs(&[]);
            r.h.flags = r.h.flags & !F_COMPRESSED | F_DELETED;
            self.put(k, Some(r));
        }
        self.map_navs(&[k])
    }
    /// Чужой навмеш, который больше не нужен: крошечный треугольник глубоко под ячейкой. Навмеш с меткой «удалён» может
    /// уронить игру, если на него кто-то ссылается, а такой безвреден.
    fn bury_nav(&mut self, k: Key) -> Result<()> {
        let (cell, _) = self.parent(k).context(t!("у навмеша нет ячейки"))?;
        let mut d = self.blank_nav(cell);
        let (x, y) = match d.home { Home::World(_, g) => (g.0 as f32 * CELL + CELL / 2.0, g.1 as f32 * CELL + CELL / 2.0), Home::Cell(_) => (0.0, 0.0) };
        for p in [[0.0, 0.0], [32.0, 0.0], [0.0, 32.0]] {
            d.add_vertex([x + p[0], y + p[1], DEEP])?;
        }
        d.add_face([0, 1, 2])?;
        let n = d.finish(k).0;
        self.write_nav(k, &n)?;
        self.map_navs(&[k])
    }
    /// Спрятан ли навмеш под землю.
    pub fn nav_buried(&self, k: Key) -> bool {
        let mut small = false;
        self.peek(k, &mut |s, d| {
            small |= s == *b"NVNM" && d.len() < 256;
            s != *b"NVNM"
        });
        // Разбирать целиком стоит только крошечные.
        small && self.nav(k).is_ok_and(|n| n.tris.len() == 1 && n.max[2] <= DEEP + 1.0)
    }
    /// Заменить все навмеши ячейки одним новым. Записи переиспользуются: на прежние ссылаются соседи, двери и карта.
    pub fn replace_navs(&mut self, cell: Key, d: &Draft) -> Result<(Key, Joined)> {
        self.txn(t!("Навмеш: построить заново").into(), None, |s| {
            let main = s.renew_nav(cell, d)?;
            let j = s.join_in(&[cell])?;
            Ok((main, j))
        })
    }
    /// Один навмеш вместо всех прежних; с соседями он ещё не связан.
    pub(crate) fn renew_nav(&mut self, cell: Key, d: &Draft) -> Result<Key> {
        ensure!(!d.faces.is_empty(), t!("в навмеше нет ни одного треугольника"));
        let s = self;
        {
            let mut old: Vec<(usize, Key)> = s.navs_of(cell).into_iter().filter_map(|k| Some((s.nav(k).ok()?.tris.len(), k))).collect();
            old.sort_by_key(|x| (std::cmp::Reverse(x.0), x.1));
            let mut d = d.clone();
            d.home = s.nav_home(cell);
            let main = match old.first() {
                Some((_, k)) => {
                    for (_, k) in &old[1..] {
                        // Чужие навмеши прячутся всегда, что бы ни стояло в настройках: метка «удалён» здесь опасна.
                        let was = std::mem::replace(&mut s.rules.bury, true);
                        let r = s.drop_nav(*k);
                        s.rules.bury = was;
                        r?;
                    }
                    s.store_nav(*k, &d)?;
                    *k
                }
                None => s.new_nav(cell, &d)?,
            };
            Ok(main)
        }
    }
    /// Где в этой ячейке появляются те, кто вошёл через двери.
    pub fn arrivals(&self, cell: Key) -> Vec<[f32; 3]> {
        self.doors_of(cell).into_iter().filter_map(|k| Some(self.placed(self.placed(k)?.door?.0)?.door?.1.pos)).collect()
    }
    /// Навмеши соседних внешних ячеек.
    pub fn navs_around(&self, cell: Key) -> Vec<Key> {
        let (Some(w), Some((x, y))) = (self.world_of(cell), self.cell_at(cell).and_then(|c| c.0)) else { return vec![] };
        [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)].into_iter().filter_map(|g| self.grid_cell(w, g)).flat_map(|c| self.navs_in(c)).collect()
    }
    fn write_nav(&mut self, k: Key, n: &Nav) -> Result<()> {
        ensure!(n.verts.iter().flatten().all(|x| x.is_finite()), t!("у точки навмеша нет места"));
        let r = (*self.grab(k)?).clone();
        self.master_all(n.keys())?;
        let b = n.write(&mut |g| self.local_or_add(g))?;
        // Добавление мастера могло сменить номера: берём запись заново.
        let mut subs = self.active.records[&k].subs()?;
        match subs.iter_mut().find(|x| x.sig == *b"NVNM") {
            Some(x) => x.data = b,
            None => subs.insert(subs.iter().take_while(|x| x.sig == *b"EDID").count(), Sub::new(b"NVNM", b)),
        }
        let mut new = self.active.records[&k].with_subs(&subs);
        new.h.flags = r.h.flags & !F_DELETED;
        self.put(k, Some(new));
        Ok(())
    }
    pub(crate) fn store_nav(&mut self, k: Key, d: &Draft) -> Result<()> {
        let old = self.nav(k).ok();
        let (n, map) = d.finish(k);
        self.write_nav(k, &n)?;
        if let Some(old) = old {
            self.fix_neighbours(k, &old, Some(&n), &map)?;
            for d in old.doors.iter().filter_map(|d| d.door).filter(|d| !n.doors.iter().any(|x| x.door == Some(*d))) {
                self.point_door(d, k, None)?;
            }
        }
        for d in &n.doors {
            if let Some(r) = d.door {
                self.point_door(r, k, Some(d.tri))?;
            }
        }
        self.map_navs(&[k])
    }
    /// Соседи ссылаются на треугольники по номерам: номера меняются, исчезнувшие переходы убираются с обеих сторон.
    fn fix_neighbours(&mut self, k: Key, old: &Nav, new: Option<&Nav>, map: &[(u16, u16)]) -> Result<()> {
        let map: FxHashMap<u16, u16> = map.iter().copied().collect();
        let mut near = old.neighbours();
        near.extend(new.iter().flat_map(|n| n.neighbours()));
        near.sort_unstable();
        near.dedup();
        for m in near.into_iter().filter(|m| *m != k) {
            let Ok(mut d) = self.draft(m) else { continue };
            let mut changed = false;
            for i in 0..d.faces.len() {
                for e in 0..3 {
                    let Some(o) = d.faces[i].out[e].filter(|o| o.mesh == Some(k)) else { continue };
                    // Ссылка на треугольник, который этой же правкой уже переписан, остаётся: у неё есть ответная.
                    let answers = |t: i16| new.and_then(|n| Some((n, n.tris.get(t as usize)?))).is_some_and(|(n, t)| (0..3).any(|j| t.flags & flag::LINK[j] != 0 && n.links.get(t.edge[j] as usize).is_some_and(|l| l.mesh == Some(m) && l.tri as usize == i)));
                    let to = map.get(&(o.tri as u16)).map(|t| *t as i16).filter(|t| answers(*t));
                    let now = to.map(|tri| Out { tri, ..o });
                    if now != d.faces[i].out[e] {
                        d.faces[i].out[e] = now;
                        changed = true;
                    }
                }
            }
            if changed {
                let n = d.finish(m).0;
                self.write_nav(m, &n)?;
                self.map_navs(&[m])?;
            }
        }
        Ok(())
    }
    /// Записать двери её треугольник; `None` — убрать связь с навмешем `k`.
    fn point_door(&mut self, door: Key, k: Key, tri: Option<i16>) -> Result<()> {
        let Some(p) = self.versions(door).last().copied() else { return Ok(()) };
        let mut now = None;
        self.peek(door, &mut |s, d| {
            if s == *b"XNDP" && d.len() >= 6 {
                now = Some((self.global(p, u32at(d, 0)), i16::from_le_bytes([d[4], d[5]])));
            }
            true
        });
        if match tri { Some(t) => now == Some((Some(k), t)), None => now.is_none_or(|n| n.0 != Some(k)) } {
            return Ok(());
        }
        self.grab(door)?;
        let link = match tri {
            Some(t) => Some([&self.local_or_add(k)?.to_le_bytes()[..], &t.to_le_bytes(), &[0, 0]].concat()),
            None => None,
        };
        let r = self.active.records[&door].clone();
        let mut subs = r.subs()?;
        subs.retain(|x| x.sig != *b"XNDP");
        if let Some(b) = link {
            // Как в файлах игры: сразу после места, куда ведёт дверь.
            let i = subs.iter().position(|x| x.sig == *b"XTEL").map_or_else(|| subs.iter().position(|x| x.sig == *b"DATA").unwrap_or(subs.len()), |i| i + 1);
            subs.insert(i, Sub::new(b"XNDP", b));
        }
        self.put(door, Some(r.with_subs(&subs)));
        Ok(())
    }

    /// Место, где появляется тот, кто вошёл через парную дверь, и ячейка, в которой оно находится.
    pub(crate) fn door_landing(&self, door: Key) -> Option<(Key, [f32; 3])> {
        let p = self.placed(door)?;
        let at = self.placed(p.door?.0)?.door.filter(|d| d.0 == door)?.1;
        let cell = match self.world_of(p.cell) {
            Some(w) => self.grid_cell(w, at.grid())?,
            None => p.cell,
        };
        Some((cell, at.pos))
    }
    /// Связать дверь с треугольником, на котором появляется вошедший. `false` — навмеша там нет.
    pub(crate) fn tie_door(&mut self, door: Key) -> Result<bool> {
        let best = self.door_landing(door).and_then(|(cell, at)| {
            self.navs_in(cell).into_iter().filter_map(|k| {
                let d = self.draft(k).ok()?;
                let t = d.under(at)?;
                Some(((crate::nav::height(d.corners(t), at)? - at[2]).abs(), k, t))
            }).filter(|x| x.0 <= DOOR_REACH).min_by(|a, b| a.0.total_cmp(&b.0))
        });
        // Прежний навмеш о двери забывает.
        let mut was = None;
        if let Some(p) = self.versions(door).last().copied() {
            self.peek(door, &mut |s, d| {
                if s == *b"XNDP" && d.len() >= 6 {
                    was = self.global(p, u32at(d, 0)).map(|n| (n, i16::from_le_bytes([d[4], d[5]])));
                }
                was.is_none()
            });
        }
        let new = best.map(|b| (b.1, b.2 as i16));
        // Дверь уже на своём треугольнике, и навмеш о ней помнит.
        if new.is_some() && was == new && self.nav(new.unwrap().0).is_ok_and(|n| n.doors.iter().any(|d| d.door == Some(door) && d.tri == new.unwrap().1)) {
            return Ok(true);
        }
        let mut touched: Vec<Key> = was.map(|w| w.0).into_iter().chain(new.map(|n| n.0)).collect();
        touched.dedup();
        for k in touched {
            let Ok(mut d) = self.draft(k) else { continue };
            for f in &mut d.faces {
                if f.doors.iter().any(|x| x.door == Some(door)) {
                    f.doors.retain(|x| x.door != Some(door));
                    if f.doors.is_empty() {
                        f.flags &= !flag::DOOR;
                    }
                }
            }
            if let Some((_, t)) = new.filter(|n| n.0 == k) {
                let f = &mut d.faces[t as usize];
                f.flags |= flag::DOOR;
                f.doors.push(crate::nav::Door { tri: t, crc: DOOR_CRC, door: Some(door) });
            }
            self.store_nav(k, &d)?;
        }
        if new.is_none() {
            if let Some((k, _)) = was {
                self.point_door(door, k, None)?;
            }
        }
        Ok(new.is_some())
    }

    /// Навмеш забывает о двери, которую сейчас уберут.
    pub(crate) fn forget_door(&mut self, door: Key) -> Result<()> {
        let mut at = None;
        if let Some(p) = self.versions(door).last().copied() {
            self.peek(door, &mut |s, d| {
                if s == *b"XNDP" && d.len() >= 6 {
                    at = self.global(p, u32at(d, 0));
                }
                at.is_none()
            });
        }
        let Some(k) = at else { return Ok(()) };
        let Ok(mut d) = self.draft(k) else { return Ok(()) };
        for f in d.faces.iter_mut().filter(|f| f.doors.iter().any(|x| x.door == Some(door))) {
            f.doors.retain(|x| x.door != Some(door));
            if f.doors.is_empty() {
                f.flags &= !flag::DOOR;
            }
        }
        self.store_nav(k, &d)
    }

    /// «Finalize» из CK: сшить границы навмешей этих ячеек с соседями и связать двери.
    pub fn join_navs(&mut self, cells: &[Key]) -> Result<Joined> {
        self.txn(t!("Навмеш: связать границы и двери").into(), None, |s| s.join_in(cells))
    }
    /// То же для многих ячеек: работа идёт кусками, чтобы навмеши всего мира не лежали в памяти разом. Соседи куска
    /// участвуют в нём сами, поэтому границы между кусками связываются тоже.
    pub(crate) fn join_wide(&mut self, cells: &[Key], tick: &mut dyn FnMut(usize) -> bool) -> Result<Joined> {
        let mut at: Vec<(Option<Key>, Option<(i32, i32)>, Key)> = cells.iter().map(|c| (self.world_of(*c), self.cell_at(*c).and_then(|x| x.0).map(|g| (g.1.div_euclid(8) * 10_000 + g.0.div_euclid(8), g.1 * 10_000 + g.0)), *c)).collect();
        at.sort_unstable();
        let doors = self.door_table(cells);
        let mut all = Joined::default();
        for (i, part) in at.chunks(64).enumerate() {
            if !tick(i * 64) { bail!(t!("Остановлено")) }
            let j = self.join_with(&part.iter().map(|x| x.2).collect::<Vec<_>>(), &doors)?;
            (all.links, all.gone, all.doors, all.lost, all.split) = (all.links + j.links, all.gone + j.gone, all.doors + j.doors, all.lost + j.lost, all.split + j.split);
        }
        Ok(all)
    }
    /// Двери с переходом по ячейкам, в которые они выходят. Постоянные объекты мира читаются один раз.
    fn door_table(&self, cells: &[Key]) -> FxHashMap<Key, Vec<Key>> {
        let mut homes: FxHashMap<Key, FxHashMap<(i32, i32), Vec<Key>>> = FxHashMap::default();
        for w in cells.iter().filter_map(|c| self.world_of(*c)) {
            homes.entry(w).or_insert_with(|| {
                let mut m: FxHashMap<(i32, i32), Vec<Key>> = FxHashMap::default();
                for p in self.home_cell(w).map(|h| self.placed_in(h)).unwrap_or_default() {
                    if p.door.is_some() && !p.deleted() { m.entry(p.spot.grid()).or_default().push(p.key) }
                }
                m
            });
        }
        cells.iter().map(|c| {
            let mut v: Vec<Key> = self.placed_in(*c).into_iter().filter(|p| p.door.is_some() && !p.deleted()).map(|p| p.key).collect();
            if let (Some(w), Some(g)) = (self.world_of(*c), self.cell_at(*c).and_then(|x| x.0)) { v.extend(homes[&w].get(&g).into_iter().flatten()) }
            (*c, v)
        }).collect()
    }
    pub(crate) fn join_in(&mut self, cells: &[Key]) -> Result<Joined> {
        let doors = cells.iter().map(|c| (*c, self.doors_of(*c))).collect();
        self.join_with(cells, &doors)
    }
    fn join_with(&mut self, cells: &[Key], doors: &FxHashMap<Key, Vec<Key>>) -> Result<Joined> {
        let s = self;
        let mut done = Joined::default();
        for k in cells.iter().flat_map(|c| s.navs_in(*c)).collect::<Vec<_>>() {
            done.split += s.split_nav(k)?.len();
        }
        let mut meshes: Vec<Key> = cells.iter().flat_map(|c| s.navs_in(*c)).collect();
        meshes.sort_unstable();
        meshes.dedup();
        // Соседние ячейки и другие навмеши этой же.
        let mut pairs: FxHashSet<(Key, Key)> = FxHashSet::default();
        for c in cells {
            let own = s.navs_in(*c);
            let mut near = own.clone();
            if let (Some(w), Some((x, y))) = (s.world_of(*c), s.cell_at(*c).and_then(|c| c.0)) {
                for g in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                    near.extend(s.grid_cell(w, g).map(|n| s.navs_in(n)).unwrap_or_default());
                }
            }
            pairs.extend(own.iter().flat_map(|a| near.iter().filter(move |b| *b != a).map(move |b| (*a.min(b), *a.max(b)))));
        }
        let mut all: FxHashMap<Key, Draft> = FxHashMap::default();
        for (a, b) in &pairs {
            for k in [a, b] {
                if let (false, Ok(d)) = (all.contains_key(k), s.draft(*k)) {
                    all.insert(*k, d);
                }
            }
        }
        for k in &meshes {
            if let (false, Ok(d)) = (all.contains_key(k), s.draft(*k)) {
                all.insert(*k, d);
            }
        }
        let before = all.clone();
        // Переходы, на которые та сторона не отвечает.
        for k in &meshes {
            let Some(d) = all.get(k) else { continue };
            let dead: Vec<(usize, usize)> = (0..d.faces.len()).flat_map(|i| (0..3).map(move |e| (i, e))).filter(|(i, e)| {
                d.faces[*i].out[*e].is_some_and(|o| {
                    if o.own { return o.tri as usize >= d.faces.len() }
                    let Some(m) = o.mesh else { return true };
                    let far = all.get(&m).cloned().or_else(|| s.draft(m).ok());
                    !far.is_some_and(|f| f.faces.get(o.tri as usize).is_some_and(|f| f.out.iter().flatten().any(|b| b.mesh == Some(*k) && b.tri as usize == *i)))
                })
            }).collect();
            done.gone += dead.len();
            let d = all.get_mut(k).unwrap();
            dead.iter().for_each(|(i, e)| d.faces[*i].out[*e] = None);
            d.drop_covered_links();
        }
        let mut order: Vec<_> = pairs.into_iter().collect();
        order.sort_unstable();
        for (a, b) in order {
            let (Some(x), Some(y)) = (all.get(&a), all.get(&b)) else { continue };
            for ((f, e), (g, h)) in seams(x, y) {
                all.get_mut(&a).unwrap().faces[f].out[e] = Some(Out { kind: 0, mesh: Some(b), tri: g as i16, own: false });
                all.get_mut(&b).unwrap().faces[g].out[h] = Some(Out { kind: 0, mesh: Some(a), tri: f as i16, own: false });
                done.links += 1;
            }
        }
        // Номера треугольников не менялись, поэтому соседей можно просто записать.
        let mut changed: Vec<Key> = all.iter().filter(|(k, d)| before.get(k) != Some(d)).map(|x| *x.0).collect();
        changed.sort_unstable();
        for k in &changed {
            let n = all[k].finish(*k).0;
            s.write_nav(*k, &n)?;
        }
        s.map_navs(&changed)?;
        for c in cells {
            for d in doors.get(c).into_iter().flatten().copied() {
                if s.tie_door(d)? { done.doors += 1 } else { done.lost += 1 }
            }
        }
        Ok(done)
    }
    /// Двери с переходом, которые выходят в эту ячейку.
    pub(crate) fn doors_of(&self, cell: Key) -> Vec<Key> {
        let home = self.world_of(cell).and_then(|w| self.home_cell(w));
        let grid = self.cell_at(cell).and_then(|c| c.0);
        self.placed_in(cell).into_iter().chain(home.into_iter().flat_map(|h| self.placed_in(h)).filter(|p| Some(p.spot.grid()) == grid)).filter(|p| p.door.is_some() && !p.deleted()).map(|p| p.key).collect()
    }

    /// Обновить карту навмеша: сведения об изменённых навмешах активного плагина.
    fn map_navs(&mut self, keys: &[Key]) -> Result<()> {
        if let Some(q) = &mut self.nav_later {
            q.extend(keys);
            return Ok(());
        }
        self.map_now(keys)
    }
    /// Большая правка: карта одна на весь плагин, и переписывать её после каждого навмеша незачем.
    pub(crate) fn nav_batch<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.nav_later.is_some() { return f(self) }
        self.nav_later = Some(Default::default());
        let r = f(self);
        let mut keys: Vec<Key> = self.nav_later.take().unwrap_or_default().into_iter().collect();
        let v = r?;
        keys.sort_unstable();
        self.map_now(&keys)?;
        Ok(v)
    }
    fn map_now(&mut self, keys: &[Key]) -> Result<()> {
        if !self.exists(NAVI) || keys.is_empty() {
            return Ok(());
        }
        if !self.active.records.contains_key(&NAVI) {
            self.start_map()?;
        }
        let near: Vec<Key> = keys.iter().filter_map(|k| self.nav(*k).ok()).flat_map(|n| n.keys()).chain(keys.iter().copied()).collect();
        self.master_all(near)?;
        let mut new: Vec<(Key, Option<Vec<u8>>)> = vec![];
        let own = self.active.records.get(&NAVI).and_then(|r| r.subs().ok()).map(|v| mains(&v, |f| self.global(self.active.idx, f))).unwrap_or_default();
        for &k in keys {
            let n = self.nav(k).ok().filter(|_| self.active.records.get(&k).is_some_and(|r| r.h.flags & F_DELETED == 0));
            let b = match n {
                Some(n) => {
                    let island = self.parent(k).is_some_and(|p| self.main_nav(p.0, &own) != Some(k));
                    Some(info(&n, k, island, &mut |g| self.local_or_add(g))?)
                }
                None => None,
            };
            new.push((k, b));
        }
        let r = self.active.records[&NAVI].clone();
        let mut subs = r.subs()?;
        let mut new: FxHashMap<Key, Option<Vec<u8>>> = new.into_iter().collect();
        // Прежние сведения заменяются на своих местах, новые встают после них.
        subs = subs.into_iter().filter_map(|mut x| {
            let k = (x.sig == *b"NVMI" && x.data.len() >= 4).then(|| self.global(self.active.idx, u32at(&x.data, 0))).flatten();
            match k.and_then(|k| new.remove(&k)) {
                Some(b) => b.map(|b| { x.data = b; x }),
                None => Some(x),
            }
        }).collect();
        let i = subs.iter().rposition(|x| matches!(&x.sig, b"NVMI" | b"NVER" | b"EDID")).map_or(0, |i| i + 1);
        subs.splice(i..i, keys.iter().filter_map(|k| new.remove(k).flatten()).map(|b| Sub::new(b"NVMI", b)));
        self.put(NAVI, Some(r.with_subs(&subs)));
        Ok(())
    }
    /// Главный навмеш ячейки: остальные игра считает островами. Он в каждой ячейке ровно один, но формулы у выбора нет:
    /// главный остаётся главным и тогда, когда другой после правок стал больше. Поэтому выбор, уже записанный в карте,
    /// сохраняется, а самый большой берётся, только когда выбора ещё не было.
    fn main_nav(&self, cell: Key, own: &FxHashMap<Key, bool>) -> Option<Key> {
        let all = self.navs_in(cell);
        let base = self.base.main_navs();
        let set = all.iter().find(|k| own.get(*k) == Some(&true)).or_else(|| all.iter().find(|k| !own.contains_key(*k) && base.get(*k) == Some(&true)));
        if let Some(k) = set {
            return Some(*k);
        }
        all.into_iter().filter_map(|k| Some((self.nav(k).ok()?.tris.len(), std::cmp::Reverse(k)))).max().map(|x| x.1 .0)
    }
    /// Начать карту плагина так, как это делает CK: готовые пути игры и сведения о навмешах их указателя.
    fn start_map(&mut self) -> Result<()> {
        let e = *self.base.versions(NAVI).first().context(t!("карта навмеша не найдена"))?;
        let r = self.base.rec(&e);
        let all = r.subs()?;
        let paths = all.iter().find(|x| x.sig == *b"NVPP");
        let (_, index) = paths.and_then(|x| path_forms(&x.data)).unwrap_or_default();
        let used: Vec<Key> = all.iter().filter(|x| x.sig == *b"NVPP" || x.sig == *b"NVMI" && x.data.len() >= 4 && index.contains(&u32at(&x.data, 0))).flat_map(|x| {
            let at = if x.sig == *b"NVPP" { path_forms(&x.data).map(|p| p.0) } else { info_forms(&x.data) };
            at.unwrap_or_default().into_iter().filter_map(|o| self.base.global(e.plugin, u32at(&x.data, o))).collect::<Vec<_>>()
        }).chain([NAVI]).collect();
        self.master_all(used)?;
        let mut subs = vec![];
        for x in all.iter().filter(|x| matches!(&x.sig, b"EDID" | b"NVER" | b"NVPP") || x.sig == *b"NVMI" && x.data.len() >= 4 && index.contains(&u32at(&x.data, 0))) {
            let at = match &x.sig {
                b"NVPP" => path_forms(&x.data).map(|p| p.0).unwrap_or_default(),
                b"NVMI" => info_forms(&x.data).context(t!("сведения о навмеше не читаются"))?,
                _ => vec![],
            };
            let mut data = x.data.clone();
            for o in at {
                let f = match self.base.global(e.plugin, u32at(&data, o)) {
                    Some(g) => self.local_or_add(g)?,
                    None => 0,
                };
                data[o..o + 4].copy_from_slice(&f.to_le_bytes());
            }
            subs.push(Sub { sig: x.sig, data });
        }
        let h = RecHeader { sig: *b"NAVI", flags: 0, form_id: self.local_or_add(NAVI)?, vcs: 0, version: 44, unk: 0 };
        self.put(NAVI, Some(Rec { h, payload: Default::default() }.with_subs(&subs)));
        Ok(())
    }

    /// Навмеши ячейки `from` — копией в ячейку `to`. `refs` — какой новый объект стоит на месте прежнего.
    pub(crate) fn copy_navs(&mut self, from: &Session, cell: Key, to: Key, refs: &FxHashMap<Key, Key>) -> Result<Vec<Key>> {
        let old = from.navs_in(cell);
        let mut new: FxHashMap<Key, Key> = FxHashMap::default();
        for k in &old {
            let r = self.import_from(Some(from), *k, *from.versions(*k).last().unwrap())?;
            let id = self.alloc_id()?;
            let nk = key(self.active.idx, id);
            let mut r = r;
            r.h.form_id = self.local(nk).unwrap();
            self.set_parent(nk, Some((to, TEMPORARY)));
            self.put(nk, Some(r));
            new.insert(*k, nk);
        }
        for k in &old {
            let nk = new[k];
            let mut d = from.draft(*k)?;
            d.home = self.nav_home(to);
            for f in &mut d.faces {
                for o in &mut f.out {
                    if let Some(x) = o.filter(|x| !x.own) {
                        *o = x.mesh.and_then(|m| new.get(&m)).map(|m| Out { mesh: Some(*m), ..x });
                    }
                }
                // Дверь остаётся связанной, только если её копия куда-то ведёт.
                f.doors = f.doors.iter().filter_map(|x| {
                    let n = *refs.get(&x.door?)?;
                    self.placed(n)?.door?;
                    Some(crate::nav::Door { door: Some(n), ..*x })
                }).collect();
                if f.doors.is_empty() {
                    f.flags &= !flag::DOOR;
                }
            }
            let n = d.finish(nk).0;
            self.write_nav(nk, &n)?;
            for x in &n.doors {
                self.point_door(x.door.unwrap(), nk, Some(x.tri))?;
            }
        }
        let v: Vec<Key> = old.iter().map(|k| new[k]).collect();
        self.map_navs(&v)?;
        Ok(v)
    }

    /// Что в навмеше помешает NPC ходить: битые номера, оборванные связи, щели, границы ячеек, двери.
    pub fn nav_flaws(&self, k: Key) -> Vec<Flaw> {
        let whole = |kind, text: String| Flaw { kind, tri: None, other: None, edge: None, at: [0.0; 3], text };
        let n = match self.nav(k) { Ok(n) => n, Err(e) => return vec![whole(Kind::Index, tf!("навмеш не читается: {e:#}"))] };
        let mut v = n.faults();
        // Дальше нужны целые номера точек.
        if n.tris.iter().any(|t| t.v.iter().any(|x| *x as usize >= n.verts.len())) || n.verts.iter().flatten().any(|x| !x.is_finite()) { return v }
        let d = Draft::of(&n, k);
        v.extend(d.gaps());
        let mut near: FxHashMap<Key, Option<Draft>> = FxHashMap::default();
        for (i, f) in d.faces.iter().enumerate() {
            let c = d.corners(i);
            for (e, o) in f.out.iter().enumerate().filter_map(|(e, o)| Some((e, (*o)?))).filter(|o| !o.1.own) {
                let line = Some([c[e], c[(e + 1) % 3]]);
                let Some(m) = o.mesh else { v.push(Flaw::new(Kind::Border, i, line, c[e], t!("переход никуда не ведёт"))); continue };
                let Some(m) = near.entry(m).or_insert_with(|| self.draft(m).ok()) else { v.push(Flaw::new(Kind::Border, i, line, c[e], tf!("переход в навмеш {}, которого нет", self.form_id(m)))); continue };
                match m.faces.get(o.tri as usize) {
                    None => v.push(Flaw::new(Kind::Border, i, line, c[e], tf!("переход в треугольник {} соседнего навмеша, а их {}", o.tri, m.faces.len()))),
                    Some(t) if !t.out.iter().flatten().any(|b| b.mesh == Some(k) && b.tri as usize == i) => v.push(Flaw::new(Kind::Border, i, line, c[e], t!("переход в другой навмеш, который на него не отвечает"))),
                    _ => {}
                }
            }
            for x in &f.doors {
                if x.door.is_none_or(|r| self.placed(r).is_none_or(|p| p.door.is_none())) {
                    v.push(Flaw::new(Kind::Door, i, None, d.middle(i), t!("связан с дверью, которой нет или которая никуда не ведёт")));
                }
            }
        }
        if let Home::World(w, (x, y)) = d.home() {
            let (x, y) = (x as i32, y as i32);
            let around: Vec<Draft> = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)].into_iter().filter_map(|g| self.grid_cell(w, g)).flat_map(|c| self.navs_in(c)).filter_map(|k| self.draft(k).ok()).collect();
            v.extend(d.loose_border(&around));
        }
        if !d.faces.is_empty() && d.connected(&[0]).len() < d.faces.len() {
            v.push(whole(Kind::Parts, t!("навмеш состоит из несвязанных частей").into()));
        }
        v.sort_by_key(|f| (f.kind, f.tri, f.other));
        v
    }
    /// Проверить, что номер записи годится для правки навмеша.
    pub fn is_nav(&self, k: Key) -> Result<()> {
        if self.sig_of(k) == Some(*b"NAVM") { Ok(()) } else { bail!(tf!("{}: это не навмеш", self.describe(k))) }
    }
}
