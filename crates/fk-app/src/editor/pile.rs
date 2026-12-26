//! «Собрать в одну статику»: выбранные неподвижные предметы становятся одной моделью и одним объектом.
use super::*;
use crate::jobs::{Job, Poll};
use fk_core::place::{angles, matrix};
use fk_core::world::Spot;
use fk_core::plugin::write_atomic;
use fk_model::assets::Assets;
use fk_model::nif::graft::{join, solid, split, unfit, Part};
use fk_model::nif::{raw::Raw, Nif, Transform};
use fk_model::scene::Scene;
use std::path::{Path, PathBuf};

/// Что годится: модели по объектам, и кто не подошёл с причиной.
#[derive(Default)]
pub struct Sorted {
    good: Vec<(Key, Arc<Raw>)>,
    pub bad: Vec<(Key, String)>,
}
pub struct Pile {
    pub name: String,
    looking: Option<Job<Sorted>>,
    pub got: Option<Sorted>,
}
/// Прочитать модели и отобрать те, что можно сложить без потерь.
fn sort(s: &fk_core::session::Snapshot, a: &Assets, keys: &[Key]) -> Sorted {
    let mut seen: HashMap<String, Result<Arc<Raw>, String>> = HashMap::new();
    let mut out = Sorted::default();
    for k in keys {
        if let Some(why) = s.unpilable(*k) { out.bad.push((*k, why)); continue }
        let p = s.placed(*k).unwrap();
        let path = Assets::normal(&s.look(p.base.unwrap()).path, "meshes");
        let m = seen.entry(path.clone()).or_insert_with(|| {
            let b = a.read(&path).map_err(|e| format!("{e:#}"))?.ok_or_else(|| tf!("нет файла модели {path}"))?;
            let r = Raw::read(&b).map_err(|e| format!("{e:#}"))?;
            unfit(&r).map_or(Ok(Arc::new(r)), Err)
        });
        match m {
            // Тело столкновений игра с размером узла не сопоставляет: проверить это без игры нельзя.
            Ok(m) if p.spot.scale != 1.0 && solid(m) => out.bad.push((*k, t!("размер не 1, а у модели есть столкновения").into())),
            Ok(m) => out.good.push((*k, m.clone())),
            Err(e) => out.bad.push((*k, e.clone())),
        }
    }
    // В одну модель идут файлы одного формата; остаётся тот, которого больше.
    let new = out.good.iter().filter(|g| g.1.bs == 100).count() * 2 >= out.good.len();
    let (good, other): (Vec<_>, Vec<_>) = out.good.into_iter().partition(|g| (g.1.bs == 100) == new);
    out.good = good;
    out.bad.extend(other.into_iter().map(|g| (g.0, t!("модель другого формата, чем у большинства").into())));
    out
}
/// Свободное имя файла: чужая или прежняя модель не затирается.
fn free_path(data: &Path, folder: &str, plugin: &str, name: &str) -> (PathBuf, String) {
    let dir = ["meshes", folder, plugin].iter().fold(data.to_path_buf(), |p, x| env::subdir(&p, x));
    (1..).map(|i| if i == 1 { format!("{name}.nif") } else { format!("{name}_{i}.nif") }).map(|f| (dir.join(&f), format!("{folder}\\{plugin}\\{f}"))).find(|x| !x.0.exists()).unwrap()
}
/// Границы модели по её формам.
fn bounds(b: &[u8]) -> anyhow::Result<[[f32; 3]; 2]> {
    let s = Scene::new(&Nif::read(b)?);
    let mut v = [[f32::MAX; 3], [f32::MIN; 3]];
    for m in s.meshes.iter().filter(|m| !m.at.wire) {
        for p in &m.verts.pos {
            let p = m.world.point(*p);
            for i in 0..3 { (v[0][i], v[1][i]) = (v[0][i].min(p[i]), v[1][i].max(p[i])) }
        }
    }
    anyhow::ensure!(v[0][0] <= v[1][0], t!("в модели нет ни одной формы"));
    Ok(v)
}

impl Editor {
    pub(super) fn open_pile(&mut self) {
        let (keys, s, data) = (self.world.picked.clone(), self.s.share(), self.data());
        let names: Vec<String> = self.s.base.plugins.iter().map(|p| p.name.clone()).collect();
        let base = keys.last().and_then(|k| self.s.placed(*k)?.base).and_then(|b| self.s.row(b)).map_or(String::new(), |r| r.edid.to_string());
        let name = (1..).map(|i| format!("{base}Pile{i:02}")).find(|n| self.s.resolve(n).is_err()).unwrap();
        self.pile = Some(Pile { name, got: None, looking: Some(Job::spawn(&self.work.ctx, move || sort(&s, &Assets::open(&data, &names), &keys))) });
    }
    pub(super) fn pile_window(&mut self, ctx: &egui::Context) {
        let Some(mut p) = self.pile.take() else { return };
        if let Some(j) = p.looking.take() {
            match j.poll() {
                Poll::Ready(v) => p.got = Some(v),
                Poll::Wait => p.looking = Some(j),
                Poll::Dead => return self.say(t!("Чтение моделей прервалось, подробности в crash.log"), true),
            }
        }
        let (mut open, mut go) = (true, false);
        egui::Window::new(t!("Собрать в одну статику")).id(egui::Id::unique("pile")).open(&mut open).collapsible(false).resizable(false).default_width(480.0).default_pos(ctx.content_rect().center() - egui::vec2(240.0, 200.0)).show(ctx, |ui| {
            let Some(got) = &p.got else { ui.horizontal(|ui| { ui.spinner(); ui.label(t!("Читаю модели…")); }); return };
            ui.label(tf!("Подходит объектов: {}", got.good.len()));
            if !got.bad.is_empty() {
                ui.colored_label(ACCENT, tf!("Не подходит: {}. Они останутся на месте", got.bad.len()));
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| for (k, why) in &got.bad { ui.label(format!("{}: {why}", self.s.placed(*k).and_then(|p| p.base).map_or_else(|| self.s.describe_nested(*k), |b| self.s.describe(b)))); });
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("EditorID:");
                named(ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(260.0)), t!("EditorID новой статики"));
            });
            ui.weak(t!("Модель запишется в Data\\meshes\\scol. Столкновения частей сохраняются. Отмена вернёт объекты, а файл останется"));
            ui.add_space(4.0);
            go = ui.add_enabled(got.good.len() > 1 && !p.name.trim().is_empty(), egui::Button::new(t!("Собрать модель"))).clicked();
        });
        if !go {
            if open { self.pile = Some(p) }
            return;
        }
        let (name, data, plugin) = (p.name.trim().to_string(), self.data(), self.s.active_name().to_string());
        if let Err(e) = self.s.check_name(&name) {
            self.say(format!("{e:#}"), true);
            self.pile = Some(p);
            return;
        }
        let good = p.got.unwrap().good;
        // Модели читаются и пишутся в фоне, каким бы малым ни был выбор.
        self.run(t!("Сборка статики"), usize::MAX, move |s| {
            let spots: Vec<Spot> = good.iter().map(|g| s.placed(g.0).map(|p| p.spot).ok_or_else(|| anyhow::anyhow!(t!("это не размещённый объект")))).collect::<anyhow::Result<_>>()?;
            // Начало сборки — под серединой, на самой низкой точке установки.
            let mid = |i: usize| { let (a, b) = spots.iter().fold((f32::MAX, f32::MIN), |x, s| (x.0.min(s.pos[i]), x.1.max(s.pos[i]))); ((a + b) / 2.0).round() };
            let home = [mid(0), mid(1), spots.iter().map(|s| s.pos[2]).fold(f32::MAX, f32::min).round()];
            let parts: Vec<Part> = good.iter().zip(&spots).map(|(g, p)| Part {
                model: &g.1,
                name: s.placed(g.0).and_then(|p| p.base).map_or(String::new(), |b| s.stable(b)),
                at: Transform { t: std::array::from_fn(|i| p.pos[i] - home[i]), r: matrix(p.rot), s: p.scale },
            }).collect();
            let nif = join(&name, &parts)?.write();
            let b = bounds(&nif)?;
            let (file, model) = free_path(&data, "scol", &plugin, &name);
            std::fs::create_dir_all(file.parent().unwrap())?;
            write_atomic(&file, &nif)?;
            let keys: Vec<Key> = good.iter().map(|g| g.0).collect();
            s.pile(&keys, &name, &model, b, Spot { pos: home, ..Default::default() }).inspect_err(|_| drop(std::fs::remove_file(&file))).map(|k| (k, model))
        }, |e, r| {
            if let Some((k, _)) = e.done(r, |(_, m)| Some(tf!("Собрано в одну модель: {m}. Ctrl+Z вернёт объекты"))) { e.pick_new(vec![k]) }
        });
    }
    /// Там, где модели выбранных статик сходятся, сделать нормали и касательные общими: шов в освещении пропадает.
    pub(super) fn smooth_seams(&mut self) {
        let (keys, data, plugin) = (self.world.picked.clone(), self.data(), self.s.active_name().to_string());
        let names: Vec<String> = self.s.base.plugins.iter().map(|p| p.name.clone()).collect();
        self.run(t!("Сглаживание стыка"), usize::MAX, move |s| {
            let a = Assets::open(&data, &names);
            let (mut good, mut bad) = (vec![], vec![]);
            for k in keys {
                let model = || -> anyhow::Result<(Raw, String, Spot)> {
                    if let Some(why) = s.unshapable(k) { anyhow::bail!(why) }
                    let p = s.placed(k).unwrap();
                    let path = Assets::normal(&s.look(p.base.unwrap()).path, "meshes");
                    let r = Raw::read(&a.read(&path)?.ok_or_else(|| anyhow::anyhow!(tf!("нет файла модели {path}")))?)?;
                    anyhow::ensure!(r.bs == 100, t!("модель старого Skyrim: у неё другая запись вершин"));
                    let name = path.rsplit('\\').next().unwrap_or(&path).trim_end_matches(".nif").to_string();
                    Ok((r, name, p.spot))
                };
                match model() { Ok(m) => good.push((k, m)), Err(e) => bad.push(format!("{}: {e:#}", s.describe_nested(k))) }
            }
            anyhow::ensure!(good.len() > 1, tf!("нужны хотя бы две статики с моделями. {}", bad.join("; ")));
            // Считать от первого объекта: далеко от начала мира у чисел не хватает точности.
            let home = good[0].1.2.pos;
            let sides: Vec<(&Raw, Transform)> = good.iter().map(|(_, (r, _, p))| (r, Transform { t: std::array::from_fn(|i| p.pos[i] - home[i]), r: matrix(p.rot), s: p.scale })).collect();
            let w = fk_model::nif::seam::weld(&sides)?;
            anyhow::ensure!(w.points > 0 || w.even == 0, tf!("стык и так ровный: общих точек {}, направления в них одинаковы", w.even));
            anyhow::ensure!(w.points > 0, t!("у выбранных моделей нет общих точек: они не сходятся вплотную"));
            let mut made = vec![];
            let mut list = vec![];
            let r = (|| {
                for ((k, (_, name, _)), m) in good.iter().zip(&w.models) {
                    let Some(m) = m else { continue };
                    let (file, model) = free_path(&data, "seams", &plugin, name);
                    std::fs::create_dir_all(file.parent().unwrap())?;
                    write_atomic(&file, &m.write())?;
                    made.push(file);
                    list.push((*k, model));
                }
                s.reshape(&list)
            })();
            r.inspect_err(|_| made.iter().for_each(|f| drop(std::fs::remove_file(f)))).map(|v| (v.len(), w.points, bad))
        }, |e, r| {
            e.done(r, |(n, p, bad)| Some(tf!("Стык сглажен: общих точек {p}, новых моделей {n}. Ctrl+Z вернёт прежние{}", if bad.is_empty() { String::new() } else { tf!(". Пропущено: {}", bad.join("; ")) })));
        });
    }
    /// Разобрать сборную статику: части встают туда, где стояли.
    pub(super) fn unpile(&mut self, k: Key) {
        let names: Vec<String> = self.s.base.plugins.iter().map(|p| p.name.clone()).collect();
        let data = self.data();
        self.run(t!("Разборка статики"), usize::MAX, move |s| {
            let p = s.placed(k).ok_or_else(|| anyhow::anyhow!(t!("это не размещённый объект")))?;
            let path = Assets::normal(&p.base.map_or(String::new(), |b| s.look(b).path), "meshes");
            let b = Assets::open(&data, &names).read(&path)?.ok_or_else(|| anyhow::anyhow!(tf!("нет файла модели {path}")))?;
            let at = Transform { t: p.spot.pos, r: matrix(p.spot.rot), s: p.spot.scale };
            let mut lost = 0;
            let parts: Vec<(Key, Spot)> = split(&Raw::read(&b)?).into_iter().filter_map(|(n, t)| {
                let base = s.from_stable(&n);
                lost += base.is_none() as usize;
                let w = at.then(&t);
                Some((base?, Spot { pos: w.t, rot: angles(w.r), scale: w.s }))
            }).collect();
            anyhow::ensure!(lost == 0 || parts.is_empty(), tf!("не разобрать: у частей ({lost}) основы нет среди загруженных плагинов"));
            s.unpile(k, &parts)
        }, |e, r| {
            if let Some(v) = e.done(r, |v| Some(tf!("Разобрано на части: {}", v.len()))) { e.pick_new(v) }
        });
    }
}
