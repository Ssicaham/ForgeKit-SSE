//! Свои клавиши: одна таблица команд на всю программу. Изменённое лежит в `keys.ron`, остальное берётся отсюда.
//!
//! Не меняются Esc, Enter, стрелки, копирование и вставка (их присылает система) и клавиши, которые держат вместе с мышью.
use super::drive::Style;
use super::*;
use std::collections::BTreeMap;

/// Где команда действует. Одно сочетание может значить разное в разных местах.
pub mod zone {
    pub const APP: u8 = 1;
    pub const TABLE: u8 = 2;
    pub const CODE: u8 = 4;
    pub const WORLD: u8 = 8;
    pub const LAND: u8 = 16;
    pub const NAV: u8 = 32;
    pub const REGION: u8 = 64;
}
use zone::*;

pub struct Def {
    pub cmd: Cmd,
    pub zones: u8,
    pub title: &'static str,
    modern: &'static str,
    ck: &'static str,
}
/// Команда, где действует, подпись, клавиши через пробел; после `;` — клавиши как в CK, если они другие.
macro_rules! commands {
    ($($id:ident $zones:expr, $title:expr, $keys:tt $(; $ck:tt)?)+) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
        pub enum Cmd { $($id),+ }
        impl Cmd {
            pub const ALL: &'static [Cmd] = &[$(Cmd::$id),+];
            /// Имя в файле настроек.
            pub fn id(self) -> &'static str { match self { $(Cmd::$id => stringify!($id)),+ } }
            pub fn def(self) -> Def {
                match self { $(Cmd::$id => { let ck: &[&str] = &[$($ck)?]; Def { cmd: self, zones: $zones, title: $title, modern: $keys, ck: ck.first().unwrap_or(&$keys) } }),+ }
            }
        }
    };
}
commands! {
    Save APP, t!("Сохранить"), "Ctrl+S"
    Undo APP, t!("Отменить"), "Ctrl+Z"
    Redo APP, t!("Повторить"), "Ctrl+Y Ctrl+Shift+Z"
    Texts APP, t!("Тексты и выгрузки"), "Ctrl+H"
    ToTable APP, t!("Открыть таблицу"), "Ctrl+1"
    ToQuest APP, t!("Открыть квест"), "Ctrl+2"
    ToScripts APP, t!("Открыть скрипты"), "Ctrl+3"
    ToStory APP, t!("Открыть менеджер сюжетов"), "Ctrl+4"
    ToWorld APP, t!("Открыть окно мира"), "Ctrl+5"
    ToVoice APP, t!("Открыть озвучку"), "Ctrl+6"
    Back APP, t!("Назад по истории"), "Alt+Left"
    Forward APP, t!("Вперёд по истории"), "Alt+Right"
    Help APP, t!("Справка"), "F1"
    Search TABLE, t!("Поиск"), "Ctrl+F"
    Create TABLE, t!("Создать запись"), "Ctrl+N"
    Duplicate TABLE, t!("Дублировать запись"), "Ctrl+D"
    Bulk TABLE, t!("Массовая правка"), "Ctrl+B"
    Faces TABLE, t!("Создать лица выбранных NPC"), "Ctrl+F4"
    Validate TABLE, t!("Проверить плагин"), "F5"
    Remove TABLE, t!("Удалить запись из плагина"), "Delete"
    SelectAll TABLE, t!("Выделить всё"), "Ctrl+A"
    Compile CODE, t!("Собрать скрипт"), "F7"
    Suggest CODE, t!("Показать подсказки"), "Ctrl+Space"
    Move WORLD, t!("Ручка сдвига"), "W"; "E"
    Turn WORLD, t!("Ручка поворота"), "E"; "W"
    Scale WORLD, t!("Ручка размера"), "R"; "2"
    LocalAxes WORLD, t!("Свои оси объекта"), "G"
    Grid WORLD, t!("Шаг по сетке"), "Q"
    Angle WORLD, t!("Поворот с шагом"), "Ctrl+Q"
    GridFrom WORLD, t!("Сетка от объекта"), "Shift+Q"
    Drop WORLD, t!("Опустить на поверхность"), "End"; "F"
    Clone WORLD, t!("Дублировать объект"), "Ctrl+D"
    PasteSame WORLD, t!("Вставить на прежнее место"), "Ctrl+Shift+V"
    Carry WORLD, t!("Перенести сюда"), "Ctrl+M"
    CarrySame WORLD, t!("Перенести, сохранив координаты"), "Ctrl+Shift+M"
    Erase WORLD, t!("Удалить объект"), "Delete"
    Deselect WORLD, t!("Снять выбор"), "D"
    Deeds WORLD, t!("Действия над выбранными"), "-"
    Find WORLD, t!("Найти и заменить объекты"), "Ctrl+F"
    FindNext WORLD, t!("Следующий найденный"), "F3"
    FindBack WORLD, t!("Предыдущий найденный"), "F2"
    Cycle WORLD, t!("Видно, прозрачно, скрыто"), "1"
    ShowAll WORLD, t!("Показать всё скрытое"), "Alt+1"
    Refresh WORLD, t!("Прочитать сцену заново"), "F5"
    Focus WORLD, t!("Камера к выбранному"), "F Shift+F"; "Shift+F"
    Flat WORLD, t!("Без перспективы"), "0"
    Top WORLD | LAND | REGION, t!("Вид сверху"), "T"
    Light WORLD | LAND, t!("Свет ячейки и погоды"), "A"
    Borders WORLD | LAND, t!("Границы ячеек"), "B"
    Wire WORLD | LAND, t!("Каркас"), "7"
    Markers WORLD, t!("Все маркеры"), "M"
    Radii WORLD, t!("Радиусы света"), "L"
    Water WORLD, t!("Вода"), "Shift+W"
    Grass WORLD, t!("Трава"), "8"
    Sky WORLD, t!("Небо"), "Y"
    Solids WORLD, t!("Столкновения"), "F4"
    Animate WORLD, t!("Движение огня и воды"), "P"
    Alone WORLD, t!("Только эта ячейка"), ""
    Land WORLD | LAND, t!("Правка земли"), "H"
    Nav WORLD | LAND | NAV, t!("Правка навмеша"), "Ctrl+E"
    BrushLess LAND, t!("Радиус кисти меньше"), "["
    BrushMore LAND, t!("Радиус кисти больше"), "]"
    BrushPick LAND, t!("Взять текстуру под указателем"), "I"
    NavPoints NAV, t!("Точки"), "V"
    NavEdges NAV, t!("Стороны"), "G"
    NavFaces NAV, t!("Треугольники"), "T"
    NavCreate NAV, t!("Создать треугольник"), "A"
    NavWeld NAV, t!("Слить точки"), "Q"
    NavFlip NAV, t!("Повернуть сторону"), "S"
    NavSplit NAV, t!("Разрезать сторону"), "X"
    NavDrop NAV, t!("На пол или всё связанное"), "F"
    NavDelete NAV, t!("Удалить из навмеша"), "R Delete"
    NavInverse NAV, t!("Выбрать остальное"), "I"
    NavClear NAV, t!("Снять выбор навмеша"), "D"
    NavPrefer NAV, t!("Предпочтительный или переход"), "P"
    NavJump NAV, t!("Спрыгивание"), "Shift+P"
    NavWater NAV, t!("Под водой"), "O"
    NavJoin NAV, t!("Связать границы и двери"), "Ctrl+1"
    NavCovers NAV, t!("Найти укрытия"), "Ctrl+2"
    NavCheck NAV, t!("Проверить навмеш"), "Ctrl+F"
    NavLook NAV, t!("Вид навмеша"), "W"
    NavBare NAV, t!("Спрятать предметы"), "Shift+C"
    NavHide NAV, t!("Спрятать навмеш выбранного"), "H"
    NavShow NAV, t!("Показать спрятанные"), "Ctrl+H"
    NavHere NAV, t!("Только средняя ячейка"), "N"
    RegionDelete REGION, t!("Удалить точку границы"), "Delete"
}

/// Сочетание клавиш.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: K,
}
impl Chord {
    pub fn parse(s: &str) -> Option<Chord> {
        let mut c = Chord { ctrl: false, shift: false, alt: false, key: K::Space };
        let mut rest = s;
        while let Some((a, b)) = rest.split_once('+').filter(|x| !x.1.is_empty()) {
            match a { "Ctrl" => c.ctrl = true, "Shift" => c.shift = true, "Alt" => c.alt = true, _ => return None }
            rest = b;
        }
        c.key = K::from_name(rest)?;
        Some(c)
    }
    fn of(m: Modifiers, key: K) -> Chord {
        Chord { ctrl: m.command || m.ctrl, shift: m.shift, alt: m.alt, key }
    }
    fn write(&self, name: &str) -> String {
        format!("{}{}{}{name}", if self.ctrl { "Ctrl+" } else { "" }, if self.shift { "Shift+" } else { "" }, if self.alt { "Alt+" } else { "" })
    }
    /// Как показать человеку.
    pub fn text(&self) -> String {
        self.write(match self.key { K::Delete => "Del", K::Minus => "-", K::ArrowLeft => "←", K::ArrowRight => "→", K::Space => t!("Пробел"), k => k.symbol_or_name() })
    }
    /// Одна клавиша без Ctrl и Alt: в поле ввода она печатает букву.
    fn types(&self) -> bool {
        !self.ctrl && !self.alt && !self.key.name().strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok())
    }
    /// Занято самой программой или системой.
    fn fixed(&self) -> bool {
        matches!(self.key, K::Escape | K::Enter | K::Tab | K::ArrowUp | K::ArrowDown) || !self.alt && matches!(self.key, K::ArrowLeft | K::ArrowRight | K::PageUp | K::PageDown)
            || self.ctrl && !self.shift && !self.alt && matches!(self.key, K::C | K::X | K::V) || self.key == K::Space && !self.ctrl && !self.alt
    }
}

/// Готовые клавиши всех команд.
pub struct Bound(Vec<Vec<Chord>>);
impl Bound {
    pub fn of(&self, c: Cmd) -> &[Chord] {
        &self.0[c as usize]
    }
    /// Клавиша для меню и подсказок; пусто — её нет.
    pub fn text(&self, c: Cmd) -> String {
        self.of(c).first().map_or(String::new(), |c| c.text())
    }
    /// Нажата ли команда; нажатие забирается, чтобы на него не ответил кто-то ещё.
    pub fn hit(&self, ctx: &egui::Context, c: Cmd) -> bool {
        let typing = ctx.egui_wants_keyboard_input();
        self.of(c).iter().any(|c| (!typing || !c.types()) && take(ctx, *c))
    }
    /// Общая команда уступает сочетание команде того места, где человек работает.
    pub fn hit_app(&self, ctx: &egui::Context, c: Cmd, place: u8) -> bool {
        let busy = |x: &Chord| Cmd::ALL.iter().any(|o| o.def().zones & place != 0 && self.of(*o).contains(x));
        let typing = ctx.egui_wants_keyboard_input();
        self.of(c).iter().any(|c| (!typing || !c.types()) && ctx.input(|i| i.events.iter().any(|e| pressed(e) == Some(*c))) && !busy(c) && take(ctx, *c))
    }
}
fn pressed(e: &egui::Event) -> Option<Chord> {
    match e { egui::Event::Key { key, pressed: true, modifiers, .. } => Some(Chord::of(*modifiers, *key)), _ => None }
}
fn take(ctx: &egui::Context, c: Chord) -> bool {
    ctx.input_mut(|i| i.events.iter().position(|e| pressed(e) == Some(c)).map(|n| i.events.remove(n)).is_some())
}

#[derive(Default)]
pub struct Keys {
    /// Изменённые команды; пустая строка — без клавиши.
    own: BTreeMap<String, String>,
    ready: Option<(Style, Arc<Bound>)>,
    pub open: bool,
    find: String,
    /// Ждём нажатия для этой команды.
    pub wait: Option<Cmd>,
    note: String,
}
impl Keys {
    fn file() -> std::path::PathBuf {
        env::config_dir().join("keys.ron")
    }
    pub(super) fn load() -> Keys {
        let own = std::fs::read_to_string(Keys::file()).ok().and_then(|t| ron::from_str(&t).ok()).unwrap_or_default();
        Keys { own, ..Default::default() }
    }
    fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(env::config_dir())?;
        std::fs::write(Keys::file(), ron::ser::to_string_pretty(&self.own, Default::default()).unwrap())
    }
    pub fn bound(&mut self, style: Style) -> Arc<Bound> {
        if let Some((_, b)) = self.ready.as_ref().filter(|r| r.0 == style) { return b.clone() }
        let list = |s: &str| s.split(' ').filter_map(Chord::parse).collect::<Vec<_>>();
        let b = Arc::new(Bound(Cmd::ALL.iter().map(|c| {
            let d = c.def();
            let usual = || list(if style == Style::Modern { d.modern } else { d.ck });
            match self.own.get(c.id()) {
                Some(s) if s.is_empty() => vec![],
                // Непонятная строка в файле не должна оставить команду без клавиши.
                Some(s) => Some(list(s)).filter(|v| !v.is_empty()).unwrap_or_else(usual),
                None => usual(),
            }
        }).collect()));
        self.ready = Some((style, b.clone()));
        b
    }
    /// Команды, у которых клавиша не обычная: подпись и что назначено.
    pub fn changed(&mut self, style: Style) -> Vec<String> {
        let b = self.bound(style);
        Cmd::ALL.iter().filter(|c| self.own.contains_key(c.id())).map(|c| {
            let t = b.of(*c).iter().map(Chord::text).collect::<Vec<_>>().join(", ");
            format!("{} — {}", c.def().title, if t.is_empty() { t!("нет") } else { &t })
        }).collect()
    }
    /// Назначить клавишу; `None` — убрать. У тех, кто держал её в том же месте, она отбирается.
    pub fn set(&mut self, style: Style, cmd: Cmd, chord: Option<Chord>) -> Vec<Cmd> {
        let lost = chord.map_or(vec![], |x| self.free(style, cmd, x));
        self.own.insert(cmd.id().into(), chord.map_or(String::new(), |c| c.write(c.key.name())));
        self.ready = None;
        lost
    }
    /// Отобрать сочетание у остальных команд того же места. Возвращает тех, кто остался без клавиши.
    fn free(&mut self, style: Style, cmd: Cmd, x: Chord) -> Vec<Cmd> {
        let b = self.bound(style);
        let mut lost = vec![];
        for o in Cmd::ALL.iter().filter(|o| **o != cmd && o.def().zones & cmd.def().zones != 0 && b.of(**o).contains(&x)) {
            let rest: Vec<String> = b.of(*o).iter().filter(|c| **c != x).map(|c| c.write(c.key.name())).collect();
            if rest.is_empty() { lost.push(*o) }
            self.own.insert(o.id().into(), rest.join(" "));
        }
        self.ready = None;
        lost
    }
    /// Вернуть обычные клавиши одной команде или всем.
    fn reset(&mut self, style: Style, cmd: Option<Cmd>) {
        self.ready = None;
        let Some(c) = cmd else { return self.own.clear() };
        self.own.remove(c.id());
        for x in self.bound(style).of(c).to_vec() { self.free(style, c, x); }
    }
}

impl Editor {
    pub(super) fn bound(&mut self) -> Arc<Bound> {
        self.keymap.bound(self.world.handling.keys)
    }
    /// Пока окно ждёт сочетание, нажатия принадлежат ему. Зовётся раньше всех, кто читает клавиши.
    pub(super) fn listen_keys(&mut self, ctx: &egui::Context) {
        let Some(cmd) = self.keymap.wait else { return };
        let mut got = None;
        ctx.input_mut(|i| i.events.retain(|e| match e {
            egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) => { got = Some(Err(())); false }
            egui::Event::Key { .. } => { if let Some(c) = pressed(e) { got = Some(Ok(c)) } false }
            egui::Event::Text(_) => false,
            _ => true,
        }));
        let style = self.world.handling.keys;
        match got {
            None => return,
            Some(Ok(c)) if c.key == K::Escape => self.keymap.note.clear(),
            Some(Ok(c)) if c.key == K::Backspace && !c.ctrl && !c.alt => { self.keymap.set(style, cmd, None); self.keymap.note.clear() }
            Some(Err(())) => { self.keymap.note = t!("Это сочетание занято копированием и вставкой").into(); return }
            Some(Ok(c)) if c.fixed() => { self.keymap.note = tf!("{}: эта клавиша занята программой", c.text()); return }
            Some(Ok(c)) => {
                let lost = self.keymap.set(style, cmd, Some(c));
                let names: Vec<&str> = lost.iter().map(|c| c.def().title).collect();
                self.keymap.note = if names.is_empty() { String::new() } else { tf!("Осталось без клавиши: {}", names.join(", ")) };
            }
        }
        self.keymap.wait = None;
        self.keep_keys();
    }
    fn keep_keys(&mut self) {
        if let Err(e) = self.keymap.save() { self.say(tf!("Настройки действуют, но не записались: {e}"), true) }
    }
    pub(super) fn keys_window(&mut self, ctx: &egui::Context) {
        if !self.keymap.open { return }
        let (b, style) = (self.bound(), self.world.handling.keys);
        let (mut open, mut undo) = (true, None);
        let m = &mut self.keymap;
        egui::Window::new(t!("Клавиши")).open(&mut open).collapsible(false).default_size([560.0, 560.0]).default_pos(ctx.content_rect().center() - egui::vec2(280.0, 300.0)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                named(ui.add(egui::TextEdit::singleline(&mut m.find).hint_text(t!("команда или клавиша")).desired_width(240.0)), t!("Найти команду"));
                if ui.add_enabled(!m.own.is_empty(), egui::Button::new(t!("Вернуть все клавиши"))).clicked() { undo = Some(None) }
            });
            if m.wait.is_some() { ui.colored_label(ACCENT, t!("Нажмите сочетание. Esc — оставить как было, Backspace — без клавиши")); }
            else { ui.weak(t!("Щёлкните клавишу, чтобы заменить её. Стрелки, Esc, Enter, копирование и клавиши, которые держат вместе с мышью, не меняются")); }
            if !m.note.is_empty() { ui.colored_label(ACCENT, &m.note); }
            ui.separator();
            let q = m.find.to_lowercase();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| for (z, name) in [(APP, t!("Вся программа")), (TABLE, t!("Таблица записей")), (CODE, t!("Скрипты")), (WORLD, t!("Окно мира")), (LAND, t!("Правка земли")), (NAV, t!("Правка навмеша")), (REGION, t!("Регионы"))] {
                // Команда на несколько мест показана в первом из них.
                let v: Vec<Def> = Cmd::ALL.iter().map(|c| c.def()).filter(|d| d.zones & d.zones.wrapping_neg() == z)
                    .filter(|d| q.is_empty() || d.title.to_lowercase().contains(&q) || b.of(d.cmd).iter().any(|c| c.text().to_lowercase().contains(&q))).collect();
                if v.is_empty() { continue }
                ui.add_space(6.0);
                ui.strong(name);
                egui::Grid::new(name).num_columns(3).striped(true).min_col_width(170.0).show(ui, |ui| for d in v {
                    ui.label(d.title);
                    let waits = m.wait == Some(d.cmd);
                    let t = if waits { t!("нажмите…").to_string() } else { b.of(d.cmd).iter().map(|c| c.text()).collect::<Vec<_>>().join(", ") };
                    let r = ui.add(egui::Button::selectable(waits, if t.is_empty() { "—" } else { &t }).min_size([170.0, 20.0].into()));
                    if named(r, &tf!("Клавиша: {}", d.title)).clicked() {
                        m.wait = (!waits).then_some(d.cmd);
                        m.note.clear();
                    }
                    if m.own.contains_key(d.cmd.id()) {
                        if named(ui.small_button("↺"), &tf!("Вернуть: {}", d.title)).on_hover_text(t!("Вернуть обычную клавишу")).clicked() { undo = Some(Some(d.cmd)) }
                    } else { ui.label(""); }
                    ui.end_row();
                });
            });
        });
        if let Some(c) = undo {
            m.reset(style, c);
            m.note.clear();
        }
        m.open = open;
        if !open { m.wait = None }
        if undo.is_some() { self.keep_keys() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn usual_keys_do_not_clash_and_can_be_moved() {
        for style in [Style::Modern, Style::Ck] {
            let mut k = Keys::default();
            let b = k.bound(style);
            for (i, a) in Cmd::ALL.iter().enumerate() {
                let d = a.def();
                let n = if style == Style::Modern { d.modern } else { d.ck }.split_whitespace().count();
                assert_eq!(b.of(*a).len(), n, "{a:?}: клавиша не прочиталась");
                for c in b.of(*a) {
                    assert_eq!(Chord::parse(&c.write(c.key.name())), Some(*c));
                    assert!(!c.fixed(), "{a:?}");
                    for o in &Cmd::ALL[i + 1..] {
                        assert!(d.zones & o.def().zones == 0 || !b.of(*o).contains(c), "{a:?} и {o:?}: {}", c.text());
                    }
                }
            }
        }
        let mut k = Keys::default();
        let g = Chord::parse("G").unwrap();
        assert_eq!(k.set(Style::Modern, Cmd::Grid, Some(g)), [Cmd::LocalAxes], "G была у осей");
        let b = k.bound(Style::Modern);
        assert_eq!((b.text(Cmd::Grid), b.text(Cmd::LocalAxes), b.text(Cmd::NavEdges)), ("G".into(), String::new(), "G".into()), "в навмеше G своя");
        // У повтора два сочетания: отобрали одно — второе осталось.
        assert!(k.set(Style::Modern, Cmd::Help, Chord::parse("Ctrl+Y")).is_empty());
        assert_eq!(k.bound(Style::Modern).text(Cmd::Redo), "Ctrl+Shift+Z");
        k.reset(Style::Modern, Some(Cmd::LocalAxes));
        assert_eq!((k.bound(Style::Modern).text(Cmd::LocalAxes), k.bound(Style::Modern).text(Cmd::Grid)), ("G".into(), String::new()));
        k.own.insert("Drop".into(), "чепуха".into());
        k.ready = None;
        assert_eq!(k.bound(Style::Ck).text(Cmd::Drop), "F", "испорченная строка не отбирает клавишу");
    }
}
