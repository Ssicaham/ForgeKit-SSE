//! Фрагменты скриптов: код, который Creation Kit прячет в стадии квеста, реплики, сцены, пакеты и перки.
//! Текст живёт в обычном .psc между служебными пометками, а запись хранит имена функций в конце VMAD.
use crate::edit::put_int;
use crate::plugin::{u16at, u32at, Sub};
use crate::schema::Int;
use crate::tree::{decode_rec, Cx, Vm};
use crate::Sig;
use anyhow::{bail, ensure, Context, Result};

/// К чему привязан фрагмент.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Slot {
    /// Стадия и номер записи журнала.
    Stage(u16, u32),
    Begin,
    End,
    Change,
    /// Фаза сцены: начало или завершение.
    PhaseBegin(u32),
    PhaseEnd(u32),
    /// Встречается в файлах CK с пометкой не «начало» и не «завершение»: сохраняем как есть.
    PhaseOther(u8, u32),
    /// Эффект перка по номеру фрагмента.
    Perk(u16),
    /// У реплики: записан, но флаг о нём молчит. Игра его не запускает.
    Lost(u8),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub slot: Slot,
    /// Служебный байт перед именем скрипта: CK пишет 1, другие программы бывает 0.
    pub unk: u8,
    pub script: String,
    pub func: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tail {
    /// Первый байт; у пустых хвостов встречается 0. `None` — хвоста нет.
    ver: Option<u8>,
    pub file: String,
    pub entries: Vec<Entry>,
    /// Скрипты алиасов квеста — без изменений.
    aliases: Vec<u8>,
}

fn wstr(b: &[u8], o: &mut usize) -> Option<String> {
    let n = u16at(b.get(*o..*o + 2)?, 0) as usize;
    let s = crate::strings::decode(b.get(*o + 2..*o + 2 + n)?);
    *o += 2 + n;
    Some(s)
}
fn put(o: &mut Vec<u8>, s: &str) -> Result<()> {
    o.extend(put_int(Int::U16, s.len() as i64)?);
    o.extend(s.as_bytes());
    Ok(())
}

impl Tail {
    fn read(sig: Sig, b: &[u8]) -> Option<Tail> {
        let mut t = Tail::default();
        if b.is_empty() {
            if sig == *b"QUST" {
                t.aliases = vec![0, 0];
            }
            return Some(t);
        }
        t.ver = Some(b[0]);
        let mut o;
        let one = |t: &mut Tail, o: &mut usize, slot: Slot| -> Option<()> {
            let unk = *b.get(*o)?;
            *o += 1;
            t.entries.push(Entry { slot, unk, script: wstr(b, o)?, func: wstr(b, o)? });
            Some(())
        };
        match &sig {
            b"QUST" => {
                let n = u16at(b.get(1..3)?, 0);
                o = 3;
                t.file = wstr(b, &mut o)?;
                for _ in 0..n {
                    let s = Slot::Stage(u16at(b.get(o..o + 8)?, 0), u32at(b, o + 4));
                    o += 8;
                    one(&mut t, &mut o, s)?;
                }
                t.aliases = b.get(o..)?.to_vec();
                return Some(t);
            }
            b"PERK" => {
                o = 1;
                t.file = wstr(b, &mut o)?;
                let n = u16at(b.get(o..o + 2)?, 0);
                o += 2;
                for _ in 0..n {
                    let s = Slot::Perk(u16at(b.get(o..o + 4)?, 0));
                    o += 4;
                    one(&mut t, &mut o, s)?;
                }
            }
            b"INFO" | b"PACK" | b"SCEN" => {
                let f = *b.get(1)?;
                o = 2;
                t.file = wstr(b, &mut o)?;
                for (i, s) in [Slot::Begin, Slot::End, Slot::Change].into_iter().enumerate() {
                    if f >> i & 1 != 0 {
                        one(&mut t, &mut o, s)?;
                    }
                }
                while sig == *b"INFO" && o < b.len() {
                    let s = Slot::Lost(t.entries.len() as u8);
                    one(&mut t, &mut o, s)?;
                }
                if sig == *b"SCEN" {
                    let n = u16at(b.get(o..o + 2)?, 0);
                    o += 2;
                    for _ in 0..n {
                        let (k, i) = (*b.get(o)?, u32at(b.get(o + 1..o + 5)?, 0));
                        o += 5;
                        one(&mut t, &mut o, match k {
                            1 => Slot::PhaseBegin(i),
                            2 => Slot::PhaseEnd(i),
                            _ => Slot::PhaseOther(k, i),
                        })?;
                    }
                }
            }
            _ => return None,
        }
        (o == b.len()).then_some(t)
    }

    /// Пустой набор скриптов алиаса: ссылка на квест с номером алиаса, версия 5, формат 2.
    pub(crate) fn add_alias(&mut self, alias: i16, quest: u32) -> Result<()> {
        ensure!(self.aliases.len() >= 2, t!("блок алиасов повреждён"));
        let n = u16at(&self.aliases, 0);
        self.aliases[..2].copy_from_slice(&n.checked_add(1).context(t!("слишком много алиасов"))?.to_le_bytes());
        self.aliases.extend([0, 0]);
        self.aliases.extend(alias.to_le_bytes());
        self.aliases.extend(quest.to_le_bytes());
        self.aliases.extend([5, 0, 2, 0, 0, 0]);
        self.ver.get_or_insert(2);
        Ok(())
    }

    fn write(&self, sig: Sig) -> Result<Vec<u8>> {
        if self.entries.is_empty() && self.ver.is_none() {
            return Ok(vec![]);
        }
        let mut o = vec![if self.entries.is_empty() { self.ver.unwrap_or(2) } else { 2 }];
        let one = |o: &mut Vec<u8>, e: &Entry| -> Result<()> {
            o.push(e.unk);
            put(o, &e.script)?;
            put(o, &e.func)
        };
        match &sig {
            b"QUST" => {
                o.extend(put_int(Int::U16, self.entries.len() as i64)?);
                put(&mut o, &self.file)?;
                for e in &self.entries {
                    let Slot::Stage(s, l) = e.slot else { bail!(t!("этот фрагмент не подходит квесту")) };
                    o.extend((s as u32).to_le_bytes());
                    o.extend(l.to_le_bytes());
                    one(&mut o, e)?;
                }
                o.extend(&self.aliases);
            }
            b"PERK" => {
                put(&mut o, &self.file)?;
                o.extend(put_int(Int::U16, self.entries.len() as i64)?);
                for e in &self.entries {
                    let Slot::Perk(i) = e.slot else { bail!(t!("этот фрагмент не подходит перку")) };
                    o.extend((i as u32).to_le_bytes());
                    one(&mut o, e)?;
                }
            }
            b"INFO" | b"PACK" | b"SCEN" => {
                let order: &[Slot] = if sig == *b"PACK" { &[Slot::Begin, Slot::End, Slot::Change] } else { &[Slot::Begin, Slot::End] };
                let find = |s: &Slot| self.entries.iter().find(|e| e.slot == *s);
                o.push(order.iter().enumerate().map(|(i, s)| (find(s).is_some() as u8) << i).sum());
                put(&mut o, &self.file)?;
                for e in order.iter().filter_map(find) {
                    one(&mut o, e)?;
                }
                let lost: Vec<&Entry> = self.entries.iter().filter(|e| matches!(e.slot, Slot::Lost(_))).collect();
                for e in &lost { one(&mut o, e)? }
                let phases: Vec<&Entry> = self.entries.iter().filter(|e| matches!(e.slot, Slot::PhaseBegin(_) | Slot::PhaseEnd(_) | Slot::PhaseOther(..))).collect();
                ensure!(order.iter().filter_map(find).count() + phases.len() + lost.len() == self.entries.len() && (lost.is_empty() || sig == *b"INFO") && (phases.is_empty() || sig == *b"SCEN"), t!("этот фрагмент не подходит записи"));
                if sig == *b"SCEN" {
                    o.extend(put_int(Int::U16, phases.len() as i64)?);
                    for e in phases {
                        let (k, i) = match e.slot {
                            Slot::PhaseBegin(i) => (1, i),
                            Slot::PhaseEnd(i) => (2, i),
                            Slot::PhaseOther(k, i) => (k, i),
                            _ => unreachable!(),
                        };
                        o.push(k);
                        o.extend(i.to_le_bytes());
                        one(&mut o, e)?;
                    }
                }
            }
            _ => bail!(t!("у записей этого типа нет фрагментов")),
        }
        Ok(o)
    }
}

/// Где в VMAD кончаются обычные скрипты.
fn tail_at(sig: Sig, subs: &[Sub], si: usize) -> Result<usize> {
    let def = crate::schema::schema().get(sig).context(t!("неизвестный тип записи"))?;
    let d = decode_rec(def, subs, &Cx::plain());
    let n = d.nodes.iter().find(|n| matches!(n.kind, crate::tree::Kind::Vm(Vm::Scripts, _)) && n.loc.sub == si).context(t!("блок скриптов повреждён"))?;
    Ok(n.children.iter().filter(|c| c.key == "Script").filter_map(|c| c.extent).map(|e| e.1).max().unwrap_or(6))
}

pub fn read(sig: Sig, subs: &[Sub]) -> Result<Tail> {
    let Some(i) = subs.iter().position(|s| s.sig == *b"VMAD") else { return Tail::read(sig, &[]).context(t!("у записей этого типа нет фрагментов")) };
    let at = tail_at(sig, subs, i)?;
    Tail::read(sig, &subs[i].data[at..]).context(t!("конец блока скриптов не распознан — фрагменты этой записи править нельзя"))
}

/// Записать фрагменты. Блок скриптов должен уже существовать.
pub fn write(sig: Sig, subs: &mut [Sub], t: &Tail) -> Result<()> {
    let i = subs.iter().position(|s| s.sig == *b"VMAD").context(t!("у записи нет блока скриптов"))?;
    let at = tail_at(sig, subs, i)?;
    let b = t.write(sig)?;
    subs[i].data.truncate(at);
    subs[i].data.extend(b);
    Ok(())
}

/// Имя скрипта фрагментов — как его даёт Creation Kit. Исключение — реплики: CK называет их только по номеру
/// (`TIF__01000800`), и файлы разных модов затирают друг друга, поэтому добавлено имя плагина.
pub fn script_name(sig: Sig, plugin: &str, edid: &str, form: u32) -> Option<String> {
    let safe = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>();
    let clean = safe(edid);
    let p = match &sig {
        b"QUST" => "QF",
        b"INFO" => return Some(format!("TIF_{}_{form:08X}", safe(plugin))),
        b"SCEN" => "SF",
        b"PACK" => "PF",
        b"PERK" => "PRKF",
        _ => return None,
    };
    Some(format!("{p}_{clean}_{form:08X}"))
}
fn parent_of(sig: Sig) -> &'static str {
    match &sig {
        b"QUST" => "Quest",
        b"INFO" => "TopicInfo",
        b"SCEN" => "Scene",
        b"PACK" => "Package",
        _ => "Perk",
    }
}
fn signature(sig: Sig) -> (&'static str, &'static str) {
    match &sig {
        b"INFO" => ("ObjectReference akSpeakerRef", "Actor akSpeaker = akSpeakerRef as Actor\r\n"),
        b"PACK" => ("Actor akActor", ""),
        b"PERK" => ("ObjectReference akTargetRef, Actor akActor", ""),
        _ => ("", ""),
    }
}

const HEAD: &str = ";BEGIN FRAGMENT CODE - Do not edit anything between this and the end comment";
const TAIL: &str = ";END FRAGMENT CODE - Do not edit anything between this and the begin comment";

pub fn new_source(sig: Sig, name: &str) -> String {
    format!("{HEAD}\r\n;NEXT FRAGMENT INDEX 0\r\nScriptname {name} Extends {} Hidden\r\n\r\n{TAIL}\r\n", parent_of(sig))
}

/// С какого знака исходника начинается код фрагмента.
pub fn code_start(src: &str, func: &str, code: &str) -> Option<usize> {
    let r = code_range(src, func)?;
    let at = r.start + src[r].find(code.trim_end())?;
    Some(src[..at].chars().count())
}
/// Диапазон кода фрагмента: между «;BEGIN CODE» и «;END CODE».
fn code_range(src: &str, func: &str) -> Option<std::ops::Range<usize>> {
    let low = src.to_lowercase();
    let mark = format!(";begin fragment {}", func.to_lowercase());
    let mut from = 0;
    let start = loop {
        let i = from + low[from..].find(&mark)?;
        // Fragment_1 не должен находиться внутри Fragment_10.
        if !low[i + mark.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
            break i;
        }
        from = i + mark.len();
    };
    let end = start + low[start..].find(";end fragment")?;
    let a = start + low[start..end].find(";begin code")?;
    let a = a + low[a..end].find('\n')? + 1;
    let b = a + low[a..end].find(";end code")?;
    Some(a..b)
}

pub fn get_code(src: &str, func: &str) -> Option<String> {
    code_range(src, func).map(|r| src[r].trim_end_matches(['\r', '\n']).replace("\r\n", "\n"))
}
pub fn set_code(src: &str, func: &str, code: &str) -> Result<String> {
    let r = code_range(src, func).with_context(|| tf!("в скрипте нет пометок фрагмента {func}"))?;
    let low = code.to_lowercase();
    ensure!(!low.contains(";begin fragment") && !low.contains(";end fragment") && !low.contains(";end code"), t!("служебные пометки фрагментов внутри кода недопустимы"));
    let mut c = code.replace("\r\n", "\n").trim_end().replace('\n', "\r\n");
    if !c.is_empty() {
        c.push_str("\r\n");
    }
    Ok(format!("{}{c}{}", &src[..r.start], &src[r.end..]))
}

/// Добавить пустой фрагмент. Возвращает новый текст и имя функции.
pub fn add(src: &str, sig: Sig) -> Result<(String, String)> {
    let low = src.to_lowercase();
    let end = low.find(";end fragment code").context(t!("в скрипте нет раздела фрагментов"))?;
    let mark = ";next fragment index ";
    let at = low.find(mark).context(t!("в скрипте нет счётчика фрагментов"))? + mark.len();
    let len = src[at..].find(['\r', '\n']).unwrap_or(0);
    // Счётчик бывает испорчен ручной правкой: номер не должен совпасть с существующей функцией.
    let mut n: u32 = src[at..at + len].trim().parse().unwrap_or(0);
    while low.contains(&format!("function fragment_{n}(")) {
        n += 1;
    }
    let f = format!("Fragment_{n}");
    let s = format!("{}{}{}{}{}", &src[..at], n + 1, &src[at + len..end], block(sig, &f), &src[end..]);
    Ok((s, f))
}
fn block(sig: Sig, f: &str) -> String {
    let (params, extra) = signature(sig);
    format!(";BEGIN FRAGMENT {f}\r\nFunction {f}({params})\r\n{extra};BEGIN CODE\r\n;END CODE\r\nEndFunction\r\n;END FRAGMENT\r\n\r\n")
}
/// Вернуть удалённый фрагмент под прежним именем вместе с кодом.
pub fn insert(src: &str, sig: Sig, func: &str, code: &str) -> Result<String> {
    if code_range(src, func).is_some() {
        return Ok(src.to_string());
    }
    let end = src.to_lowercase().find(";end fragment code").context(t!("в скрипте нет раздела фрагментов"))?;
    set_code(&format!("{}{}{}", &src[..end], block(sig, func), &src[end..]), func, code)
}
pub fn remove(src: &str, func: &str) -> String {
    let low = src.to_lowercase();
    let Some(r) = code_range(src, func) else { return src.to_string() };
    let a = low[..r.start].rfind(";begin fragment ").unwrap();
    let e = r.end + low[r.end..].find(";end fragment").unwrap();
    let e = e + src[e..].find('\n').map_or(src.len() - e, |n| n + 1);
    let rest = src[e..].strip_prefix("\r\n").or_else(|| src[e..].strip_prefix('\n')).unwrap_or(&src[e..]);
    format!("{}{rest}", &src[..a])
}

/// Объявления алиасов квеста в скрипте фрагментов: `Alias_Имя`.
/// `aliases` — текущее имя, это локация и уже существующее свойство из VMAD (если есть):
/// переименованный алиас сохраняет старое имя свойства, чтобы не ломать код фрагментов.
pub fn sync_aliases(src: &str, aliases: &[(String, bool, Option<String>)]) -> String {
    let mut s = src.to_string();
    let wanted: Vec<(String, bool, String)> = aliases
        .iter()
        .filter_map(|(n, loc, old)| {
            let prop = match old {
                Some(p) if !p.is_empty() => p.clone(),
                _ => format!("Alias_{}", n.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>()),
            };
            (prop != "Alias_").then(|| {
                let comment = prop.strip_prefix("Alias_").unwrap_or(&prop).to_string();
                (prop, *loc, comment)
            })
        })
        .collect();
    // Убираем блоки свойств, которых больше нет (удалённые алиасы); остальные не трогаем.
    let low = s.to_ascii_lowercase();
    let mut remove = vec![];
    let mut pos = 0;
    while let Some(a) = low[pos..].find(";begin alias property") {
        let a = pos + a;
        let Some(e) = low[a..].find(";end alias property") else { break };
        let e = a + e;
        let e = e + s[e..].find('\n').map_or(s.len() - e, |n| n + 1);
        let e = if s[e..].starts_with("\r\n") { e + 2 } else if s[e..].starts_with('\n') { e + 1 } else { e };
        let block = s[a..e].to_lowercase();
        if !wanted.iter().any(|(p, ..)| block.contains(&format!("property {} ", p.to_lowercase()))) {
            remove.push((a, e));
        }
        pos = e;
    }
    for (a, e) in remove.into_iter().rev() {
        s.replace_range(a..e, "");
    }
    for (prop, loc, comment) in &wanted {
        if s.to_lowercase().contains(&format!("property {} ", prop.to_lowercase())) {
            continue;
        }
        let low = s.to_ascii_lowercase();
        let Some(h) = low.find("scriptname ") else { return s };
        let mut at = h + s[h..].find('\n').map_or(s.len() - h, |n| n + 1);
        if s[at..].starts_with("\r\n") {
            at += 2;
        } else if s[at..].starts_with('\n') {
            at += 1;
        }
        let t = if *loc { "LocationAlias" } else { "ReferenceAlias" };
        let block = format!(";BEGIN ALIAS PROPERTY {comment}\r\n;ALIAS PROPERTY TYPE {t}\r\n{t} Property {prop} Auto\r\n;END ALIAS PROPERTY\r\n\r\n");
        s.insert_str(at, &block);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_markers() {
        let s = new_source(*b"INFO", "TIF__0100ABCD");
        let mut s2 = s.clone();
        let mut names = vec![];
        for _ in 0..11 {
            let (t, f) = add(&s2, *b"INFO").unwrap();
            s2 = t;
            names.push(f);
        }
        assert_eq!(names[10], "Fragment_10");
        let s3 = set_code(&s2, "Fragment_1", "Debug.Trace(\"Привет\")\nakSpeaker.Kill()").unwrap();
        assert_eq!(get_code(&s3, "Fragment_1").unwrap(), "Debug.Trace(\"Привет\")\nakSpeaker.Kill()");
        assert_eq!(get_code(&s3, "Fragment_10").unwrap(), "");
        assert_eq!(set_code(&s3, "Fragment_1", "").unwrap(), s2);
        assert!(set_code(&s3, "Fragment_1", ";END CODE").is_err());
        assert!(crate::papyrus_ast::parse(&s3).1.is_empty());
        let mut s4 = s2;
        for f in &names {
            s4 = remove(&s4, f);
        }
        assert_eq!(s4.replace("INDEX 11", "INDEX 0"), s);
        // Удалённый фрагмент возвращается на место вместе с кодом.
        let back = insert(&remove(&s3, "Fragment_10"), *b"INFO", "Fragment_10", "").unwrap();
        assert_eq!(back, s3);
        assert_eq!(get_code(&insert(&s3, *b"INFO", "Fragment_77", "x = 1").unwrap(), "Fragment_77").unwrap(), "x = 1");
        // Повреждённый счётчик не приводит к повтору номера.
        assert_eq!(add(&s3.replace("INDEX 11", "INDEX 3"), *b"INFO").unwrap().1, "Fragment_11");
    }

    #[test]
    fn alias_blocks_follow_quest() {
        let s = new_source(*b"QUST", "QF_My_01000800");
        let a = sync_aliases(&s, &[("Player".into(), false, None), ("Town".into(), true, None)]);
        assert_eq!(sync_aliases(&s.replace("\r\n", "\n"), &[("Player".into(), false, None), ("Town".into(), true, None)]).replace("\r\n", "\n"), a.replace("\r\n", "\n"));
        assert!(a.contains("LocationAlias Property Alias_Town Auto") && crate::papyrus_ast::parse(&a).1.is_empty());
        assert_eq!(sync_aliases(&a, &[("Player".into(), false, None), ("Town".into(), true, None)]), a);
        assert_eq!(sync_aliases(&a, &[]), s);
        // Переименованный алиас сохраняет прежнее имя свойства из VMAD, новый получает своё.
        let b = sync_aliases(&a, &[("Hero".into(), false, Some("Alias_Player".into())), ("Town".into(), true, None), ("Shop".into(), false, None)]);
        assert!(b.contains("ReferenceAlias Property Alias_Player Auto"), "{b}");
        assert!(b.contains("ReferenceAlias Property Alias_Shop Auto"), "{b}");
        assert!(!b.contains("Alias_Hero") && crate::papyrus_ast::parse(&b).1.is_empty());
    }
}
