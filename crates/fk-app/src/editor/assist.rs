//! Всплывающие подсказки в полях с кодом: список вариантов и параметры вызова.
use super::*;
use fk_core::papyrus::assist::{Help, Kind, Tip};
use fk_core::papyrus::Env;
use eframe::egui::text::{CCursor, CCursorRange};

#[derive(Default)]
pub struct Assist {
    /// Поле, к которому относится подсказка.
    id: Option<egui::Id>,
    pub help: Help,
    pub cur: usize,
    pub open: bool,
    /// Для какого текста и места посчитано.
    seen: Option<(egui::Id, usize, usize)>,
    /// Просили подсказку сочетанием клавиш.
    asked: bool,
    scroll: bool,
}
/// Что сделать с полем до того, как оно само увидит клавиши.
pub enum Before {
    Nothing,
    /// Текст изменился: вставлена подсказка.
    Put,
}
/// Подставить подсказку на место начатого слова. Возвращает новое место курсора.
fn put(text: &mut String, from: usize, to: usize, tip: &Tip) -> usize {
    let at = |n: usize| text.char_indices().nth(n).map_or(text.len(), |x| x.0);
    let (a, b) = (at(from), at(to));
    // Скобка уже стоит: второй не нужно.
    let mut new = tip.insert.as_str();
    if text[b..].starts_with('(') { new = new.trim_end_matches(['(', ')']) }
    let caret = tip.caret.min(new.chars().count());
    text.replace_range(a..b, new);
    from + caret
}
impl Assist {
    fn cursor(ctx: &egui::Context, id: egui::Id) -> Option<usize> {
        egui::text_edit::TextEditState::load(ctx, id)?.cursor.char_range().map(|r| r.primary.index.into())
    }
    pub fn close(&mut self) {
        self.open = false;
    }
    /// Клавиши списка. Вызывается перед показом поля.
    pub fn before(&mut self, ui: &Ui, id: egui::Id, text: &mut String) -> Before {
        if !ui.memory(|m| m.has_focus(id)) {
            if self.id == Some(id) { self.open = false }
            return Before::Nothing;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, K::Space)) {
            (self.asked, self.seen) = (true, None);
            return Before::Nothing;
        }
        if !self.open || self.id != Some(id) || self.help.tips.is_empty() {
            return Before::Nothing;
        }
        let n = self.help.tips.len();
        let hit = |k: K| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if hit(K::Escape) { self.open = false; return Before::Nothing }
        if hit(K::ArrowDown) { (self.cur, self.scroll) = ((self.cur + 1) % n, true) }
        if hit(K::ArrowUp) { (self.cur, self.scroll) = ((self.cur + n - 1) % n, true) }
        let Some(at) = Assist::cursor(ui.ctx(), id) else { return Before::Nothing };
        let tip = self.help.tips[self.cur.min(n - 1)].clone();
        // Слово дописано до конца: Enter — это новая строка.
        let typed: String = text.chars().skip(self.help.from).take(at.saturating_sub(self.help.from)).collect();
        let done = self.cur == 0 && typed.eq_ignore_ascii_case(&tip.label);
        if at >= self.help.from && (hit(K::Tab) || !done && hit(K::Enter)) {
            self.accept(ui.ctx(), id, text, at, &tip);
            return Before::Put;
        }
        Before::Nothing
    }
    fn accept(&mut self, ctx: &egui::Context, id: egui::Id, text: &mut String, at: usize, tip: &Tip) {
        let c = put(text, self.help.from, at, tip);
        let mut st = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
        st.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(c))));
        st.store(ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
        // Вставка сама открывает следующий список только для вызова: там видны параметры.
        (self.open, self.seen) = (false, None);
    }
    /// Нужно ли пересчитать подсказку для этого места.
    pub fn wants(&mut self, ctx: &egui::Context, id: egui::Id, text: &str, changed: bool) -> Option<usize> {
        if !ctx.memory(|m| m.has_focus(id)) { return None }
        let at = Assist::cursor(ctx, id)?;
        let now = (id, text.len(), at);
        if self.seen == Some(now) && !self.asked { return None }
        // Курсор просто переставили: список больше не к месту, а параметры вызова нужны.
        if !changed && !self.asked { self.open = false }
        self.seen = Some(now);
        Some(at)
    }
    /// Посчитать. `full` и `at` — весь скрипт и место в нём, `shift` — на сколько оно дальше места в самом поле.
    pub fn count(&mut self, id: egui::Id, full: &str, at: usize, shift: usize, env: &Env, changed: bool) {
        let mut h = fk_core::papyrus::assist::help(full, at, env);
        let typed = at - h.from;
        let dot = full.chars().nth(h.from.wrapping_sub(1)) == Some('.');
        self.open = !h.tips.is_empty() && (self.asked || changed && (dot || typed > 1));
        h.from = h.from.saturating_sub(shift);
        (self.id, self.help, self.cur, self.asked, self.scroll) = (Some(id), h, 0, false, true);
    }
    /// Показать под курсором. Щелчок по варианту вставляет его; тогда возвращается `true`.
    pub fn show(&mut self, ui: &Ui, id: egui::Id, o: &egui::text_edit::TextEditOutput, text: &mut String) -> bool {
        if self.id != Some(id) || !ui.memory(|m| m.has_focus(id)) || !self.open && self.help.call.is_none() {
            return false;
        }
        let Some(at) = Assist::cursor(ui.ctx(), id) else { return false };
        let r = o.galley.pos_from_cursor(CCursor::new(at)).translate(o.galley_pos.to_vec2());
        if !ui.clip_rect().expand(4.0).contains(r.center()) { return false }
        let mut picked = None;
        if let Some(c) = &self.help.call {
            egui::Area::new(id.with("call")).order(egui::Order::Foreground).fixed_pos(r.left_top() - egui::vec2(0.0, 6.0)).pivot(egui::Align2::LEFT_BOTTOM).constrain(true).interactable(false).show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.monospace(format!("{}(", c.name));
                        for (i, p) in c.params.iter().enumerate() {
                            if i > 0 { ui.monospace(", "); }
                            let t = RichText::new(p).monospace();
                            ui.label(if i == c.at { t.strong().color(ACCENT) } else { t.weak() });
                        }
                        ui.monospace(if c.ret.is_empty() { ")".into() } else { format!(") → {}", c.ret) });
                    });
                });
            });
        }
        if self.open {
            let left = o.galley.pos_from_cursor(CCursor::new(self.help.from.min(at))).left() + o.galley_pos.x;
            egui::Area::new(id.with("tips")).order(egui::Order::Foreground).fixed_pos(egui::pos2(left, r.bottom() + 2.0)).constrain(true).show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(230.0).min_scrolled_height(60.0).show(ui, |ui| {
                        for (i, t) in self.help.tips.iter().enumerate() {
                            let mark = match t.kind { Kind::Local => "•", Kind::Property => "≡", Kind::Function => "ƒ", Kind::Event => "⚡", Kind::Type => "T", Kind::Keyword => " " };
                            let r = ui.horizontal(|ui| {
                                let r = ui.selectable_label(i == self.cur, RichText::new(format!("{mark} {}", t.label)).monospace());
                                let d: String = t.detail.chars().take(90).collect();
                                ui.weak(d);
                                r
                            }).inner;
                            if i == self.cur && self.scroll { r.scroll_to_me(None) }
                            if r.clicked() { picked = Some(t.clone()) }
                        }
                    });
                });
            });
            self.scroll = false;
        }
        if let Some(t) = picked {
            self.accept(ui.ctx(), id, text, at, &t);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_tip_replaces_the_started_word() {
        let tip = |i: &str, c| Tip { kind: Kind::Function, label: i.trim_end_matches('(').into(), insert: i.into(), caret: c, detail: String::new() };
        let mut t = "\tжук.Ad)".to_string();
        assert_eq!((put(&mut t, 5, 7, &tip("AddItem(", 8)), t.as_str()), (13, "\tжук.AddItem()"));
        let mut t = "a.Ad(1)".to_string();
        assert_eq!((put(&mut t, 2, 4, &tip("AddItem(", 8)), t.as_str()), (9, "a.AddItem(1)"), "скобка уже была");
    }
}
