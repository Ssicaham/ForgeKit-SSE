//! Слои объектов: спрятать или запереть сразу целую группу. Это удобство редактора, а не данные игры: слои лежат
//! в папке настроек, в плагин ничего не пишется.
use super::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Layer {
    pub name: String,
    pub hidden: bool,
    /// Мышь объекты этого слоя не замечает.
    pub locked: bool,
}
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Layers {
    pub list: Vec<Layer>,
    of: FxHashMap<Key, usize>,
    /// Сюда попадает всё новое.
    pub current: Option<usize>,
    /// Кого больше нет среди загруженных плагинов: запоминаем, чтобы не потерять.
    lost: Vec<(usize, String)>,
    hidden: Arc<FxHashSet<Key>>,
    locked: Arc<FxHashSet<Key>>,
}
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct Saved {
    name: String,
    hidden: bool,
    locked: bool,
    current: bool,
    items: Vec<String>,
}
impl Layers {
    pub fn of(&self, k: Key) -> Option<usize> {
        self.of.get(&k).copied()
    }
    pub fn members(&self, layer: usize) -> Vec<Key> {
        let mut v: Vec<Key> = self.of.iter().filter(|x| *x.1 == layer).map(|x| *x.0).collect();
        v.sort_unstable();
        v
    }
    /// Объекты спрятанных слоёв.
    pub fn hidden(&self) -> &Arc<FxHashSet<Key>> {
        &self.hidden
    }
    pub fn locked(&self, k: Key) -> bool {
        self.locked.contains(&k)
    }
    /// Положить в слой; `None` — вынуть из всех.
    pub fn put(&mut self, keys: &[Key], layer: Option<usize>) {
        for k in keys {
            match layer.filter(|l| *l < self.list.len()) { Some(l) => drop(self.of.insert(*k, l)), None => drop(self.of.remove(k)) }
        }
        self.settle();
    }
    /// Новый объект — в текущий слой, если он выбран.
    pub fn add_new(&mut self, keys: &[Key]) {
        if self.current.is_some() { self.put(keys, self.current) }
    }
    /// Убрать слой; его объекты остаются без слоя.
    pub fn remove(&mut self, layer: usize) {
        self.list.remove(layer);
        self.of.retain(|_, l| *l != layer);
        self.lost.retain(|x| x.0 != layer);
        let down = |l: &mut usize| if *l > layer { *l -= 1 };
        self.of.values_mut().for_each(down);
        self.lost.iter_mut().for_each(|x| down(&mut x.0));
        self.current = self.current.filter(|c| *c != layer).map(|mut c| { down(&mut c); c });
        self.settle();
    }
    /// Пересчитать спрятанное и запертое. Зовётся после любой перемены.
    pub fn settle(&mut self) {
        let set = |f: fn(&Layer) -> bool| Arc::new(self.of.iter().filter(|x| self.list.get(*x.1).is_some_and(f)).map(|x| *x.0).collect());
        (self.hidden, self.locked) = (set(|l| l.hidden), set(|l| l.locked));
    }
    fn file(dir: &Path, plugin: &str) -> PathBuf {
        dir.join("layers").join(format!("{plugin}.ron"))
    }
    /// У каждого активного плагина свой набор слоёв.
    pub fn load(dir: &Path, s: &Session) -> Layers {
        let v: Vec<Saved> = std::fs::read_to_string(Layers::file(dir, s.active_name())).ok().and_then(|t| ron::from_str(&t).ok()).unwrap_or_default();
        let mut l = Layers::default();
        for (i, x) in v.into_iter().enumerate() {
            l.list.push(Layer { name: x.name, hidden: x.hidden, locked: x.locked });
            if x.current { l.current = Some(i) }
            for t in x.items { match s.from_stable(&t) { Some(k) => drop(l.of.insert(k, i)), None => l.lost.push((i, t)) } }
        }
        l.settle();
        l
    }
    pub fn save(&self, dir: &Path, s: &Session) -> anyhow::Result<()> {
        let v: Vec<Saved> = self.list.iter().enumerate().map(|(i, l)| Saved {
            name: l.name.clone(), hidden: l.hidden, locked: l.locked, current: self.current == Some(i),
            items: self.members(i).iter().map(|k| s.stable(*k)).chain(self.lost.iter().filter(|x| x.0 == i).map(|x| x.1.clone())).collect(),
        }).collect();
        let f = Layers::file(dir, s.active_name());
        std::fs::create_dir_all(f.parent().unwrap())?;
        fk_core::plugin::write_atomic(&f, ron::ser::to_string_pretty(&v, Default::default())?.as_bytes())
    }
}

/// Чего хотят от слоя кнопки его строки.
enum Wish { Pick(usize), Put(Option<usize>), Remove(usize) }

impl Editor {
    /// Слои активного плагина читаются при первом показе окна мира.
    pub(super) fn keep_layers(&mut self) {
        let name = self.s.active_name().to_string();
        if self.world.layers_of.as_ref() != Some(&name) {
            // Плагин сохранили под другим именем: слои те же.
            if self.world.layers_of.is_none() { self.world.layers = Layers::load(&env::config_dir(), &self.s) }
            self.world.layers_of = Some(name);
        }
    }
    fn save_layers(&mut self) {
        if let Err(e) = self.world.layers.save(&env::config_dir(), &self.s) { self.say(tf!("Слои действуют, но не записались: {e}"), true) }
    }
    /// Новые объекты идут в текущий слой.
    pub(super) fn into_layer(&mut self, keys: &[Key]) {
        if self.world.layers.current.is_some() {
            self.world.layers.add_new(keys);
            self.save_layers();
        }
    }
    pub(super) fn layers_window(&mut self, ctx: &egui::Context) {
        if !self.world.layers_open { return }
        let picked = self.world.picked.clone();
        let l = &mut self.world.layers;
        let (was, mut open, mut wish) = (l.clone(), true, None);
        egui::Window::new(t!("Слои")).id(egui::Id::unique("layers")).open(&mut open).collapsible(false).default_width(430.0).default_pos(ctx.content_rect().center() - egui::vec2(215.0, 250.0)).show(ctx, |ui| {
            ui.weak(t!("Слои видны только в редакторе и в плагин не пишутся. Отмеченный слой получает новые объекты"));
            egui::Grid::new("layers").num_columns(7).striped(true).show(ui, |ui| {
                if named(ui.radio(l.current.is_none(), ""), t!("Новое — без слоя")).clicked() { l.current = None }
                ui.label("");
                ui.label("");
                ui.label(t!("без слоя"));
                ui.label("");
                ui.label("");
                if ui.add_enabled(picked.iter().any(|k| l.of(*k).is_some()), egui::Button::new(t!("Сюда выбранное")).small()).clicked() { wish = Some(Wish::Put(None)) }
                ui.end_row();
                for i in 0..l.list.len() {
                    let n = l.of.values().filter(|x| **x == i).count();
                    let title = l.list[i].name.clone();
                    if named(ui.radio(l.current == Some(i), ""), &tf!("Новое — в слой «{title}»")).clicked() { l.current = Some(i) }
                    let mut shown = !l.list[i].hidden;
                    if named(ui.checkbox(&mut shown, t!("виден")), &tf!("Виден: {title}")).changed() { l.list[i].hidden = !shown }
                    named(ui.checkbox(&mut l.list[i].locked, t!("заперт")), &tf!("Заперт: {title}")).on_hover_text(t!("Мышь не выбирает объекты этого слоя"));
                    named(ui.add(egui::TextEdit::singleline(&mut l.list[i].name).desired_width(130.0)), &tf!("Имя слоя {}", i + 1));
                    if named(ui.add_enabled(n > 0, egui::Button::new(n.to_string()).small()), &tf!("Выбрать слой «{title}»")).on_hover_text(t!("Выбрать объекты слоя в открытой ячейке")).clicked() { wish = Some(Wish::Pick(i)) }
                    if named(ui.small_button("✕"), &tf!("Убрать слой «{title}»")).on_hover_text(t!("Убрать слой. Объекты останутся")).clicked() { wish = Some(Wish::Remove(i)) }
                    if named(ui.add_enabled(!picked.is_empty(), egui::Button::new(t!("Сюда выбранное")).small()), &tf!("Выбранное — в слой «{title}»")).clicked() { wish = Some(Wish::Put(Some(i))) }
                    ui.end_row();
                }
            });
            if ui.button(t!("Новый слой")).clicked() {
                let name = (l.list.len() + 1..).map(|i| tf!("Слой {i}")).find(|n| l.list.iter().all(|x| x.name != *n)).unwrap();
                l.list.push(Layer { name, ..Default::default() });
            }
        });
        match wish {
            Some(Wish::Pick(i)) => {
                let v = l.members(i);
                if let Some(s) = &self.world.stage { self.world.picked = v.into_iter().filter(|k| s.thing(*k).is_some()).collect() }
            }
            Some(Wish::Put(to)) => l.put(&picked, to),
            Some(Wish::Remove(i)) => l.remove(i),
            None => {}
        }
        let l = &mut self.world.layers;
        l.settle();
        if *l != was {
            let gone: Vec<Key> = self.world.picked.iter().copied().filter(|k| self.world.layers.hidden().contains(k)).collect();
            self.world.picked.retain(|k| !gone.contains(k));
            self.save_layers();
        }
        self.world.layers_open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removing_a_layer_keeps_the_rest_in_place() {
        let mut l = Layers { list: ["a", "b", "c"].map(|n| Layer { name: n.into(), ..Default::default() }).to_vec(), ..Default::default() };
        l.put(&[1], Some(0));
        l.put(&[2, 3], Some(1));
        l.put(&[4], Some(2));
        l.lost = vec![(1, "Gone.esp|000001".into()), (2, "Gone.esp|000002".into())];
        l.current = Some(2);
        l.list[2].hidden = true;
        l.settle();
        assert_eq!(l.hidden().len(), 1);
        l.remove(1);
        assert_eq!((l.members(0), l.members(1), l.of(2), l.current), (vec![1], vec![4], None, Some(1)));
        assert_eq!(l.lost, [(1, "Gone.esp|000002".to_string())]);
        assert!(l.hidden().contains(&4));
        l.add_new(&[9]);
        assert_eq!(l.of(9), Some(1));
        l.put(&[4], Some(7));
        assert_eq!(l.of(4), None, "слоя с таким номером нет");
    }
}
