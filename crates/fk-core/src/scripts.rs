//! Скрипты на записях целиком: заполнить свойства по именам, найти, где скрипт используется, переименовать, собрать много сразу.
use crate::papyrus::{self, Env};
use crate::papyrus_ast::Diag;
use crate::pex::{Library, Prop};
use crate::plugin::*;
use crate::session::*;
use crate::tree::{self, Kind, Node, Val, Vm};
use crate::Sig;
use anyhow::{ensure, Context, Result};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Записи, которые может хранить свойство такого типа. Имена типов — исходники скриптов игры.
const KINDS: &[(&str, &[&[u8; 4]])] = &[
    ("action", &[b"AACT"]), ("activator", &[b"ACTI", b"TACT", b"FLOR", b"FURN", b"DOOR"]), ("talkingactivator", &[b"TACT"]), ("flora", &[b"FLOR", b"TREE"]), ("furniture", &[b"FURN"]), ("door", &[b"DOOR"]),
    ("actorbase", &[b"NPC_"]), ("leveledactor", &[b"LVLN"]), ("ammo", &[b"AMMO"]), ("apparatus", &[b"APPA"]), ("armor", &[b"ARMO"]), ("armoraddon", &[b"ARMA"]), ("art", &[b"ARTO"]), ("associationtype", &[b"ASTP"]),
    ("book", &[b"BOOK"]), ("cell", &[b"CELL"]), ("class", &[b"CLAS"]), ("colorform", &[b"CLFM"]), ("combatstyle", &[b"CSTY"]), ("constructibleobject", &[b"COBJ"]), ("container", &[b"CONT"]), ("effectshader", &[b"EFSH"]),
    ("enchantment", &[b"ENCH"]), ("encounterzone", &[b"ECZN"]), ("equipslot", &[b"EQUP"]), ("explosion", &[b"EXPL"]), ("faction", &[b"FACT"]), ("formlist", &[b"FLST"]), ("globalvariable", &[b"GLOB"]), ("hazard", &[b"HAZD"]),
    ("headpart", &[b"HDPT"]), ("idle", &[b"IDLE"]), ("imagespacemodifier", &[b"IMAD"]), ("impactdataset", &[b"IPDS"]), ("ingredient", &[b"INGR"]), ("key", &[b"KEYM"]), ("keyword", &[b"KYWD"]), ("leveleditem", &[b"LVLI"]),
    ("leveledspell", &[b"LVSP"]), ("light", &[b"LIGH"]), ("location", &[b"LCTN"]), ("locationreftype", &[b"LCRT"]), ("magiceffect", &[b"MGEF"]), ("message", &[b"MESG"]), ("miscobject", &[b"MISC", b"KEYM", b"SLGM"]), ("musictype", &[b"MUSC"]),
    ("outfit", &[b"OTFT"]), ("package", &[b"PACK"]), ("perk", &[b"PERK"]), ("potion", &[b"ALCH"]), ("projectile", &[b"PROJ"]), ("quest", &[b"QUST"]), ("race", &[b"RACE"]), ("scene", &[b"SCEN"]), ("scroll", &[b"SCRL"]), ("shaderparticlegeometry", &[b"SPGD"]),
    ("shout", &[b"SHOU"]), ("soulgem", &[b"SLGM"]), ("sound", &[b"SOUN"]), ("soundcategory", &[b"SNCT"]), ("spell", &[b"SPEL"]), ("static", &[b"STAT", b"MSTT"]), ("movablestatic", &[b"MSTT"]), ("textureset", &[b"TXST"]), ("topic", &[b"DIAL"]),
    ("topicinfo", &[b"INFO"]), ("tree", &[b"TREE"]), ("visualeffect", &[b"RFCT"]), ("voicetype", &[b"VTYP"]), ("weapon", &[b"WEAP"]), ("weather", &[b"WTHR"]), ("wordofpower", &[b"WOOP"]), ("worldspace", &[b"WRLD"]),
    ("actor", &[b"ACHR"]), ("objectreference", &[b"REFR", b"ACHR", b"PGRE", b"PMIS", b"PHZD"]), ("form", &[]),
];
/// Тип скрипта мода сводится к типу игры, от которого он наследует.
fn kinds(ty: &str, lib: &Library) -> Option<&'static [&'static [u8; 4]]> {
    let mut t = ty.to_lowercase();
    for _ in 0..64 {
        if let Some(k) = KINDS.iter().find(|k| k.0 == t) { return Some(k.1) }
        t = lib.get(&t)?.parent.to_lowercase();
    }
    None
}

/// Что подставить в свойство.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    /// Путь скрипта в записи и его имя.
    pub path: String,
    pub script: String,
    pub prop: Prop,
    /// Место свойства, если оно уже есть, но пустое.
    pub at: Option<usize>,
    pub form: Key,
    /// Для свойств-алиасов — номер.
    pub alias: i64,
}

/// Скрипты записи вместе со скриптами алиасов: путь, имя и узел.
fn attached(nodes: &[Node]) -> Vec<(String, String, &Node)> {
    fn go<'a>(n: &'a Node, path: &str, out: &mut Vec<(String, String, &'a Node)>) {
        if matches!(n.kind, Kind::Vm(Vm::Script, _)) { out.push((path.to_string(), n.label.to_string(), n)) }
        for (i, c) in n.children.iter().enumerate() { go(c, &tree::child_path(path, n, i, c), out) }
    }
    let mut v = vec![];
    nodes.iter().filter(|n| n.key == "Scripts").for_each(|n| go(n, n.key, &mut v));
    v
}
fn vmad(s: &Session, k: Key) -> Option<Vec<u8>> {
    let mut v = None;
    s.peek(k, &mut |t, d| { if t == *b"VMAD" { v = Some(d.to_vec()) } v.is_none() })?;
    v
}
/// Есть ли в блоке скриптов такое имя: длина и буквы без учёта регистра.
fn holds(d: &[u8], name: &str) -> bool {
    d.windows(name.len() + 2).any(|w| u16at(w, 0) as usize == name.len() && w[2..].eq_ignore_ascii_case(name.as_bytes()))
}

impl Session {
    /// Чем заполнить незаданные свойства: запись с таким же EditorID и подходящим типом, для алиасов — алиас с таким именем.
    /// `refs` — именованные размещённые объекты; без них свойства ObjectReference не заполняются.
    pub fn fills(&self, k: Key, lib: &Library, refs: &[(String, Key)]) -> Vec<Fill> {
        let Ok((p, d)) = self.decode_winner(k) else { return vec![] };
        let mut out = vec![];
        let quest = self.quest_of(k);
        let aliases = quest.map_or(vec![], |q| self.aliases(q));
        for (path, script, n) in attached(&d.nodes) {
            for prop in lib.props(&script).0 {
                if prop.code() != 1 { continue }
                let at = n.children.iter().position(|c| c.label.eq_ignore_ascii_case(&prop.name));
                // Заданное не трогаем: пустым считается только «ссылки нет».
                if let Some(i) = at {
                    let form = n.children[i].children.iter().find(|c| c.key == "Form").and_then(|c| c.val());
                    if !matches!(form, Some(Val::Form(f)) if self.global(p, *f).is_none()) { continue }
                }
                let ty = prop.ty.to_lowercase();
                let alias = matches!(ty.as_str(), "alias" | "referencealias" | "locationalias") || lib_is_alias(lib, &ty);
                let found = if alias {
                    let bare = |t: &str| t.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>().to_lowercase();
                    let want = bare(prop.name.strip_prefix("Alias_").or_else(|| prop.name.strip_prefix("alias_")).unwrap_or(&prop.name));
                    aliases.iter().find(|a| bare(&a.1) == want && (ty != "locationalias" || a.2) && (ty != "referencealias" || !a.2)).and_then(|a| Some((quest?, a.0)))
                } else {
                    self.fill_form(&prop, lib, refs).map(|f| (f, -1))
                };
                if let Some((form, alias)) = found { out.push(Fill { path: path.clone(), script: script.clone(), prop, at, form, alias }) }
            }
        }
        out
    }
    fn fill_form(&self, p: &Prop, lib: &Library, refs: &[(String, Key)]) -> Option<Key> {
        let sigs = kinds(&p.ty, lib)?;
        // Свойство типа Form подходит к чему угодно, поэтому берём только точное имя обычной записи.
        let fits = |s: Sig| sigs.is_empty() || sigs.contains(&&s);
        if let Some(r) = self.rows.iter().find(|r| r.alive && fits(r.sig) && r.edid.eq_ignore_ascii_case(&p.name)) { return Some(r.key) }
        let low = p.name.to_lowercase();
        let i = refs.partition_point(|x| x.0.to_lowercase() < low);
        refs[i..].iter().take_while(|x| x.0.to_lowercase() == low).find(|x| !sigs.is_empty() && self.sig_of(x.1).is_some_and(fits)).map(|x| x.1)
    }
    pub fn fill(&mut self, k: Key, list: &[Fill]) -> Result<usize> {
        self.txn(tf!("{}: заполнить свойства ({})", self.describe(k), list.len()), None, |s| {
            for f in list {
                let (_, d) = s.decode_winner(k)?;
                let n = tree::find(&d.nodes, &f.path).context(t!("скрипт не найден"))?;
                let at = match n.children.iter().position(|c| c.label.eq_ignore_ascii_case(&f.prop.name)) {
                    Some(i) => i,
                    None => { s.apply_ops(k, &[EOp::AddProp(f.path.clone(), f.prop.name.clone(), 1)])?; n.children.len() }
                };
                let p = format!("{}.Property[{at}]", f.path);
                s.apply_ops(k, &[EOp::Set(format!("{p}.Form"), EVal::Form(Some(f.form)))])?;
                if f.alias >= 0 { s.apply_ops(k, &[EOp::Set(format!("{p}.Alias"), EVal::Val(Val::Int(f.alias)))])? }
            }
            Ok(list.len())
        })
    }

    /// Записи, на которых висит скрипт, и как: прикреплён, на алиасе или только во фрагментах.
    pub fn script_users(&self, name: &str) -> Vec<(Key, &'static str)> {
        let mut keys: Vec<Key> = self.base.entries.iter().map(|e| e.key).chain(self.active.records.keys().copied()).collect();
        keys.sort_unstable();
        keys.dedup();
        keys.into_par_iter().filter_map(|k| {
            let d = vmad(self, k)?;
            if !holds(&d, name) { return None }
            let (_, dec) = self.decode_winner(k).ok()?;
            let all = attached(&dec.nodes);
            Some((k, match all.iter().find(|x| x.1.eq_ignore_ascii_case(name)) {
                Some(x) if x.0.matches("Script[").count() == 1 && !x.0.contains("Alias") => t!("прикреплён"),
                Some(_) => t!("на алиасе"),
                None if self.fragment_script(k).is_ok_and(|f| f.eq_ignore_ascii_case(name)) => t!("фрагменты"),
                // Имя совпало со строкой в свойстве: это не использование.
                None => return None,
            }))
        }).collect()
    }
    /// Скрипты, названные в активном плагине: прикреплённые и файлы фрагментов.
    pub fn own_scripts(&self) -> Vec<String> {
        let mut v: Vec<String> = self.active.records.keys().copied().collect::<Vec<_>>().into_par_iter().flat_map_iter(|k| {
            let mut v = vec![];
            if vmad(self, k).is_some() {
                if let Ok((_, d)) = self.decode_winner(k) { v.extend(attached(&d.nodes).into_iter().map(|x| x.1)) }
                v.extend(self.fragments(k).into_iter().flatten().map(|e| e.script));
            }
            v
        }).filter(|n| !n.is_empty()).collect();
        v.sort_by_cached_key(|x| x.to_lowercase());
        v.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        v
    }
    /// Переименовать скрипт во всех записях, где он есть. Чужие записи становятся правками активного плагина.
    pub fn rename_script(&mut self, old: &str, new: &str) -> Result<usize> {
        ensure!(name_ok(new), t!("имя скрипта: латинские буквы, цифры и «_»"));
        let users: Vec<Key> = self.script_users(old).into_iter().map(|x| x.0).collect();
        self.txn(tf!("Переименовать скрипт {old} → {new}"), None, |s| {
            for &k in &users {
                let r = (*s.ensure_active(k)?).clone();
                let (_, d) = s.decode_winner(k)?;
                let mut subs = r.subs()?;
                let i = subs.iter().position(|x| x.sig == *b"VMAD").context(t!("нет блока скриптов"))?;
                // Имена скриптов стоят в начале своих отрезков, а в хвосте фрагментов — сами по себе.
                let mut at: Vec<usize> = attached(&d.nodes).iter().filter(|x| x.1.eq_ignore_ascii_case(old)).filter_map(|x| x.2.extent).map(|e| e.0).collect();
                let last = d.nodes.iter().filter(|n| n.key == "Scripts").flat_map(|n| &n.children).filter(|c| c.key == "Script").filter_map(|c| c.extent).map(|e| e.1).max().unwrap_or(6);
                let b = subs[i].data.to_vec();
                at.extend((last..b.len().saturating_sub(old.len() + 1)).filter(|&o| u16at(&b, o) as usize == old.len() && b[o + 2..o + 2 + old.len()].eq_ignore_ascii_case(old.as_bytes())));
                at.sort_unstable();
                at.dedup();
                let (mut out, mut from) = (Vec::with_capacity(b.len()), 0);
                for o in at {
                    ensure!(u16at(&b, o) as usize == old.len(), tf!("{}: имя скрипта стоит не там, где ожидалось", s.describe(k)));
                    out.extend(&b[from..o]);
                    out.extend((new.len() as u16).to_le_bytes());
                    out.extend(new.as_bytes());
                    from = o + 2 + old.len();
                }
                out.extend(&b[from..]);
                subs[i] = Sub::new(b"VMAD", out);
                s.put(k, Some(r.with_subs(&subs)));
            }
            Ok(users.len())
        })
    }
}
fn lib_is_alias(lib: &Library, ty: &str) -> bool {
    let mut t = ty.to_string();
    for _ in 0..64 {
        if matches!(t.as_str(), "referencealias" | "locationalias" | "alias") { return true }
        match lib.get(&t) { Some(s) if !s.parent.is_empty() => t = s.parent.to_lowercase(), _ => return false }
    }
    false
}
fn name_ok(n: &str) -> bool {
    !n.is_empty() && n.len() < 200 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !n.starts_with(|c: char| c.is_ascii_digit())
}

/// Исходник под новым именем: меняется строка `ScriptName`, а также обращения скрипта к самому себе по имени.
pub fn renamed_source(text: &str, old: &str, new: &str) -> String {
    swap_word(text, old, new)
}
/// Слово целиком вне строк и комментариев.
fn swap_word(t: &str, old: &str, new: &str) -> String {
    let b = t.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let (mut out, mut from, mut i) = (String::with_capacity(t.len()), 0, 0);
    while i < b.len() {
        match b[i] {
            b'"' => { i += 1; while i < b.len() && b[i] != b'"' && b[i] != b'\n' { i += 1 + (b[i] == b'\\') as usize } i += 1 }
            b';' if b.get(i + 1) == Some(&b'/') => i = t[i..].find("/;").map_or(b.len(), |n| i + n + 2),
            b';' => i = t[i..].find('\n').map_or(b.len(), |n| i + n),
            b'{' => i = t[i..].find('}').map_or(b.len(), |n| i + n + 1),
            c if word(c) => {
                let s = i;
                while i < b.len() && word(b[i]) { i += 1 }
                if t[s..i].eq_ignore_ascii_case(old) { out.push_str(&t[from..s]); out.push_str(new); from = i }
            }
            _ => i += 1,
        }
        // Экранирование в конце текста могло перешагнуть край.
        i = i.min(b.len());
    }
    out.push_str(&t[from..]);
    out
}
/// Исходники, где упомянут скрипт: он назван типом, родителем или вызван по имени.
pub fn mentions(dirs: &[PathBuf], name: &str) -> Vec<PathBuf> {
    let files: Vec<PathBuf> = dirs.iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("psc")) && !p.file_stem().is_some_and(|s| s.eq_ignore_ascii_case(name))).collect();
    let mut v: Vec<PathBuf> = files.into_par_iter().filter(|p| std::fs::read(p).is_ok_and(|b| { let t = papyrus::decode_source(&b); swap_word(&t, name, "\u{1}").len() != t.len() || name.len() == 1 && swap_word(&t, name, "\u{1}") != t })).collect();
    v.sort();
    v
}

/// Собранный скрипт: сообщения и готовый файл.
pub struct Built {
    pub name: String,
    pub diags: Vec<Diag>,
    pub pex: Option<Vec<u8>>,
}
/// Собрать много скриптов на всех ядрах. `open` — тексты из редактора, они важнее файлов. `tick` возвращает `false`, чтобы остановиться.
pub fn build_all(data: &Path, lib: Option<Arc<Library>>, open: &[(String, String)], names: &[String], tick: &(dyn Fn() -> bool + Sync)) -> Vec<Built> {
    let part = names.len().div_ceil(rayon::current_num_threads().max(1)).max(1);
    names.par_chunks(part).flat_map_iter(|c| {
        // Своё окружение у каждого потока: внутри него хранятся разобранные скрипты.
        let mut e = Env::of_data(data, lib.clone());
        open.iter().for_each(|(n, t)| e.set_open(n, t));
        c.iter().map_while(|n| {
            if !tick() { return None }
            let text = open.iter().find(|o| o.0.eq_ignore_ascii_case(n)).map(|o| o.1.clone()).or_else(|| e.text(n));
            let Some(text) = text else { return Some(Built { name: n.clone(), diags: vec![Diag { line: 0, col: 0, msg: t!("нет исходника .psc").into(), warn: false }], pex: None }) };
            let r = papyrus::compile(&text, &format!("{n}.psc"), &e);
            let mut diags = r.diags;
            let pex = r.pex.and_then(|p| match crate::pexfile::write(&p).and_then(|b| { ensure!(crate::pexfile::read(&b)? == p, t!("самопроверка .pex не прошла")); Ok(b) }) {
                Ok(b) => Some(b),
                Err(x) => { diags.push(Diag { line: 0, col: 0, msg: format!("{x:#}"), warn: false }); None }
            });
            Some(Built { name: if r.name.is_empty() { n.clone() } else { r.name }, diags, pex })
        }).collect::<Vec<_>>()
    }).collect()
}
/// Исходники, которые новее собранного файла или ещё не собраны.
pub fn stale(data: &Path) -> Vec<String> {
    let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let out = crate::env::subdir(data, "Scripts");
    let ready: FxHashMap<String, _> = std::fs::read_dir(out).into_iter().flatten().flatten().filter_map(|e| { let n = e.file_name().to_string_lossy().to_lowercase(); Some((n.strip_suffix(".pex")?.to_string(), e.metadata().and_then(|m| m.modified()).ok()?)) }).collect();
    let mut seen = FxHashSet::default();
    let mut v = vec![];
    for d in crate::env::source_dirs(data) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let Some(stem) = n.to_lowercase().strip_suffix(".psc").map(String::from) else { continue };
            if !seen.insert(stem.clone()) { continue }
            let t = e.metadata().and_then(|m| m.modified()).ok().or_else(|| time(&e.path()));
            if ready.get(&stem).is_none_or(|r| t.is_some_and(|t| t > *r)) { v.push(n[..stem.len().min(n.len())].to_string()) }
        }
    }
    v.sort_by_key(|x| x.to_lowercase());
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rename_leaves_text_alone() {
        let t = "ScriptName Old extends Quest ; Old here\n{Old doc}\nOld Property Me Auto\nString s = \"Old\"\nOldest x = (y as old)\n";
        assert_eq!(renamed_source(t, "Old", "Newer"), "ScriptName Newer extends Quest ; Old here\n{Old doc}\nNewer Property Me Auto\nString s = \"Old\"\nOldest x = (y as Newer)\n");
        assert_eq!(swap_word("s = \"не закрыта\\", "s", "q"), "q = \"не закрыта\\");
    }
}
