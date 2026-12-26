//! Карточка «Что выпадет» у списков уровней, сундуков, комплектов одежды и NPC.
use super::*;
use crate::jobs::{Job, Poll};
use fk_core::loot::{Haul, Loot};

/// Дольше список в карточке не показывается: остальное прячет таблицу полей.
const SHOWN: usize = 200;

pub struct LootView {
    pub level: i64,
    seed: u64,
    /// Для чего посчитано: запись, ревизия, уровень, бросок.
    made: Option<((Key, u64, i64, u64), Vec<Loot>, Vec<String>)>,
    /// Добыча зоны: для какой записи, ревизии и уровня.
    pub haul: Option<((Key, u64, i64), Haul)>,
    digging: Option<((Key, u64, i64), Job<Haul>)>,
    /// Авторасчёт показанной записи.
    sums: Option<((Key, u64), Vec<fk_core::calc::Sum>)>,
}
impl Default for LootView {
    fn default() -> LootView {
        LootView { level: 20, seed: 1, made: None, haul: None, digging: None, sums: None }
    }
}
fn percent(x: f64) -> String {
    let x = x * 100.0;
    if x > 0.0 && x < 0.1 { "< 0,1".into() } else if x == x.round() || x >= 10.0 && x < 99.5 { format!("{x:.0}") } else { format!("{x:.1}").replace('.', ",") }
}

impl Editor {
    pub(super) fn loot_card(&mut self, ui: &mut Ui, k: Key) {
        let mut open = None;
        egui::CollapsingHeader::new(t!("Что выпадет")).id_salt("loot").show(ui, |ui| {
            let w = &mut self.loot;
            ui.horizontal(|ui| {
                ui.label(t!("Уровень игрока"));
                named(ui.add(egui::DragValue::new(&mut w.level).range(1..=255)), t!("Уровень игрока"));
                if ui.button(t!("Бросить")).on_hover_text(t!("Другой случайный результат, как «Preview Calculated Result» в CK")).clicked() { w.seed = w.seed.wrapping_add(0x9E37_79B9_7F4A_7C15) }
            });
            let key = (k, self.s.revision, w.level, w.seed);
            if w.made.as_ref().is_none_or(|m| m.0 != key) {
                let (v, notes) = self.s.loot(k, w.level, w.seed);
                w.made = Some((key, v, notes));
            }
            let Some((_, v, notes)) = &w.made else { return };
            for n in notes { ui.colored_label(ACCENT, n); }
            let name = |k: Key| self.s.row(k).map_or_else(|| self.s.describe(k), |r| if r.name.is_empty() { r.edid.to_string() } else { r.name.to_string() });
            for (n, l) in v.iter().enumerate() {
                if !l.title.is_empty() { ui.strong(l.title); }
                let sample = l.sample.iter().map(|(k, n)| if *n > 1 { format!("{} ×{n}", name(*k)) } else { name(*k) }).collect::<Vec<_>>().join(", ");
                ui.label(tf!("Пример: {}", if sample.is_empty() { t!("ничего").to_string() } else { sample }));
                if l.nothing > 0.0 { ui.weak(tf!("Ничего не выпадет: {}%", percent(l.nothing))); }
                egui::ScrollArea::vertical().id_salt(("loot rows", n)).max_height(220.0).show(ui, |ui| {
                    egui::Grid::new(("loot", n)).num_columns(3).striped(true).show(ui, |ui| {
                        for x in l.shares.iter().take(SHOWN) {
                            ui.label(tf!("{}%", percent(x.chance))).on_hover_text(t!("Шанс получить хотя бы один"));
                            ui.weak(format!("{:.2}", x.mean).replace('.', ",")).on_hover_text(t!("В среднем"));
                            if ui.link(name(x.key)).on_hover_text(self.s.describe(x.key)).clicked() { open = Some(x.key) }
                            ui.end_row();
                        }
                    });
                    if l.shares.len() > SHOWN { ui.weak(tf!("Показаны первые {}, всего {}", SHOWN, l.shares.len())); }
                });
            }
            if v.iter().all(|l| l.shares.is_empty()) { ui.weak(t!("ничего")); }
        });
        if let Some(k) = open { if self.mode == Mode::Table { self.goto(k) } else { self.open(k) } }
    }
    /// Добыча всей зоны столкновений. Обходит все её ячейки, поэтому считается в фоне.
    pub(super) fn haul_card(&mut self, ui: &mut Ui, k: Key) {
        if let Some((key, j)) = self.loot.digging.take() {
            match j.poll() {
                Poll::Wait => self.loot.digging = Some((key, j)),
                Poll::Ready(h) => self.loot.haul = Some((key, h)),
                Poll::Dead => self.say(t!("Расчёт прервался, подробности в crash.log"), true),
            }
        }
        let (mut open, mut go) = (None, false);
        egui::CollapsingHeader::new(t!("Добыча зоны")).id_salt("haul").default_open(true).show(ui, |ui| {
            let w = &mut self.loot;
            let key = (k, self.s.revision, w.level);
            ui.horizontal(|ui| {
                ui.label(t!("Уровень игрока"));
                named(ui.add(egui::DragValue::new(&mut w.level).range(1..=255)), t!("Уровень игрока"));
                go = ui.add_enabled(w.digging.is_none(), egui::Button::new(t!("Посчитать"))).on_hover_text(t!("Сундуки, жители и предметы во всех ячейках зоны, как «Analyze Loot» в CK. Цены без зачарований")).clicked();
                if w.digging.is_some() { ui.spinner(); }
            });
            let Some((at, h)) = w.haul.as_ref().filter(|x| x.0.0 == k) else { return };
            if *at != key { ui.colored_label(ACCENT, t!("Посчитано для других условий")); }
            if h.cells == 0 { ui.label(t!("К этой зоне не отнесена ни одна ячейка.")); return }
            ui.label(tf!("ячеек {} · уровень {} · всего на {:.0} золотых · вес {:.0}", h.cells, h.level, h.value, h.weight));
            for (t, n, v) in &h.from { ui.weak(tf!("{t}: {n}, на {:.0}", v)); }
            egui::ScrollArea::vertical().id_salt("haul rows").max_height(260.0).show(ui, |ui| {
                egui::Grid::new("haul").num_columns(3).striped(true).show(ui, |ui| {
                    for (k, n, v) in h.items.iter().take(SHOWN) {
                        ui.label(format!("{v:.0}")).on_hover_text(t!("Цена всех штук"));
                        ui.weak(format!("{n:.2}").replace('.', ",")).on_hover_text(t!("В среднем"));
                        let name = self.s.row(*k).map_or_else(|| self.s.describe(*k), |r| if r.name.is_empty() { r.edid.to_string() } else { r.name.to_string() });
                        if ui.link(name).on_hover_text(self.s.describe(*k)).clicked() { open = Some(*k) }
                        ui.end_row();
                    }
                });
                if h.items.len() > SHOWN { ui.weak(tf!("Показаны первые {}, всего {}", SHOWN, h.items.len())); }
            });
        });
        if go {
            let (s, level) = (self.s.share(), self.loot.level);
            self.loot.digging = Some(((k, self.s.revision, level), Job::spawn(&self.work.ctx, move || s.zone_loot(k, level))));
        }
        if let Some(k) = open { if self.mode == Mode::Table { self.goto(k) } else { self.open(k) } }
    }
    /// Числа, которые CK считает сам: цена магии, характеристики и навыки NPC.
    pub(super) fn auto_card(&mut self, ui: &mut Ui, k: Key, editable: bool) {
        let key = (k, self.s.revision);
        if self.loot.sums.as_ref().is_none_or(|x| x.0 != key) { self.loot.sums = Some((key, self.s.auto(k))); }
        let v = &self.loot.sums.as_ref().unwrap().1;
        if v.is_empty() { return }
        let off: Vec<_> = v.iter().filter(|x| x.have != x.want).cloned().collect();
        let mut write = false;
        ui.horizontal_wrapped(|ui| {
            ui.strong(t!("Авторасчёт"));
            if off.is_empty() { ui.colored_label(OKC, t!("записанные числа верны")); return }
            write = ui.add_enabled(editable, egui::Button::new(t!("Пересчитать"))).on_hover_text(t!("Записать числа, которые посчитал бы CK")).clicked();
            for x in &off { ui.label(tf!("{}: записано {}, по расчёту {}", x.title, x.have, x.want)); }
        });
        if write {
            let r = self.s.write_auto(&[k]);
            self.done(r, |_| Some(t!("Пересчитано").into()));
        }
    }
    /// Пересчитать всё выделенное.
    /// Тон тела по окраске лица: у выбранных NPC, а без выбора — у всех своих.
    pub fn retone(&mut self) {
        let mut keys: Vec<Key> = self.selected().into_iter().filter(|k| self.s.sig_of(*k) == Some(*b"NPC_")).collect();
        if keys.is_empty() { keys = self.s.active.records.keys().copied().filter(|k| self.s.sig_of(*k) == Some(*b"NPC_")).collect() }
        self.run(t!("Тон кожи"), keys.len(), move |s| s.fix_tones(&keys), |e, r| {
            e.done(r, |n| Some(if *n == 0 { t!("Тон тела и лица уже совпадает или окраски лица нет").into() } else { tf!("Тон кожи обновлён у NPC: {n}. Отмена — Ctrl+Z") }));
        });
    }
    pub fn recount(&mut self) {
        let keys: Vec<Key> = self.selected();
        let n = keys.len();
        self.run(t!("Пересчёт"), n, move |s| s.write_auto(&keys), |e, r| {
            let text = r.as_ref().ok().map(|n| if *n == 0 { t!("Пересчитывать нечего: числа верны или авторасчёт выключен").to_string() } else { tf!("Пересчитано записей: {n}. Отмена — Ctrl+Z") });
            e.done(r, |_| text);
        });
    }
}
#[cfg(test)]
mod tests {
    use super::percent;
    #[test]
    fn percents_are_short_but_never_lie() {
        assert_eq!([1.0, 0.999, 0.25, 0.034, 0.0004, 0.0].map(percent), ["100", "99,9", "25", "3,4", "< 0,1", "0"].map(String::from));
    }
}
