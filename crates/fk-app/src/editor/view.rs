//! Панель «Просмотр»: модель выбранной записи.
use super::*;
use crate::preview::{real, Info, Look, Out, Start, Swap, Want, Worker};
use fk_core::tree::{Kind, Node, Val};
use fk_render::camera::Camera;

/// Модель записи: подпись поля, путь и замены текстур (форма, набор текстур, номер).
type Found = (String, String, Vec<(String, u32, i32)>);

#[derive(Default)]
pub struct Preview {
    /// Кто рисует; `None` — Direct3D 11.
    pub start: Option<Start>,
    worker: Option<Worker>,
    off: Option<String>,
    /// Для какой записи и какой её версии составлен список.
    of: Option<(Key, u64)>,
    list: Vec<(String, Want)>,
    pick: usize,
    id: u64,
    asked: Option<Want>,
    pub info: Option<Result<Info, String>>,
    pub again: u32,
    pub cam: Option<Camera>,
    sent: Option<Look>,
    pub image: Option<(Look, egui::TextureHandle)>,
    /// В кадре только фон.
    blank: bool,
    /// Выбранное движение (`None` — обычная стойка), строка поиска, идёт ли оно и сколько прошло секунд.
    pub motion: Option<String>,
    find: String,
    pub play: bool,
    pub time: f32,
    /// Каркас столкновений, падение и что известно о телах модели: словами и могут ли они падать.
    pub wires: bool,
    pub fall: bool,
    solid: (String, bool),
    /// Показана новая модель: она сама решит, двигаться ли сразу.
    fresh: bool,
}

fn is_model(n: &Node) -> Option<&str> {
    match n.val() {
        Some(Val::Str(s)) if s.trim_end_matches('\0').to_lowercase().ends_with(".nif") => Some(s),
        _ => None,
    }
}
fn child<'a>(n: &'a Node, key: &str) -> Option<&'a Val> {
    n.children.iter().find(|c| c.key == key)?.val()
}
/// Все пути к моделям, в каком бы поле они ни лежали.
fn models(nodes: &[Node], up: &str, out: &mut Vec<Found>) {
    for (i, n) in nodes.iter().enumerate() {
        let label = if up.is_empty() { n.label.to_string() } else { format!("{up}: {}", n.label) };
        if let Some(p) = is_model(n) {
            // Замены текстур стоят следом за своей моделью.
            let swaps = nodes[i + 1..].iter().take_while(|x| is_model(x).is_none()).flat_map(|x| &x.children).filter_map(|c| match (child(c, "Name"), child(c, "Texture"), child(c, "Index")) {
                (Some(Val::Str(n)), Some(Val::Form(f)), Some(Val::Int(i))) => Some((n.clone(), *f, *i as i32)),
                _ => None,
            }).collect();
            out.push((label, p.into(), swaps));
        } else if !matches!(n.kind, Kind::Leaf(..)) {
            models(&n.children, if n.label.is_empty() { up } else { &label }, out);
        }
    }
}

impl Preview {
    /// Строка движения: список с поиском, пуск и время.
    fn motion_ui(&mut self, ui: &mut Ui) {
        let Some(Ok(i)) = &self.info else { return };
        if i.motions.is_empty() && !i.live {
            return;
        }
        let (all, playing, live) = (i.motions.clone(), i.playing.clone(), i.live);
        ui.horizontal(|ui| {
            if !all.is_empty() {
                self.pick_motion(ui, &all, playing.as_ref().map(|p| p.0.as_str()).filter(|n| !n.is_empty()));
            }
            let long = playing.map_or(0.0, |p| p.1);
            if long <= 0.0 && !live {
                return;
            }
            if ui.button(if self.play { t!("Стоп") } else { t!("Пуск") }).on_hover_text(if self.play { t!("Остановить") } else { t!("Пустить движение") }).clicked() {
                self.play = !self.play;
            }
            if self.play {
                self.time += ui.input(|i| i.stable_dt.min(0.1));
                if long > 0.0 {
                    self.time %= long;
                }
                ui.ctx().request_repaint();
            }
            // У огня и дыма конца нет, и прокручивать нечего.
            if long <= 0.0 {
                return;
            }
            self.time = self.time.min(long);
            let r = ui.add(egui::Slider::new(&mut self.time, 0.0..=long).fixed_decimals(2).suffix(t!(" с")));
            if r.dragged() {
                self.play = false;
            }
            named(r, t!("Время движения"));
        });
    }
    /// Список движений с поиском.
    fn pick_motion(&mut self, ui: &mut Ui, all: &[String], playing: Option<&str>) {
        let now = playing.unwrap_or(t!("без движения"));
        let mut chosen = None;
        let r = egui::ComboBox::from_id_salt("motion").width(200.0).height(320.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).selected_text(now).show_ui(ui, |ui| {
            named(ui.add(egui::TextEdit::singleline(&mut self.find).hint_text(tf!("поиск среди {}", all.len()))), t!("Поиск движения"));
            if ui.selectable_label(playing.is_none(), t!("без движения")).clicked() {
                chosen = Some(String::new());
            }
            let words = self.find.to_lowercase();
            let fit: Vec<&String> = all.iter().filter(|x| words.split_whitespace().all(|w| x.contains(w))).collect();
            let h = ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
            egui::ScrollArea::vertical().max_height(260.0).show_rows(ui, h, fit.len(), |ui, rows| {
                ui.set_min_width(260.0);
                for x in &fit[rows] {
                    if ui.selectable_label(now == x.as_str(), x.as_str()).clicked() {
                        chosen = Some(x.to_string());
                    }
                }
            });
        });
        named(r.response, t!("Движение"));
        if let Some(c) = chosen {
            self.play = !c.is_empty();
            self.time = 0.0;
            self.motion = Some(c);
            egui::Popup::close_all(ui.ctx());
        }
    }
    fn poll(&mut self, ctx: &egui::Context) {
        let Some(w) = &self.worker else { return };
        while let Ok(o) = w.out.try_recv() {
            match o {
                Out::Off(e) => self.off = Some(e),
                Out::Model(id, r) if id == self.id => {
                    if let (Ok(i), None) = (&r, self.cam) {
                        self.cam = Some(i.home);
                    }
                    if let (Ok(i), true) = (&r, std::mem::take(&mut self.fresh)) {
                        self.play = i.live;
                    }
                    if let Ok(i) = &r {
                        self.solid = (i.solid.clone(), i.falls);
                    }
                    self.info = Some(r);
                    self.sent = None;
                }
                Out::Frame(id, l, r) if id == self.id => match r {
                    Ok(px) => {
                        self.blank = px.chunks_exact(4).all(|c| c == &px[..4]);
                        let img = egui::ColorImage::from_rgba_unmultiplied([l.size.0 as usize, l.size.1 as usize], &px);
                        match &mut self.image {
                            Some((k, t)) => {
                                *k = l;
                                t.set(img, Default::default());
                            }
                            None => self.image = Some((l, ctx.load_texture("preview", img, Default::default()))),
                        }
                    }
                    Err(e) => self.info = Some(Err(e)),
                },
                _ => {}
            }
        }
    }
}

impl Editor {
    /// Модели текущей записи; список обновляется после каждой правки.
    fn find_models(&mut self) {
        let of = self.current.map(|k| (k, self.s.revision));
        if of == self.preview.of {
            return;
        }
        let same = of.map(|x| x.0) == self.preview.of.map(|x| x.0);
        let mut found = vec![];
        let mut plugin = 0;
        let grass = of.is_some_and(|x| self.s.sig_of(x.0) == Some(*b"GRAS"));
        if let Some((k, _)) = of {
            if let Some(c) = self.decoded(k) {
                plugin = c.2;
                if let Ok(d) = c.4.as_ref() {
                    models(&d.nodes, "", &mut found);
                }
            }
        }
        // Вода в модели берётся из поля «Тип воды», а без него — обычная вода игры.
        let own = of.and_then(|(k, _)| {
            let c = self.decoded(k)?;
            let f = match tree::find(&c.4.as_ref().as_ref().ok()?.nodes, "WaterType")?.val() { Some(Val::Form(f)) => *f, _ => return None };
            self.s.global(plugin, f)
        });
        let water = own.or_else(|| self.s.resolve("DefaultWater").ok()).and_then(|k| fk_core::water::water(&self.s, k)).map(std::sync::Arc::new);
        // NPC показывается целиком; отдельных моделей у него нет.
        let actor = of.and_then(|x| fk_core::actor::look(&self.s, x.0)).filter(|a| !a.skeleton.is_empty());
        let whole = actor.map(|a| (t!("NPC целиком").to_string(), Want { path: a.skeleton.clone(), actor: Some(a.into()), ..Default::default() }));
        let list: Vec<(String, Want)> = whole.into_iter().chain(found.into_iter().map(|(label, path, swaps)| {
            let swaps = swaps.into_iter().filter_map(|(shape, f, index)| {
                let k = self.s.global(plugin, f)?;
                Some(Swap { shape, index, textures: fk_core::actor::textures(&self.s, k)? })
            }).collect();
            (label, Want { path, swaps, grass, water: water.clone(), ..Default::default() })
        })).collect();
        let p = &mut self.preview;
        p.of = of;
        p.pick = if same { p.pick.min(list.len().saturating_sub(1)) } else { 0 };
        p.list = list;
    }

    pub(super) fn preview_ui(&mut self, ui: &mut Ui) {
        self.find_models();
        self.preview.poll(ui.ctx());
        if self.preview.list.is_empty() {
            ui.centered_and_justified(|ui| ui.weak(if self.current.is_some() { t!("У этой записи нет модели") } else { t!("Выберите запись, чтобы увидеть её модель") }));
            return;
        }
        let ctx = ui.ctx().clone();
        if self.preview.worker.is_none() && self.preview.off.is_none() {
            let start = self.preview.start.take().unwrap_or_else(|| real(self.data(), self.s.base.plugins.iter().map(|p| p.name.clone()).chain([self.s.active_name().to_string()]).collect()));
            self.preview.worker = Some(Worker::new(ctx, start));
        }
        let p = &mut self.preview;
        ui.horizontal(|ui| {
            if p.list.len() > 1 {
                let r = egui::ComboBox::from_id_salt("model").width(200.0).selected_text(&p.list[p.pick].0).show_ui(ui, |ui| {
                    for (i, m) in p.list.iter().enumerate() {
                        ui.selectable_value(&mut p.pick, i, &m.0).on_hover_text(&m.1.path);
                    }
                });
                named(r.response, t!("Модель"));
            }
            if ui.button("⟲").on_hover_text(t!("Показать модель целиком (двойной щелчок по картинке)")).clicked() {
                p.cam = p.info.as_ref().and_then(|i| i.as_ref().ok()).map(|i| i.home);
            }
            if ui.button(t!("Обновить")).on_hover_text(t!("Перечитать модель и текстуры с диска")).clicked() {
                p.again += 1;
            }
            ui.add(egui::Label::new(RichText::new(&p.list[p.pick].1.path).weak()).truncate()).on_hover_text(&p.list[p.pick].1.path);
        });
        if p.asked.as_ref().is_some_and(|a| a.path != p.list[p.pick].1.path) {
            (p.motion, p.play, p.time, p.fall) = (None, false, 0.0, false);
            p.solid = Default::default();
        }
        if !p.solid.0.is_empty() {
            ui.horizontal(|ui| {
                ui.checkbox(&mut p.wires, t!("Столкновения")).on_hover_text(tf!("Каркас, по которому игра считает удары и опору: {}.\nЖёлтое может падать, синее закреплено.", p.solid.0));
                let r = ui.add_enabled(p.solid.1, egui::Checkbox::new(&mut p.fall, t!("Падение"))).on_hover_text(t!("Уронить на пол. Считает библиотека Rapier по формам и массам из модели: похоже на игру, но не точно так же.")).on_disabled_hover_text(t!("Все тела этой модели неподвижны"));
                if r.changed() {
                    (p.time, p.fresh) = (0.0, true);
                }
            });
        }
        p.motion_ui(ui);
        let want = Want { again: p.again, motion: p.motion.clone(), wires: p.wires, fall: p.fall, ..p.list[p.pick].1.clone() };
        if p.asked.as_ref() != Some(&want) {
            // Та же модель с другими текстурами остаётся в том же ракурсе.
            if p.asked.as_ref().is_none_or(|a| a.path != want.path) {
                p.cam = None;
                p.image = None;
                p.fresh = true;
            }
            p.id += 1;
            // При смене одного движения модель остаётся прежней, и убирать её не нужно.
            if p.asked.as_ref().is_none_or(|a| Want { motion: want.motion.clone(), ..a.clone() } != want) {
                p.info = None;
            }
            p.sent = None;
            if let Some(w) = &p.worker {
                w.model(p.id, want.clone());
            }
            p.asked = Some(want);
        }

        let foot = 24.0;
        let size = egui::vec2(ui.available_width(), (ui.available_height() - foot).max(40.0));
        let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, t!("Просмотр модели")));
        let r = r.on_hover_cursor(egui::CursorIcon::Grab);
        ui.painter().rect_filled(rect, 3.0, egui::Color32::from_rgb(41, 43, 48));
        let home = p.info.as_ref().and_then(|i| i.as_ref().ok()).map(|i| i.home);
        if let (Some(c), Some(home)) = (&mut p.cam, home) {
            if r.double_clicked() {
                *c = home;
            }
            let d = r.drag_delta();
            if r.dragged_by(egui::PointerButton::Primary) {
                c.turn(d.x * 0.01, d.y * 0.01);
            } else if r.dragged() {
                c.pan(d.x / rect.height(), d.y / rect.height());
            }
            if r.hovered() {
                let z = ui.input(|i| i.smooth_scroll_delta.y);
                if z != 0.0 {
                    c.zoom(z * 0.003, &home);
                }
            }
            let px = ui.ctx().pixels_per_point();
            let l = Look { time: p.time, cam: *c, size: (((rect.width() * px) as u32).clamp(16, 4096), ((rect.height() * px) as u32).clamp(16, 4096)) };
            if p.sent != Some(l) {
                if let Some(w) = &p.worker {
                    w.look(p.id, l);
                }
                p.sent = Some(l);
            }
        }
        let say = |ui: &Ui, t: &str, c| {
            let g = ui.painter().layout(t.into(), egui::FontId::proportional(13.0), c, rect.width() - 40.0);
            ui.painter().galley(rect.center() - g.size() / 2.0, g, c);
        };
        let gray = egui::Color32::from_gray(165);
        match (&p.off, &p.info) {
            (Some(e), _) => say(ui, e, gray),
            (_, Some(Err(e))) => say(ui, e, ERR),
            _ => match &p.image {
                Some((_, t)) => {
                    ui.painter().image(t.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                }
                None => say(ui, t!("Загружаю модель…"), gray),
            },
        }
        ui.horizontal(|ui| {
            if let Some(Ok(i)) = &p.info {
                ui.weak(tf!("{} · форм {} · треугольников {}", i.source, i.shapes, i.triangles));
                if p.blank && p.image.is_some() {
                    ui.colored_label(ACCENT, t!("модель не видна")).on_hover_text(t!("Файл прочитан, но в кадре только фон. Обычно это значит, что модель прозрачна, пока не запущено её движение (выберите его в списке, если он есть), или видна лишь с другой стороны: поверните её мышью."));
                }
                if !i.notes.is_empty() {
                    ui.colored_label(ACCENT, tf!("замечаний: {}", i.notes.len())).on_hover_text(i.notes.join("\n"));
                }
            } else {
                ui.weak(t!("мышь: вращать · правая кнопка: двигать · колесо: ближе и дальше"));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_model_field_is_found_with_its_textures() {
        use fk_core::plugin::Sub;
        use fk_core::tree::{decode_rec, Cx};
        let swap = |n: &str, f: u32, i: u32| [(n.len() as u32).to_le_bytes().to_vec(), n.as_bytes().to_vec(), f.to_le_bytes().to_vec(), i.to_le_bytes().to_vec()].concat();
        let subs = vec![
            Sub::new(b"EDID", b"Helm\0".to_vec()),
            Sub::new(b"MOD2", b"armor\\m.nif\0".to_vec()),
            Sub::new(b"MO2S", [2u32.to_le_bytes().to_vec(), swap("A", 0x800, 1), swap("B", 0x801, 0)].concat()),
            Sub::new(b"MOD4", b"Armor\\F.NIF\0".to_vec()),
        ];
        let d = decode_rec(schema().get(*b"ARMO").unwrap(), &subs, &Cx::plain());
        let mut v = vec![];
        models(&d.nodes, "", &mut v);
        assert_eq!(v.iter().map(|x| (x.0.as_str(), x.1.as_str(), x.2.len())).collect::<Vec<_>>(), [("Мужская модель (мир)", "armor\\m.nif", 2), ("Женская модель (мир)", "Armor\\F.NIF", 0)]);
        assert_eq!(v[0].2[0], ("A".into(), 0x800, 1));
    }
}
