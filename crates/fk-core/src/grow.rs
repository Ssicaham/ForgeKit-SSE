//! Навмеш из столкновений: где человек пройдёт, не ударится головой и не застрянет.
//!
//! Работает Recast — его же вызывает CK в «Recast Based Generation» — в переносе на Rust (`rerecast`). Здесь
//! подготовка сцены, перевод осей (у Recast вверх смотрит Y) и сборка треугольников в один связный навмеш.
use crate::nav::{flag, height, turn, Draft, Face, Home};
use crate::world::CELL;
use anyhow::{bail, ensure, Result};
use glam::{UVec3, Vec3A};
use rerecast::{Aabb3d, AreaType, BuildContoursFlags, DetailNavmesh, HeightfieldBuilder, TriMesh};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

type V3 = [f32; 3];

/// Всё, на чём стоят и обо что ударяются.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Terrain {
    pub verts: Vec<V3>,
    pub tris: Vec<[u32; 3]>,
    /// Места, где точно ходят: двери, NPC. По ним отличаются комнаты от крыш и столов.
    pub seeds: Vec<V3>,
    /// Где стоит мебель: она держит только пол под собой, а не свою крышку.
    pub seats: Vec<V3>,
    /// Вода: прямоугольник и высота.
    pub water: Vec<([f32; 2], [f32; 2], f32)>,
    /// Стороны навмешей соседних ячеек. Кусок у границы нужен, только если у соседа там есть продолжение.
    pub near: Vec<(V3, V3)>,
    /// Треугольники, которые есть только в одном из вариантов сцены (`rivals`). Навмеш накроет все варианты.
    pub only: Vec<(std::ops::Range<usize>, u8)>,
}
impl Terrain {
    pub fn add(&mut self, v: &[V3], t: &[[u32; 3]]) {
        let n = self.verts.len() as u32;
        self.verts.extend(v);
        self.tris.extend(t.iter().map(|t| t.map(|i| i + n)));
    }
    pub fn wet(&self, p: V3) -> bool {
        self.water.iter().any(|(a, b, z)| p[2] < *z && (0..2).all(|i| p[i] >= a[i] && p[i] <= b[i]))
    }
}
/// Кто должен пройти и насколько подробным быть навмешу. Длины — в единицах игры.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recipe {
    /// Насколько навмеш отступает от стен.
    pub radius: f32,
    pub height: f32,
    /// Ступень, на которую ещё можно подняться.
    pub climb: f32,
    /// Щель в полу, через которую нога не проваливается: такие закрываются до построения.
    pub crack: f32,
    /// Самый крутой склон, в градусах.
    pub slope: f32,
    /// Клетка разбора сцены: мельче — точнее и дольше.
    pub cell: f32,
    /// Насколько край может отойти от настоящего контура, а поверхность — от пола.
    pub drift: f32,
    pub level: f32,
    /// Куски меньше этой площади не нужны, если на них никто не стоит. В квадратных единицах.
    pub least: f32,
    /// Отступать ли от обрыва ещё на клетку сверх `radius`.
    pub ledge: bool,
    /// Убирать ли треугольники, без которых поверхность почти не меняется.
    pub simple: bool,
    /// Оставлять ли куски, до которых не дойти от дверей и NPC.
    pub islands: bool,
    /// Брать зависимые объекты (Enable Parent) такими, какие они в начале игры; иначе — по их собственному флажку.
    pub start: bool,
}
/// Размеры подобраны дважды: по навмешам игры и по узким местам (`cargo run --example tears`): с этими проход шириной 64 и
/// крутая лестница под низким потолком не рвутся ни под каким углом.
impl Recipe {
    /// Для внешней ячейки: она намного больше комнаты, и на навмешах игры точнее всего вышла клетка 20.
    pub fn outside(self) -> Recipe {
        Recipe { cell: self.cell * 2.5, ..self }
    }
}
impl Default for Recipe {
    fn default() -> Recipe {
        Recipe { radius: 16.0, height: 100.0, climb: 36.0, crack: 24.0, slope: 50.0, cell: 8.0, drift: 14.0, level: 12.0, least: 128.0 * 128.0, ledge: true, simple: true, islands: false, start: true }
    }
}
/// Что получилось.
#[derive(Clone, Debug)]
pub struct Grown {
    pub draft: Draft,
    /// Что нашла самопроверка.
    pub flaws: Vec<crate::navcheck::Flaw>,
    /// Сколько кусков осталось и сколько отброшено: крыши, столы, пустоты за стенами.
    pub parts: usize,
    pub dropped: usize,
}

/// Больше стольких клеток сверху сцена не делится: дальше растут и память, и ожидание.
const MOST: f32 = 1.2e7;
/// Клетки, по которым можно пройти: разбор сцены до построения сетки.
pub struct Columns {
    pub open: rerecast::CompactHeightfield,
    pub lo: V3,
    pub hi: V3,
    pub cell: f32,
    /// Шаг по высоте.
    pub tall: f32,
    pub border: u16,
    /// Поверхности, на которых стоят: по ним выправляется высота.
    ground: Vec<[u32; 3]>,
}
/// Разобрать сцену на клетки. `square` — координаты внешней ячейки: навмеш кончится точно на её границах.
pub fn columns(t: &Terrain, r: &Recipe, square: Option<(i32, i32)>) -> Result<Columns> {
    ensure!(r.radius >= 0.0 && r.height > 0.0 && r.climb >= 0.0 && r.cell >= 1.0 && (0.0..90.0).contains(&r.slope), t!("неверные размеры для построения навмеша"));
    ensure!(!t.tris.is_empty(), t!("здесь не на чем ходить: у моделей нет столкновений, а земли нет"));
    let mut cell = r.cell;
    let (mut lo, mut hi) = t.verts.iter().filter(|p| p.iter().all(|x| x.is_finite())).fold(([f32::MAX; 3], [f32::MIN; 3]), |(a, b), p| (std::array::from_fn(|i| a[i].min(p[i])), std::array::from_fn(|i| b[i].max(p[i]))));
    ensure!(lo[0] <= hi[0], t!("координаты столкновений испорчены"));
    let mut border = 0u16;
    if let Some((x, y)) = square {
        // Квадрат делится на клетки нацело, иначе край навмеша не попал бы на границу ячейки.
        cell = CELL / (CELL / cell).round().max(1.0);
        border = (r.radius / cell).ceil() as u16 + 3;
        let out = border as f32 * cell;
        (lo[0], lo[1]) = (x as f32 * CELL - out, y as f32 * CELL - out);
        (hi[0], hi[1]) = ((x + 1) as f32 * CELL + out, (y + 1) as f32 * CELL + out);
    } else {
        // Огромное помещение разбираем грубее: иначе не хватит ни памяти, ни терпения.
        cell = cell.max(((hi[0] - lo[0]) * (hi[1] - lo[1]) / MOST).sqrt());
    }
    let tall = (cell / 2.0).max((hi[2] - lo[2]) / 60_000.0);
    // Ниже пола и выше потолка нужно место, чтобы было где стоять.
    (lo[2], hi[2]) = (lo[2] - tall * 2.0, hi[2] + r.height + tall * 2.0);
    let near = |k: &[u32; 3]| {
        let p = k.map(|i| t.verts[i as usize]);
        p.iter().flatten().all(|x| x.is_finite()) && (0..2).all(|i| p.iter().any(|q| q[i] >= lo[i]) && p.iter().any(|q| q[i] <= hi[i]))
    };
    // У сцены может быть любая сторона обхода: пол распознаём по наклону, а не по тому, куда он смотрит.
    let flat = r.slope.to_radians().cos();
    let steep = |k: &[u32; 3]| {
        let p = k.map(|i| Vec3A::from(t.verts[i as usize]));
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        n.z.abs() < flat * n.length()
    };
    let turned = |p: &V3| Vec3A::new(p[0], p[2], -p[1]);
    let aabb = Aabb3d { min: glam::Vec3::new(lo[0], lo[2], -hi[1]), max: glam::Vec3::new(hi[0], hi[2], -lo[1]) };
    let (tall_v, climb_v) = ((r.height / tall).ceil().max(3.0) as u16, (r.climb / tall).floor() as u16);
    let blank = || HeightfieldBuilder { aabb, cell_size: cell, cell_height: tall }.build().map_err(|e| bad(&e));
    // `wing` — принадлежит ли треугольник варианту, а не всей сцене.
    let take = |used: &[(&[u32; 3], bool)]| -> Result<rerecast::CompactHeightfield> {
        let mesh = TriMesh {
            vertices: t.verts.iter().map(turned).collect(),
            indices: used.iter().map(|k| UVec3::from_array(*k.0)).collect(),
            area_types: used.iter().map(|(k, wing)| if steep(k) { AreaType::NOT_WALKABLE } else if *wing { WING } else { AreaType::DEFAULT_WALKABLE }).collect(),
        };
        let mut field = blank()?;
        field.rasterize_triangles(&mesh, climb_v).map_err(|e| bad(&e))?;
        bridge(&mut field, tall_v, climb_v, (r.crack / cell).round() as usize);
        field.filter_low_hanging_walkable_obstacles(climb_v);
        if r.ledge {
            field.filter_ledge_spans(tall_v, climb_v);
        }
        field.filter_walkable_low_height_spans(tall_v);
        let mut open = field.into_compact(tall_v, climb_v).map_err(|e| bad(&e))?;
        // Крыша пристройки: ниже пол её же, выше — ничего. Проём над ней ведёт туда, где у другого варианта комната.
        for z in 0..open.height { for x in 0..open.width {
            let c = open.cell_at(x, z).index_range();
            if let Some(top) = c.clone().last().filter(|i| open.areas[*i] == WING && open.spans[*i].height() == u8::MAX && c.clone().any(|j| j < *i && open.areas[j] == WING)) { open.areas[top] = AreaType::NOT_WALKABLE }
        } }
        open.erode_walkable_area((r.radius / cell).round() as u16);
        Ok(open)
    };
    let ground = t.tris.iter().filter(|k| near(k) && !steep(k)).copied().collect();
    let last = t.only.iter().map(|x| x.1).max();
    let sorted = |n: Option<u8>| -> Vec<(&[u32; 3], bool)> {
        let mut on = vec![Some(false); t.tris.len()];
        for (r, k) in &t.only { on[r.clone()].fill((Some(*k) == n).then_some(true)) }
        t.tris.iter().zip(on).filter(|(k, on)| on.is_some() && near(k)).map(|(k, on)| (k, on == Some(true))).collect()
    };
    let open = match last {
        None => take(&sorted(None))?,
        Some(last) => {
            let all = (0..=last).map(|n| take(&sorted(Some(n)))).collect::<Result<Vec<_>>>()?;
            merge(&all, blank()?, tall_v, climb_v)?
        }
    };
    Ok(Columns { open, lo, hi, cell, tall, border, ground })
}
/// Пол, который есть только в одном из вариантов.
const WING: AreaType = AreaType(1);
/// Сложить проходимые места нескольких вариантов одной сцены: пройти можно там, где можно хотя бы в одном.
fn merge(all: &[rerecast::CompactHeightfield], mut field: rerecast::Heightfield, tall: u16, climb: u16) -> Result<rerecast::CompactHeightfield> {
    let (lo, cs, ch) = (field.aabb.min, field.cell_size, field.cell_height);
    for z in 0..field.height { for x in 0..field.width {
        let mut ys: Vec<u16> = vec![];
        for c in all {
            for i in c.cell_at(x, z).index_range().filter(|i| c.areas[*i].is_walkable()) {
                // Тот же пол из другого варианта или слишком близкий к нему второго раза не нужен.
                if ys.iter().all(|y| y.abs_diff(c.spans[i].y) >= tall) { ys.push(c.spans[i].y) }
            }
        }
        ys.sort_unstable();
        for y in ys {
            let p = |a: f32, b: f32| Vec3A::new(lo.x + (x as f32 + a) * cs, lo.y + (y.max(1) as f32 - 0.5) * ch, lo.z + (z as f32 + b) * cs);
            field.rasterize_triangle([p(0.2, 0.2), p(0.2, 0.8), p(0.8, 0.5)], AreaType::DEFAULT_WALKABLE, climb).map_err(|e| bad(&e))?;
        }
    } }
    field.into_compact(tall, climb).map_err(|e| bad(&e))
}
/// Закрыть щели в полу: детали набора сходятся не вплотную, а нога шире зазора. `wide` — сколько клеток она накрывает.
///
/// Без этого щель в одну клетку рвёт навмеш: у клеток по её краям нет соседа, край отступает от «обрыва», и два куска
/// пола расходятся на две ширины отступа.
fn bridge(field: &mut rerecast::Heightfield, tall: u16, climb: u16, wide: usize) {
    if wide == 0 { return }
    let (w, h) = (field.width as i32, field.height as i32);
    // Все слои каждого столбца: низ, верх, можно ли на верхнем стоять.
    let mut first = Vec::with_capacity((w * h) as usize + 1);
    let mut all: Vec<(u16, u16, bool)> = vec![];
    for z in 0..h { for x in 0..w {
        first.push(all.len() as u32);
        let mut k = field.span_key_at(x as u16, z as u16);
        while let Some(i) = k { let s = field.span(i); all.push((s.min, s.max, s.area.is_walkable())); k = s.next }
    } }
    first.push(all.len() as u32);
    let of = |x: i32, z: i32| if x < 0 || z < 0 || x >= w || z >= h { &all[0..0] } else { let i = (x + z * w) as usize; &all[first[i] as usize..first[i + 1] as usize] };
    let head = |c: &[(u16, u16, bool)], i: usize| c.get(i + 1).map_or(u16::MAX, |n| n.0) as i32 - c[i].1 as i32;
    let stand = |c: &[(u16, u16, bool)], y: i32| (0..c.len()).any(|i| c[i].2 && (c[i].1 as i32 - y).abs() <= climb as i32 && head(c, i) >= tall as i32);
    let found: Vec<(i32, i32, u16)> = (0..h).into_par_iter().flat_map_iter(|z| {
        let mut add = vec![];
        for x in 0..w {
        let c = of(x, z);
        for i in (0..c.len()).filter(|i| c[*i].2 && head(c, *i) >= tall as i32) {
            let y = c[i].1 as i32;
            for (dx, dz) in [(1, 0), (0, 1), (1, 1), (1, -1)] {
                // Наискосок клетка длиннее: ту же ширину она набирает меньшим числом.
                let most = if dx != 0 && dz != 0 { (wide * 7).div_ceil(10) } else { wide } as i32;
                if stand(of(x + dx, z + dz), y) { continue }
                let Some((n, far)) = (2..=most + 1).find_map(|n| {
                    let c = of(x + dx * n, z + dz * n);
                    (0..c.len()).filter(|j| c[*j].2 && head(c, *j) >= tall as i32 && (c[*j].1 as i32 - y).abs() <= climb as i32).map(|j| c[j].1 as i32).min_by_key(|f| (f - y).abs()).map(|f| (n, f))
                }) else { continue };
                // Над щелью должно быть пусто: стена, решётка или край плиты — это преграда, а не щель.
                let level = |k: i32| y + (far - y) * k / n;
                let clear = |k: i32| of(x + dx * k, z + dz * k).iter().all(|s| s.1 as i32 <= level(k).max(y.max(far)) || s.0 as i32 >= level(k) + tall as i32);
                if (1..n).all(|k| x + dx * k >= 0 && z + dz * k >= 0 && x + dx * k < w && z + dz * k < h && clear(k)) {
                    add.extend((1..n).map(|k| (x + dx * k, z + dz * k, level(k).max(1) as u16)))
                }
            }
        }
        }
        add
    }).collect();
    let mut add: FxHashMap<(i32, i32), Vec<u16>> = FxHashMap::default();
    found.into_iter().for_each(|(x, z, y)| add.entry((x, z)).or_default().push(y));
    let mut v: Vec<_> = add.into_iter().collect();
    v.sort_unstable();
    let (lo, cs, ch) = (field.aabb.min, field.cell_size, field.cell_height);
    for ((x, z), mut ys) in v {
        ys.sort_unstable();
        ys.dedup_by(|a, b| a.abs_diff(*b) <= climb);
        for y in ys {
            // Тонкая плитка на высоте соседей; вторая половина квадрата клетке не нужна: слой ставится на всю клетку.
            let p = |a: f32, b: f32| Vec3A::new(lo.x + (x as f32 + a) * cs, lo.y + (y as f32 - 0.5) * ch, lo.z + (z as f32 + b) * cs);
            let _ = field.rasterize_triangle([p(0.2, 0.2), p(0.2, 0.8), p(0.8, 0.5)], AreaType::DEFAULT_WALKABLE, climb);
        }
    }
}
/// Построить навмеш. `square` — координаты внешней ячейки: навмеш кончится точно на её границах.
pub fn grow(t: &Terrain, r: &Recipe, square: Option<(i32, i32)>, home: Home) -> Result<Grown> {
    let c = columns(t, r, square)?;
    mesh(c, t, r, square, home)
}
fn bad(e: &dyn std::fmt::Display) -> anyhow::Error {
    anyhow::anyhow!(tf!("навмеш построить не удалось: {e}"))
}
fn mesh(mut c: Columns, t: &Terrain, r: &Recipe, square: Option<(i32, i32)>, home: Home) -> Result<Grown> {
    let one = c.cell * c.cell;
    let cells = |area: f32| (area / one).clamp(0.0, 60_000.0) as u16;
    let merge = cells(320.0 * 320.0);
    crumbs(&mut c, cells(r.least.min(64.0 * 64.0)) as usize);
    c.open.build_distance_field();
    c.open.build_regions(c.border, 0, merge).map_err(|e| bad(&e))?;
    let twice = folded(&c);
    chop(&mut c, &twice, None);
    let mut d = polygons(&c, t, r, square, home)?;
    // Контур иногда выходит самопересекающимся, и разбить его на треугольники нельзя: место остаётся пустым молча.
    // Такие места видны по клеткам; их области режем мельче, пока навмеш не ляжет на всё, по чему можно пройти.
    let mut best = lost(&c, &d, r);
    for size in [24, 12, 6, 3] {
        if best.is_empty() { break }
        let near = regions(&c, &best);
        chop(&mut c, &near, Some(size));
        let new = polygons(&c, t, r, square, home)?;
        let left = lost(&c, &new, r);
        if left.len() < best.len() { d = new }
        best = left;
    }
    let (parts, dropped) = sift(&mut d, t, r, square);
    if r.simple {
        crate::trim::simplify(&mut d, None, &crate::trim::Slack { level: r.level, drift: r.drift });
    }
    ensure!(!d.faces.is_empty(), t!("нашлись только места, до которых не дойти от дверей и NPC. Включите «Оставлять отдельные куски»"));
    ensure!(d.faces.len() < 32_767, tf!("получилось {} треугольников, а навмеш вмещает 32 766: возьмите клетку покрупнее", d.faces.len()));
    let wet: Vec<usize> = (0..d.faces.len()).filter(|f| t.wet(d.middle(*f))).collect();
    d.set_flag(&wet, flag::WATER, true);
    // Самопроверка: рвётся ли там, где пройти можно.
    let mut flaws = crate::navcheck::torn(&c, &d, r.climb, &t.seeds);
    flaws.extend(d.gaps());
    Ok(Grown { draft: d, parts, dropped, flaws })
}

/// Места, где по клеткам пройти можно, а навмеш рвётся. Отдельные пятачки не в счёт.
fn lost(c: &Columns, d: &Draft, r: &Recipe) -> Vec<Vec<usize>> {
    crate::navcheck::lost(c, d, r.climb, &[]).into_iter().map(|x| x.1).collect()
}
/// Настоящая ли это область. Полоса вокруг внешней ячейки помечена старшим битом: навмеша на ней не бывает, и трогать её
/// нельзя — без пометки навмеш вылез бы за границу ячейки.
fn real(r: u16) -> bool {
    r != 0 && r & rerecast::RegionId::BORDER_REGION.bits() == 0
}
/// Области, в которых лежат эти клетки, и их соседи.
fn regions(c: &Columns, places: &[Vec<usize>]) -> FxHashSet<u16> {
    let at = c.places();
    places.iter().flatten().flat_map(|i| c.steps(at[*i], *i).chain([*i]).collect::<Vec<_>>()).map(|i| c.open.spans[i].region.bits()).filter(|r| real(*r)).collect()
}
/// Убрать обрывки пола, на которых не повернуться: их больше, чем всего остального, а навмешу они не нужны.
fn crumbs(c: &mut Columns, least: usize) {
    let at = c.places();
    let mut seen = vec![false; at.len()];
    for i in 0..at.len() {
        if seen[i] || !c.open.areas[i].is_walkable() { continue }
        seen[i] = true;
        let (mut p, mut k, mut edge) = (vec![i], 0, false);
        while k < p.len() {
            edge |= !c.inner(at[p[k]]);
            for j in c.steps(at[p[k]], p[k]) { if !std::mem::replace(&mut seen[j], true) { p.push(j) } }
            k += 1;
        }
        // У границы внешней ячейки видна только часть места.
        if p.len() < least && !edge { p.iter().for_each(|i| c.open.areas[*i] = AreaType::NOT_WALKABLE) }
    }
}
/// Области, которые накладываются сами на себя: винтовая лестница, лестница туда и обратно. Их контур пересекает сам
/// себя, и треугольников из него не выйдет.
fn folded(c: &Columns) -> FxHashSet<u16> {
    let mut out = FxHashSet::default();
    for z in 0..c.open.height { for x in 0..c.open.width {
        let r = c.open.cell_at(x, z).index_range();
        for i in r.clone() { for j in i + 1..r.end { let a = c.open.spans[i].region.bits(); if real(a) && a == c.open.spans[j].region.bits() { out.insert(a); } } }
    } }
    out
}
/// Разрезать области на куски, ни один из которых не лежит сам над собой. `size` — ещё и по решётке такого размера.
fn chop(c: &mut Columns, which: &FxHashSet<u16>, size: Option<u16>) {
    if which.is_empty() { return }
    let at = c.places();
    let mut by: std::collections::BTreeMap<u16, Vec<usize>> = Default::default();
    for (i, s) in c.open.spans.iter().enumerate() { let r = s.region.bits(); if which.contains(&r) { by.entry(r).or_default().push(i) } }
    let tile = |i: usize| size.map_or((0, 0), |s| (at[i].0 / s, at[i].1 / s));
    for (old, all) in by {
        let mut left: FxHashSet<usize> = all.iter().copied().collect();
        let mut first = true;
        let mut from = all[0];
        let mut rest = all.iter().copied();
        if size.is_none() {
            // Начинаем с конца: от случайного места идём до самого дальнего.
            let (mut seen, mut q) = (FxHashSet::default(), std::collections::VecDeque::from([from]));
            seen.insert(from);
            while let Some(i) = q.pop_front() { from = i; for j in c.steps(at[i], i) { if left.contains(&j) && seen.insert(j) { q.push_back(j) } } }
        }
        while !left.is_empty() {
            if !left.contains(&from) { from = rest.find(|i| left.contains(i)).unwrap() }
            // Волна идёт ровным фронтом и останавливается целиком, как только упрётся в столбец, где уже была.
            let mut taken: FxHashSet<(u16, u16)> = FxHashSet::default();
            let (mut wave, mut piece) = (vec![from], vec![]);
            let mut seen: FxHashSet<usize> = [from].into_iter().collect();
            let mut stop = None;
            'grow: while !wave.is_empty() {
                let mut now: FxHashSet<(u16, u16)> = FxHashSet::default();
                for i in &wave { if taken.contains(&at[*i]) || !now.insert(at[*i]) { stop = Some(*i); break 'grow } }
                taken.extend(now);
                let mut next = vec![];
                for i in &wave { for j in c.steps(at[*i], *i) { if left.contains(&j) && tile(j) == tile(from) && seen.insert(j) { next.push(j) } } }
                piece.append(&mut wave);
                wave = next;
            }
            // Фронт может встретить сам себя сразу: одна клетка — уже кусок.
            if piece.is_empty() { piece.push(from) }
            piece.iter().for_each(|i| { left.remove(i); });
            let id = if std::mem::replace(&mut first, false) { old } else {
                // Старшие биты заняты признаками границы.
                if c.open.max_region.bits() >= 0x7FF0 { return }
                c.open.max_region += 1;
                c.open.max_region.bits()
            };
            piece.iter().for_each(|i| c.open.spans[*i].region = id.into());
            if let Some(i) = stop { from = i }
        }
    }
}
/// Контуры областей → многоугольники → треугольники, сшитые и опущенные на пол.
fn polygons(c: &Columns, t: &Terrain, r: &Recipe, square: Option<(i32, i32)>, home: Home) -> Result<Draft> {
    let (cell, tall) = (c.cell, c.tall);
    let rings = c.open.build_contours((r.drift / cell).max(1.2), 0, BuildContoursFlags::default());
    if rings.contours.is_empty() {
        bail!(t!("места, где человек может пройти, здесь не нашлось"));
    }
    let polys = rings.into_polygon_mesh(6).map_err(|e| bad(&e))?;
    let fine = DetailNavmesh::new(&polys, &c.open, (cell * 8.0).max(64.0), r.level.max(tall)).map_err(|e| bad(&e))?;
    let mut soup: Vec<[V3; 3]> = vec![];
    for m in &fine.meshes {
        let at = |i: u8| { let v = fine.vertices[m.base_vertex_index as usize + i as usize]; [v.x, -v.z, v.y] };
        soup.extend(fine.triangles[m.base_triangle_index as usize..(m.base_triangle_index + m.triangle_count) as usize].iter().map(|t| t.map(at)));
    }
    let mut d = sew(&soup, home, r.climb.max(tall * 2.0))?;
    settle(&mut d, &t.verts, &c.ground, tall, r.climb);
    if let Some((x, y)) = square {
        // Ошибка в тысячную долю сделала бы границу ступенчатой.
        for v in &mut d.verts {
            for (i, g) in [x, y].into_iter().enumerate() {
                for edge in [g as f32 * CELL, (g + 1) as f32 * CELL] {
                    if (v[i] - edge).abs() < 0.5 { v[i] = edge }
                }
            }
        }
    }
    Ok(d)
}

/// Опустить точки на настоящую поверхность: клетки разбора округляют высоту вверх.
fn settle(d: &mut Draft, verts: &[V3], tris: &[[u32; 3]], tall: f32, climb: f32) {
    const STEP: f32 = 96.0;
    let tile = |x: f32| (x / STEP).floor() as i32;
    let mut at: FxHashMap<(i32, i32), Vec<u16>> = FxHashMap::default();
    d.verts.iter().enumerate().for_each(|(i, p)| at.entry((tile(p[0]), tile(p[1]))).or_default().push(i as u16));
    let mut best: Vec<Option<f32>> = vec![None; d.verts.len()];
    // Большой треугольник пола накрывает тысячи клеток, поэтому идём от того, чего меньше.
    let all: Vec<((i32, i32), &Vec<u16>)> = at.iter().map(|(k, v)| (*k, v)).collect();
    for t in tris {
        let c = t.map(|i| verts[i as usize]);
        let ends = |k: usize| (tile(c.iter().map(|p| p[k]).fold(f32::MAX, f32::min) - 1.0), tile(c.iter().map(|p| p[k]).fold(f32::MIN, f32::max) + 1.0));
        let ((x0, x1), (y0, y1)) = (ends(0), ends(1));
        let mut try_on = |v: &u16| {
            let p = d.verts[*v as usize];
            if let Some(z) = height(c, p).filter(|z| *z <= p[2] + tall && *z >= p[2] - climb.max(tall * 3.0)) {
                let b = &mut best[*v as usize];
                if b.is_none_or(|x| z > x) { *b = Some(z) }
            }
        };
        if ((x1 - x0) as i64 + 1) * ((y1 - y0) as i64 + 1) > all.len() as i64 {
            all.iter().filter(|(k, _)| k.0 >= x0 && k.0 <= x1 && k.1 >= y0 && k.1 <= y1).for_each(|(_, v)| v.iter().for_each(&mut try_on));
        } else {
            for y in y0..=y1 { for x in x0..=x1 { at.get(&(x, y)).into_iter().flatten().for_each(&mut try_on) } }
        }
    }
    // Под точкой у самого края пола может и не быть: там снимаем среднее округление.
    d.verts.iter_mut().zip(best).for_each(|(p, z)| p[2] = z.unwrap_or(p[2] - tall * 1.5));
}
/// Сшить отдельные треугольники: одинаковые точки становятся одной, стороны — общими.
fn sew(soup: &[[V3; 3]], home: Home, climb: f32) -> Result<Draft> {
    let mut d = Draft::new(home);
    let mut at: FxHashMap<(i32, i32), Vec<u16>> = FxHashMap::default();
    let spot = |p: V3| ((p[0] * 2.0).round() as i32, (p[1] * 2.0).round() as i32);
    for t in soup {
        let mut v = [0u16; 3];
        for (k, p) in t.iter().enumerate() {
            let near = at.entry(spot(*p)).or_default();
            v[k] = match near.iter().find(|i| (d.verts[**i as usize][2] - p[2]).abs() <= climb) {
                Some(i) => *i,
                None => {
                    let i = d.add_vertex(*p)?;
                    near.push(i);
                    i
                }
            };
        }
        put(&mut d, v);
    }
    heal(&mut d, climb, 0)?;
    Ok(d)
}
/// Добавить треугольник лицом вверх, если у него есть площадь.
fn put(d: &mut Draft, v: [u16; 3]) {
    if v[0] == v[1] || v[1] == v[2] || v[2] == v[0] {
        return;
    }
    let p = v.map(|i| d.verts[i as usize]);
    let a = turn(p[0], p[1], p[2]);
    if a.abs() > 1.0 {
        d.faces.push(Face { v: if a < 0.0 { [v[0], v[2], v[1]] } else { v }, flags: flag::FOUND, ..Default::default() });
    }
}
/// Точка одного треугольника посреди стороны другого — щель, через которую не пройти. Такую сторону режем в этой точке.
/// Куски наследуют всё от целого и получают ещё биты `mark`.
pub(crate) fn heal(d: &mut Draft, climb: f32, mark: u16) -> Result<()> {
    const STEP: f32 = 256.0;
    for _ in 0..6 {
        let rim = d.rim();
        let mut at: FxHashMap<(i32, i32), Vec<u16>> = FxHashMap::default();
        let ends: FxHashSet<u16> = rim.iter().flat_map(|(f, e)| [d.faces[*f].v[*e], d.faces[*f].v[(e + 1) % 3]]).collect();
        let tile = |x: f32| (x / STEP).floor() as i32;
        for v in ends {
            let p = d.verts[v as usize];
            at.entry((tile(p[0]), tile(p[1]))).or_default().push(v);
        }
        let mut cuts: FxHashMap<usize, (usize, u16)> = FxHashMap::default();
        for (f, e) in rim {
            let (a, b) = (d.faces[f].v[e], d.faces[f].v[(e + 1) % 3]);
            let (p, q) = (d.verts[a as usize], d.verts[b as usize]);
            let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
            let long = (dx * dx + dy * dy).sqrt();
            let mut best: Option<(f32, u16)> = None;
            for y in tile(p[1].min(q[1]) - 1.0)..=tile(p[1].max(q[1]) + 1.0) {
                for x in tile(p[0].min(q[0]) - 1.0)..=tile(p[0].max(q[0]) + 1.0) {
                    for v in at.get(&(x, y)).into_iter().flatten().filter(|v| !d.faces[f].v.contains(v)) {
                        let c = d.verts[*v as usize];
                        let (k, off) = (((c[0] - p[0]) * dx + (c[1] - p[1]) * dy) / long, ((c[0] - p[0]) * dy - (c[1] - p[1]) * dx).abs() / long);
                        if off < 0.75 && k > 0.75 && k < long - 0.75 && (p[2] + (q[2] - p[2]) * k / long - c[2]).abs() <= climb && best.is_none_or(|b| (k - long / 2.0).abs() < b.0) {
                            best = Some(((k - long / 2.0).abs(), *v));
                        }
                    }
                }
            }
            if let Some((_, v)) = best { cuts.entry(f).or_insert((e, v)); }
        }
        if cuts.is_empty() {
            return Ok(());
        }
        let mut cuts: Vec<_> = cuts.into_iter().collect();
        cuts.sort_unstable();
        let mut gone = vec![];
        for (f, (e, m)) in cuts {
            let old = d.faces[f].clone();
            let (p, q, r) = (old.v[e], old.v[(e + 1) % 3], old.v[(e + 2) % 3]);
            let flat = |v: [u16; 3]| { let c = v.map(|i| d.verts[i as usize]); turn(c[0], c[1], c[2]) <= 1.0 };
            let (one, two) = ([p, m, r], [m, q, r]);
            // Дверь и переход через разрезанную сторону остаются у первой половины, если она есть.
            let keep = !flat(one);
            let half = |first: bool| Face {
                v: if first { one } else { two },
                flags: old.flags | mark,
                cover: 0,
                out: if first { [old.out[e], None, old.out[(e + 2) % 3]] } else { [if keep { None } else { old.out[e] }, old.out[(e + 1) % 3], None] },
                doors: if first || !keep { old.doors.clone() } else { vec![] },
                was: if first { old.was } else { None },
            };
            match (keep, !flat(two)) {
                (true, two) => {
                    d.faces[f] = half(true);
                    if two { d.faces.push(half(false)) }
                }
                (false, true) => d.faces[f] = half(false),
                (false, false) => gone.push(f),
            }
        }
        d.remove_faces(&gone);
    }
    Ok(())
}
pub fn area(d: &Draft, f: usize) -> f32 {
    let c = d.corners(f);
    turn(c[0], c[1], c[2]).abs() / 2.0
}
/// Убрать куски, на которые никто не попадёт. Возвращает, сколько осталось и сколько ушло.
fn sift(d: &mut Draft, t: &Terrain, r: &Recipe, square: Option<(i32, i32)>) -> (usize, usize) {
    let parts = d.parts();
    // Кто-то один держит только один кусок: тот, на котором стоит. Если под ним навмеша нет (паук сидит в трубе, дверь в
    // нише), — ближайший. Иначе NPC у стены оставлял бы и пол под собой, и верх этой стены.
    let mut held = vec![false; parts.len()];
    let mut whose = vec![0; d.faces.len()];
    parts.iter().enumerate().for_each(|(i, p)| p.iter().for_each(|f| whose[*f] = i));
    let big: Vec<bool> = parts.iter().map(|p| p.iter().map(|f| area(d, *f)).sum::<f32>() >= r.least / 4.0).collect();
    for s in &t.seeds {
        let on = (0..d.faces.len()).filter(|f| big[whose[*f]]).filter_map(|f| {
            let c = d.corners(f);
            if let Some(z) = height(c, *s).map(|z| (s[2] - z).abs()).filter(|z| *z < 96.0) { return Some((z, f)) }
            // Мимо навмеша: дальше любого, кто стоит прямо на нём.
            let v = c.iter().map(|v| ((v[0] - s[0]).hypot(v[1] - s[1]), (v[2] - s[2]).abs())).filter(|v| v.0 < 128.0 && v.1 < 96.0).map(|v| v.0 + v.1).min_by(f32::total_cmp)?;
            Some((v + 48.0, f))
        }).min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, f)) = on { held[whose[f]] = true }
    }
    let room: Vec<bool> = parts.iter().map(|p| p.iter().map(|f| area(d, *f)).sum::<f32>() >= r.least).collect();
    for s in &t.seats {
        if let Some(f) = (0..d.faces.len()).filter(|f| room[whose[*f]]).find(|f| height(d.corners(*f), *s).is_some_and(|z| (s[2] - z).abs() < 24.0)) { held[whose[f]] = true }
    }
    // Кусок у границы внешней ячейки продолжается у соседа. Если навмеша нет ни у кого вокруг, нужен любой такой кусок.
    let goes_on = |a: V3, b: V3, axis: usize| {
        let y = 1 - axis;
        t.near.is_empty() || t.near.iter().any(|(p, q)| {
            let (from, to) = (a[y].min(b[y]).max(p[y].min(q[y])), a[y].max(b[y]).min(p[y].max(q[y])));
            // Высоту сравниваем в середине общего участка: на склоне длинный край проходит через все высоты сразу.
            let at = |u: V3, v: V3| u[2] + (v[2] - u[2]) * ((from + to) / 2.0 - u[y]) / (v[y] - u[y]);
            (p[axis] - a[axis]).abs() < 48.0 && (q[axis] - a[axis]).abs() < 48.0 && to - from > 8.0 && (at(a, b) - at(*p, *q)).abs() < 52.0
        })
    };
    let leaves = |p: &[usize]| square.is_some_and(|(x, y)| p.iter().any(|f| {
        let c = d.corners(*f);
        (0..3).any(|e| (0..2).any(|i| {
            let (a, b, g) = (c[e], c[(e + 1) % 3], [x, y][i] as f32 * CELL);
            [g, g + CELL].iter().any(|g| (a[i] - g).abs() < 0.01 && (b[i] - g).abs() < 0.01) && goes_on(a, b, i)
        }))
    }));
    let size: Vec<f32> = parts.iter().map(|p| p.iter().map(|f| area(d, *f)).sum()).collect();
    let mut stay: Vec<bool> = parts.iter().zip(&size).zip(&held).map(|((p, a), held)| *held || r.islands && *a >= r.least || *a >= r.least && leaves(p)).collect();
    if !stay.iter().any(|x| *x) {
        // Ни дверей, ни NPC: берём самый большой кусок.
        if let Some(i) = (0..parts.len()).max_by(|a, b| size[*a].total_cmp(&size[*b])) { stay[i] = true }
    }
    let gone: Vec<usize> = parts.iter().zip(&stay).filter(|x| !x.1).flat_map(|x| x.0.iter().copied()).collect();
    let left = stay.iter().filter(|x| **x).count();
    d.remove_faces(&gone);
    (left, parts.len() - left)
}

/// Слой, в котором живут NPC и игрок.
const PEOPLE: u32 = 30;
impl crate::session::Session {
    /// Слои столкновений, в которые упирается человек. Берутся из записей COLL; двери и подвижное сюда не входят.
    pub fn walk_layers(&self) -> FxHashSet<u32> {
        let mut by: FxHashMap<crate::session::Key, (u32, Vec<crate::session::Key>)> = FxHashMap::default();
        for r in self.rows.iter().filter(|r| r.alive && r.sig == *b"COLL") {
            let (mut n, mut with) = (None, vec![]);
            let p = self.peek(r.key, &mut |s, d| {
                match &s {
                    b"BNAM" if d.len() >= 4 => n = Some(crate::plugin::u32at(d, 0)),
                    b"CNAM" => with = d.chunks_exact(4).map(|c| crate::plugin::u32at(c, 0)).collect::<Vec<_>>(),
                    _ => {}
                }
                true
            });
            if let (Some(n), Some((p, _))) = (n, p) {
                by.insert(r.key, (n, with.into_iter().filter_map(|f| self.global(p, f)).collect()));
            }
        }
        // С людьми сталкиваются и вода, и звуковые области, и ловушки. Пол и стены — только эти слои.
        const FIRM: [u32; 15] = [1, 2, 3, 4, 9, 10, 13, 17, 20, 26, 27, 28, 29, 31, 35];
        let me = by.iter().find(|x| x.1 .0 == PEOPLE).map(|x| (*x.0, x.1 .1.clone()));
        let v: FxHashSet<u32> = match me {
            Some((k, with)) => by.iter().filter(|(o, x)| with.contains(o) || x.1.contains(&k)).map(|x| x.1 .0).filter(|n| FIRM.contains(n)).collect(),
            None => FxHashSet::default(),
        };
        // Без записей игры — то, что неподвижно в самих моделях.
        if v.contains(&1) { v } else { FIRM.into_iter().collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn quad(t: &mut Terrain, a: V3, b: V3, c: V3, e: V3) {
        t.add(&[a, b, c, e], &[[0, 1, 2], [0, 2, 3]]);
    }
    fn floor(t: &mut Terrain, lo: [f32; 2], hi: [f32; 2], z: f32) {
        quad(t, [lo[0], lo[1], z], [hi[0], lo[1], z], [hi[0], hi[1], z], [lo[0], hi[1], z]);
    }
    fn block(t: &mut Terrain, lo: V3, hi: V3) {
        let c: Vec<V3> = (0..8).map(|i| std::array::from_fn(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] })).collect();
        t.add(&c, &[[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]]);
    }
    fn room() -> Terrain {
        let mut t = Terrain::default();
        floor(&mut t, [0.0, 0.0], [1000.0, 800.0], 0.0);
        for (a, b) in [([-20.0, -20.0], [1020.0, 0.0]), ([-20.0, 800.0], [1020.0, 820.0]), ([-20.0, 0.0], [0.0, 800.0]), ([1000.0, 0.0], [1020.0, 800.0])] {
            block(&mut t, [a[0], a[1], -10.0], [b[0], b[1], 300.0]);
        }
        t.seeds.push([100.0, 100.0, 0.0]);
        t
    }
    fn total(d: &Draft) -> f32 { (0..d.faces.len()).map(|f| area(d, f)).sum() }
    /// Треугольники смотрят вверх, стороны общие не больше чем у двух, а щелей посреди навмеша нет.
    fn sound(d: &Draft) {
        for f in 0..d.faces.len() {
            let c = d.corners(f);
            assert!(turn(c[0], c[1], c[2]) > 0.0);
        }
        let mut n: FxHashMap<(u16, u16), usize> = FxHashMap::default();
        d.faces.iter().for_each(|f| (0..3).for_each(|e| *n.entry((f.v[e].min(f.v[(e + 1) % 3]), f.v[e].max(f.v[(e + 1) % 3]))).or_default() += 1));
        assert!(n.values().all(|x| *x <= 2));
        for (f, e) in d.rim() {
            let c = d.corners(f);
            let (a, b) = (c[e], c[(e + 1) % 3]);
            let l = (b[0] - a[0]).hypot(b[1] - a[1]);
            // Чуть наружу от края: там не должно быть другого треугольника той же высоты.
            let p = [(a[0] + b[0]) / 2.0 + (b[1] - a[1]) / l * 2.0, (a[1] + b[1]) / 2.0 - (b[0] - a[0]) / l * 2.0, (a[2] + b[2]) / 2.0];
            if let Some(o) = d.under(p) {
                assert!((height(d.corners(o), p).unwrap() - p[2]).abs() > 40.0, "щель у {p:?}");
            }
        }
    }
    const IN: Home = Home::Cell(Some(1));

    /// Два крыла дома на одном месте, каждое со своими стенами: навмеш накрывает оба и проходит сквозь стены другого.
    #[test]
    fn rival_rooms_are_joined() {
        let mut t = Terrain { seeds: vec![[-200.0, 0.0, 0.0]], ..Default::default() };
        let block = |t: &mut Terrain, lo: V3, hi: V3| t.add(&(0..8).map(|i| std::array::from_fn(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] })).collect::<Vec<V3>>(), &[[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]]);
        block(&mut t, [-400.0, -300.0, -20.0], [0.0, 300.0, 0.0]);
        // Широкое и низкое, узкое и длинное: у каждого стена поперёк другого.
        let mut wing = |n: u8, x: f32, y: f32| {
            let from = t.tris.len();
            block(&mut t, [0.0, -y, -20.0], [x, y, 0.0]);
            block(&mut t, [x, -y, 0.0], [x + 16.0, y, 200.0]);
            for y in [-y - 16.0, y] { block(&mut t, [0.0, y, 0.0], [x, y + 16.0, 200.0]) }
            // Плоская крыша у широкого крыла.
            if n == 0 { block(&mut t, [0.0, -y, 200.0], [x, y, 210.0]) }
            t.only.push((from..t.tris.len(), n));
        };
        wing(0, 300.0, 280.0);
        wing(1, 600.0, 120.0);
        let g = grow(&t, &Recipe::default(), None, Home::Cell(None)).unwrap();
        let on = |x: f32, y: f32| (0..g.draft.faces.len()).any(|f| height(g.draft.corners(f), [x, y, 0.0]).is_some_and(|z| z.abs() < 16.0));
        assert_eq!((on(150.0, 200.0), on(500.0, 0.0), on(308.0, 0.0), on(150.0, 128.0), on(500.0, 200.0)), (true, true, true, true, false));
        assert_eq!((g.parts, g.draft.parts().len(), g.flaws.len()), (1, 1, 0));
        // По крыше не ходят, даже если просят оставить и недоступные места.
        let all = grow(&t, &Recipe { islands: true, ..Recipe::default() }, None, Home::Cell(None)).unwrap().draft;
        assert!((0..all.faces.len()).all(|f| all.middle(f)[2] < 100.0));
        // Стоящие разом, они перегородили бы друг друга.
        t.only.clear();
        let g = grow(&t, &Recipe::default(), None, Home::Cell(None)).unwrap();
        assert!(!(0..g.draft.faces.len()).any(|f| height(g.draft.corners(f), [500.0, 0.0, 0.0]).is_some_and(|z| z.abs() < 16.0)));
    }
    #[test]
    fn a_room_is_filled_up_to_its_walls() {
        let r = Recipe::default();
        let g = grow(&room(), &r, None, IN).unwrap();
        sound(&g.draft);
        let want = (1000.0 - 2.0 * r.radius) * (800.0 - 2.0 * r.radius);
        assert!((total(&g.draft) / want - 1.0).abs() < 0.05, "{} из {want}", total(&g.draft));
        assert!(g.draft.verts.iter().all(|v| v[0] > 8.0 && v[0] < 992.0 && v[1] > 8.0 && v[1] < 792.0 && v[2].abs() < 0.01), "{:?}", g.draft.verts);
        assert!(g.draft.faces.len() <= 8, "лишних треугольников нет: {}", g.draft.faces.len());
    }
    #[test]
    fn furniture_is_walked_around_and_its_top_is_not_a_floor() {
        let mut t = room();
        // Стол 300 на 200 и низкий порог поперёк комнаты.
        block(&mut t, [350.0, 300.0, 0.0], [650.0, 500.0, 60.0]);
        block(&mut t, [800.0, 0.0, 0.0], [830.0, 800.0, 12.0]);
        let g = grow(&t, &Recipe::default(), None, IN).unwrap();
        sound(&g.draft);
        assert!(g.draft.under([500.0, 400.0, 0.0]).is_none(), "на столе навмеша нет");
        assert_eq!(g.parts, 1, "через порог проходят");
        assert!(g.draft.under([900.0, 400.0, 0.0]).is_some() && g.draft.under([100.0, 400.0, 0.0]).is_some());
        let all = grow(&t, &Recipe { islands: true, ..Default::default() }, None, IN).unwrap();
        assert!(all.parts > 1 && all.draft.under([500.0, 400.0, 60.0]).is_some(), "а по просьбе остаётся и стол");
    }
    #[test]
    fn stairs_and_ramps_join_floors_but_cliffs_do_not() {
        let mut t = room();
        floor(&mut t, [1020.0, 0.0], [1500.0, 800.0], 200.0);
        // Второй этаж над частью комнаты и лестница к нему из десяти ступеней.
        for i in 0..10 {
            block(&mut t, [200.0 + i as f32 * 40.0, 0.0, 0.0], [240.0 + i as f32 * 40.0, 150.0, 20.0 * (i + 1) as f32]);
        }
        block(&mut t, [600.0, 0.0, 180.0], [1000.0, 800.0, 200.0]);
        let g = grow(&t, &Recipe::default(), None, IN).unwrap();
        sound(&g.draft);
        assert_eq!(g.parts, 1);
        let up = g.draft.under([800.0, 400.0, 200.0]).unwrap();
        assert!((height(g.draft.corners(up), [800.0, 400.0, 200.0]).unwrap() - 200.0).abs() < 12.0);
        let low = [800.0, 400.0, 0.0];
        assert!((height(g.draft.corners(g.draft.under(low).unwrap()), low).unwrap()).abs() < 12.0, "под вторым этажом тоже ходят");
        assert!(g.draft.connected(&[up]).contains(&g.draft.under([100.0, 700.0, 0.0]).unwrap()), "по лестнице можно подняться");
        // Середина лестницы лежит на ступенях, а не в воздухе.
        let mid = [400.0, 75.0, 110.0];
        let z = height(g.draft.corners(g.draft.under(mid).unwrap()), mid).unwrap();
        assert!((z - 110.0).abs() < 25.0, "{z}");
    }
    #[test]
    fn narrow_places_hold_at_any_angle() {
        for wide in [64.0, 80.0] {
            let w = wide / 2.0;
            let mut t = Terrain::default();
            // Проём в стене, за ним крутая лестница под низким потолком.
            block(&mut t, [-500.0, -300.0, -20.0], [200.0, 300.0, 0.0]);
            block(&mut t, [-112.0, -300.0, 0.0], [-88.0, -w, 300.0]);
            block(&mut t, [-112.0, w, 0.0], [-88.0, 300.0, 300.0]);
            for i in 0..8 {
                let (x, z) = (200.0 + i as f32 * 32.0, 32.0 * (i + 1) as f32);
                block(&mut t, [x, -w, 0.0], [x + 32.0, w, z]);
                block(&mut t, [x, -w, z + 140.0], [x + 32.0, w, z + 160.0]);
            }
            block(&mut t, [456.0, -300.0, 236.0], [900.0, 300.0, 256.0]);
            for i in 0..24 {
                let (s, c) = (i as f32 * 0.7).sin_cos();
                let sh = [(i * 37 % 101) as f32 * 0.31, (i * 53 % 97) as f32 * 0.29, (i * 17 % 89) as f32 * 0.13];
                let turn = |p: V3| [p[0] * c - p[1] * s + sh[0], p[0] * s + p[1] * c + sh[1], p[2] + sh[2]];
                let (a, b) = (turn([-300.0, 0.0, 0.0]), turn([700.0, 0.0, 256.0]));
                let t = Terrain { verts: t.verts.iter().map(|p| turn(*p)).collect(), seeds: vec![a], ..t.clone() };
                let g = grow(&t, &Recipe::default(), None, IN).unwrap();
                sound(&g.draft);
                let (x, y) = (g.draft.under(a).unwrap(), g.draft.under(b));
                assert!(y.is_some_and(|y| g.draft.connected(&[x]).contains(&y)), "ширина {wide}, поворот {i}: куска {}", g.parts);
            }
        }
    }
    fn built(t: &Terrain) -> Grown { grow(t, &Recipe::default(), None, Home::Cell(None)).unwrap() }
    fn joined(g: &Grown, a: V3, b: V3) -> bool {
        let (a, b) = (g.draft.under(a).expect("начало"), g.draft.under(b).expect("конец"));
        g.draft.connected(&[a]).contains(&b)
    }
    /// Детали набора сходятся не вплотную: щель, которую нога перекрывает, навмеш не рвёт, а пропасть и стена — рвут.
    #[test]
    fn a_crack_in_the_floor_does_not_tear_the_navmesh() {
        for (wide, whole) in [(4.0, true), (12.0, true), (20.0, true), (48.0, false), (90.0, false)] {
            for turned in [0.0f32, 0.4, 0.785] {
                let mut t = Terrain::default();
                let (s, c) = turned.sin_cos();
                let mut plate = |x0: f32, x1: f32, z: f32| {
                    let v: Vec<V3> = [[x0, -200.0], [x1, -200.0], [x1, 200.0], [x0, 200.0]].iter().map(|p| [p[0] * c - p[1] * s, p[0] * s + p[1] * c, z]).collect();
                    quad(&mut t, v[0], v[1], v[2], v[3]);
                };
                plate(-400.0, -wide / 2.0, 0.0);
                plate(wide / 2.0, 400.0, 6.0);
                let at = |x: f32| [x * c, x * s, 0.0];
                t.seeds = vec![at(-200.0), at(200.0)];
                assert_eq!(joined(&built(&t), at(-200.0), at(200.0)), whole, "щель {wide}, поворот {turned}");
            }
        }
        // Тонкая стена и низкая балка — не щель, даже если под ними нет пола.
        for (lo, hi) in [(0.0, 200.0), (60.0, 90.0)] {
            let mut t = Terrain::default();
            floor(&mut t, [-400.0, -200.0], [-6.0, 200.0], 0.0);
            floor(&mut t, [6.0, -200.0], [400.0, 200.0], 0.0);
            block(&mut t, [-3.0, -200.0, lo], [3.0, 200.0, hi]);
            t.seeds = vec![[-200.0, 0.0, 0.0], [200.0, 0.0, 0.0]];
            assert!(!joined(&built(&t), [-200.0, 0.0, 0.0], [200.0, 0.0, 0.0]), "{lo}–{hi}");
        }
    }
    /// Винтовая лестница лежит сама над собой: Recast делает из неё один пустой контур.
    #[test]
    fn a_spiral_staircase_stays_in_one_piece() {
        for (turns, out) in [(1.5f32, 150.0f32), (2.5, 160.0), (4.0, 200.0)] {
            let mut t = Terrain::default();
            let n = (turns * 24.0) as usize;
            for i in 0..n {
                let (a, b) = (i as f32 * 0.2618, (i + 1) as f32 * 0.2618);
                let p = |a: f32, r: f32| [a.cos() * r, a.sin() * r, (i + 1) as f32 * 9.0];
                quad(&mut t, p(a, 40.0), p(a, out), p(b, out), p(b, 40.0));
            }
            let end = (n as f32 - 1.0) * 0.2618;
            let (low, high) = ([95.0, 12.0, 9.0], [end.cos() * 95.0, end.sin() * 95.0, n as f32 * 9.0]);
            t.seeds = vec![low, high];
            let g = built(&t);
            assert!(joined(&g, low, high), "оборотов {turns}: {:?}", g.flaws);
            assert_eq!(g.flaws, [], "оборотов {turns}");
            sound(&g.draft);
        }
    }
    /// Самопроверка построения молчит на том, что построено целиком.
    #[test]
    fn a_finished_navmesh_has_no_tears() {
        assert_eq!(built(&room()).flaws, []);
    }
    #[test]
    fn low_ceilings_and_steep_slopes_stop_people() {
        let mut t = room();
        block(&mut t, [600.0, 0.0, 80.0], [1000.0, 800.0, 100.0]);
        let g = grow(&t, &Recipe::default(), None, IN).unwrap();
        assert!(g.draft.under([800.0, 400.0, 0.0]).is_none());
        let slope = |deg: f32| {
            let mut t = Terrain::default();
            let z = 1000.0 * deg.to_radians().tan();
            quad(&mut t, [0.0, 0.0, 0.0], [1000.0, 0.0, z], [1000.0, 1000.0, z], [0.0, 1000.0, 0.0]);
            grow(&t, &Recipe::default(), None, IN)
        };
        assert!(slope(30.0).is_ok());
        assert!(slope(70.0).is_err());
    }
    #[test]
    fn a_dead_end_at_the_border_is_left_out() {
        // Две площадки у восточной границы; дорога у соседа есть только к северной.
        let mut t = Terrain::default();
        floor(&mut t, [2000.0, 2500.0], [5000.0, 3500.0], 0.0);
        floor(&mut t, [2000.0, 500.0], [5000.0, 1500.0], 900.0);
        let home = Home::World(5, (0, 0));
        assert_eq!(grow(&t, &Recipe::default(), Some((0, 0)), home).unwrap().parts, 2, "соседей ещё нет: нужны обе");
        t.near.push(([CELL, 3400.0, 0.0], [CELL, 2600.0, 0.0]));
        let g = grow(&t, &Recipe::default(), Some((0, 0)), home).unwrap();
        assert_eq!((g.parts, g.dropped), (1, 1));
        assert!(g.draft.under([3000.0, 3000.0, 0.0]).is_some());
    }
    /// Мост через границу: в полосе вокруг ячейки земля и настил лежат друг над другом, но навмеша там быть не должно.
    #[test]
    fn a_bridge_over_the_border_does_not_spill_out() {
        let mut t = Terrain::default();
        floor(&mut t, [-500.0, -500.0], [CELL + 500.0, CELL + 500.0], 0.0);
        block(&mut t, [CELL - 800.0, 1800.0, 280.0], [CELL + 500.0, 2300.0, 300.0]);
        block(&mut t, [1800.0, CELL - 800.0, 280.0], [2300.0, CELL + 500.0, 300.0]);
        let r = Recipe { cell: 20.0, islands: true, ..Default::default() };
        let g = grow(&t, &r, Some((0, 0)), Home::World(5, (0, 0))).unwrap();
        assert!(g.draft.under([CELL - 100.0, 2000.0, 300.0]).is_some());
        let far = g.draft.verts.iter().flat_map(|p| [-p[0], -p[1], p[0] - CELL, p[1] - CELL]).fold(f32::MIN, f32::max);
        assert!(far <= 0.01, "навмеш вышел за ячейку на {far}");
    }
    /// На крутом склоне длинный край проходит через много высот; дорога соседа на другой высоте его не продолжает.
    #[test]
    fn a_slope_is_joined_only_where_the_heights_meet() {
        let mut t = Terrain::default();
        // Склон вдоль границы: от 0 до 1200 на трёх тысячах.
        quad(&mut t, [3000.0, 500.0, 0.0], [5000.0, 500.0, 0.0], [5000.0, 3500.0, 1200.0], [3000.0, 3500.0, 1200.0]);
        floor(&mut t, [500.0, 500.0], [2500.0, 3500.0], 0.0);
        t.seeds.push([1000.0, 1000.0, 0.0]);
        let slope = |near: [V3; 2]| { let t = Terrain { near: vec![(near[0], near[1])], ..t.clone() }; grow(&t, &Recipe { cell: 20.0, ..Default::default() }, Some((0, 0)), Home::World(5, (0, 0))).unwrap().parts };
        // Дорога проходит на высоте 100 там, где склон уже на высоте 1000.
        assert_eq!(slope([[CELL, 3100.0, 100.0], [CELL, 2900.0, 100.0]]), 1);
        assert_eq!(slope([[CELL, 3100.0, 1040.0], [CELL, 2900.0, 960.0]]), 2);
    }
    /// Остаётся пол, на котором кто-то стоит, а не всё, что рядом: ни верх стены, ни крышка стола никому не нужны.
    #[test]
    fn only_floors_someone_stands_on_are_kept() {
        let mut t = room();
        block(&mut t, [60.0, 0.0, 0.0], [400.0, 160.0, 90.0]);
        t.seeds = vec![[230.0, 190.0, 0.0]];
        let g = built(&t);
        assert_eq!((g.parts, g.dropped), (1, 1));
        assert!((0..g.draft.faces.len()).all(|f| g.draft.middle(f)[2] < 20.0));
        // Кто-то стоит наверху — верх тоже нужен.
        t.seeds.push([200.0, 80.0, 90.0]);
        assert_eq!(built(&t).parts, 2);
        // Мебель держит пол под собой, но не свою крышку.
        let mut t = room();
        block(&mut t, [300.0, 300.0, 0.0], [600.0, 560.0, 50.0]);
        t.seats = vec![[450.0, 430.0, 0.0]];
        assert_eq!(built(&t).parts, 1);
        // Под тем, кто сидит в нише, навмеша нет: берём ближайший кусок.
        let mut t = room();
        t.seeds = vec![[-60.0, 400.0, 30.0]];
        assert_eq!(built(&t).parts, 1);
    }
    #[test]
    fn outside_the_mesh_ends_exactly_at_the_cell_border() {
        // Холмы на девять ячеек вокруг.
        let mut t = Terrain::default();
        let n = 96;
        let z = |x: f32, y: f32| (x / 700.0).sin() * 120.0 + (y / 900.0).cos() * 150.0;
        let v: Vec<V3> = (0..=n).flat_map(|j| (0..=n).map(move |i| (i, j))).map(|(i, j)| { let (x, y) = (i as f32 * 128.0 - CELL, j as f32 * 128.0 - CELL); [x, y, z(x, y)] }).collect();
        let k: Vec<[u32; 3]> = (0..n).flat_map(|j| (0..n).flat_map(move |i| { let a = (j * (n + 1) + i) as u32; let b = a + n as u32 + 1; [[a, a + 1, b + 1], [a, b + 1, b]] })).collect();
        t.add(&v, &k);
        t.water.push(([0.0, 0.0], [CELL, CELL], -100.0));
        let r = Recipe { cell: 16.0, ..Default::default() };
        let one = grow(&t, &r, Some((0, 0)), Home::World(5, (0, 0))).unwrap();
        let two = grow(&t, &r, Some((1, 0)), Home::World(5, (1, 0))).unwrap();
        for g in [&one, &two] { sound(&g.draft) }
        assert!((total(&one.draft) / CELL / CELL - 1.0).abs() < 0.01);
        let c = one.draft.verts.iter().fold(([f32::MAX; 2], [f32::MIN; 2]), |(a, b), p| ([a[0].min(p[0]), a[1].min(p[1])], [b[0].max(p[0]), b[1].max(p[1])]));
        assert_eq!(c, ([0.0; 2], [CELL; 2]));
        // Высота навмеша близка к высоте земли.
        for i in 0..400 {
            let p = [(i % 20) as f32 * 200.0 + 60.0, (i / 20) as f32 * 200.0 + 60.0];
            let p = [p[0], p[1], z(p[0], p[1])];
            let h = height(one.draft.corners(one.draft.under(p).unwrap()), p).unwrap();
            assert!((h - p[2]).abs() < 40.0, "{p:?}: {h}");
        }
        let wet = one.draft.faces.iter().filter(|f| f.flags & flag::WATER != 0).count();
        assert!(wet > 0 && wet < one.draft.faces.len());
        eprintln!("ячейка: {} треугольников, сосед {}", one.draft.faces.len(), two.draft.faces.len());
    }
}
