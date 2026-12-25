//! Дерево процедур пакета ИИ картинкой: ветви и шаги коробками, соединёнными линиями, и правка выбранного шага.
use super::*;
use eframe::egui::{pos2, vec2, Color32, FontId, Rect, Sense, Stroke};
use fk_core::procs::{Input, Step, Tweak, BRANCHES};

const W: f32 = 178.0;
const H: f32 = 40.0;
const GAP: [f32; 2] = [34.0, 10.0];

#[derive(Default)]
pub struct ProcTree {
    pub key: Option<(Key, u64)>,
    pub steps: Vec<Step>,
    inputs: Vec<Input>,
    err: Option<String>,
    pub cur: usize,
    drag: Option<usize>,
    /// Показывать в отдельном окне: в узкой колонке большое дерево не помещается.
    pub wide: bool,
    /// Процедуры, для которых есть образец; ищутся один раз.
    known: Option<(usize, Vec<String>)>,
}
/// Что значит вид ветви — словами.
fn about(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "Sequence" => (t!("По порядку"), t!("Шаги выполняются один за другим")),
        "Random" => (t!("Наугад"), t!("Выполняется один случайный шаг")),
        "Simultaneous" => (t!("Одновременно"), t!("Все шаги выполняются сразу")),
        "Stacked" => (t!("Первый подходящий"), t!("Выполняется самый верхний шаг, чьи условия верны")),
        _ => (t!("Ветвь"), t!("Вид ветви из файла")),
    }
}
/// Места коробок: глубина — по горизонтали, соседи — сверху вниз; ветвь стоит посередине своих шагов.
pub fn layout(v: &[Step]) -> Vec<[f32; 2]> {
    fn put(v: &[Step], i: usize, next: &mut f32, out: &mut Vec<[f32; 2]>) {
        let x = v[i].deep as f32 * (W + GAP[0]);
        if v[i].kids.is_empty() {
            out[i] = [x, *next];
            *next += H + GAP[1];
            return;
        }
        for k in &v[i].kids { put(v, *k, next, out) }
        let (a, b) = (out[v[i].kids[0]][1], out[*v[i].kids.last().unwrap()][1]);
        out[i] = [x, (a + b) / 2.0];
    }
    let mut out = vec![[0.0; 2]; v.len()];
    let mut next = 0.0;
    for i in (0..v.len()).filter(|i| v[*i].parent.is_none()) { put(v, i, &mut next, &mut out) }
    out
}

impl Editor {
    /// Дерево процедур пакета; у пакета по шаблону дерево показывается, но правится в шаблоне.
    pub(super) fn proc_tree(&mut self, ui: &mut Ui, pack: Key) {
        let own = self.s.steps(pack).is_ok_and(|v| !v.is_empty()) || self.s.int_at(pack, "PackData.Type") == Some(19);
        let k = if own { pack } else { match self.s.form_of(pack, "Counter.PackageTemplate") { Some(t) => t, None => return } };
        let stamp = Some((k, self.s.revision));
        if self.procs.key != stamp {
            let same = self.procs.key.is_some_and(|x| x.0 == k);
            let r = self.s.steps(k);
            let t = &mut self.procs;
            t.err = r.as_ref().err().map(|e| format!("{e:#}"));
            (t.steps, t.inputs, t.key) = (r.unwrap_or_default(), self.s.pack_inputs(k), stamp);
            t.cur = if same { t.cur.min(t.steps.len().saturating_sub(1)) } else { 0 };
        }
        let title = if own { t!("Дерево процедур") } else { t!("Дерево процедур шаблона") };
        let mut tweak: Option<Tweak> = None;
        let mut open = false;
        egui::CollapsingHeader::new(title).default_open(true).id_salt("proctree").show(ui, |ui| {
            if let Some(e) = &self.procs.err {
                ui.colored_label(ERR, e);
                return;
            }
            if !own {
                ui.horizontal(|ui| {
                    ui.weak(t!("Правится в самом шаблоне."));
                    open = ui.button(t!("Открыть шаблон")).clicked();
                });
            }
            if !self.procs.steps.is_empty() && ui.selectable_label(self.procs.wide, t!("В отдельном окне")).clicked() { self.procs.wide ^= true }
            if self.procs.wide { return }
            self.proc_canvas(ui, own, &mut tweak);
            if own { self.proc_edit(ui, &mut tweak) }
        });
        if self.procs.wide {
            let mut on = true;
            let name = self.s.row(k).map(|r| r.edid.to_string()).unwrap_or_default();
            egui::Window::new(format!("{title}: {name}")).id(egui::Id::unique("procwin")).open(&mut on).default_size([940.0, 520.0]).show(ui.ctx(), |ui| {
                self.proc_canvas(ui, own, &mut tweak);
                if own { self.proc_edit(ui, &mut tweak) }
            });
            self.procs.wide = on;
        }
        if open { self.goto(k) }
        if let Some(t) = tweak {
            let r = self.s.tweak(k, &t);
            if let Some(i) = self.done(r, |_| None) { self.procs.cur = i }
            self.s.seal();
        }
    }
    fn proc_canvas(&mut self, ui: &mut Ui, own: bool, tweak: &mut Option<Tweak>) {
        let t = &mut self.procs;
        if t.steps.is_empty() {
            ui.weak(t!("Шагов пока нет. Начните с ветви «По порядку»."));
            return;
        }
        let at = layout(&t.steps);
        let size = at.iter().fold([0.0f32; 2], |a, p| [a[0].max(p[0] + W), a[1].max(p[1] + H)]);
        egui::ScrollArea::both().id_salt("procs").max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
            let (area, _) = ui.allocate_exact_size(vec2(size[0] + 12.0, size[1] + 12.0), Sense::hover());
            let o = area.min + vec2(4.0, 4.0);
            let rect = |i: usize| Rect::from_min_size(o + vec2(at[i][0], at[i][1]), vec2(W, H));
            let p = ui.painter().clone();
            let line = Stroke::new(1.5, ui.visuals().weak_text_color());
            for (i, s) in t.steps.iter().enumerate() {
                for k in &s.kids {
                    let (a, b) = (rect(i).right_center(), rect(*k).left_center());
                    let mid = (a.x + b.x) / 2.0;
                    p.line_segment([a, pos2(mid, a.y)], line);
                    p.line_segment([pos2(mid, a.y), pos2(mid, b.y)], line);
                    p.line_segment([pos2(mid, b.y), b], line);
                }
            }
            let mouse = ui.input(|i| i.pointer.interact_pos());
            let over = mouse.and_then(|m| (0..t.steps.len()).find(|i| rect(*i).contains(m)));
            for (i, s) in t.steps.iter().enumerate() {
                let r = rect(i);
                let (name, hint) = match &s.branch { Some(b) => about(b), None => ("", t!("Процедура")) };
                let title = if s.branch.is_some() { name.to_string() } else { s.proc.clone() };
                let q = ui.interact(r, ui.scope_id().with(("step", i)), if own { Sense::click_and_drag() } else { Sense::click() }).on_hover_text(match &s.branch { Some(b) => format!("{b}: {hint}"), None => format!("{hint} {}", s.proc) });
                crate::named(q.clone(), &tf!("Шаг {i}: {title}"));
                let fill = if s.branch.is_some() { Color32::from_rgb(46, 60, 84) } else { Color32::from_rgb(48, 66, 52) };
                p.rect_filled(r, 6.0, fill);
                let target = t.drag.is_some_and(|d| d != i) && over == Some(i);
                if t.cur == i || target { p.rect_stroke(r, 6.0, Stroke::new(2.0, if target { OKC } else { ACCENT }), egui::StrokeKind::Outside); }
                let mut sub = match &s.branch {
                    Some(_) => tf!("шагов: {}{}", s.kids.len(), if s.repeat { t!(" · повтор") } else { "" }),
                    None => s.inputs.iter().filter_map(|n| t.inputs.iter().find(|x| x.index == *n)).map(|x| if x.name.is_empty() { x.kind.as_str() } else { x.name.as_str() }).collect::<Vec<_>>().join(", "),
                };
                if s.conditions > 0 { sub = tf!("условий: {} · {sub}", s.conditions) }
                if s.ends { sub = format!("■ {sub}") }
                p.with_clip_rect(r.shrink(3.0)).text(r.min + vec2(8.0, 5.0), egui::Align2::LEFT_TOP, &title, FontId::proportional(13.5), Color32::WHITE);
                p.with_clip_rect(r.shrink(3.0)).text(r.min + vec2(8.0, 22.0), egui::Align2::LEFT_TOP, sub, FontId::proportional(11.0), Color32::from_gray(185));
                if q.clicked() || q.drag_started() { t.cur = i }
                if q.drag_started() { t.drag = Some(i) }
            }
            // Перетащили на ветвь — в конец её шагов; на процедуру — встаёт перед ней.
            if ui.input(|i| i.pointer.any_released()) {
                if let (Some(from), Some(to)) = (t.drag.take(), over) {
                    if from != to {
                        *tweak = Some(if t.steps[to].branch.is_some() { Tweak::Move(from, Some(to), usize::MAX) } else {
                            let up = t.steps[to].parent;
                            let sib: Vec<usize> = match up { Some(p) => t.steps[p].kids.clone(), None => (0..t.steps.len()).filter(|i| t.steps[*i].parent.is_none()).collect() };
                            // Вынутый шаг освобождает место, если стоял среди этих же соседей выше.
                            let i = sib.iter().filter(|x| **x < to && **x != from).count();
                            Tweak::Move(from, up, i)
                        });
                    }
                }
            }
            if let (Some(d), Some(m)) = (t.drag, mouse) { p.rect_stroke(Rect::from_center_size(m, rect(d).size()), 6.0, Stroke::new(1.5, OKC), egui::StrokeKind::Middle); }
        });
    }
    fn proc_edit(&mut self, ui: &mut Ui, tweak: &mut Option<Tweak>) {
        let count = self.s.rows.len();
        if self.procs.known.as_ref().is_none_or(|k| k.0 != count) {
            self.procs.known = Some((count, self.s.known_procs().into_iter().map(|k| k.0).collect()));
        }
        let t = &self.procs;
        let cur = t.steps.get(t.cur);
        // Новое встаёт в выбранную ветвь, а если выбрана процедура — рядом с ней.
        let to = cur.and_then(|s| if s.branch.is_some() { Some(t.cur) } else { s.parent });
        let names = t.known.as_ref().map(|k| k.1.clone()).unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            ui.menu_button(t!("+ Процедура"), |ui| {
                if names.is_empty() { ui.weak(t!("В открытых плагинах нет ни одного шаблона пакета")); }
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| for n in &names { if ui.button(n).clicked() { *tweak = Some(Tweak::Proc(to, n.clone())); ui.close() } });
            });
            ui.menu_button(t!("+ Ветвь"), |ui| for b in BRANCHES { let (n, h) = about(b); if ui.button(n).on_hover_text(format!("{b}: {h}")).clicked() { *tweak = Some(Tweak::Branch(to, b.into())) } });
            let Some(s) = cur else { return };
            ui.menu_button(t!("Обернуть"), |ui| for b in BRANCHES { let (n, h) = about(b); if ui.button(n).on_hover_text(h).clicked() { *tweak = Some(Tweak::Wrap(t.cur, b.into())) } }).response.on_hover_text(t!("Поместить шаг внутрь новой ветви"));
            let sib: Vec<usize> = match s.parent { Some(p) => t.steps[p].kids.clone(), None => (0..t.steps.len()).filter(|i| t.steps[*i].parent.is_none()).collect() };
            let i = sib.iter().position(|x| *x == t.cur).unwrap_or(0);
            if named(ui.add_enabled(i > 0, egui::Button::new("▲")), t!("Шаг выше")).clicked() { *tweak = Some(Tweak::Move(t.cur, s.parent, i - 1)) }
            if named(ui.add_enabled(i + 1 < sib.len(), egui::Button::new("▼")), t!("Шаг ниже")).clicked() { *tweak = Some(Tweak::Move(t.cur, s.parent, i + 1)) }
            if ui.button(t!("Убрать шаг")).on_hover_text(t!("Вместе со всем, что внутри")).clicked() { *tweak = Some(Tweak::Remove(t.cur)) }
        });
        let Some(s) = cur else { return };
        if let Some(b) = &s.branch {
            ui.horizontal_wrapped(|ui| {
                let r = egui::ComboBox::from_id_salt("branch").selected_text(about(b).0).show_ui(ui, |ui| for x in BRANCHES { if ui.selectable_label(b == x, about(x).0).on_hover_text(about(x).1).clicked() && b != x { *tweak = Some(Tweak::Kind(t.cur, x.into())) } });
                named(r.response, t!("Вид ветви"));
                let (mut a, mut w) = (s.repeat, s.wait_all);
                if ui.checkbox(&mut a, t!("Повторять после завершения")).changed() { *tweak = Some(Tweak::Repeat(t.cur, a)) }
                if ui.checkbox(&mut w, t!("Ждать, пока закончат все")).changed() { *tweak = Some(Tweak::WaitAll(t.cur, w)) }
            });
        } else {
            let mut e = s.ends;
            if ui.checkbox(&mut e, t!("Успех завершает пакет")).changed() { *tweak = Some(Tweak::Ends(t.cur, e)) }
            egui::Grid::new("procin").num_columns(2).show(ui, |ui| {
                for (i, n) in s.inputs.iter().enumerate() {
                    let now = t.inputs.iter().find(|x| x.index == *n);
                    let kind = now.map_or("", |x| x.kind.as_str());
                    ui.label(if kind.is_empty() { t!("значение").into() } else { kind.to_string() });
                    let label = |x: &Input| if x.name.is_empty() { format!("№{}", x.index) } else { format!("{} (№{})", x.name, x.index) };
                    let r = egui::ComboBox::from_id_salt(("in", i)).width(260.0).selected_text(now.map_or(t!("нет").into(), label)).show_ui(ui, |ui| {
                        // Подставить можно только значение того же вида.
                        for x in t.inputs.iter().filter(|x| x.kind == kind) { if ui.selectable_label(x.index == *n, label(x)).clicked() && x.index != *n { *tweak = Some(Tweak::Use(t.cur, i, x.index)) } }
                    });
                    named(r.response, &tf!("Входное значение {i}"));
                    ui.end_row();
                }
            });
        }
        ui.weak(tf!("Условия шага — в полях записи: «Дерево процедур», элемент {}. Тяните коробки мышью, чтобы переставить.", t.cur));
    }

    /// Действия, которые перк добавляет при активации, вместе с их кодом.
    pub(super) fn perk_choices(&mut self, ui: &mut Ui, k: Key) {
        use fk_core::fragments::Slot;
        let v = self.s.choices(k);
        let mut act: Option<Box<dyn FnOnce(&mut Editor) -> anyhow::Result<()>>> = None;
        egui::CollapsingHeader::new(t!("Действия при активации")).default_open(!v.is_empty()).show(ui, |ui| {
            for (n, c) in v.iter().enumerate() {
                ui.group(|ui| {
                    let path = |p: &str| format!("Effects[{}].{p}", c.effect);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(t!("Надпись"));
                        let id = ui.make_persistent_id(("choice", k, c.effect));
                        let mut t = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| c.label.clone());
                        let r = named(ui.add(egui::TextEdit::singleline(&mut t).desired_width(180.0)), &tf!("Надпись действия {n}"));
                        if r.changed() { ui.data_mut(|d| d.insert_temp(id, t.clone())); }
                        if r.lost_focus() {
                            ui.data_mut(|d| d.remove::<String>(id));
                            if t != c.label { let p = path("Button"); act = Some(Box::new(move |e| e.s.edit(k, &[EOp::Set(p, EVal::Val(tree::Val::Str(t)))]))) }
                        }
                        let (mut now, mut rep) = (c.now, c.replace);
                        let a = ui.checkbox(&mut now, t!("Сразу")).on_hover_text(t!("Выполнить без выбора, как только объект активировали")).changed();
                        let b = ui.checkbox(&mut rep, t!("Вместо обычного")).on_hover_text(t!("Обычное действие объекта не выполняется")).changed();
                        if a || b { let p = path("ScriptFlags.Flags"); act = Some(Box::new(move |e| e.s.edit(k, &[EOp::Set(p, EVal::Val(tree::Val::Int(now as i64 | (rep as i64) << 1)))]))) }
                    });
                    if v[..n].iter().any(|x| x.fragment == c.fragment) {
                        ui.horizontal(|ui| {
                            ui.colored_label(ACCENT, t!("Код общий с действием выше."));
                            let i = c.effect;
                            if ui.button(t!("Дать свой")).clicked() { act = Some(Box::new(move |e| e.s.split_choice(k, i).map(|_| ()))) }
                        });
                    } else { self.fragment_box(ui, k, Slot::Perk(c.fragment), t!("Код действия")) }
                });
            }
            if ui.button(t!("+ Действие")).on_hover_text(t!("Новая строка в подсказке при активации: «Add Activate Choice» с кодом Papyrus")).clicked() {
                act = Some(Box::new(move |e| { let n = e.s.add_choice(k, t!("Новое действие"))?; e.add_fragment(k, Slot::Perk(n)) }));
            }
        });
        if let Some(f) = act {
            let r = f(self);
            self.done(r, |_| None);
            self.s.seal();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boxes_do_not_overlap_and_parents_stand_beside_children() {
        let s = |deep, parent, kids: &[usize]| Step { deep, parent, kids: kids.to_vec(), branch: (!kids.is_empty()).then(|| "Sequence".into()), proc: String::new(), repeat: false, wait_all: false, ends: false, inputs: vec![], conditions: 0 };
        let v = vec![s(0, None, &[1, 4]), s(1, Some(0), &[2, 3]), s(2, Some(1), &[]), s(2, Some(1), &[]), s(1, Some(0), &[])];
        let p = layout(&v);
        for i in 0..5 { for j in 0..i { assert!((p[i][0] - p[j][0]).abs() >= W || (p[i][1] - p[j][1]).abs() >= H, "{i} и {j}: {p:?}") } }
        assert_eq!(p[1][1], (p[2][1] + p[3][1]) / 2.0);
    }
}
