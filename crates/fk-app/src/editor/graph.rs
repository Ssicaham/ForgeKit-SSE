//! Граф диалогов: темы-узлы, реплики-строки, связи «реплика → тема».
use super::quest::short;
use super::*;
use eframe::egui::epaint::CubicBezierShape;
use eframe::egui::{pos2, vec2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use fk_core::quest::{Link, Parts, TopicNode};

const W: f32 = 270.0;
const HEAD: f32 = 26.0;
const ROW: f32 = 20.0;
const GAP: f32 = 90.0;

pub struct Graph {
    built: Option<(Key, u64)>,
    nodes: Vec<(TopicNode, String)>,
    /// Узлы, передвинутые вручную; остальные расставляются сами.
    moved: HashMap<Key, Pos2>,
    pos: HashMap<Key, Pos2>,
    pan: Vec2,
    zoom: f32,
    drag: Option<Key>,
    pub focus: Option<Key>,
    /// Подобрать масштаб, чтобы был виден весь граф.
    fit: bool,
    /// Условия, при которых смотрим на разговор: кто говорит и на какой стадии квест.
    pub who: Option<Key>,
    pub stage: Option<i64>,
    /// Что при этом не прозвучит и почему; ключ — для чего посчитано.
    pub mute: (Option<Mood>, HashMap<Key, String>),
}
/// Квест, ревизия записей, говорящий, стадия и готов ли список людей.
type Mood = (Key, u64, Option<Key>, Option<i64>, bool);
impl Default for Graph {
    fn default() -> Graph {
        Graph { built: None, nodes: vec![], moved: HashMap::new(), pos: HashMap::new(), pan: vec2(20.0, 20.0), zoom: 1.0, drag: None, focus: None, fit: false, who: None, stage: None, mute: Default::default() }
    }
}

fn height(n: &TopicNode) -> f32 {
    HEAD + ROW * n.infos.len().max(1) as f32 + 4.0
}

/// Слева направо по глубине от начальных тем; ответ старается стоять на уровне своей реплики.
pub fn layout(nodes: &[&TopicNode]) -> HashMap<Key, Pos2> {
    let by: HashMap<Key, &TopicNode> = nodes.iter().map(|n| (n.key, *n)).collect();
    let linked: HashSet<Key> = nodes.iter().flat_map(|n| n.infos.iter().flat_map(|i| i.links.iter().map(|l| l.0))).collect();
    let mut roots: Vec<&&TopicNode> = nodes.iter().collect();
    // Сначала начала веток, затем темы без входящих связей, затем замкнутые круги.
    roots.sort_by_key(|n| (!n.start, !n.start && linked.contains(&n.key), n.branch, n.key));
    // Начало ветки всегда в первом столбце, даже если в него возвращаются из другого разговора.
    let mut depth: HashMap<Key, usize> = nodes.iter().filter(|n| n.start).map(|n| (n.key, 0)).collect();
    let mut order: Vec<Key> = vec![];
    for r in roots {
        if !r.start && depth.contains_key(&r.key) {
            continue;
        }
        depth.insert(r.key, 0);
        // Обход в ширину: глубина — кратчайший путь разговора.
        let mut q = std::collections::VecDeque::from([r.key]);
        while let Some(k) = q.pop_front() {
            order.push(k);
            for l in by[&k].infos.iter().flat_map(|i| &i.links) {
                if by.contains_key(&l.0) && !depth.contains_key(&l.0) {
                    depth.insert(l.0, depth[&k] + 1);
                    q.push_back(l.0);
                }
            }
        }
    }
    let mut next: Vec<f32> = vec![];
    let mut out: HashMap<Key, Pos2> = HashMap::new();
    let mut want: HashMap<Key, f32> = HashMap::new();
    for k in order {
        let (d, n) = (depth[&k], by[&k]);
        if next.len() <= d {
            next.resize(d + 1, 0.0);
        }
        // Новый разговор начинается ниже всех прежних.
        let floor = if d == 0 { next.iter().copied().fold(0.0, f32::max) } else { next[d] };
        let y = floor.max(want.get(&k).copied().unwrap_or(0.0));
        out.insert(k, pos2(d as f32 * (W + GAP), y));
        next[d] = y + height(n) + 24.0;
        for (i, inf) in n.infos.iter().enumerate() {
            for l in &inf.links {
                want.entry(l.0).or_insert(y + ROW * i as f32);
            }
        }
    }
    out
}

impl Editor {
    pub(super) fn graph_ui(&mut self, ui: &mut Ui, q: Key, parts: &Parts) {
        if self.qw.graph.built != Some((q, self.s.revision)) {
            let nodes = self.s.dialog_graph(parts);
            let v: Vec<(TopicNode, String)> = nodes
                .into_iter()
                .map(|n| {
                    // Реплики видны тут же, под заголовком: безымянной теме здесь хватает номера.
                    let t = match self.s.row(n.key) {
                        Some(r) if !r.name.is_empty() => r.name.to_string(),
                        Some(r) if !r.edid.is_empty() => r.edid.to_string(),
                        _ => self.s.describe(n.key).trim().to_string(),
                    };
                    (n, t)
                })
                .collect();
            let g = &mut self.qw.graph;
            g.nodes = v;
            g.pos = layout(&g.nodes.iter().map(|n| &n.0).collect::<Vec<_>>());
            g.pos.extend(g.moved.iter().filter(|(k, _)| g.nodes.iter().any(|n| n.0.key == **k)).map(|(k, p)| (*k, *p)).collect::<Vec<_>>());
            g.built = Some((q, self.s.revision));
        }
        self.graph_mood(q);
        self.graph_bar(ui, q);
        let mut g = std::mem::take(&mut self.qw.graph);
        let (area, bg) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let z0 = g.zoom;
        if let Some(p) = ui.input(|i| i.pointer.hover_pos()).filter(|p| area.contains(*p) && ui.ui_contains_pointer()) {
            let (z, s) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta()));
            g.zoom = (g.zoom * z).clamp(0.25, 2.0);
            // Точка под курсором остаётся на месте.
            let c = p - area.min;
            g.pan = c - (c - g.pan) * (g.zoom / z0) + s;
        }
        if bg.dragged() {
            g.pan += bg.drag_delta();
        }
        if std::mem::take(&mut g.fit) {
            let end = g.nodes.iter().fold(vec2(1.0, 1.0), |m, (n, _)| m.max(g.pos[&n.key].to_vec2() + vec2(W, height(n))));
            let k = (area.size() - vec2(40.0, 40.0)) / end;
            (g.pan, g.zoom) = (vec2(20.0, 20.0), k.x.min(k.y).clamp(0.25, 1.0));
        }
        if let Some(f) = g.focus.take() {
            if let Some(p) = g.pos.get(&f) {
                g.pan = area.size() * 0.3 - p.to_vec2() * g.zoom;
            }
        }
        let z = g.zoom;
        let at = |p: Pos2| area.min + g.pan + p.to_vec2() * z;
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, Color32::from_gray(22));
        let node_rect: HashMap<Key, Rect> = g.nodes.iter().map(|(n, _)| (n.key, Rect::from_min_size(at(g.pos[&n.key]), vec2(W, height(n)) * z))).collect();
        let row_rect = |r: &Rect, i: usize| Rect::from_min_size(r.min + vec2(0.0, (HEAD + ROW * i as f32) * z), vec2(W, ROW) * z);
        // Связи под узлами.
        for (n, _) in &g.nodes {
            for (i, inf) in n.infos.iter().enumerate() {
                for (to, kind) in &inf.links {
                    let Some(t) = node_rect.get(to) else { continue };
                    let a = row_rect(&node_rect[&n.key], i).right_center();
                    let b = t.left_top() + vec2(0.0, HEAD * 0.5 * z);
                    let on = self.current == Some(inf.key);
                    let c = if *kind == Link::WalkAway { Color32::from_rgb(170, 120, 120) } else if on { ACCENT } else if b.x < a.x { Color32::from_rgb(75, 85, 105) } else { Color32::from_rgb(110, 130, 160) };
                    let k = ((b.x - a.x).abs() * 0.5).clamp(40.0 * z, 200.0 * z);
                    painter.add(CubicBezierShape::from_points_stroke([a, a + vec2(k, 0.0), b - vec2(k, 0.0), b], false, Color32::TRANSPARENT, Stroke::new(if on { 2.5 } else { 1.5 }, c)));
                    painter.circle_filled(b, 3.0 * z, c);
                }
            }
        }
        let (mut open, mut link, mut unmoved) = (None, None, None);
        let font = FontId::proportional((13.0 * z).max(4.0));
        let label = |r: Rect, t: &str, c: Color32| {
            if z > 0.35 {
                let g = painter.layout_job(egui::text::LayoutJob { wrap: egui::text::TextWrapping::truncate_at_width(r.width() - 26.0 * z), ..egui::text::LayoutJob::simple_singleline(t.to_string(), font.clone(), c) });
                painter.galley(pos2(r.left() + 8.0 * z, r.center().y - g.size().y / 2.0), g, c);
            }
        };
        for (n, title) in &g.nodes {
            let r = node_rect[&n.key];
            if !r.intersects(area) {
                continue;
            }
            let sel = self.current == Some(n.key);
            let mine = self.s.active.records.contains_key(&n.key);
            painter.rect_filled(r, 5.0 * z, Color32::from_gray(38));
            let h = Rect::from_min_size(r.min, vec2(W, HEAD) * z);
            painter.rect_filled(h, 5.0 * z, if n.start { Color32::from_rgb(52, 74, 58) } else { Color32::from_rgb(48, 54, 68) });
            painter.rect_stroke(r, 5.0 * z, Stroke::new(if sel { 2.0 } else { 1.0 }, if sel { ACCENT } else { Color32::from_gray(75) }), egui::StrokeKind::Outside);
            // Тема, в которой ничего не прозвучит, гаснет целиком.
            let silent = !n.infos.is_empty() && n.infos.iter().all(|i| g.mute.1.contains_key(&i.key));
            label(h, title, if silent { Color32::from_gray(95) } else if mine { OKC } else { Color32::from_gray(225) });
            let hr = ui.interact(h.intersect(area), ui.scope_id().with(("topic", n.key)), Sense::click_and_drag());
            hr.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tf!("Тема: {title}")));
            if hr.clicked() {
                open = Some(n.key);
            }
            if hr.double_clicked() {
                unmoved = Some(n.key);
            }
            if hr.dragged() {
                let p = g.pos[&n.key] + hr.drag_delta() / z;
                g.moved.insert(n.key, p);
            }
            hr.on_hover_text(tf!("{}\n{}\nПеретащите, чтобы сдвинуть; двойной щелчок возвращает на место", self.s.describe(n.key), if n.start { t!("начальная тема ветки") } else { "" }));
            if n.infos.is_empty() {
                label(row_rect(&r, 0), t!("нет реплик"), Color32::from_gray(120));
            }
            for (i, inf) in n.infos.iter().enumerate() {
                let rr = row_rect(&r, i);
                if !rr.intersects(area) {
                    continue;
                }
                let on = self.current == Some(inf.key);
                if on {
                    painter.rect_filled(rr.shrink(1.0), 2.0, Color32::from_rgb(80, 66, 40));
                }
                let mut t = String::new();
                if !inf.prompt.is_empty() {
                    t = format!("[{}] ", short(&inf.prompt, 40));
                }
                t += if inf.text.is_empty() { t!("(без текста)") } else { &inf.text };
                let t = format!("{}{}", if inf.conditions > 0 { format!("({}) ", inf.conditions) } else { String::new() }, short(&t, 90));
                let mute = g.mute.1.get(&inf.key);
                label(rr, &t, if mute.is_some() { Color32::from_gray(85) } else if self.s.active.records.contains_key(&inf.key) { Color32::from_gray(225) } else { Color32::from_gray(165) });
                let ir = ui.interact(rr.intersect(area), ui.scope_id().with(("info", inf.key)), Sense::click());
                ir.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tf!("Реплика: {t}")));
                if ir.clicked() {
                    open = Some(inf.key);
                }
                ir.on_hover_text(match mute { Some(why) => tf!("{}\nНе прозвучит: {why}", inf.text), None => inf.text.clone() });
                // Кружок справа — начало новой связи.
                let port = rr.right_center() - vec2(8.0, 0.0) * z;
                let pr = ui.interact(Rect::from_center_size(port, vec2(16.0, 16.0) * z), ui.scope_id().with(("port", inf.key)), Sense::drag()).on_hover_text(t!("Потяните к теме, чтобы добавить выбор игрока"));
                painter.circle(port, 4.0 * z, if pr.hovered() || g.drag == Some(inf.key) { ACCENT } else { Color32::from_gray(90) }, Stroke::NONE);
                if pr.drag_started() {
                    g.drag = Some(inf.key);
                }
                if g.drag == Some(inf.key) {
                    if let Some(p) = ui.input(|i| i.pointer.hover_pos()) {
                        painter.line_segment([port, p], Stroke::new(2.0, ACCENT));
                        if pr.drag_stopped() {
                            link = node_rect.iter().find(|(_, r)| r.contains(p)).map(|(k, _)| (inf.key, *k));
                        }
                    }
                    if pr.drag_stopped() {
                        g.drag = None;
                    }
                }
            }
        }
        if g.nodes.is_empty() {
            painter.text(area.center(), egui::Align2::CENTER_CENTER, t!("В квесте нет диалогов. «+ Ветка» создаст ветку, начальную тему и первую реплику."), FontId::proportional(14.0), Color32::from_gray(150));
        }
        if let Some(k) = unmoved {
            g.moved.remove(&k);
            g.built = None;
        } else {
            let m: Vec<(Key, Pos2)> = g.moved.iter().map(|(k, p)| (*k, *p)).collect();
            g.pos.extend(m);
        }
        self.qw.graph = g;
        if let Some(k) = open {
            self.open(k);
        }
        if let Some((i, t)) = link {
            let r = self.s.link_topic(i, t, true);
            self.done(r, |_| Some(t!("Связь добавлена").into()));
        }
    }

    /// Номера стадий квеста по порядку.
    fn stages(&self, q: Key) -> Vec<i64> {
        let Ok((_, d)) = self.s.decode_winner(q) else { return vec![] };
        let mut v: Vec<i64> = tree::find(&d.nodes, "Stages").into_iter().flat_map(|n| &n.children).filter_map(|n| match tree::find(&n.children, "StageIndex.StageIndex")?.val()? { fk_core::tree::Val::Int(i) => Some(*i), _ => None }).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
    /// Что не прозвучит при выбранном говорящем и стадии.
    fn graph_mood(&mut self, q: Key) {
        let (who, stage) = (self.qw.graph.who, self.qw.graph.stage);
        if who.is_none() && stage.is_none() { return self.qw.graph.mute = Default::default() }
        let cast = if who.is_some() { self.people() } else { None };
        let now = (q, self.s.revision, who, stage, cast.is_some());
        if self.qw.graph.mute.0 == Some(now) { return }
        let mut out = HashMap::new();
        for i in self.qw.graph.nodes.iter().flat_map(|n| &n.0.infos) {
            let why = stage.and_then(|s| self.s.blocked_at(i.key, q, s)).or_else(|| {
                let v = cast.as_ref()?.cast.voices(&self.s, i.key);
                (v.known && !v.people.contains(&who?)).then(|| t!("это говорит другой").to_string())
            });
            if let Some(w) = why { out.insert(i.key, w); }
        }
        self.qw.graph.mute = (Some(now), out);
    }

    fn graph_bar(&mut self, ui: &mut Ui, q: Key) {
        let sig = self.current.and_then(|k| self.s.sig_of(k));
        let cur = self.current.unwrap_or_default();
        let topic = match sig {
            Some(s) if s == *b"DIAL" => Some(cur),
            Some(s) if s == *b"INFO" => self.s.parent(cur).map(|p| p.0),
            _ => None,
        }
        .filter(|t| self.qw.graph.nodes.iter().any(|n| n.0.key == *t));
        let branch = topic.and_then(|t| self.qw.graph.nodes.iter().find(|n| n.0.key == t)?.0.branch);
        ui.horizontal_wrapped(|ui| {
            if ui.button(t!("+ Ветка")).on_hover_text(t!("Ветка, начальная тема и первая реплика")).clicked() {
                self.ask = Some(Ask::new(AskKind::Branch(q), self.free_edid(q, "Branch")));
            }
            if ui.button(t!("+ Тема")).on_hover_text(t!("Тема в ветке выбранной темы")).clicked() {
                self.ask = Some(Ask::new(AskKind::Topic(q, branch), self.free_edid(q, "Topic")));
            }
            if let Some(t) = topic {
                if ui.button(t!("+ Реплика в тему")).clicked() {
                    let r = self.s.create_info(t);
                    if let Some(k) = self.done(r, |_| None) {
                        self.open(k);
                    }
                }
                if let Some(b) = branch {
                    if ui.button(t!("Ветка")).on_hover_text(t!("Открыть запись ветки")).clicked() {
                        self.open(b);
                    }
                }
            }
            if ui.button(t!("Показать всё")).clicked() {
                let g = &mut self.qw.graph;
                g.fit = true;
                g.moved.clear();
                g.built = None;
            }
            ui.weak(t!("колесо — прокрутка, Ctrl+колесо — масштаб"));
        });
        let (mut pick, stages) = (false, self.stages(q));
        ui.horizontal_wrapped(|ui| {
            let who = self.qw.graph.who.and_then(|k| self.s.row(k)).map_or(t!("любой").to_string(), |r| if r.name.is_empty() { r.edid.to_string() } else { r.name.to_string() });
            let g = &mut self.qw.graph;
            pick = ui.button(tf!("Говорит: {who}")).on_hover_text(t!("Реплики, которые этот NPC сказать не может, погаснут")).clicked();
            if g.who.is_some() && named(ui.small_button("✕"), t!("Говорит любой")).clicked() { g.who = None }
            let now = g.stage.map_or(t!("любая").to_string(), |s| s.to_string());
            let r = egui::ComboBox::from_id_salt("graph-stage").selected_text(tf!("Стадия: {now}")).show_ui(ui, |ui| {
                ui.selectable_value(&mut g.stage, None, t!("любая"));
                for s in &stages { ui.selectable_value(&mut g.stage, Some(*s), s.to_string()); }
            });
            named(r.response, t!("Стадия квеста"));
            if g.who.is_some() || g.stage.is_some() {
                let all: usize = g.nodes.iter().map(|n| n.0.infos.len()).sum();
                ui.weak(tf!("прозвучат {} из {all}", all - g.mute.1.len())).on_hover_text(t!("Проверяются говорящий и стадия этого квеста. Остальные условия без игры не проверить, они считаются выполненными"));
                if g.who.is_some() && g.mute.0.is_some_and(|m| !m.4) { ui.spinner(); }
            }
        });
        if pick { self.picker = Some(Picker::new(Target::Talker, &[*b"NPC_", *b"TACT"])) }
        let info = topic.filter(|_| sig == Some(*b"INFO")).and_then(|t| {
            let n = &self.qw.graph.nodes.iter().find(|n| n.0.key == t)?.0;
            let i = n.infos.iter().position(|i| i.key == cur)?;
            Some((t, i, n.infos.len(), n.infos[i].links.clone()))
        });
        let Some((t, i, n, links)) = info else { return };
        ui.horizontal_wrapped(|ui| {
            ui.label(tf!("Реплика {} из {n}:", i + 1));
            for (s, on, to) in [("▲", i > 0, i.wrapping_sub(1)), ("▼", i + 1 < n, i + 1)] {
                if ui.add_enabled(on, egui::Button::new(s).small()).on_hover_text(t!("Изменить порядок: игра берёт первую подходящую реплику")).clicked() {
                    let r = self.s.move_info(t, cur, to);
                    self.done(r, |_| None);
                }
            }
            if ui.small_button(t!("+ Связь")).on_hover_text(t!("Выбрать тему, которая откроется после реплики")).clicked() {
                self.picker = Some(Picker::new(Target::Link(cur), &[*b"DIAL"]));
            }
            for (k, l) in links {
                let name = self.s.topic_title(k);
                ui.label(format!("→ {}{}", short(&name, 30), if l == Link::WalkAway { t!(" (при уходе)") } else { "" }));
                if ui.small_button("✕").on_hover_text(t!("Убрать связь")).clicked() {
                    let r = if l == Link::Choice { self.s.link_topic(cur, k, false) } else { self.s.edit(cur, &[EOp::Remove("WalkAwayTopic".into())]) };
                    self.done(r, |_| None);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fk_core::quest::InfoNode;
    #[test]
    fn nodes_do_not_overlap_even_in_cycles() {
        let t = |k: Key, start: bool, links: &[&[Key]]| TopicNode { key: k, branch: None, start, infos: links.iter().map(|l| InfoNode { links: l.iter().map(|x| (*x, Link::Choice)).collect(), ..Default::default() }).collect() };
        let v = [t(1, true, &[&[2, 3], &[4]]), t(2, false, &[&[1]]), t(3, false, &[]), t(4, false, &[&[4, 2]]), t(5, true, &[&[2]]), t(6, false, &[&[7]]), t(7, false, &[&[6]]), t(8, false, &[&[99]])];
        let refs: Vec<&TopicNode> = v.iter().collect();
        let p = layout(&refs);
        assert_eq!(p.len(), v.len());
        let r = |n: &TopicNode| Rect::from_min_size(p[&n.key], vec2(W, height(n)));
        for a in &v {
            for b in &v {
                assert!(a.key == b.key || !r(a).intersects(r(b)), "{} и {}", a.key, b.key);
            }
        }
        assert!(p[&1].x < p[&2].x && p[&2].x == p[&4].x);
    }
}
