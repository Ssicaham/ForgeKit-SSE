//! Действия над плагином из командной строки: то же, что делает окно. Удобно для сборки мода одним файлом .bat.
use anyhow::{bail, ensure, Context, Result};
use fk_core::export;
use fk_core::face;
use fk_core::plugin::write_atomic;
use fk_core::reports::Scope;
use fk_core::session::{key_plugin, ActiveSpec, Key, Session, Severity};
use fk_core::{bsa, env};
use fk_model::assets::Assets;
use fk_model::facegen::{apart, Shop};
use fk_model::making::{self, Choice, Course, Order, LEVELS};
use fk_model::{census, needs};
use rayon::prelude::*;
use std::path::{Path, PathBuf};

/// Слова команды и ключи: `--level 20` или `--all`.
pub struct Args {
    pub words: Vec<String>,
    keys: Vec<(String, Option<String>)>,
}
/// Ключи, за которыми идёт значение.
const VALUED: [&str; 10] = ["--level", "--levels", "--out", "--cells", "--cell", "--over", "--by", "--what", "--black", "--white"];
const FLAGS: [&str; 10] = ["--covers", "--force", "--auto", "--all", "--interiors", "--whole", "--no-trees", "--sources", "--one", "--plain"];
impl Args {
    pub fn new(a: &[String]) -> Result<Args> {
        let mut r = Args { words: vec![], keys: vec![] };
        let mut i = a.iter();
        while let Some(x) = i.next() {
            if VALUED.contains(&x.as_str()) { r.keys.push((x.clone(), Some(i.next().with_context(|| tf!("после {x} нужно значение"))?.clone()))) }
            else if FLAGS.contains(&x.as_str()) { r.keys.push((x.clone(), None)) }
            else if x.starts_with("--") { bail!(tf!("незнакомый ключ {x}")) }
            else { r.words.push(x.clone()) }
        }
        Ok(r)
    }
    pub fn on(&self, k: &str) -> bool {
        self.keys.iter().any(|x| x.0 == k)
    }
    pub fn get(&self, k: &str) -> Option<&str> {
        self.keys.iter().find(|x| x.0 == k)?.1.as_deref()
    }
    pub fn word(&self, i: usize, what: &str) -> Result<&str> {
        self.words.get(i).map(|s| s.as_str()).with_context(|| tf!("не хватает: {what}"))
    }
}
pub struct Mod {
    pub s: Session,
    pub data: PathBuf,
    /// Порядок загрузки вместе с самим плагином.
    pub names: Vec<String>,
}
pub fn open(a: &Args) -> Result<Mod> {
    let (data, plugin) = (PathBuf::from(a.word(0, t!("папка Data"))?), a.word(1, t!("имя плагина"))?);
    let all = env::discover(&data, None)?;
    let order = env::with_masters(&all, &[plugin.to_string()]).map_err(anyhow::Error::msg)?;
    let name = order.iter().find(|n| n.eq_ignore_ascii_case(plugin)).cloned().context(t!("плагин не найден"))?;
    let s = Session::load(&data, &order, ActiveSpec::Existing(name), "english")?;
    let names = s.base.plugins.iter().map(|p| p.name.clone()).collect();
    Ok(Mod { s, data, names })
}
pub fn spare() -> PathBuf {
    env::config_dir().join("backups")
}
pub fn output(a: &Args, t: &str) -> Result<()> {
    match a.get("--out") {
        Some(f) => { export::write(Path::new(f), t)?; println!("{}", tf!("Записано: {f}")) }
        None => println!("{t}"),
    }
    Ok(())
}
/// Ошибки плагина. Число ошибок становится кодом выхода.
fn check(a: &Args) -> Result<bool> {
    let m = open(a)?;
    let v = m.s.validate();
    let n = |s| v.iter().filter(|i| i.sev == s).count();
    for i in v.iter().filter(|i| i.sev != Severity::Info) {
        println!("{}  {}  {}", if i.sev == Severity::Error { t!("ОШИБКА") } else { t!("внимание") }, i.key.map_or(String::new(), |k| m.s.describe_nested(k)), i.text);
    }
    println!("{}", tf!("Проверка: ошибок {}, предупреждений {}, сведений {}", n(Severity::Error), n(Severity::Warn), n(Severity::Info)));
    Ok(n(Severity::Error) == 0)
}
pub const REPORTS: [&str; 14] = ["navmeshes", "rooms", "water", "missing", "cells", "test-cells", "plugins", "stale", "sizes", "spare", "tones", "locks", "spawns", "conditions"];
fn report(a: &Args) -> Result<bool> {
    let what = a.word(2, &REPORTS.join(", "))?;
    ensure!(REPORTS.contains(&what), tf!("нет отчёта {what}; есть {}", REPORTS.join(", ")));
    let m = open(a)?;
    let scope = if a.on("--all") { Scope::All } else { Scope::Mine };
    let level: i64 = a.get("--level").unwrap_or("20").parse().ok().filter(|l| (1..=255).contains(l)).context(t!("уровень — число от 1 до 255"))?;
    let assets = || Assets::open(&m.data, &m.names);
    let r = match what {
        "missing" => census::missing(&m.s, &assets(), scope),
        "cells" => m.s.cell_faults(scope),
        "plugins" => m.s.faults_of_all(),
        "stale" => {
            let keys: Vec<Key> = m.s.rows.iter().filter(|r| r.alive && m.s.in_scope(r.key, scope)).map(|r| r.key).collect();
            census::stale_report(&m.s, &census::stale(&m.s, &assets(), &keys))
        }
        "sizes" => census::sizes(&m.s, &assets(), scope),
        "spare" => census::spare(&m.s, &m.data, &m.names)?,
        "navmeshes" => m.s.nav_audit(scope),
        "rooms" => m.s.room_faults(scope),
        "water" => m.s.water_faults(scope),
        "locks" => m.s.locks(scope),
        "test-cells" => census::cells(&m.s, &assets(), scope, a.on("--interiors"), &Default::default()),
        "tones" => m.s.tones(scope),
        "conditions" => m.s.conditions(scope),
        _ => m.s.spawns(level),
    };
    output(a, &r.text())?;
    eprintln!("{}", tf!("Строк: {}", r.lines.len()));
    Ok(true)
}
/// Лица NPC: те, которых нет или которые сделаны по прежней записи; `--all` — все.
fn faces(a: &Args) -> Result<bool> {
    let m = open(a)?;
    let assets = Assets::open(&m.data, &m.names);
    let shop = Shop::new(&assets);
    let time = making::stamp();
    let list = face::needed(&m.s);
    let res: Vec<(Key, Result<Option<Vec<String>>>)> = list.par_iter().map(|(k, f)| {
        let ready = || -> Option<()> {
            let (old, new) = (assets.read(&f.model()).ok()??, shop.head(f).ok()?.nif);
            assets.find(&f.tint())?;
            apart(&old, &new).filter(|d| *d < 0.1).map(|_| ())
        };
        if !a.on("--all") && ready().is_some() { return (*k, Ok(None)) }
        (*k, making::write_face(&m.data, &spare(), &time, f, &shop).map(Some))
    }).collect();
    let (mut made, mut bad) = (0, 0);
    for (k, r) in &res {
        match r {
            Ok(None) => {}
            Ok(Some(notes)) => { made += 1; notes.iter().for_each(|n| println!("{}: {n}", m.s.describe(*k))) }
            Err(e) => { bad += 1; println!("{}  {}: {e:#}", t!("ОШИБКА"), m.s.describe(*k)) }
        }
    }
    println!("{}", tf!("Лица: нужны {}, создано {made}, не вышло {bad}, остальные уже верны", list.len()));
    Ok(bad == 0)
}
/// Дальняя земля мира. Без видеокарты: картинки деревьев берутся только из готового набора игры.
fn lod(a: &Args) -> Result<bool> {
    let world = a.word(2, t!("EditorID мира"))?;
    let m = open(a)?;
    let w = m.s.resolve(world)?;
    ensure!(m.s.sig_of(w) == Some(*b"WRLD"), tf!("{world} — не мир"));
    let mut o = Order { world: Some(w), mine: !a.on("--whole"), trees: !a.on("--no-trees"), ..Default::default() };
    if let Some(l) = a.get("--levels") {
        let v: Vec<i32> = l.split(',').map(|x| x.trim().parse::<i32>().ok().filter(|x| LEVELS.contains(x))).collect::<Option<_>>().context(t!("уровни: 4, 8, 16, 32 через запятую"))?;
        o.levels = LEVELS.map(|x| v.contains(&x));
    }
    let r = making::make_lod(&m.s, &m.data, &m.data, &m.names, &o, &Course::default(), &mut |_| None)?;
    r.notes.iter().for_each(|n| println!("{n}"));
    println!("{}", tf!("Дальняя земля: файлов {}, {} КБ", r.files, r.bytes / 1024));
    if let Some(p) = &r.spare { println!("{}", tf!("Прежние файлы — в {}", p.display())) }
    Ok(true)
}
/// Архив мода: всё, что нужно его записям и чего нет в архивах игры.
fn pack(a: &Args) -> Result<bool> {
    let m = open(a)?;
    let c = Choice { squeeze: !a.on("--plain"), apart: !a.on("--one"), sources: a.on("--sources") };
    let me = m.s.active_name().to_string();
    let n = needs::gather(&m.s, &m.data, &m.names, &me, c.sources)?;
    n.notes.iter().for_each(|n| println!("{n}"));
    n.missing.iter().for_each(|(f, who)| println!("{}  {f} ← {who}", t!("нет файла")));
    // Замена файла игры могла остаться от чужого мода: как и в окне, сама она в архив не идёт.
    let (go, over): (Vec<_>, Vec<_>) = n.list.into_iter().filter(|x| bsa::fits(&x.path)).partition(|x| !matches!(x.how, needs::How::Over(_)) || x.path.contains("\\facegendata\\"));
    over.iter().for_each(|x| println!("{}  {}", t!("замена файла игры, не взята"), x.path));
    ensure!(!go.is_empty(), t!("Упаковывать нечего"));
    let files = go.into_iter().map(|x| (x.path, x.from)).collect();
    for (n, w) in making::write_archives(&m.data, &me, files, &c, &spare(), &Course::default())? { println!("{}", tf!("{n}: файлов {}, {} КБ", w.files, w.bytes / 1024)) }
    Ok(true)
}
/// Файл Seq: квесты, которые стартуют вместе с игрой.
fn seq(a: &Args) -> Result<bool> {
    let m = open(a)?;
    let b = m.s.build_seq();
    let stem = Path::new(m.s.active_name()).file_stem().unwrap().to_string_lossy().to_string();
    let to = env::subdir(&m.data, "Seq").join(format!("{stem}.seq"));
    if b.is_empty() { println!("{}", t!("Квестов, которые стартуют вместе с игрой, нет: файл Seq не нужен")); return Ok(true) }
    if to.is_file() {
        std::fs::create_dir_all(spare())?;
        std::fs::copy(&to, spare().join(format!("{stem}.seq.{}.bak", making::stamp())))?;
    }
    std::fs::create_dir_all(to.parent().unwrap())?;
    write_atomic(&to, &b)?;
    println!("{}", tf!("{}: квестов {}", to.display(), b.len() / 4));
    Ok(true)
}
/// Выгрузки в таблицы: все или названные.
fn texts(a: &Args) -> Result<bool> {
    let dir = PathBuf::from(a.word(2, t!("папка для таблиц"))?);
    let all: Vec<(export::What, String)> = export::ALL.iter().filter(|x| x.0 != export::What::Placed).map(|x| (x.0, format!("{:?}", x.0))).collect();
    let want = &a.words[3..];
    if let Some(x) = want.iter().find(|w| !all.iter().any(|x| x.1.eq_ignore_ascii_case(w))) { bail!(tf!("нет выгрузки {x}; есть {}", all.iter().map(|x| x.1.as_str()).collect::<Vec<_>>().join(", "))) }
    let m = open(a)?;
    std::fs::create_dir_all(&dir)?;
    let voices = Assets::only(&m.data, &m.names, &["sound\\voice\\"]);
    let have = |l: &fk_core::voice::Line, v: Key| {
        let base = format!("sound\\voice\\{}\\{}\\{}", m.s.plugin(key_plugin(l.info)).name, m.s.row(v).map_or("", |r| &r.edid), l.stem).to_lowercase();
        ["fuz", "xwm", "wav"].iter().any(|e| voices.find(&format!("{base}.{e}")).is_some())
    };
    for (w, n) in all.iter().filter(|x| want.is_empty() || want.iter().any(|w| x.1.eq_ignore_ascii_case(w))) {
        let t = export::table(&m.s, *w, !a.on("--all"), &[], &have);
        let to = dir.join(format!("{n}.txt"));
        export::write(&to, &t)?;
        println!("{}", tf!("{}: строк {}", to.display(), t.lines().count().saturating_sub(1)));
    }
    Ok(true)
}
/// Сделать плагин лёгким: номера записей ужимаются до 800–FFF, ссылки на них меняются.
fn esl(a: &Args) -> Result<bool> {
    let mut m = open(a)?;
    let me = m.s.active.idx;
    // Кто ссылается на плагин, тот помнит прежние номера.
    let users: Vec<String> = env::discover(&m.data, None)?.into_iter().filter(|f| f.masters.iter().any(|x| x.eq_ignore_ascii_case(m.s.active_name()))).map(|f| f.name).collect();
    let n = m.s.compact()?;
    if n > 0 && !users.is_empty() && !a.on("--all") { bail!(tf!("номера сменятся у записей ({n}), а на этот плагин ссылаются {}: их ссылки сломаются. Ключ --all — всё равно сделать", users.join(", "))) }
    let (author, desc) = (m.s.active.header.text(b"CNAM"), m.s.active.header.text(b"SNAM"));
    m.s.set_meta(&author, &desc, true)?;
    let own = m.s.active.records.keys().filter(|k| key_plugin(**k) == me).count();
    let b = m.s.save(&spare(), false)?;
    println!("{}", tf!("{}: лёгкий плагин, своих записей {own}, сменили номер {n}", m.s.active_name()));
    if let Some(b) = b { println!("{}", tf!("Прежний плагин — в {}", b.display())) }
    if n > 0 { println!("{}", t!("Лица и озвучка лежат под прежними номерами: создайте их заново. Начатые сохранения игры прежних номеров не найдут")) }
    Ok(true)
}

/// `None` — такой команды нет.
pub fn run(name: &str, a: &Args) -> Option<Result<bool>> {
    Some(match name {
        "check" => check(a),
        "report" => report(a),
        "faces" => faces(a),
        "lod" => lod(a),
        "pack" => pack(a),
        "seq" => seq(a),
        "texts" => texts(a),
        "esl" => esl(a),
        "world" => crate::wide::run(a),
        _ => return None,
    })
}
