//! Панель «Озвучка»: все реплики с отбором, голоса и файлы каждой, запись, губы, `.fuz`.
//! Заменяет три окна CK: Filtered Dialogue, Player Dialogue и Edit Response.
use super::*;
use crate::jobs::{Course, Job, Poll};
use crate::sound::{self, Audio, Tools, TONGUES};
use fk_core::log;
use fk_core::voice::{Cast, Line, Voices, EMOTIONS};
use fk_model::assets::Assets;
use fk_model::sound as files;
use fk_model::sound::Pcm;
use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::OnceLock;

const FUZ: u8 = 1;
const WAV: u8 = 2;
const XWM: u8 = 4;
const LIP: u8 = 8;
/// Файл лежит отдельно, а не в архиве.
const LOOSE: u8 = 16;

pub struct Row {
    pub line: Line,
    pub voices: Arc<Voices>,
    quest: String,
    topic: String,
}
/// Фраза игрока: у реплики своя или общая — имя темы.
struct Prompt {
    key: Key,
    text: String,
    quest: String,
    topic: String,
    q: Option<Key>,
}
/// Все реплики сборки на одну версию записей.
pub struct Book {
    pub rows: Vec<Row>,
    prompts: Vec<Prompt>,
    pub cast: Cast,
    /// «плагин\голос\имя» → что есть.
    files: FxHashMap<String, u8>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Where {
    Mine,
    Quest,
    All,
}
#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Choice {
    pub tongue: usize,
    /// Насколько широко открывается рот.
    pub force: f32,
    /// Убирать тишину по краям записи.
    pub trim: bool,
    pub device: Option<u32>,
}
impl Default for Choice {
    fn default() -> Choice {
        Choice { tongue: 0, force: 1.0, trim: true, device: None }
    }
}
impl Choice {
    fn file() -> PathBuf {
        env::config_dir().join("voice.ron")
    }
    fn load() -> Choice {
        std::fs::read_to_string(Choice::file()).ok().and_then(|t| ron::from_str(&t).ok()).unwrap_or_default()
    }
}
type Key4 = (String, Where, bool, bool, bool, Option<Key>, Option<Key>, Option<Key>);
pub struct VoiceWin {
    book: Option<(u64, Arc<Book>)>,
    making: Option<(u64, Job<Book>)>,
    pub q: String,
    pub place: Where,
    /// Показывать фразы игрока, а не ответы.
    pub player: bool,
    pub missing: bool,
    pub neutral: bool,
    pub npc: Option<Key>,
    voice: Option<Key>,
    view: (Option<(u64, Key4)>, Vec<u32>),
    pub sel: Option<(Key, i64)>,
    scroll: bool,
    choice: Option<Choice>,
    mics: Vec<String>,
    /// Куда пойдёт запись с микрофона.
    record: Option<(usize, Key)>,
    taking: Option<(usize, Key, Receiver<anyhow::Result<Pcm>>)>,
    writing: Option<(usize, Arc<Course>, Job<anyhow::Result<Done>>)>,
    pub said: Option<(String, bool)>,
}
impl Default for VoiceWin {
    fn default() -> VoiceWin {
        VoiceWin { book: None, making: None, q: String::new(), place: Where::Mine, player: false, missing: false, neutral: false, npc: None, voice: None, view: (None, vec![]), sel: None, scroll: false, choice: None, mics: vec![], record: None, taking: None, writing: None, said: None }
    }
}
/// Что записано и чего при этом не получилось.
#[derive(Default, Debug)]
pub struct Done {
    /// Ключи списка файлов и что теперь есть.
    files: Vec<(String, u8)>,
    notes: Vec<String>,
}
/// Одна работа: звук, текст и место.
pub struct Task {
    pub sound: Source,
    pub text: String,
    /// От `Data`: `Sound\Voice\Плагин\Голос`.
    pub dir: String,
    pub stem: String,
}
pub enum Source {
    Pcm(Pcm),
    File(PathBuf),
    /// Уже готовая озвучка: меняются только губы, звук остаётся байт в байт.
    Ready(Vec<u8>),
}

/// Записать файл; прежний сначала копируется.
fn put(data: &Path, spare: &Path, rel: &str, b: &[u8]) -> anyhow::Result<()> {
    let to = rel.split('\\').fold(data.to_path_buf(), |p, x| env::subdir(&p, x));
    if let Some(d) = to.parent() { std::fs::create_dir_all(d)? }
    if std::fs::read(&to).is_ok_and(|o| o != b) {
        let dir = spare.join("Voice");
        std::fs::create_dir_all(&dir)?;
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        std::fs::copy(&to, dir.join(format!("{}.{}.bak", rel.rsplit('\\').next().unwrap_or_default(), env::utc_stamp(secs))))?;
    }
    fk_core::plugin::write_atomic(&to, b)
}
/// Сделать озвучку одного ответа: губы, сжатие, `.fuz`. Без программ CK остаётся `.wav`.
pub fn produce(data: &Path, spare: &Path, tools: &Tools, c: &Choice, t: Task) -> anyhow::Result<(u8, Vec<String>)> {
    let base = format!("{}\\{}", t.dir, t.stem);
    let mut notes = vec![];
    let (pcm, squeezed, mine) = match t.sound {
        Source::Ready(b) => {
            let raw = if b.starts_with(b"FUZE") { files::fuz(&b)?.sound.to_vec() } else { b };
            (sound::decode(&raw, Some(tools))?.0, (files::riff(&raw)?.format == files::XWMA).then_some(raw), false)
        }
        Source::File(p) => {
            let b = std::fs::read(&p)?;
            (sound::decode(&b, Some(tools))?.0, None, true)
        }
        Source::Pcm(p) => (p, None, true),
    };
    let pcm = if c.trim && mine { pcm.trimmed() } else { pcm };
    let lip = match tools.lips(&pcm, &t.text, TONGUES[c.tongue.min(TONGUES.len() - 1)], c.force) {
        Ok(l) => l,
        // Старые губы от другого звука не годятся, а смена одних губ без них бессмысленна.
        Err(e) if !mine => return Err(e.context(t!("губы не созданы, файл не тронут"))),
        Err(e) => { notes.push(tf!("{}: без губ — {e:#}", t.stem)); vec![] }
    };
    if mine {
        // Исходный звук без потерь: в папку озвучки его класть нельзя, игра взяла бы его вместо .fuz.
        put(data, spare, &format!("Source\\{}.wav", base.strip_prefix("Sound\\").unwrap_or(&base)), &pcm.wav())?;
    }
    let x = match squeezed { Some(x) => Ok(x), None => tools.squeeze(&pcm) };
    match x {
        Ok(x) => {
            put(data, spare, &format!("{base}.fuz"), &files::make_fuz(&lip, &x))?;
            // Отдельные части рядом с .fuz лишние, но удалять чужое нельзя: только сообщаем.
            for e in ["wav", "xwm", "lip"] {
                if env::subdir(&t.dir.split('\\').fold(data.to_path_buf(), |p, x| env::subdir(&p, x)), &format!("{}.{e}", t.stem)).is_file() { notes.push(tf!("рядом с {}.fuz лежит .{e}: игра может взять его", t.stem)) }
            }
            Ok((FUZ | LOOSE, notes))
        }
        Err(e) => {
            put(data, spare, &format!("{base}.wav"), &pcm.wav())?;
            if !lip.is_empty() { put(data, spare, &format!("{base}.lip"), &lip)? }
            notes.push(tf!("{}: записан .wav — {e:#}", t.stem));
            Ok((WAV | LOOSE | if lip.is_empty() { 0 } else { LIP }, notes))
        }
    }
}

impl Book {
    fn new(s: &Session, sounds: &Assets) -> Book {
        let cast = Cast::new(s);
        let edid = |k: Option<Key>| k.and_then(|k| s.row(k)).map(|r| r.edid.to_string()).unwrap_or_default();
        let infos = s.infos(None);
        let rows: Vec<Row> = infos.par_iter().flat_map_iter(|&k| {
            let l = s.lines(k);
            let v = Arc::new(if l.is_empty() { Voices::default() } else { cast.voices(s, k) });
            l.into_iter().map(move |line| (line, v.clone())).collect::<Vec<_>>()
        }).map(|(line, voices)| Row { quest: edid(line.quest), topic: edid(Some(line.topic)), line, voices }).collect();
        let topics: Vec<Key> = s.rows.iter().filter(|r| r.alive && r.sig == *b"DIAL").map(|r| r.key).collect();
        let mut prompts: Vec<Prompt> = topics.par_iter().chain(infos.par_iter()).filter_map(|&k| {
            let own = s.sig_of(k) == Some(*b"INFO");
            let text = s.text_at(k, if own { "Prompt" } else { "Name" });
            if text.trim().is_empty() { return None }
            let t = if own { s.parent(k)?.0 } else { k };
            let q = fk_core::voice::quest_of_topic(s, t);
            Some(Prompt { key: k, text, quest: edid(q), topic: edid(Some(t)), q })
        }).collect();
        prompts.sort_by(|a, b| (&a.quest, &a.topic, a.key).cmp(&(&b.quest, &b.topic, b.key)));
        Book { rows, prompts, cast, files: existing(sounds) }
    }
    fn place(s: &Session, l: &Line, voice: Key) -> String {
        format!("{}\\{}\\{}", s.plugin(key_plugin(l.info)).name, s.row(voice).map_or("", |r| &r.edid), l.stem).to_lowercase()
    }
    fn state(&self, s: &Session, l: &Line, voice: Key) -> u8 {
        self.files.get(&Book::place(s, l, voice)).copied().unwrap_or(0)
    }
    /// Сколько голосов озвучено.
    fn ready(&self, s: &Session, r: &Row) -> usize {
        r.voices.list.iter().filter(|v| self.state(s, &r.line, **v) & (FUZ | WAV | XWM) != 0).count()
    }
}
/// Вся озвучка на диске и в архивах: «плагин\голос\имя» → что есть.
fn existing(sounds: &Assets) -> FxHashMap<String, u8> {
    let mut files: FxHashMap<String, u8> = FxHashMap::default();
    let mut add = |p: &str, loose: u8| {
        let Some((stem, e)) = p.strip_prefix("sound\\voice\\").and_then(|p| p.rsplit_once('.')) else { return };
        let bit = match e { "fuz" => FUZ, "wav" => WAV, "xwm" => XWM, "lip" => LIP, _ => return };
        *files.entry(stem.to_string()).or_default() |= bit | loose;
    };
    sounds.packed("sound\\voice\\").for_each(|p| add(p, 0));
    sounds.on_disk("sound\\voice\\").iter().for_each(|p| add(p, LOOSE));
    files
}
fn show(m: u8) -> String {
    if m & (FUZ | WAV | XWM | LIP) == 0 { return t!("нет").into() }
    let v: Vec<&str> = [(FUZ, ".fuz"), (XWM, ".xwm"), (WAV, ".wav"), (LIP, ".lip")].iter().filter(|x| m & x.0 != 0).map(|x| x.1).collect();
    format!("{}{}", v.join(" + "), if m & LOOSE != 0 { "" } else { t!(" в архиве") })
}

impl Editor {
    pub fn audio(&mut self) -> &Audio {
        let ctx = self.work.ctx.clone();
        self.audio.get_or_insert_with(|| Audio::new(move || if let Some(c) = &ctx { c.request_repaint() }))
    }
    fn tools(&self) -> Tools {
        Tools::find(&self.data(), env::config_dir().join("voice"))
    }
    /// Прослушать файл из `Data`: отдельный или из архива. В записях часто указан `.wav`, а лежит сжатый `.xwm`.
    pub(super) fn listen(&mut self, path: &str) {
        let (sounds, data, tools) = (self.sounds.clone(), self.data(), self.tools());
        let plugins = self.plugins();
        let name = path.to_string();
        self.audio().play(path, move || {
            let a = sounds.get_or_init(|| Assets::only(&data, &plugins, &["sound\\", "music\\"]));
            let l = Assets::normal(&name, if name.to_lowercase().contains("music\\") { "music" } else { "sound" });
            let stem = l.rsplit_once('.').map_or(l.as_str(), |x| x.0);
            for p in [l.clone(), format!("{stem}.fuz"), format!("{stem}.xwm"), format!("{stem}.wav")] {
                if let Some(b) = a.read(&p)? { return Ok(sound::decode(&b, Some(&tools))?.0) }
            }
            anyhow::bail!(tf!("файла нет: {l}"))
        });
    }
    /// Звуки записи: файлы описания, дорожки музыки, озвучка реплики.
    pub(super) fn heard(&self, k: Key) -> Vec<String> {
        let Ok((p, d)) = self.s.decode_winner(k) else { return vec![] };
        let mut v = vec![];
        match self.s.sig_of(k).as_ref() {
            Some(b"SNDR" | b"MUST") => tree::leaves(&d.nodes, &mut |_, n| if let Some(tree::Val::Str(t)) = n.val() {
                let l = t.to_lowercase();
                if l.ends_with(".wav") || l.ends_with(".xwm") { v.push(t.clone()) }
            }),
            Some(b"SOUN" | b"MUSC") => tree::leaves(&d.nodes, &mut |_, n| if let Some(tree::Val::Form(f)) = n.val() {
                if let Some(x) = self.s.global(p, *f).filter(|x| *x != k && matches!(self.s.sig_of(*x).as_ref(), Some(b"SNDR" | b"MUST"))) { v.extend(self.heard(x)) }
            }),
            _ => {}
        }
        v
    }
    fn plugins(&self) -> Vec<String> {
        self.s.base.plugins.iter().map(|p| p.name.clone()).collect()
    }
    /// Есть ли у ответа файл: для выгрузок, которые собираются в фоне.
    pub(super) fn voice_have(&self) -> impl FnOnce() -> Box<dyn Fn(&Line, Key) -> bool + Sync + Send> + Send + 'static {
        let (sounds, data, plugins) = (self.sounds.clone(), self.data(), self.plugins());
        let voices: HashMap<Key, String> = self.s.rows.iter().filter(|r| r.alive && r.sig == *b"VTYP").map(|r| (r.key, r.edid.to_lowercase())).collect();
        move || {
            let files = existing(sounds.get_or_init(|| Assets::only(&data, &plugins, &["sound\\", "music\\"])));
            Box::new(move |l, v| {
                let place = format!("{}\\{}\\{}", plugins.get(key_plugin(l.info) as usize).map_or("", |p| p), voices.get(&v).map_or("", |v| v), l.stem).to_lowercase();
                files.get(&place).is_some_and(|m| m & (FUZ | WAV | XWM) != 0)
            })
        }
    }
    /// Люди и голоса сборки, если они уже собраны; иначе начинает собирать.
    pub(super) fn people(&mut self) -> Option<Arc<Book>> {
        self.poll_voice();
        self.voice.book.as_ref().filter(|b| b.0 == self.s.revision).map(|b| b.1.clone())
    }
    pub fn open_voice(&mut self, info: Option<Key>) {
        if let Some(k) = info {
            self.voice.sel = Some((k, self.s.lines(k).first().map_or(1, |l| l.number)));
            self.voice.scroll = true;
            self.voice.player = false;
            if !self.s.active.records.contains_key(&k) && self.voice.place == Where::Mine { self.voice.place = Where::All }
        }
        self.go(Mode::Voice);
    }
    fn poll_voice(&mut self) {
        let rev = self.s.revision;
        if let Some((r, j)) = self.voice.making.take() {
            match j.poll() {
                Poll::Wait => self.voice.making = Some((r, j)),
                Poll::Ready(b) => self.voice.book = Some((r, Arc::new(b))),
                Poll::Dead => { self.voice.book = None; self.voice.said = Some((t!("Список реплик не построился, подробности в crash.log").into(), true)) }
            }
        }
        // Пока пользователь печатает, список не пересобираем на каждую букву.
        if self.voice.making.is_none() && self.voice.book.as_ref().is_none_or(|b| b.0 != rev) && (self.voice.book.is_none() || self.last_edit.elapsed() > Duration::from_millis(600)) {
            let (s, sounds, data) = (self.s.share(), self.sounds.clone(), self.data());
            let plugins = self.plugins();
            self.voice.making = Some((rev, Job::spawn(&self.work.ctx, move || Book::new(&s, sounds.get_or_init(|| Assets::only(&data, &plugins, &["sound\\", "music\\"]))))));
        }
        if let Some((row, v, rx)) = self.voice.taking.take() {
            match rx.try_recv() {
                Ok(Ok(p)) => self.voice_task(vec![(row, v, Source::Pcm(p))]),
                Ok(Err(e)) => self.voice.said = Some((tf!("Не записано: {e:#}"), true)),
                Err(std::sync::mpsc::TryRecvError::Empty) => self.voice.taking = Some((row, v, rx)),
                Err(_) => self.voice.said = Some((t!("Запись прервалась").into(), true)),
            }
        }
        if let Some((n, c, j)) = self.voice.writing.take() {
            let r = match j.poll() {
                Poll::Wait => { self.voice.writing = Some((n, c, j)); return }
                Poll::Ready(r) => r,
                Poll::Dead => Err(anyhow::anyhow!(t!("работа прервалась, подробности в crash.log"))),
            };
            match r {
                Ok(d) => {
                    let ok = d.files.len();
                    d.notes.iter().for_each(|n| log::warn(tf!("озвучка: {n}")));
                    let more = if d.notes.is_empty() { String::new() } else { tf!(". Замечаний {}: {}", d.notes.len(), d.notes[0]) };
                    self.voice.said = Some((tf!("Готово файлов: {ok}{}{more}", if ok < n { tf!(" из {n}") } else { String::new() }), ok == 0 || ok < n));
                    // Книга общая с фоном: пересобирать её ради нескольких файлов незачем.
                    if let Some((_, b)) = &mut self.voice.book {
                        if let Some(b) = Arc::get_mut(b) { d.files.into_iter().for_each(|(k, m)| { b.files.insert(k, m); }) } else { self.voice.book = None }
                    }
                    self.voice.view.0 = None;
                }
                Err(e) => self.voice.said = Some((tf!("Не получилось: {e:#}"), true)),
            }
        }
    }
    /// Выполнить работы в фоне, по одной: программы CK вместе не запускаются.
    fn voice_task(&mut self, list: Vec<(usize, Key, Source)>) {
        let Some((_, b)) = self.voice.book.clone() else { return };
        if self.voice.writing.is_some() || list.is_empty() { return }
        let tasks: Vec<(String, Task)> = list.into_iter().map(|(i, v, sound)| {
            let l = &b.rows[i].line;
            (Book::place(&self.s, l, v), Task { sound, text: l.text.clone(), dir: self.s.voice_dir(l.info, v), stem: l.stem.clone() })
        }).collect();
        let (data, tools, c, spare) = (self.data(), self.tools(), self.voice_choice(), env::config_dir().join("backups"));
        let (n, course) = (tasks.len(), Arc::new(Course::default()));
        let mine = course.clone();
        self.voice.said = None;
        self.voice.writing = Some((n, course, Job::spawn(&self.work.ctx, move || {
            let mut d = Done::default();
            for (k, t) in tasks {
                if mine.stop.load(Ordering::Relaxed) { d.notes.push(t!("остановлено").into()); break }
                let stem = t.stem.clone();
                match produce(&data, &spare, &tools, &c, t) {
                    Ok((m, notes)) => { d.files.push((k, m)); d.notes.extend(notes) }
                    Err(e) if n == 1 => return Err(e),
                    Err(e) => d.notes.push(format!("{stem}: {e:#}")),
                }
                mine.done.fetch_add(1, Ordering::Relaxed);
            }
            Ok(d)
        })));
    }
    fn voice_choice(&mut self) -> Choice {
        self.voice.choice.get_or_insert_with(Choice::load).clone()
    }
    /// Готовые записи из папки: имя файла должно совпадать с именем озвучки, папка — с голосом.
    fn voice_folder(&mut self, dir: &Path) {
        let Some((_, b)) = self.voice.book.clone() else { return };
        let mut at: HashMap<String, usize> = HashMap::new();
        b.rows.iter().enumerate().for_each(|(i, r)| { at.insert(r.line.stem.to_lowercase(), i); });
        let voices: HashMap<String, Key> = b.cast.all().iter().filter_map(|k| Some((self.s.row(*k)?.edid.to_lowercase(), *k))).collect();
        let (mut list, mut odd, mut todo) = (vec![], vec![], vec![dir.to_path_buf()]);
        while let Some(d) = todo.pop() {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() { todo.push(p); continue }
                if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wav")) { continue }
                let stem = p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
                let parent = p.parent().and_then(|x| x.file_name()).unwrap_or_default().to_string_lossy().to_lowercase();
                match at.get(&stem) {
                    Some(&i) => match voices.get(&parent).copied().or_else(|| (b.rows[i].voices.list.len() == 1).then(|| b.rows[i].voices.list[0])) {
                        Some(v) => list.push((i, v, Source::File(p))),
                        None => odd.push(tf!("{stem}: голос не понятен, положите файл в папку с именем голоса")),
                    },
                    None => odd.push(tf!("{stem}: такой реплики нет")),
                }
            }
        }
        odd.iter().for_each(|n| log::warn(tf!("озвучка из папки: {n}")));
        let t = tf!("Найдено записей: {}{}", list.len(), odd.first().map_or(String::new(), |o| tf!(", пропущено {}: {o}", odd.len())));
        let bad = list.is_empty();
        self.voice_task(list);
        self.voice.said = Some((t, bad));
    }

    fn voice_view(&mut self, b: &Book, rev: u64) {
        let w = &self.voice;
        let quest = (w.place == Where::Quest).then_some(self.qw.key).flatten();
        let key: (u64, Key4) = (rev, (w.q.clone(), w.place, w.player, w.missing, w.neutral, w.npc, w.voice, quest));
        if self.voice.view.0.as_ref() == Some(&key) { return }
        let (place, neutral, missing, npc, voice) = (w.place, w.neutral, w.missing, w.npc, w.voice);
        let words: Vec<String> = w.q.to_lowercase().split_whitespace().map(String::from).collect();
        let s = &self.s;
        let near = |k: Key, q: Option<Key>| match place { Where::All => true, Where::Mine => s.active.records.contains_key(&k), Where::Quest => q.is_some() && q == quest };
        let has = |v: &[&str]| words.iter().all(|x| v.iter().any(|t| t.to_lowercase().contains(x)));
        let v: Vec<u32> = if w.player {
            b.prompts.par_iter().enumerate().filter(|(_, p)| near(p.key, p.q) && has(&[&p.text, &p.quest, &p.topic])).map(|x| x.0 as u32).collect()
        } else {
            b.rows.par_iter().enumerate().filter(|(_, r)| {
                let l = &r.line;
                near(l.info, l.quest) && (!neutral || l.emotion == 0) && npc.is_none_or(|n| r.voices.people.contains(&n)) && voice.is_none_or(|v| r.voices.list.contains(&v))
                    && has(&[&l.text, &l.prompt, &r.quest, &r.topic, &l.stem, &l.notes]) && (!missing || !r.voices.known || voice.map_or(b.ready(s, r) < r.voices.list.len(), |v| b.state(s, l, v) & (FUZ | WAV | XWM) == 0))
            }).map(|x| x.0 as u32).collect()
        };
        self.voice.view = (Some(key), v);
    }

    pub(super) fn voice_ui(&mut self, ui: &mut Ui) {
        self.poll_voice();
        let Some((rev, b)) = self.voice.book.clone() else {
            ui.horizontal(|ui| { ui.spinner(); ui.label(t!("Собираю реплики…")) });
            return;
        };
        self.voice_view(&b, rev);
        self.voice_filters(ui, &b);
        let n = self.voice.view.1.len();
        if self.voice.player {
            ui.weak(tf!("Фраз игрока: {n}. Щелчок открывает запись, где фраза хранится."));
            let row = ui.spacing().interact_size.y;
            let view = std::mem::take(&mut self.voice.view.1);
            let mut open = None;
            let mut t = TableBuilder::new(ui).id_salt("prompts").striped(true).sense(egui::Sense::click()).resizable(true).auto_shrink(false);
            for w in [150.0, 190.0] { t = t.column(Column::initial(w).at_least(40.0).clip(true)) }
            t.column(Column::remainder().clip(true)).header(20.0, |mut h| for n in [t!("Квест"), t!("Тема"), t!("Фраза игрока")] { h.col(|ui| drop(ui.strong(n))); }).body(|t| t.rows(row, view.len(), |mut r| {
                let p = &b.prompts[view[r.index()] as usize];
                r.set_selected(self.current == Some(p.key));
                for (t, weak) in [(&p.quest, true), (&p.topic, true), (&p.text, false)] {
                    let t = RichText::new(quest::short(t, 300));
                    r.col(|ui| drop(ui.add(egui::Label::new(if weak { t.weak() } else { t }).selectable(false).truncate())));
                }
                if r.response().clicked() { open = Some(p.key) }
            }));
            self.voice.view.1 = view;
            if let Some(k) = open { self.open(k) }
            return;
        }
        self.voice_totals(ui, &b);
        let picked = self.voice.sel.and_then(|(k, n)| b.rows.iter().position(|r| (r.line.info, r.line.number) == (k, n)));
        if let Some(i) = picked {
            egui::Panel::bottom("реплика").resizable(true).default_size(230.0).min_size(24.0).max_size(side(ui.available_height(), 130.0)).show(ui, |ui| egui::ScrollArea::vertical().id_salt("вся реплика").auto_shrink(false).min_scrolled_height(24.0).show(ui, |ui| self.voice_line(ui, &b, i)));
        } else if n > 0 {
            ui.weak(t!("Щёлкните реплику: внизу появятся её голоса и кнопки «● Записать» и «Из файла…»."));
        }
        // Пустая таблица сама ничего не объясняет.
        if n == 0 {
            ui.add_space(12.0);
            let w = &self.voice;
            let narrow = !w.q.is_empty() || w.missing || w.neutral || w.npc.is_some() || w.voice.is_some();
            ui.label(match w.place {
                _ if narrow => t!("Под эти условия отбора не подходит ни одна реплика."),
                Where::Mine => t!("В вашем плагине пока нет реплик. Создайте их в панели «Квест», вкладка «Диалоги», или нажмите «Все», чтобы увидеть реплики игры."),
                Where::Quest => t!("В открытом квесте нет реплик, или квест не выбран в панели «Квест»."),
                Where::All => t!("В загруженных плагинах нет реплик."),
            });
            if !narrow && w.place != Where::All && ui.button(t!("Показать все реплики")).clicked() { self.voice.place = Where::All }
            return;
        }
        self.voice_table(ui, &b, picked);
    }
    fn voice_filters(&mut self, ui: &mut Ui, b: &Book) {
        let mut pick = false;
        ui.horizontal_wrapped(|ui| {
            let w = &mut self.voice;
            named(ui.add(egui::TextEdit::singleline(&mut w.q).hint_text(t!("Текст, квест, тема, имя файла")).desired_width(220.0)), t!("Поиск реплик"));
            for (p, t, tip) in [(Where::Mine, t!("Мой плагин"), t!("Реплики, которые есть в активном плагине")), (Where::Quest, t!("Квест"), t!("Реплики квеста, открытого в панели «Квест»")), (Where::All, t!("Все"), t!("Вся сборка"))] {
                ui.selectable_value(&mut w.place, p, t).on_hover_text(tip);
            }
            ui.separator();
            ui.checkbox(&mut w.player, t!("Фразы игрока"));
            if w.player { return }
            ui.checkbox(&mut w.missing, t!("Без озвучки"));
            ui.checkbox(&mut w.neutral, t!("Без эмоции")).on_hover_text(t!("Эмоция Neutral: отчёт CK «List Neutral Emotion Dialogue»"));
            let t = w.npc.and_then(|k| self.s.row(k)).map_or(t!("Любой NPC").to_string(), |r| if r.name.is_empty() { r.edid.to_string() } else { r.name.to_string() });
            pick = ui.button(t).on_hover_text(t!("Что может сказать этот NPC")).clicked();
            if w.npc.is_some() && named(ui.small_button("✕"), t!("Любой NPC")).clicked() { w.npc = None }
            let t = w.voice.and_then(|k| self.s.row(k)).map_or(t!("Любой голос").to_string(), |r| r.edid.to_string());
            let r = egui::ComboBox::from_id_salt("голос").selected_text(t).width(190.0).height(360.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut w.voice, None, t!("Любой голос"));
                for k in b.cast.all() { if let Some(r) = self.s.row(*k) { ui.selectable_value(&mut w.voice, Some(*k), &*r.edid); } }
            });
            named(r.response, t!("Голос"));
        });
        if pick { self.picker = Some(Picker::new(Target::Speaker, &[*b"NPC_", *b"TACT"])) }
    }
    fn voice_totals(&mut self, ui: &mut Ui, b: &Arc<Book>) {
        let (s, view) = (&self.s, &self.voice.view.1);
        let id = egui::Id::unique("итог озвучки");
        // Считать тысячи файлов каждый кадр незачем.
        let stamp = (self.voice.view.0.clone(), Arc::as_ptr(b) as usize, view.len());
        let hash = { use std::hash::{Hash, Hasher}; let mut h = std::collections::hash_map::DefaultHasher::new(); format!("{stamp:?}").hash(&mut h); h.finish() };
        let sum = match ui.data(|d| d.get_temp::<(u64, [usize; 4])>(id)).filter(|x| x.0 == hash) {
            Some(x) => x.1,
            None => {
                let v = view.par_iter().map(|i| { let r = &b.rows[*i as usize]; [r.voices.list.len(), b.ready(s, r), !r.voices.known as usize, 0] }).reduce(|| [0; 4], |a, b| [a[0] + b[0], a[1] + b[1], a[2] + b[2], 0]);
                ui.data_mut(|d| d.insert_temp(id, (hash, v)));
                v
            }
        };
        let (mut folder, mut stop, mut out) = (false, false, false);
        ui.horizontal_wrapped(|ui| {
            ui.label(tf!("Ответов: {} · файлов нужно {} · есть {} · нет {}", view.len(), sum[0], sum[1], sum[0] - sum[1])).on_hover_text(t!("Файлов нужно столько, сколько голосов может произнести каждый ответ. Условия, которых без игры не проверить, считаются выполненными"));
            if sum[2] > 0 { ui.weak(tf!("голос не определён: {}", sum[2])).on_hover_text(t!("Условия не называют говорящего. Добавьте GetIsID, GetIsVoiceType или GetIsAliasRef")) ; }
            ui.separator();
            let busy = self.voice.writing.is_some();
            folder = ui.add_enabled(!busy, egui::Button::new(t!("Записи из папки…"))).on_hover_text(t!("Файлы .wav с именами озвучки: каждый получит губы и станет .fuz. Голос — имя папки, где лежит файл")).clicked();
            out = ui.button(t!("Выгрузить…")).on_hover_text(t!("Показанные реплики таблицей, столбцы как у Export Dialogue в CK")).clicked();
            if let Some((n, c, _)) = &self.voice.writing {
                let k = c.done.load(Ordering::Relaxed);
                ui.add(egui::ProgressBar::new(k as f32 / *n as f32).desired_width(160.0).text(tf!("{k} из {n}")));
                if *n > 1 { stop = ui.button(t!("Остановить")).clicked() }
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
        });
        if let Some((t, bad)) = &self.voice.said { ui.colored_label(if *bad { ERR } else { OKC }, t); }
        if stop { if let Some((_, c, _)) = &self.voice.writing { c.stop.store(true, Ordering::Relaxed) } }
        if folder { if let Some(d) = rfd::FileDialog::new().pick_folder() { self.voice_folder(&d) } }
        if out { self.voice_export(b) }
    }
    fn voice_table(&mut self, ui: &mut Ui, b: &Arc<Book>, picked: Option<usize>) {
        let view = std::mem::take(&mut self.voice.view.1);
        let at = picked.and_then(|p| view.iter().position(|x| *x as usize == p));
        let mut go = None;
        if !ui.ctx().egui_wants_keyboard_input() && self.dock.is(dock::Pane::Voice) {
            let k = |k: K| ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, k));
            let step = if k(K::ArrowDown) { 1i64 } else if k(K::ArrowUp) { -1 } else { 0 };
            if step != 0 && !view.is_empty() { go = Some((at.map_or(0, |a| a as i64 + step).clamp(0, view.len() as i64 - 1) as usize, true)) }
            if k(K::Space) { if let Some(i) = picked { self.voice_play(b, i, None) } }
        }
        let row = ui.spacing().interact_size.y;
        let mut t = TableBuilder::new(ui).id_salt("lines").min_scrolled_height(0.0).striped(true).sense(egui::Sense::click()).resizable(true).auto_shrink(false);
        for w in [120.0, 130.0, 150.0, 330.0, 76.0, 120.0] { t = t.column(Column::initial(w).at_least(40.0).clip(true)) }
        if let (true, Some(a)) = (std::mem::take(&mut self.voice.scroll), at) { t = t.scroll_to_row(a, Some(egui::Align::Center)) }
        t.column(Column::remainder().at_least(60.0).clip(true)).header(20.0, |mut h| for n in [t!("Квест"), t!("Тема"), t!("Фраза игрока"), t!("Ответ"), t!("Эмоция"), t!("Голоса"), t!("Озвучено")] { h.col(|ui| drop(ui.strong(n))); }).body(|t| t.rows(row, view.len(), |mut r| {
            let x = &b.rows[view[r.index()] as usize];
            let l = &x.line;
            r.set_selected(picked == Some(view[r.index()] as usize));
            let mut txt = |t: RichText| drop(r.col(|ui| drop(ui.add(egui::Label::new(t).selectable(false).truncate()))));
            txt(RichText::new(&x.quest).weak());
            txt(RichText::new(&x.topic).weak());
            txt(RichText::new(quest::short(&l.prompt, 200)));
            txt(RichText::new(quest::short(&l.text, 300)));
            txt(RichText::new(format!("{} {}", EMOTIONS.get(l.emotion as usize).copied().unwrap_or("?"), l.force)).weak());
            let v = &x.voices.list;
            txt(match v.len() { 0 => RichText::new(if x.voices.known { t!("никто") } else { t!("не определён") }).weak(), 1 => RichText::new(self.s.row(v[0]).map_or("", |r| &r.edid)), n => RichText::new(tf!("{n} голосов")) });
            let have = b.ready(&self.s, x);
            let t = RichText::new(tf!("{have} из {}", v.len()));
            txt(if v.is_empty() { RichText::new("—").weak() } else if have == v.len() { t.color(OKC) } else if have == 0 { t.color(ERR) } else { t.color(ACCENT) });
            if r.response().clicked() { go = Some((r.index(), false)) }
        }));
        if let Some((i, scroll)) = go {
            let l = &b.rows[view[i] as usize].line;
            self.voice.sel = Some((l.info, l.number));
            self.voice.scroll = scroll;
            self.open(l.info);
        }
        self.voice.view.1 = view;
    }
    /// Проиграть озвучку; без указания голоса — первую, какая есть.
    fn voice_play(&mut self, b: &Book, i: usize, v: Option<Key>) {
        let r = &b.rows[i];
        let Some(v) = v.or_else(|| r.voices.list.iter().copied().find(|v| b.state(&self.s, &r.line, *v) & (FUZ | WAV | XWM) != 0)) else { return self.say(t!("Озвучки у этого ответа нет"), false) };
        let p = format!("{}\\{}.fuz", self.s.voice_dir(r.line.info, v), r.line.stem);
        if self.audio().now().what.as_deref() == Some(&p) { self.audio().stop() } else { self.listen(&p) }
    }
    fn voice_line(&mut self, ui: &mut Ui, b: &Arc<Book>, i: usize) {
        let r = &b.rows[i];
        let l = &r.line;
        let now = self.audio().now();
        let was = self.voice_choice();
        let mut c = was.clone();
        let (busy, tools) = (self.voice.writing.is_some() || self.voice.taking.is_some(), self.tools());
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(if l.text.is_empty() { t!("(без текста)") } else { &l.text }).strong());
            if !l.notes.is_empty() { ui.weak(format!("({})", l.notes)); }
        });
        ui.horizontal_wrapped(|ui| {
            ui.monospace(&l.stem);
            if ui.small_button(t!("Копировать имя")).clicked() { ui.ctx().copy_text(l.stem.clone()) }
            ui.separator();
            let t = egui::ComboBox::from_id_salt("язык губ").selected_text(TONGUES[c.tongue.min(6)]).width(100.0).show_ui(ui, |ui| for (i, t) in TONGUES.iter().enumerate() { ui.selectable_value(&mut c.tongue, i, *t); });
            named(t.response, t!("Язык губ")).on_hover_text(t!("Языки LipGenerator. Русского нет: текст передаётся по звучанию английскими буквами"));
            named(ui.add(egui::DragValue::new(&mut c.force).range(0.0..=3.0).speed(0.02).prefix(t!("рот ×"))), t!("Размах губ"));
            ui.checkbox(&mut c.trim, t!("Обрезать тишину"));
            if self.voice.mics.len() > 1 {
                let name = |d: Option<u32>| d.and_then(|d| self.voice.mics.get(d as usize)).map_or(t!("Микрофон Windows"), |x| x);
                let t = egui::ComboBox::from_id_salt("микрофон").selected_text(name(c.device)).show_ui(ui, |ui| {
                    ui.selectable_value(&mut c.device, None, t!("Микрофон Windows"));
                    for (i, m) in self.voice.mics.iter().enumerate() { ui.selectable_value(&mut c.device, Some(i as u32), m); }
                });
                named(t.response, t!("Микрофон"));
            }
        });
        if tools.lips.is_none() || tools.squeeze.is_none() {
            ui.colored_label(ACCENT, t!("Creation Kit не найден рядом с игрой: губ и .fuz не будет, запись сохранится как .wav"));
        }
        if let Some(e) = &now.error { ui.colored_label(ERR, e); }
        // Файл ложится в папку плагина, где реплика создана: у чужой он заменит прежнюю озвучку.
        let home = &*self.s.plugin(key_plugin(l.info)).name;
        if home != self.s.active_name() { ui.colored_label(ACCENT, tf!("Реплика из {home}: новая запись заменит её озвучку в игре")); }
        if !r.voices.known { ui.weak(t!("Условия не называют говорящего, поэтому голос не определён. Подойдут GetIsID, GetIsVoiceType, GetIsAliasRef или говорящий в самой реплике.")); }
        if let Some(d) = self.s.form_of(l.info, "SharedInfo") { ui.weak(tf!("Звук берётся у общей реплики {}", self.s.describe(d))); }
        let mut act = None;
        let height = ui.spacing().interact_size.y;
        for &v in &r.voices.list {
            // Голосов бывает больше сотни: невидимые строки только занимают место.
            let row = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), height));
            if r.voices.list.len() > 30 && !ui.is_rect_visible(row) { ui.allocate_space(row.size()); continue }
            let name = self.s.row(v).map_or("", |r| &r.edid).to_string();
            let m = b.state(&self.s, l, v);
            let heard = m & (FUZ | WAV | XWM) != 0;
            ui.horizontal(|ui| {
                let playing = now.what.as_deref().is_some_and(|w| w == format!("{}\\{}.fuz", self.s.voice_dir(l.info, v), l.stem));
                if named(ui.add_enabled(heard, egui::Button::new(if playing { "■" } else { "▶" })), &tf!("Прослушать {name}")).clicked() { act = Some((v, 0)) }
                ui.add_sized([210.0, height], egui::Label::new(&name).truncate());
                let t = RichText::new(show(m));
                ui.add_sized([120.0, height], egui::Label::new(if heard { t.color(OKC) } else { t.weak() }).truncate());
                if self.voice.record == Some((i, v)) {
                    let (t, loud) = now.recording.unwrap_or_default();
                    if ui.button(RichText::new(t!("■ Готово")).color(ERR)).clicked() { act = Some((v, 2)) }
                    ui.add(egui::ProgressBar::new(loud.sqrt()).desired_width(120.0).text(tf!("{t:.1} с")));
                    if ui.button(t!("Отмена")).clicked() { act = Some((v, 5)) }
                } else {
                    let free = !busy && self.voice.record.is_none();
                    if ui.add_enabled(free, egui::Button::new(t!("● Записать"))).on_hover_text(t!("Записать с микрофона. Прежний файл останется в резервных копиях")).clicked() { act = Some((v, 1)) }
                    if ui.add_enabled(free, egui::Button::new(t!("Из файла…"))).on_hover_text(t!("Готовая запись: .wav, .xwm или .fuz")).clicked() { act = Some((v, 3)) }
                    if ui.add_enabled(free && heard, egui::Button::new(t!("Губы"))).on_hover_text(t!("Создать губы заново по звуку и тексту; сам звук не меняется")).clicked() { act = Some((v, 4)) }
                    if playing { ui.add(egui::ProgressBar::new(if now.len > 0.0 { now.at / now.len } else { 0.0 }).desired_width(120.0).text(tf!("{:.1} / {:.1} с", now.at, now.len))); }
                }
            });
        }
        if c != was {
            self.voice.choice = Some(c.clone());
            let r = std::fs::create_dir_all(env::config_dir()).and_then(|_| std::fs::write(Choice::file(), ron::to_string(&c).unwrap()));
            if let Err(e) = r { self.say(tf!("Настройки озвучки не записались: {e}"), true) }
        }
        let Some((v, a)) = act else { return };
        self.audio().forget_error();
        match a {
            0 => self.voice_play(b, i, Some(v)),
            1 => {
                self.voice.mics = sound::microphones();
                self.voice.record = Some((i, v));
                self.voice.said = None;
                self.audio().record(c.device);
            }
            2 => {
                self.voice.record = None;
                let rx = self.audio().finish();
                self.voice.taking = Some((i, v, rx));
            }
            3 => if let Some(p) = rfd::FileDialog::new().add_filter(t!("Звук"), &["wav", "xwm", "fuz"]).pick_file() { self.voice_task(vec![(i, v, Source::File(p))]) },
            4 => {
                let p = Assets::normal(&format!("{}\\{}", self.s.voice_dir(l.info, v), l.stem), "sound");
                let found = self.sounds.get().map(|a| [".fuz", ".xwm", ".wav"].iter().find_map(|e| a.read(&format!("{p}{e}")).transpose()));
                match found.flatten() {
                    Some(Ok(x)) => self.voice_task(vec![(i, v, Source::Ready(x))]),
                    Some(Err(e)) => self.say(tf!("Озвучка не читается: {e:#}"), true),
                    None => self.say(t!("Файл озвучки не найден"), true),
                }
            }
            _ => { self.voice.record = None; drop(self.audio().finish()) }
        }
    }
    fn voice_export(&mut self, b: &Book) {
        let Some(to) = rfd::FileDialog::new().set_file_name("dialogueExport.txt").add_filter(t!("Таблица"), &["txt"]).save_file() else { return };
        let lines: Vec<(&Line, &Voices)> = self.voice.view.1.iter().map(|i| { let r = &b.rows[*i as usize]; (&r.line, &*r.voices) }).collect();
        let t = fk_core::export::lines(&self.s, &lines, &|l, v| b.state(&self.s, l, v) & (FUZ | WAV | XWM) != 0);
        let r = fk_core::export::write(&to, &t);
        self.voice.said = Some(match r { Ok(()) => (tf!("Выгружено строк: {}, {}", t.lines().count() - 1, to.display()), false), Err(e) => (tf!("Не выгружено: {e:#}"), true) });
    }
}
/// Общий список звуков: собирается один раз, тем потоком, которому понадобился первым.
pub type Sounds = Arc<OnceLock<Assets>>;

#[cfg(test)]
mod tests {
    use super::*;
    fn tone() -> Pcm {
        Pcm { rate: 22050, channels: 1, data: (0..22050).map(|i| ((i as f32 * 0.1).sin() * 9000.0) as i16).collect() }
    }
    fn task(sound: Source) -> Task {
        Task { sound, text: "Привет".into(), dir: "Sound\\Voice\\Talk.esp\\FemaleNord".into(), stem: "A_B_00000801_1".into() }
    }
    #[test]
    fn without_ck_a_recording_becomes_wav_and_old_file_is_kept() {
        let t = tempfile::tempdir().unwrap();
        let (data, spare) = (t.path().join("Data"), t.path().join("spare"));
        let tools = Tools::find(&data, t.path().join("work"));
        let c = Choice::default();
        let (m, notes) = produce(&data, &spare, &tools, &c, task(Source::Pcm(tone()))).unwrap();
        assert_eq!(m, WAV | LOOSE);
        assert!(notes.iter().any(|n| n.contains("LipGenerator")) && notes.iter().any(|n| n.contains("xwmaencode")), "{notes:?}");
        let f = data.join("Sound/Voice/Talk.esp/FemaleNord/A_B_00000801_1.wav");
        assert_eq!(files::riff(&std::fs::read(&f).unwrap()).unwrap().pcm().unwrap(), tone());
        // Исходная запись лежит отдельно: из папки озвучки её взяла бы игра.
        assert!(data.join("Source/Voice/Talk.esp/FemaleNord/A_B_00000801_1.wav").is_file());
        // Другая запись на то же место: прежняя остаётся в резервных копиях.
        let p = Pcm { data: tone().data.iter().map(|v| v / 2).collect(), ..tone() };
        produce(&data, &spare, &tools, &c, task(Source::Pcm(p))).unwrap();
        assert!(std::fs::read_dir(spare.join("Voice")).unwrap().count() >= 1);
        // Губы без LipGenerator не меняются, и файл остаётся цел.
        let was = std::fs::read(&f).unwrap();
        let e = produce(&data, &spare, &tools, &c, task(Source::Ready(was.clone()))).unwrap_err();
        assert!(format!("{e:#}").contains("файл не тронут"), "{e:#}");
        assert_eq!(std::fs::read(&f).unwrap(), was);
    }
    /// Программы CK заменяет сценарий с теми же ключами: проверяется, что и как им передаётся.
    #[cfg(unix)]
    #[test]
    fn with_ck_tools_a_recording_becomes_fuz() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("Game/Data");
        std::fs::create_dir_all(&data).unwrap();
        // Готовый xWMA: заголовок настоящий, содержимое не важно.
        let mut x = b"RIFF\0\0\0\0XWMAfmt \x12\0\0\0\x61\x01\x01\0\x44\xAC\0\0\xA0\x0F\0\0\xCF\x05\x10\0\0\0data\x04\0\0\0abcd".to_vec();
        let n = x.len() as u32 - 8;
        x[4..8].copy_from_slice(&n.to_le_bytes());
        for (dir, name, body) in [
            ("Tools/Audio", "xwmaencode.exe", "#!/bin/sh\necho \"$@\" >> calls.txt\ncp ready.xwm \"$4\"\n"),
            ("Tools/LipGen/LipGenerator", "LipGenerator.exe", "#!/bin/sh\necho \"$1|$2|$3|$4\" >> calls.txt\nprintf '\\001\\000\\000\\0000123456789abcdef' > fk_lip.lip\n"),
        ] {
            let d = t.path().join("Game").join(dir);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(name), body).unwrap();
            std::fs::set_permissions(d.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(t.path().join("Game/Tools/LipGen/LipGenerator/FonixData.cdf"), b"data").unwrap();
        let work = t.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("ready.xwm"), &x).unwrap();
        let tools = Tools::find(&data, work.clone());
        let c = Choice { tongue: 1, force: 1.5, ..Default::default() };
        let (m, notes) = produce(&data, &t.path().join("spare"), &tools, &c, task(Source::Pcm(tone()))).unwrap();
        assert_eq!((m, notes.len()), (FUZ | LOOSE, 0), "{notes:?}");
        let b = std::fs::read(data.join("Sound/Voice/Talk.esp/FemaleNord/A_B_00000801_1.fuz")).unwrap();
        let f = files::fuz(&b).unwrap();
        assert_eq!((f.lip.len(), f.sound), (20, &x[..]));
        let said = std::fs::read_to_string(work.join("calls.txt")).unwrap();
        assert_eq!(said, "fk_lip.wav|preevet|-Language:French|-GestureExaggeration:1.5\n-b 32000 fk_in.wav fk_out.xwm\n");
        // Временные файлы за собой убраны, папка CK не тронута.
        assert!(!work.join("fk_in.wav").exists() && !work.join("fk_lip.lip").exists());
        assert_eq!(std::fs::read_dir(t.path().join("Game/Tools/LipGen/LipGenerator")).unwrap().count(), 2);
    }
}
