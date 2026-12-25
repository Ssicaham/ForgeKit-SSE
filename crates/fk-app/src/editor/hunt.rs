//! «Найти и заменить»: в выбранном, в открытой ячейке, во всём мире или во всей игре.
use super::*;
use fk_core::hunt::Found;
use fk_core::stage::Area;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Scope {
    Picked,
    #[default]
    Cell,
    World,
    Game,
}
impl Scope {
    const ALL: [Scope; 4] = [Scope::Picked, Scope::Cell, Scope::World, Scope::Game];
    fn title(self) -> &'static str {
        match self {
            Scope::Picked => t!("в выбранном"),
            Scope::Cell => t!("в открытой ячейке"),
            Scope::World => t!("во всём этом мире"),
            Scope::Game => t!("во всей игре"),
        }
    }
    fn far(self) -> bool {
        matches!(self, Scope::World | Scope::Game)
    }
}
/// Что искали: по этому видно, что найденное устарело.
type Asked = (u64, String, Option<Key>);
#[derive(Default)]
pub struct Find {
    pub what: String,
    pub with: String,
    pub scope: Scope,
    at: usize,
    pub(super) focus: bool,
    far: Option<(Asked, Arc<Vec<Found>>)>,
    rx: Option<(Asked, Receiver<Vec<Found>>)>,
}

impl Editor {
    /// Мир, который открыт в окне; у внутренней ячейки его нет.
    fn world_here(&self) -> Option<Key> {
        match self.world.area { Some(Area::Outside(w, _)) => Some(w), _ => None }
    }
    /// Что подходит под строку поиска. Во всём мире ищет другой поток, и список догоняет строку.
    fn found(&self) -> Arc<Vec<Found>> {
        let Some(f) = &self.world.find else { return Default::default() };
        if f.scope.far() { return f.far.as_ref().map(|x| x.1.clone()).unwrap_or_default() }
        let Some(s) = &self.world.stage else { return Default::default() };
        let words: Vec<String> = f.what.to_lowercase().split_whitespace().map(String::from).collect();
        if words.is_empty() { return Default::default() }
        Arc::new(s.things.iter().filter(|t| f.scope == Scope::Cell || self.world.picked.contains(&t.at.key)).filter(|t| {
            let n = format!("{}\n{}\n{}\n{}", t.look.name, t.at.edid, sig_str(t.look.sig), self.s.form_id(t.at.key)).to_lowercase();
            words.iter().all(|w| n.contains(w))
        }).map(|t| Found { cell: t.at.cell, key: t.at.key, base: t.at.base }).collect())
    }
    fn seek_far(&mut self, ctx: &egui::Context) {
        let here = self.world_here();
        let Some(f) = &mut self.world.find else { return };
        if !f.scope.far() { f.rx = None; return }
        if let Some((a, rx)) = &f.rx {
            match rx.try_recv() {
                Ok(v) => { f.far = Some((a.clone(), Arc::new(v))); f.rx = None }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => f.rx = None,
                Err(_) => ctx.request_repaint_after(Duration::from_millis(50)),
            }
        }
        let ask: Asked = (self.s.revision, f.what.trim().to_lowercase(), here.filter(|_| f.scope == Scope::World));
        // По одной букве найдётся полмира.
        if ask.1.chars().count() < 2 { f.far = None; return }
        if f.rx.is_none() && f.far.as_ref().is_none_or(|x| x.0 != ask) {
            let (tx, rx) = channel();
            let s = self.s.share();
            let (a, c) = (ask.clone(), ctx.clone());
            std::thread::spawn(move || { let _ = tx.send(s.hunt(&a.1, a.2)); c.request_repaint(); });
            f.rx = Some((ask, rx));
        }
    }
    /// Показать найденное: в открытой сцене — выбрать, иначе открыть его ячейку.
    pub(super) fn show_found(&mut self, f: Found) {
        if self.world.stage.as_ref().is_some_and(|s| s.thing(f.key).is_some()) {
            self.world.picked = vec![f.key];
            let t = self.world.chosen();
            self.world.focus(&t);
        } else {
            self.open_cell(f.cell, Some(f.key));
        }
    }
    /// Показать следующий или предыдущий из найденных.
    pub(super) fn find_next(&mut self, by: i32) {
        let all = self.found();
        let Some(f) = self.world.find.as_mut().filter(|_| !all.is_empty()) else { return };
        // Первый переход — к первому найденному, а не ко второму.
        let was = self.world.picked.last().and_then(|k| all.iter().position(|a| a.key == *k));
        f.at = was.map_or(0, |i| (i as i32 + by).rem_euclid(all.len() as i32) as usize);
        let to = all[f.at];
        self.show_found(to);
    }
    pub(super) fn find_ui(&mut self, ctx: &egui::Context) {
        self.seek_far(ctx);
        let all = self.found();
        let keys = self.bound();
        let here = self.world_here();
        let Some(mut f) = self.world.find.take() else { return };
        let (mut open, mut next, mut every, mut swap, mut go) = (true, 0, false, false, None);
        egui::Window::new(t!("Найти и заменить объекты")).id(egui::Id::unique("hunt")).open(&mut open).collapsible(false).default_size([460.0, 380.0]).default_pos(ctx.content_rect().center() - egui::vec2(230.0, 60.0)).show(ctx, |ui| {
            egui::Grid::new("find").num_columns(2).show(ui, |ui| {
                ui.label(t!("Найти:"));
                let r = named(ui.add(egui::TextEdit::singleline(&mut f.what).hint_text(t!("базовый объект, имя, тип или FormID")).desired_width(300.0)), t!("Найти объект"));
                if std::mem::take(&mut f.focus) { r.request_focus() }
                if r.lost_focus() && ui.input(|i| i.key_pressed(K::Enter)) { next = 1 }
                ui.end_row();
                ui.label(t!("Где:"));
                named(egui::ComboBox::from_id_salt("where").selected_text(f.scope.title()).width(300.0).show_ui(ui, |ui| for s in Scope::ALL {
                    ui.add_enabled_ui(s != Scope::World || here.is_some(), |ui| ui.selectable_value(&mut f.scope, s, s.title()));
                }).response, t!("Где искать"));
                ui.end_row();
                ui.label(t!("Заменить на:"));
                named(ui.add(egui::TextEdit::singleline(&mut f.with).hint_text(t!("EditorID базового объекта")).desired_width(300.0)), t!("Заменить на"));
                ui.end_row();
            });
            ui.horizontal(|ui| {
                if f.rx.is_some() { ui.spinner(); }
                ui.weak(tf!("Найдено: {}", all.len()));
                ui.add_enabled_ui(!all.is_empty(), |ui| {
                    if ui.button(t!("Предыдущий")).on_hover_text(keys.text(Cmd::FindBack)).clicked() { next = -1 }
                    if ui.button(t!("Следующий")).on_hover_text(keys.text(Cmd::FindNext)).clicked() { next = 1 }
                    every = ui.add_enabled(!f.scope.far(), egui::Button::new(t!("Выбрать все"))).clicked();
                    // Пока идёт поиск, список может быть от прошлой строки.
                    swap = ui.add_enabled(!f.with.trim().is_empty() && f.rx.is_none(), egui::Button::new(t!("Заменить все"))).on_hover_text(t!("Чужие объекты получат правку в активном плагине. Отмена — одним шагом")).clicked();
                });
            });
            if all.is_empty() { return }
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(320.0).show_rows(ui, 20.0, all.len(), |ui, r| for x in &all[r] {
                let base = x.base.map_or(t!("без основы").to_string(), |b| self.s.row(b).map_or_else(|| self.s.describe(b), |r| r.edid.to_string()));
                let place = if f.scope.far() { format!(" — {}", self.s.describe_nested(x.cell)) } else { String::new() };
                let on = self.world.picked.contains(&x.key);
                if ui.add(egui::Button::selectable(on, format!("{base} · {}{place}", self.s.form_id(x.key))).truncate().min_size([ui.available_width(), 18.0].into())).clicked() { go = Some(*x) }
            });
        });
        let (with, far) = (f.with.trim().to_string(), f.scope.far());
        self.world.find = open.then_some(f);
        if next != 0 { self.find_next(next) }
        if let Some(x) = go { self.show_found(x) }
        if every { self.world.picked = all.iter().map(|f| f.key).collect() }
        if swap {
            let v: Vec<Key> = all.iter().map(|f| f.key).collect();
            let n = v.len();
            match self.s.resolve(&with) {
                Err(e) => self.say(format!("{e:#}"), true),
                Ok(b) if far => self.run(t!("Замена объектов"), n, move |s| s.swap_base(&v, b), move |e, r| { e.done(r, |_| Some(tf!("Заменено объектов: {}", n))); }),
                Ok(b) => { let r = self.s.swap_base(&v, b); self.done(r, |_| Some(tf!("Заменено объектов: {}", n))); }
            }
        }
    }
}
