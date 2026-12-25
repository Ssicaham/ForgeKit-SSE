//! Менеджер сюжетов: какие квесты запускает событие.
use super::*;

#[derive(Default)]
pub struct Story {
    tree: Option<(u64, fk_core::quest::StoryTree)>,
}

impl Editor {
    pub(super) fn story_ui(&mut self, ui: &mut Ui) {
        if self.story.tree.as_ref().is_none_or(|t| t.0 != self.s.revision) {
            self.story.tree = Some((self.s.revision, self.s.story_tree()));
        }
        let cur = self.current.filter(|k| matches!(self.s.sig_of(*k), Some(s) if matches!(&s, b"SMEN" | b"SMBN" | b"SMQN")));
        ui.horizontal(|ui| {
            let sig = cur.and_then(|k| self.s.sig_of(k));
            let parent = matches!(sig, Some(s) if s != *b"SMQN");
            for (t, s) in [(t!("+ Ветка"), *b"SMBN"), (t!("+ Узел квестов"), *b"SMQN")] {
                if ui.add_enabled(parent, egui::Button::new(t)).on_disabled_hover_text(t!("Сначала выберите событие или ветку")).clicked() {
                    self.ask = Some(Ask::new(AskKind::Story(s, cur.unwrap()), String::new()));
                }
            }
            if ui.add_enabled(sig == Some(*b"SMQN"), egui::Button::new(t!("+ Квест в узел"))).on_disabled_hover_text(t!("Сначала выберите узел квестов")).clicked() {
                self.picker = Some(Picker::new(Target::StoryQuest(cur.unwrap()), &[*b"QUST"]));
            }
            ui.weak(t!("Игра идёт по дереву сверху вниз и запускает первый подходящий квест"));
        });
        ui.separator();
        let tree = self.story.tree.take().unwrap();
        let mut go = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let roots = tree.1.get(&None).cloned().unwrap_or_default();
            if roots.is_empty() {
                ui.weak(t!("В загруженных плагинах нет узлов менеджера сюжетов: корневые события находятся в Skyrim.esm."));
            }
            for k in roots {
                self.story_node(ui, &tree.1, k, 0, &mut go);
            }
        });
        self.story.tree = Some(tree);
        if let Some(k) = go {
            self.open(k);
        }
    }
    fn story_node(&self, ui: &mut Ui, t: &fk_core::quest::StoryTree, k: Key, depth: usize, go: &mut Option<Key>) {
        // Замкнутое дерево в повреждённом плагине не должно зациклить окно.
        if depth > 40 {
            return;
        }
        let kids = t.get(&Some(k)).map(|v| v.as_slice()).unwrap_or_default();
        let sig = self.s.sig_of(k).unwrap_or_default();
        let icon = match &sig {
            b"SMEN" => t!("Событие"),
            b"SMBN" => t!("Ветка"),
            _ => t!("Квесты"),
        };
        let quests = if sig == *b"SMQN" { self.s.story_quests(k) } else { vec![] };
        let line = |ui: &mut Ui, go: &mut Option<Key>| {
            ui.weak(icon);
            if ui.selectable_label(self.current == Some(k), self.s.describe(k)).clicked() {
                *go = Some(k);
            }
            let n = self.s.int_at(k, "ConditionCount").unwrap_or(0);
            if n > 0 {
                ui.weak(tf!("условий: {n}"));
            }
        };
        if kids.is_empty() && quests.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(18.0);
                line(ui, go);
            });
            return;
        }
        let id = ui.make_persistent_id(("story", k));
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, depth < 2).show_header(ui, |ui| line(ui, go)).body(|ui| {
            for q in quests {
                if ui.link(self.s.describe(q)).clicked() {
                    *go = Some(q);
                }
            }
            for &c in kids {
                self.story_node(ui, t, c, depth + 1, go);
            }
        });
    }
}
