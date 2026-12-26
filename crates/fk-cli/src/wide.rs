//! `world Data Мод.esp МИР ДЕЙСТВИЕ`: то же, что меню «Мир» в окне, — навмеш, высоты, перенос ячеек, карта высот, дальний вид.
use crate::work::{open, output, spare, Args, Mod};
use anyhow::{bail, ensure, Context, Result};
use fk_core::grow::Recipe;
use fk_core::relief::Lay;
use fk_core::session::Key;
use fk_core::shift::{Block, Parts, Shift};
use fk_model::assets::Assets;
use fk_model::chart::{Chart, Legend, Tune};
use fk_model::making::{self, Course, Outcome};
use fk_physics::field::{grow_all, write_tops, Over};
use std::path::Path;

type Grid = (i32, i32);
/// Вместо мира: помещения плагина, с ключом `--whole` — все.
const ROOMS: &str = "rooms";

fn numbers<T: std::str::FromStr>(t: &str, n: std::ops::RangeInclusive<usize>, what: &str) -> Result<Vec<T>> {
    t.split(',').map(|x| x.trim().parse().ok()).collect::<Option<Vec<T>>>().filter(|v| n.contains(&v.len())).with_context(|| tf!("{what}: числа через запятую"))
}
fn block(a: &Args) -> Result<Option<Block>> {
    a.get("--cells").map(|t| numbers::<i32>(t, 4..=4, "--cells").map(|v| Block::new((v[0], v[1]), (v[2], v[3])))).transpose()
}
fn parts(a: &Args) -> Result<Parts> {
    let Some(t) = a.get("--what") else { return Ok(Parts::default()) };
    let mut p = Parts { refs: false, navs: false, land: false, cell: false };
    for x in t.split(',') {
        match x.trim() { "refs" => p.refs = true, "navs" => p.navs = true, "land" => p.land = true, "cell" => p.cell = true, x => bail!(tf!("--what: refs, navs, land, cell, а не {x}")) }
    }
    Ok(p)
}
fn said(o: &Outcome) {
    o.notes.iter().for_each(|n| println!("{n}"));
    println!("{}", tf!("Записано файлов: {}, {} КБ", o.files, o.bytes / 1024));
    if let Some(p) = &o.spare { println!("{}", tf!("Прежние файлы — в {}", p.display())) }
}

pub fn run(a: &Args) -> Result<bool> {
    let (name, act) = (a.word(2, t!("EditorID мира"))?.to_string(), a.word(3, t!("действие"))?.to_string());
    let mut m = open(a)?;
    let rooms = name == ROOMS;
    let world: Option<Key> = if rooms { None } else {
        let w = m.s.resolve(&name)?;
        ensure!(m.s.sig_of(w) == Some(*b"WRLD"), tf!("{} — не мир", name));
        Some(w)
    };
    let the = || world.with_context(|| tf!("{act}: нужен мир, а не помещения"));
    let block = block(a)?;
    let cells: Vec<(Grid, Key)> = match (world, block) {
        (Some(w), Some(b)) => b.grids().filter_map(|g| Some((g, m.s.grid_cell(w, g)?))).collect(),
        (Some(w), None) if a.on("--whole") => m.s.map().world(w).map(|w| w.grid.iter().map(|(g, c)| (*g, *c)).collect()).unwrap_or_default(),
        (Some(w), None) => m.s.touched_cells(w),
        _ => vec![],
    };
    let inside: Vec<Key> = match (rooms, a.on("--whole")) { (true, true) => m.s.map().inside, (true, false) => m.s.touched_rooms(), _ => vec![] };
    let keys: Vec<Key> = cells.iter().map(|c| c.1).chain(inside.iter().copied()).collect();
    let (course, auto) = (Course::default(), a.on("--auto"));
    let assets = |m: &Mod| Assets::open(&m.data, &m.names);
    let tile = || -> Result<(i32, Grid)> {
        let v = numbers::<i32>(a.get("--cell").context(t!("нужен ключ --cell x,y"))?, 2..=2, "--cell")?;
        Ok((a.get("--level").unwrap_or("4").parse().context(t!("уровни: 4, 8, 16, 32 через запятую"))?, (v[0], v[1])))
    };
    match act.as_str() {
        "navmesh" => {
            let over = match a.get("--over") { None | Some("auto") => Over::Auto, Some("empty") => Over::Empty, Some("all") => Over::All, Some(x) => bail!(tf!("--over: empty, auto или all, а не {x}")) };
            let files = assets(&m);
            let (n, bad, j) = grow_all(&mut m.s, &files, &course, world, cells, inside, &Recipe::default(), over, a.on("--covers"))?;
            bad.iter().for_each(|b| println!("{b}"));
            println!("{}", tf!("Навмеш построен в ячейках: {n}. Не вышло: {}. Переходов {}, дверей {}", bad.len(), j.links, j.doors));
        }
        "join" => {
            let (n, j) = m.s.finalize(&keys, a.on("--force"), &mut |_| true)?;
            println!("{}", tf!("Связано ячеек: {n}. Новых переходов {}, убрано мёртвых {}, дверей {}", j.links, j.gone, j.doors));
        }
        // Файл не меняется: только таблица и код выхода.
        "loose" => {
            let r = m.s.loose_report(&keys);
            output(a, &r.text())?;
            return Ok(r.lines.is_empty());
        }
        "no-navmesh" => println!("{}", tf!("Удалено навмешей: {}", m.s.clear_navs(&keys, auto)?)),
        "no-islands" => { let n = m.s.drop_islands(&keys, auto)?; println!("{}", tf!("Убрано островов: {}, навмешей изменено {}", n.1, n.0)) }
        "no-covers" => println!("{}", tf!("Укрытия убраны у навмешей: {}", m.s.clear_covers(&keys, auto)?)),
        "heights" => {
            let (w, files) = (the()?, assets(&m));
            let n = write_tops(&mut m.s, &files, &course, w, &cells)?;
            println!("{}", tf!("Наибольшие высоты: просмотрено ячеек {}, изменено {n}", cells.len()));
        }
        "normals" => { let w = the()?; println!("{}", tf!("Нормали пересчитаны у ячеек: {}", m.s.renew_normals(w, &cells.iter().map(|c| c.0).collect::<Vec<_>>())?)) }
        "sight" => {
            let w = the()?;
            let q = fk_model::lodgen::quads(&m.s, &assets(&m), w).context(t!("в мире нет ни одной ячейки с землёй"))?;
            let v = m.s.look_around(w, q, &cells, &|| true).unwrap_or_default();
            let r = m.s.set_sight(q, v)?;
            println!("{}", tf!("Видимость посчитана у ячеек: {}, изменилась у {}. Закрыто горами {:.0} % плиток", r.cells, r.changed, r.hidden * 100.0));
        }
        "large" => { let w = the()?; let l = m.s.large_refs(w); println!("{}", tf!("Крупных объектов в списке мира: {}", m.s.set_large(w, &l)?)) }
        "move" => {
            let v = numbers::<f32>(a.get("--by").context(t!("нужен ключ --by восток,север[,вверх]"))?, 2..=3, "--by")?;
            let from = block.context(t!("нужен ключ --cells запад,юг,восток,север"))?;
            let r = m.s.shift_cells(&Shift { world: the()?, from, by: (v[0] as i32, v[1] as i32), z: v.get(2).copied().unwrap_or(0.0), what: parts(a)?, seam: true })?;
            println!("{}", tf!("Перенесено ячеек: {}. Объектов {}, навмешей {}, земли {}", r.cells, r.refs, r.navs, r.lands));
        }
        "clear" => {
            let (r, e) = m.s.clear_cells(the()?, &block.context(t!("нужен ключ --cells запад,юг,восток,север"))?, parts(a)?)?;
            println!("{}", tf!("Очищено ячеек: {}. Объектов удалено {}, отключено чужих {}, навмешей {}, земли {}", r.cells, e.gone, e.off, r.navs, r.lands));
        }
        "map-out" => {
            let (w, to) = (the()?, a.word(4, t!("файл карты"))?);
            let b = block.or_else(|| m.s.world_block(w)).context(t!("в мире нет ни одной ячейки с землёй"))?;
            let l = Chart::write(Path::new(to), &m.s.relief(w, &b)?, &name)?;
            println!("{}", tf!("Карта {} × {} записана: {}. Чёрный — {:.0}, белый — {:.0}", l.size.0, l.size.1, to, l.black, l.white));
            return Ok(true);
        }
        "map-in" => {
            let (w, from) = (the()?, Path::new(a.word(4, t!("файл карты"))?));
            let l = Legend::beside(from);
            let b = block.or(l.as_ref().map(|l| l.block)).context(t!("нужен ключ --cells запад,юг,восток,север"))?;
            let c = Chart::read(from, l.as_ref().map(|l| l.size).or(Some((b.size().0 as usize * 32 + 1, b.size().1 as usize * 32 + 1)))).or_else(|_| Chart::read(from, None))?;
            let height = |k: &str, was: Option<f32>| a.get(k).map_or(Ok(was), |t| t.parse().map(Some).with_context(|| tf!("{k}: нужно число")));
            let (black, white) = (height("--black", l.as_ref().map(|l| l.black))?, height("--white", l.as_ref().map(|l| l.white))?);
            let (black, white) = black.zip(white).context(t!("нужны высоты чёрного и белого: --black и --white"))?;
            let was = m.s.relief(w, &b)?;
            let mut r = was.clone();
            c.fill(&mut r, &Tune { black, white, flip: false });
            let n = m.s.lay_relief(w, &r, Some(&was), Lay { all: true, ..Default::default() })?;
            println!("{}", tf!("Земля записана: ячеек {}, из них новых {}", n.cells, n.new));
        }
        "mesh-out" => {
            let (l, g) = tile()?;
            let to = a.word(4, t!("файл сетки"))?;
            let (_, text) = making::export_mesh(&m.s, &m.data, &m.names, the()?, l, g)?;
            fk_core::plugin::write_atomic(Path::new(to), text.as_bytes())?;
            println!("{}", tf!("Записано: {}", to));
            return Ok(true);
        }
        "mesh-in" => {
            let (l, g) = tile()?;
            let text = std::fs::read_to_string(a.word(4, t!("файл сетки"))?)?;
            said(&making::import_mesh(&m.s, &m.data, &m.data, &m.names, the()?, l, g, &text)?);
            return Ok(true);
        }
        "stats" => { output(a, &making::lod_stats(&m.s, &m.data, &m.names, the()?)?.text())?; return Ok(true) }
        x => bail!(tf!("нет действия {x}; есть {}", ACTIONS.join(", "))),
    }
    if !m.s.dirty() { println!("{}", t!("Изменений нет")); return Ok(true) }
    if let Some(b) = m.s.save(&spare(), false)? { println!("{}", tf!("Прежний плагин — в {}", b.display())) }
    Ok(true)
}
pub const ACTIONS: [&str; 17] = ["navmesh", "join", "loose", "no-navmesh", "no-islands", "no-covers", "heights", "normals", "sight", "large", "move", "clear", "map-out", "map-in", "mesh-out", "mesh-in", "stats"];
