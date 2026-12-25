//! Сцены: шкала фаз, строки актёров, действия.
use super::quest::{child, int, short, txt, ScenePick};
use super::*;
use eframe::egui::{pos2, vec2, Color32, FontId, Rect, Sense, Stroke};
use fk_core::fragments::Slot;
use fk_core::quest::Parts;
use fk_core::tree::Val;

const NAME_W: f32 = 150.0;
const PHASE_W: f32 = 130.0;
const HEAD: f32 = 28.0;
const LANE: f32 = 26.0;

impl Editor {
    pub(super) fn scenes_ui(&mut self, ui: &mut Ui, q: Key, parts: &Parts) {
        if self.qw.scene.is_none_or(|s| !parts.scenes.contains(&s)) {
            self.qw.scene = parts.scenes.first().copied();
            self.qw.pick = ScenePick::None;
        }
        ui.horizontal(|ui| {
            if ui.button(t!("+ Сцена")).clicked() {
                self.ask = Some(Ask::new(AskKind::Scene(q), self.free_edid(q, "Scene")));
            }
            let was = self.qw.scene;
            if let Some(s) = self.qw.scene {
                let r = egui::ComboBox::from_id_salt("scene").width(320.0).selected_text(self.s.describe(s)).show_ui(ui, |ui| {
                    for &k in &parts.scenes {
                        ui.selectable_value(&mut self.qw.scene, Some(k), self.s.describe(k));
                    }
                });
                named(r.response, t!("Сцена"));
                if ui.button(t!("Запись")).on_hover_text(t!("Показать запись сцены справа")).clicked() {
                    self.open(s);
                }
            }
            if was != self.qw.scene {
                self.qw.pick = ScenePick::None;
            }
        });
        match self.qw.scene {
            Some(s) => self.scene_ui(ui, q, s),
            None => {
                ui.centered_and_justified(|ui| ui.weak(t!("В квесте нет сцен")));
            }
        }
    }

    fn scene_ui(&mut self, ui: &mut Ui, q: Key, sc: Key) {
        let Some((_, _, p, _, dec, _)) = self.decoded(sc) else { return };
        let Ok(d) = &*dec else { return };
        let list = |k: &str| tree::find(&d.nodes, k).map(|n| n.children.as_slice()).unwrap_or_default();
        let (phases, actors, actions) = (list("Phases"), list("Actors"), list("Actions"));
        let aliases = self.s.aliases(q);
        let alias = |id: i64| aliases.iter().find(|a| a.0 == id).map_or(tf!("алиас {id}?"), |a| a.1.clone());
        let ids: Vec<i64> = actors.iter().map(|a| int(a, "ActorID")).collect();
        let sel_actor = match self.qw.pick {
            ScenePick::Actor(i) => ids.get(i).copied(),
            ScenePick::Action(i) => actions.get(i).map(|a| int(a, "ActorID")),
            _ => None,
        }
        .or(ids.first().copied());
        let sel_phase = match self.qw.pick {
            ScenePick::Phase(i) => i as i64,
            ScenePick::Action(i) => actions.get(i).map_or(0, |a| int(a, "StartPhase")),
            _ => 0,
        };
        let mut ops: Option<Vec<EOp>> = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button(t!("+ Фаза")).clicked() {
                ops = Some(vec![EOp::Add("Phases".into())]);
            }
            ui.menu_button(t!("+ Актёр"), |ui| {
                for (id, n, _) in aliases.iter().filter(|a| !a.2 && !ids.contains(&a.0)) {
                    if ui.button(n).clicked() {
                        ops = Some(vec![EOp::Add("Actors".into()), EOp::Set(format!("Actors[{}].ActorID", actors.len()), EVal::Val(Val::Int(*id)))]);
                    }
                }
                if aliases.iter().all(|a| a.2 || ids.contains(&a.0)) {
                    ui.weak(t!("Нет свободных алиасов: добавьте их на вкладке «Алиасы»"));
                }
            });
            ui.separator();
            for (t, ty) in [(t!("+ Диалог"), 0), (t!("+ Пакеты"), 1), (t!("+ Таймер"), 2)] {
                if ui.add_enabled(sel_actor.is_some() && !phases.is_empty(), egui::Button::new(t)).on_disabled_hover_text(t!("Сначала добавьте актёра и фазу")).clicked() {
                    let r = self.s.add_action(sc, ty, sel_actor.unwrap(), sel_phase);
                    if let Some(i) = self.done(r, |_| None) {
                        self.qw.pick = ScenePick::Action(i);
                    }
                }
            }
            let del = match self.qw.pick {
                ScenePick::Action(i) if i < actions.len() => Some(tf!("Удалить действие {}", i + 1)),
                ScenePick::Phase(i) if i < phases.len() => Some(tf!("Удалить фазу {}", i + 1)),
                ScenePick::Actor(i) if i < actors.len() => Some(tf!("Убрать актёра {}", alias(ids[i]))),
                _ => None,
            };
            if del.is_some_and(|t| ui.button(t).clicked()) {
                match self.qw.pick {
                    ScenePick::Action(i) => ops = Some(vec![EOp::Remove(format!("Actions[{i}]"))]),
                    ScenePick::Actor(i) if actions.iter().any(|a| int(a, "ActorID") == ids[i]) => self.say(t!("У актёра есть действия: сначала удалите их или передайте другому"), true),
                    ScenePick::Actor(i) => ops = Some(vec![EOp::Remove(format!("Actors[{i}]"))]),
                    ScenePick::Phase(i) => {
                        let r = self.s.remove_phase(sc, i);
                        self.done(r, |_| None);
                    }
                    ScenePick::None => {}
                }
                self.qw.pick = ScenePick::None;
            }
        });
        // Раскладка: действия одного актёра, идущие одновременно, занимают разные дорожки.
        let mut lanes: Vec<Vec<Vec<usize>>> = vec![vec![]; ids.len() + 1];
        for (i, a) in actions.iter().enumerate() {
            let row = ids.iter().position(|x| *x == int(a, "ActorID")).unwrap_or(ids.len());
            let (b, e) = (int(a, "StartPhase"), int(a, "EndPhase"));
            let free = lanes[row].iter().position(|l| l.iter().all(|&j| int(&actions[j], "EndPhase") < b || int(&actions[j], "StartPhase") > e));
            match free {
                Some(l) => lanes[row][l].push(i),
                None => lanes[row].push(vec![i]),
            }
        }
        let rows = ids.len() + !lanes[ids.len()].is_empty() as usize;
        let hs: Vec<f32> = lanes.iter().map(|l| LANE * l.len().max(1) as f32 + 6.0).collect();
        let size = vec2(NAME_W + PHASE_W * phases.len() as f32, HEAD + hs[..rows].iter().sum::<f32>());
        let mut pick = self.qw.pick;
        let max_h = (ui.available_height() * 0.5).max(120.0);
        egui::ScrollArea::both().id_salt(("scene", sc)).max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            let painter = ui.painter_at(area.expand(2.0));
            let font = FontId::proportional(13.0);
            let hit = |ui: &Ui, r: Rect, id: (&str, usize), name: String, s: Sense| {
                let x = ui.interact(r, ui.scope_id().with(id), s);
                x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name.clone()));
                x
            };
            let text = |r: Rect, t: &str, c: Color32| {
                let g = painter.layout_job(egui::text::LayoutJob { wrap: egui::text::TextWrapping::truncate_at_width((r.width() - 12.0).max(4.0)), ..egui::text::LayoutJob::simple_singleline(t.to_string(), font.clone(), c) });
                painter.galley(pos2(r.left() + 6.0, r.center().y - g.size().y / 2.0), g, c);
            };
            let x_of = |i: f32| area.left() + NAME_W + PHASE_W * i;
            for (i, ph) in phases.iter().enumerate() {
                let r = Rect::from_min_size(pos2(x_of(i as f32), area.top()), vec2(PHASE_W, HEAD));
                let on = pick == ScenePick::Phase(i);
                painter.rect_filled(Rect::from_min_max(r.min, pos2(r.right(), area.bottom())), 0.0, Color32::from_gray(if i % 2 == 0 { 30 } else { 36 }));
                painter.rect_filled(r.shrink(1.0), 2.0, if on { Color32::from_rgb(80, 66, 40) } else { Color32::from_gray(52) });
                let n = txt(ph, "Name");
                let t = if n.is_empty() { tf!("Фаза {}", i + 1) } else { format!("{}. {n}", i + 1) };
                text(r, &t, Color32::from_gray(225));
                if hit(ui, r, ("phase", i), t, Sense::click()).clicked() {
                    pick = ScenePick::Phase(i);
                }
            }
            let mut y = area.top() + HEAD;
            for row in 0..rows {
                let r = Rect::from_min_size(pos2(area.left(), y), vec2(NAME_W, hs[row]));
                painter.hline(area.x_range(), y, Stroke::new(1.0, Color32::from_gray(60)));
                let name = ids.get(row).map_or(t!("не в списке актёров").into(), |id| alias(*id));
                text(r, &name, if pick == ScenePick::Actor(row) { ACCENT } else { Color32::from_gray(210) });
                if row < ids.len() && hit(ui, r, ("actor", row), tf!("Актёр: {name}"), Sense::click()).clicked() {
                    pick = ScenePick::Actor(row);
                }
                for (l, items) in lanes[row].iter().enumerate() {
                    for &i in items {
                        let a = &actions[i];
                        let (mut b, mut e) = (int(a, "StartPhase"), int(a, "EndPhase"));
                        // Пока тянут мышью, показываем будущее положение.
                        if let Some((j, resize, b0, e0, dx)) = self.qw.drag {
                            if j == i {
                                let n = (dx / PHASE_W).round() as i64;
                                let last = phases.len() as i64 - 1;
                                if resize {
                                    (b, e) = (b0, (e0 + n).clamp(b0, last.max(b0)));
                                } else {
                                    let n = n.clamp(-b0, (last - e0).max(-b0));
                                    (b, e) = (b0 + n, e0 + n);
                                }
                            }
                        }
                        let ty = int(a, "Type");
                        let r = Rect::from_min_max(pos2(x_of(b as f32) + 2.0, y + 3.0 + LANE * l as f32), pos2(x_of(e as f32 + 1.0) - 2.0, y + 1.0 + LANE * (l + 1) as f32));
                        let fill = [Color32::from_rgb(52, 74, 100), Color32::from_rgb(60, 88, 62), Color32::from_rgb(96, 78, 48)][ty.clamp(0, 2) as usize];
                        painter.rect_filled(r, 4.0, fill);
                        if pick == ScenePick::Action(i) {
                            painter.rect_stroke(r, 4.0, Stroke::new(2.0, ACCENT), egui::StrokeKind::Inside);
                        }
                        let t = self.action_label(a, p, ty);
                        text(r, &t, Color32::from_gray(235));
                        let body = hit(ui, r, ("action", i), tf!("Действие {}: {t}", i + 1), Sense::click_and_drag()).on_hover_text(tf!("{t}\nФазы {}–{}. Тяните, чтобы сдвинуть; правый край меняет длину", b + 1, e + 1));
                        let edge = ui.interact(Rect::from_min_max(pos2(r.right() - 8.0, r.top()), r.max), ui.scope_id().with(("edge", i)), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
                        if body.clicked() {
                            pick = ScenePick::Action(i);
                        }
                        for (resp, resize) in [(&edge, true), (&body, false)] {
                            if resp.drag_started() {
                                self.qw.drag = Some((i, resize, b, e, 0.0));
                                pick = ScenePick::Action(i);
                            }
                            if resp.dragged() {
                                if let Some(x) = &mut self.qw.drag {
                                    x.4 += resp.drag_delta().x;
                                }
                            }
                            if resp.drag_stopped() {
                                self.qw.drag = None;
                                if (b, e) != (int(a, "StartPhase"), int(a, "EndPhase")) {
                                    ops = Some(vec![EOp::Set(format!("Actions[{i}].StartPhase"), EVal::Val(Val::Int(b))), EOp::Set(format!("Actions[{i}].EndPhase"), EVal::Val(Val::Int(e)))]);
                                }
                            }
                        }
                    }
                }
                y += hs[row];
            }
        });
        self.qw.pick = pick;
        if let Some(o) = ops {
            let r = self.s.edit(sc, &o);
            self.done(r, |_| None);
            return;
        }
        ui.separator();
        egui::ScrollArea::vertical().id_salt(("scdet", sc)).auto_shrink(false).show(ui, |ui| {
            let (n, path) = match pick {
                ScenePick::Action(i) if i < actions.len() => (&actions[i], format!("Actions[{i}]")),
                ScenePick::Phase(i) if i < phases.len() => (&phases[i], format!("Phases[{i}]")),
                ScenePick::Actor(i) if i < actors.len() => (&actors[i], format!("Actors[{i}]")),
                _ => {
                    ui.weak(t!("Щёлкните фазу, актёра или действие. Код начала и конца всей сцены:"));
                    self.fragment_box(ui, sc, Slot::Begin, t!("При начале сцены"));
                    self.fragment_box(ui, sc, Slot::End, t!("При завершении сцены"));
                    return;
                }
            };
            if let ScenePick::Action(_) | ScenePick::Actor(_) = pick {
                ui.weak(tf!("Актёр: {}", alias(int(n, "ActorID"))));
            }
            let body: Vec<(&tree::Node, String)> = n.children.iter().map(|c| (c, format!("{path}.{}", c.key))).collect();
            self.nodes_form(ui, sc, p, &body, vec![]);
            if let ScenePick::Phase(i) = pick {
                self.fragment_box(ui, sc, Slot::PhaseBegin(i as u32), t!("При начале фазы"));
                self.fragment_box(ui, sc, Slot::PhaseEnd(i as u32), t!("При завершении фазы"));
            }
            ui.add_space(30.0);
        });
    }

    fn action_label(&self, a: &tree::Node, plugin: u16, ty: i64) -> String {
        let n = txt(a, "Name");
        let form = |x: Option<&Val>| if let Some(Val::Form(f)) = x { self.s.global(plugin, *f) } else { None };
        let name = |k: Key| self.s.row(k).map_or(String::new(), |r| if r.name.is_empty() { r.edid.to_string() } else { r.name.to_string() });
        let t = match ty {
            0 => {
                let t = form(child(a, "Topic").and_then(|c| c.val())).map(|k| self.s.topic_title(k));
                tf!("Диалог: {}", t.as_deref().unwrap_or(t!("тема не задана")))
            }
            1 => {
                let p: Vec<String> = child(a, "Packages").map(|l| l.children.iter().filter_map(|c| form(c.val())).map(name).collect()).unwrap_or_default();
                tf!("Пакеты: {}", if p.is_empty() { t!("не заданы").into() } else { p.join(", ") })
            }
            _ => tf!("Таймер: {} с", child(a, "Timer").and_then(|t| child(t, "DurationSeconds")).and_then(|c| if let Some(Val::F32(f)) = c.val() { Some(*f) } else { None }).unwrap_or(0.0)),
        };
        if n.is_empty() { t } else { format!("{} · {t}", short(&n, 30)) }
    }
}
