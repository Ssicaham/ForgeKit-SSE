//! Квесты, диалоги, сцены, пакеты и менеджер сюжетов: связи между записями и составные правки.
use crate::edit::number_alias;
use crate::fragments::{self, Entry, Slot};
use crate::plugin::*;
use crate::session::*;
use crate::tree::{self, Decoded, Val};
use crate::Sig;
use anyhow::{bail, ensure, Context, Result};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

/// Родитель → дети менеджера сюжетов.
pub type StoryTree = FxHashMap<Option<Key>, Vec<Key>>;

pub const START_ENABLED: i64 = 1;

/// Всё, что относится к одному квесту.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Parts {
    pub branches: Vec<Key>,
    pub topics: Vec<Key>,
    pub scenes: Vec<Key>,
    pub packages: Vec<Key>,
}

/// Связь на графе диалогов.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Link {
    /// Выбор игрока после реплики.
    Choice,
    /// Тема при уходе.
    WalkAway,
}

#[derive(Clone, Debug, Default)]
pub struct TopicNode {
    pub key: Key,
    pub branch: Option<Key>,
    pub start: bool,
    pub infos: Vec<InfoNode>,
}
#[derive(Clone, Debug, Default)]
pub struct InfoNode {
    pub key: Key,
    /// Фраза игрока, если она своя у этой реплики.
    pub prompt: String,
    pub text: String,
    pub conditions: usize,
    pub links: Vec<(Key, Link)>,
}

fn leaf<'a>(d: &'a Decoded, p: &str) -> Option<&'a Val> {
    tree::find(&d.nodes, p)?.val()
}

impl Session {
    pub fn form_of(&self, k: Key, path: &str) -> Option<Key> {
        let (p, d) = self.decode_winner(k).ok()?;
        match leaf(&d, path)? {
            Val::Form(f) => self.global(p, *f),
            _ => None,
        }
    }
    pub fn int_at(&self, k: Key, path: &str) -> Option<i64> {
        match leaf(&self.decode_winner(k).ok()?.1, path)? {
            Val::Int(i) => Some(*i),
            _ => None,
        }
    }
    pub fn text_at(&self, k: Key, path: &str) -> String {
        self.decode_winner(k).ok().and_then(|(_, d)| leaf(&d, path).and_then(text)).unwrap_or_default()
    }

    /// Кандидаты: по готовому индексу ссылок или полным перебором, пока он строится.
    fn citing(&self, target: Key, refs: Option<&Refs>, sigs: &[Sig]) -> Vec<Key> {
        let mut v: Vec<Key> = match refs {
            Some(r) => r.of(target).iter().map(|x| x.1).chain(self.active_refs(target)).filter(|k| self.sig_of(*k).is_some_and(|s| sigs.contains(&s))).collect(),
            None => self.rows.iter().filter(|r| r.alive && sigs.contains(&r.sig)).map(|r| r.key).collect(),
        };
        v.sort_unstable();
        v.dedup();
        v
    }

    pub fn quest_parts(&self, q: Key, refs: Option<&Refs>) -> Parts {
        let c = self.citing(q, refs, &[*b"DLBR", *b"DIAL", *b"SCEN", *b"PACK"]);
        let own: Vec<(Sig, Key)> = c
            .par_iter()
            .filter_map(|&k| {
                let s = self.sig_of(k)?;
                let field = match &s {
                    b"SCEN" => "ParentQuest",
                    b"PACK" => "OwnerQuest",
                    _ => "Quest",
                };
                (self.form_of(k, field) == Some(q)).then_some((s, k))
            })
            .collect();
        let pick = |s: &Sig| own.iter().filter(|x| x.0 == *s).map(|x| x.1).collect();
        Parts { branches: pick(b"DLBR"), topics: pick(b"DIAL"), scenes: pick(b"SCEN"), packages: pick(b"PACK") }
    }

    /// Ссылка действующей версии реплики на предыдущую.
    pub(crate) fn prev_of(&self, k: Key) -> PrevInfo {
        let p = *self.versions(k).last()?;
        let r = self.rec(k, p)?;
        if p == self.active.idx { self.active_prev(&r) } else { crate::session::prev_info(&r.h, &r.payload).map(|f| self.global(p, f)) }
    }
    /// Реплики темы в том порядке, в каком их проверяет игра.
    ///
    /// Основа — порядок в файле. PNAM уточняет его: «после такой-то» или «первая». Проверено на оригинальных файлах:
    /// в Skyrim.esm поля нет ни у одной реплики, в дополнениях оно в 99% случаев повторяет порядок файла,
    /// а у реплик, добавленных в чужую тему, указывает место среди чужих.
    pub fn ordered_infos(&self, topic: Key) -> Vec<Key> {
        let mut out: Vec<Key> = vec![];
        let place = |out: &mut Vec<Key>, k: Key, after: Option<Key>| {
            out.retain(|x| *x != k);
            let at = after.and_then(|p| out.iter().position(|x| *x == p)).map_or(0, |i| i + 1);
            out.insert(at, k);
        };
        for file in self.infos_by_file(topic) {
            let mut last = None;
            let mut later = vec![];
            for &(k, prev) in &file {
                match prev {
                    Some(None) => place(&mut out, k, None),
                    Some(Some(p)) if p != k && out.contains(&p) => place(&mut out, k, Some(p)),
                    _ => {
                        // Ссылка вперёд по файлу или на удалённую запись.
                        if let Some(Some(p)) = prev {
                            later.push((k, p));
                        }
                        // Переопределение без указания места остаётся там, где было.
                        if !out.contains(&k) {
                            match last {
                                Some(l) => place(&mut out, k, Some(l)),
                                None => out.push(k),
                            }
                        }
                    }
                }
                last = Some(k);
            }
            for (k, p) in later {
                if p != k && out.contains(&p) {
                    place(&mut out, k, Some(p));
                }
            }
        }
        out
    }

    pub fn dialog_graph(&self, parts: &Parts) -> Vec<TopicNode> {
        let starts: FxHashSet<Key> = parts.branches.iter().filter_map(|&b| self.form_of(b, "StartingTopic")).collect();
        parts
            .topics
            .par_iter()
            .map(|&t| {
                let infos = self.ordered_infos(t).into_iter().map(|k| self.info_node(k)).collect();
                TopicNode { key: t, branch: self.form_of(t, "Branch"), start: starts.contains(&t), infos }
            })
            .collect()
    }
    fn info_node(&self, k: Key) -> InfoNode {
        let Ok((p, d)) = self.decode_winner(k) else { return InfoNode { key: k, ..Default::default() } };
        let forms = |path: &str| -> Vec<Key> {
            let n = tree::find(&d.nodes, path);
            let one = |v: &Val| if let Val::Form(f) = v { self.global(p, *f) } else { None };
            n.map(|n| n.val().and_then(one).into_iter().chain(n.children.iter().filter_map(|c| c.val().and_then(one))).collect()).unwrap_or_default()
        };
        let mut links: Vec<(Key, Link)> = forms("LinkTo").into_iter().map(|k| (k, Link::Choice)).collect();
        links.extend(forms("WalkAwayTopic").into_iter().map(|k| (k, Link::WalkAway)));
        let t = |p: &str| leaf(&d, p).and_then(text).unwrap_or_default();
        InfoNode {
            key: k,
            prompt: t("Prompt"),
            text: t("Responses[0].ResponseText"),
            conditions: tree::find(&d.nodes, "Conditions").map_or(0, |n| n.children.len()),
            links,
        }
    }

    /// Как назвать тему человеку: название или EditorID. У тем, которые звучат в сценах игры, нет ни того, ни другого,
    /// такую узнают по первой реплике, а если нет и её — по номеру.
    pub fn topic_title(&self, topic: Key) -> String {
        if let Some(r) = self.row(topic).filter(|r| !r.name.is_empty() || !r.edid.is_empty()) {
            return if r.name.is_empty() { r.edid.to_string() } else { r.name.to_string() };
        }
        let line = self.ordered_infos(topic).into_iter().map(|k| self.info_node(k).text).find(|t| !t.is_empty());
        line.map_or_else(|| self.describe(topic).trim().to_string(), |t| format!("“{t}”"))
    }

    // ───── составные правки ─────

    /// Тема в квесте; при `branch` — в ветке, а если у ветки нет начальной темы, то ещё и начальная.
    pub fn new_topic(&mut self, quest: Key, edid: &str, branch: Option<Key>) -> Result<Key> {
        self.check_edid(edid)?;
        self.txn(tf!("Создать тему {edid}"), None, |s| {
            let t = s.create_in(*b"DIAL", edid, None)?;
            s.apply_ops(t, &[EOp::Add("Name".into()), EOp::Set("Quest".into(), EVal::Form(Some(quest)))])?;
            if let Some(b) = branch {
                s.apply_ops(t, &[EOp::Set("Branch".into(), EVal::Form(Some(b)))])?;
                if s.form_of(b, "StartingTopic").is_none() {
                    s.apply_ops(b, &[EOp::Set("StartingTopic".into(), EVal::Form(Some(t)))])?;
                }
            }
            s.create_info_in(t)?;
            Ok(t)
        })
    }
    /// Ветка вместе с начальной темой и первой репликой: пустая ветка в игре не видна.
    pub fn new_branch(&mut self, quest: Key, edid: &str) -> Result<(Key, Key)> {
        self.check_edid(edid)?;
        let topic = format!("{edid}Topic");
        self.check_edid(&topic)?;
        self.txn(tf!("Создать ветку {edid}"), None, |s| {
            let b = s.create_in(*b"DLBR", edid, None)?;
            let t = s.create_in(*b"DIAL", &topic, None)?;
            // Флаг 1 — ветка верхнего уровня: игрок видит её сразу.
            s.apply_ops(b, &[EOp::Set("Quest".into(), EVal::Form(Some(quest))), EOp::Set("Flags".into(), EVal::Val(Val::Int(1))), EOp::Set("StartingTopic".into(), EVal::Form(Some(t)))])?;
            s.apply_ops(t, &[EOp::Add("Name".into()), EOp::Set("Quest".into(), EVal::Form(Some(quest))), EOp::Set("Branch".into(), EVal::Form(Some(b)))])?;
            s.create_info_in(t)?;
            Ok((b, t))
        })
    }
    pub fn new_scene(&mut self, quest: Key, edid: &str) -> Result<Key> {
        self.check_edid(edid)?;
        self.txn(tf!("Создать сцену {edid}"), None, |s| {
            let k = s.create_in(*b"SCEN", edid, None)?;
            s.apply_ops(k, &[EOp::Set("ParentQuest".into(), EVal::Form(Some(quest))), EOp::Add("Phases".into())])?;
            Ok(k)
        })
    }
    pub fn new_package(&mut self, quest: Key, edid: &str) -> Result<Key> {
        self.check_edid(edid)?;
        self.txn(tf!("Создать пакет {edid}"), None, |s| {
            let k = s.create_in(*b"PACK", edid, None)?;
            s.apply_ops(k, &[EOp::Set("OwnerQuest".into(), EVal::Form(Some(quest)))])?;
            Ok(k)
        })
    }
    /// Действие сцены: 0 — диалог, 1 — пакеты ИИ, 2 — таймер.
    pub fn add_action(&mut self, scene: Key, ty: i64, actor: i64, phase: i64) -> Result<usize> {
        self.txn(tf!("{}: новое действие", self.describe(scene)), None, |s| {
            let (_, d) = s.decode_winner(scene)?;
            let list = tree::find(&d.nodes, "Actions").map(|n| n.children.as_slice()).unwrap_or_default();
            let n = list.len();
            // Номер действия не переиспользуется: на него ссылаются условия и журналы.
            let used = list.iter().filter_map(|a| a.children.iter().find(|c| c.key == "Index")).filter_map(|c| if let Some(Val::Int(i)) = c.val() { Some(*i) } else { None }).max().unwrap_or(0);
            let next = used.max(s.int_at(scene, "LastActionIndex").unwrap_or(0)) + 1;
            let set = |k: &str, v: i64| EOp::Set(format!("Actions[{n}].{k}"), EVal::Val(Val::Int(v)));
            let mut ops = vec![EOp::Add("Actions".into()), set("Type", ty), set("ActorID", actor), set("Index", next), set("StartPhase", phase), set("EndPhase", phase), EOp::Set("LastActionIndex".into(), EVal::Val(Val::Int(next)))];
            if ty == 2 {
                ops.extend([EOp::Add(format!("Actions[{n}].Timer")), EOp::Set(format!("Actions[{n}].Timer.DurationSeconds"), EVal::Val(Val::F32(1.0)))]);
            }
            s.apply_ops(scene, &ops)?;
            Ok(n)
        })
    }
    /// Удалить фазу: действия и фрагменты следующих фаз сдвигаются вместе с ними.
    pub fn remove_phase(&mut self, scene: Key, i: usize) -> Result<()> {
        self.txn(tf!("{}: удалить фазу {}", self.describe(scene), i + 1), None, |s| {
            s.ensure_active(scene)?;
            let (_, d) = s.decode_winner(scene)?;
            let n = tree::find(&d.nodes, "Phases").map_or(0, |n| n.children.len());
            ensure!(i < n, t!("такой фазы нет"));
            ensure!(n > 1, t!("в сцене должна остаться хотя бы одна фаза"));
            let mut ops = vec![EOp::Remove(format!("Phases[{i}]"))];
            for (a, x) in tree::find(&d.nodes, "Actions").map(|n| n.children.as_slice()).unwrap_or_default().iter().enumerate() {
                let get = |k: &str| x.children.iter().find(|c| c.key == k).and_then(|c| if let Some(Val::Int(v)) = c.val() { Some(*v) } else { None });
                let (Some(b), Some(e)) = (get("StartPhase"), get("EndPhase")) else { continue };
                let i = i as i64;
                let nb = if b > i { b - 1 } else { b }.min(n as i64 - 2);
                let ne = if e >= i { e - 1 } else { e }.max(nb);
                for (k, old, new) in [("StartPhase", b, nb), ("EndPhase", e, ne)] {
                    if old != new {
                        ops.push(EOp::Set(format!("Actions[{a}].{k}"), EVal::Val(Val::Int(new))));
                    }
                }
            }
            s.apply_ops(scene, &ops)?;
            let r = s.active.records[&scene].clone();
            let mut subs = r.subs()?;
            if subs.iter().any(|x| x.sig == *b"VMAD") {
                let mut t = fragments::read(*b"SCEN", &subs)?;
                let at = i as u32;
                t.entries.retain(|e| !matches!(e.slot, Slot::PhaseBegin(p) | Slot::PhaseEnd(p) if p == at));
                for e in &mut t.entries {
                    if let Slot::PhaseBegin(p) | Slot::PhaseEnd(p) = &mut e.slot {
                        *p -= (*p > at) as u32;
                    }
                }
                fragments::write(*b"SCEN", &mut subs, &t)?;
                s.put(scene, Some(r.with_subs(&subs)));
            }
            Ok(())
        })
    }
    /// Добавить или убрать выбор игрока: реплика → тема.
    pub fn link_topic(&mut self, info: Key, topic: Key, on: bool) -> Result<()> {
        self.bulk_list(&[info], "LinkTo", topic, on).map(|_| ())
    }

    pub(crate) fn create_info_in(&mut self, topic: Key) -> Result<Key> {
        self.ensure_active(topic)?;
        let prev = self.ordered_infos(topic).last().copied();
        let k = self.create_in(*b"INFO", "", Some((topic, 7)))?;
        self.apply_ops(k, &[
            EOp::Add("Data2".into()),
            EOp::Set("PreviousINFO".into(), EVal::Form(prev)),
            EOp::Add("Responses".into()),
            EOp::Add("Responses[0].ResponseText".into()),
            EOp::Add("Responses[0].ScriptNotes".into()),
            EOp::Add("Responses[0].Edits".into()),
            EOp::Set("Responses[0].ResponseData.ResponseNumber".into(), EVal::Val(Val::Int(1))),
            EOp::Set("Responses[0].ResponseData.EmotionValue".into(), EVal::Val(Val::Int(50))),
        ])?;
        self.fix_info_count(topic)?;
        Ok(k)
    }
    /// Число реплик темы Creation Kit хранит в самой теме.
    pub(crate) fn fix_info_count(&mut self, topic: Key) -> Result<()> {
        if self.active.records.contains_key(&topic) {
            let n = self.children(topic).len() as i64;
            self.apply_ops(topic, &[EOp::Set("InfoCount".into(), EVal::Val(Val::Int(n)))])?;
        }
        Ok(())
    }

    /// Сдвинуть реплику на место `to`. Меняются только ссылки «предыдущая реплика».
    pub fn move_info(&mut self, topic: Key, info: Key, to: usize) -> Result<()> {
        let mut v = self.ordered_infos(topic);
        let from = v.iter().position(|k| *k == info).context(t!("реплика не из этой темы"))?;
        let old = v.clone();
        v.remove(from);
        v.insert(to.min(v.len()), info);
        if v == old {
            return Ok(());
        }
        self.txn(tf!("{}: порядок реплик", self.describe(topic)), None, |s| {
            for (i, &k) in v.iter().enumerate() {
                let before = |v: &[Key], i: usize| i.checked_sub(1).map(|i| v[i]);
                let prev = before(&v, i);
                let same_place = before(&old, old.iter().position(|x| *x == k).unwrap()) == prev;
                // Без PNAM место задаёт файл; указывать его явно нужно только тому, у кого сменился сосед.
                let ok = match s.prev_of(k) {
                    Some(p) => p == prev,
                    None => same_place,
                };
                if !ok {
                    s.apply_ops(k, &[EOp::Set("PreviousINFO".into(), EVal::Form(prev))])?;
                }
            }
            ensure!(s.ordered_infos(topic) == v, t!("порядок задать не удалось: часть реплик принадлежит разным плагинам"));
            Ok(())
        })
    }

    // ───── фрагменты ─────

    pub fn fragments(&self, k: Key) -> Result<Vec<Entry>> {
        let p = *self.versions(k).last().context(t!("запись не найдена"))?;
        let r = self.rec(k, p).context(t!("запись не найдена"))?;
        Ok(fragments::read(r.h.sig, &r.subs()?)?.entries)
    }
    /// Скрипт фрагментов записи: уже назначенный или имя для нового.
    pub fn fragment_script(&self, k: Key) -> Result<String> {
        let sig = self.sig_of(k).context(t!("запись не найдена"))?;
        if let Some(e) = self.fragments(k)?.first() {
            return Ok(e.script.clone());
        }
        let p = *self.versions(k).last().unwrap();
        let t = fragments::read(sig, &self.rec(k, p).unwrap().subs()?)?;
        if !t.file.is_empty() {
            return Ok(t.file);
        }
        // Номер мастера — как у записи в активном плагине.
        let form = self.local_or_next(k);
        fragments::script_name(sig, self.active_name().rsplit_once('.').map_or("", |x| x.0), &self.row(k).map(|r| r.edid.to_string()).unwrap_or_default(), form).context(t!("у записей этого типа нет фрагментов"))
    }
    /// Связать место с функцией скрипта. Скрипт добавляется к записи, алиасы квеста — к его свойствам.
    pub fn set_fragment(&mut self, k: Key, slot: Slot, script: &str, func: Option<&str>) -> Result<()> {
        self.txn(tf!("{}: фрагмент скрипта", self.describe(k)), None, |s| s.put_fragment(k, slot, script, func))
    }
    fn put_fragment(&mut self, k: Key, slot: Slot, script: &str, func: Option<&str>) -> Result<()> {
        let s = self;
        let sig = s.ensure_active(k)?.h.sig;
        let has = |s: &Session| -> Result<bool> { Ok(s.decode_winner(k)?.1.nodes.iter().find(|n| n.key == "Scripts").is_some_and(|n| n.children.iter().any(|c| c.key == "Script" && c.label.eq_ignore_ascii_case(script)))) };
        if func.is_some() && !has(s)? {
            s.apply_ops(k, &[EOp::AddScript("Scripts".into(), script.into())])?;
        }
        let r = s.active.records[&k].clone();
        let mut subs = r.subs()?;
        let mut t = fragments::read(sig, &subs)?;
        t.entries.retain(|e| e.slot != slot);
        if let Some(f) = func {
            t.entries.push(Entry { slot, unk: 1, script: script.into(), func: f.into() });
            t.file = script.into();
            t.entries.sort_by_key(|e| e.slot);
        } else if t.entries.is_empty() {
            t.file.clear();
        }
        fragments::write(sig, &mut subs, &t)?;
        s.put(k, Some(r.with_subs(&subs)));
        if sig == *b"QUST" && func.is_some() {
            s.sync_alias_props(k, script)?;
        }
        Ok(())
    }
    /// Включить фрагмент реплики, который записан без флага: сам код в скрипте уже есть.
    pub fn wake_fragment(&mut self, k: Key, lost: Slot, to: Slot) -> Result<()> {
        anyhow::ensure!(matches!((lost, to), (Slot::Lost(_), Slot::Begin | Slot::End)), t!("включить можно только фрагмент без флага"));
        let e = self.fragments(k)?;
        anyhow::ensure!(e.iter().all(|e| e.slot != to), t!("это место уже занято другим фрагментом"));
        let e = e.into_iter().find(|e| e.slot == lost).context(t!("такого фрагмента нет"))?;
        self.txn(tf!("{}: включить фрагмент {}", self.describe(k), e.func), None, |s| {
            s.put_fragment(k, lost, &e.script, None)?;
            s.put_fragment(k, to, &e.script, Some(&e.func))
        })
    }
    /// Правка стадий: фрагменты привязаны к номеру стадии и записи журнала, поэтому следуют за ними.
    pub(crate) fn edit_stages(&mut self, q: Key, ops: &[EOp]) -> Result<()> {
        for op in ops {
            let (path, removed) = match op {
                EOp::Set(p, _) => (p.as_str(), false),
                EOp::Remove(p) => (p.as_str(), true),
                _ => ("", false),
            };
            let old = self.stage_of(q, path);
            self.apply_ops(q, std::slice::from_ref(op))?;
            let Some((num, log)) = old else { continue };
            let new = if removed { None } else { self.stage_of(q, path).map(|x| x.0) };
            if new == Some(num) {
                continue;
            }
            let r = self.active.records[&q].clone();
            let mut subs = r.subs()?;
            let Ok(mut t) = fragments::read(*b"QUST", &subs) else { continue };
            if t.entries.is_empty() {
                continue;
            }
            t.entries.retain_mut(|e| match (&mut e.slot, new, log) {
                (Slot::Stage(s, _), Some(n), _) if *s == num => {
                    *s = n;
                    true
                }
                (Slot::Stage(s, l), None, Some(j)) if *s == num => {
                    let keep = *l != j;
                    *l -= (*l > j) as u32;
                    keep
                }
                (Slot::Stage(s, _), None, None) => *s != num,
                _ => true,
            });
            fragments::write(*b"QUST", &mut subs, &t)?;
            self.put(q, Some(r.with_subs(&subs)));
        }
        Ok(())
    }
    /// Номер стадии и записи журнала, если путь указывает на саму стадию, её номер или запись целиком.
    fn stage_of(&self, q: Key, path: &str) -> Option<(u16, Option<u32>)> {
        let (i, rest) = path.strip_prefix("Stages[")?.split_once(']')?;
        let log = match rest {
            "" | ".StageIndex.StageIndex" => None,
            r => Some(r.strip_prefix(".LogEntries[")?.strip_suffix(']')?.parse().ok()?),
        };
        Some((self.int_at(q, &format!("Stages[{i}].StageIndex.StageIndex"))? as u16, log))
    }

    /// Квест, к которому относится запись.
    pub fn quest_of(&self, k: Key) -> Option<Key> {
        match &self.sig_of(k)? {
            b"QUST" => Some(k),
            b"DIAL" | b"DLBR" => self.form_of(k, "Quest"),
            b"SCEN" => self.form_of(k, "ParentQuest"),
            b"PACK" => self.form_of(k, "OwnerQuest"),
            b"INFO" => self.quest_of(self.parent(k)?.0),
            _ => None,
        }
    }

    /// Завести алиасу место для скриптов. Сами скрипты добавляются как у любой записи.
    pub fn add_alias_scripts(&mut self, q: Key, alias: i64) -> Result<()> {
        self.add_alias_scripts_many(q, &[alias])
    }
    /// То же сразу для нескольких алиасов: один шаг отмены на всех.
    pub fn add_alias_scripts_many(&mut self, q: Key, aliases: &[i64]) -> Result<()> {
        let have = self.aliases(q);
        for a in aliases {
            ensure!(have.iter().any(|x| x.0 == *a), tf!("у квеста нет алиаса с номером {a}"));
        }
        if aliases.is_empty() {
            return Ok(());
        }
        self.txn(tf!("{}: скрипты алиаса", self.describe(q)), None, |s| {
            s.ensure_active(q)?;
            let r = s.active.records[&q].clone();
            let mut subs = r.subs()?;
            if !subs.iter().any(|x| x.sig == *b"VMAD") {
                let at = subs.iter().position(|x| x.sig == *b"EDID").map_or(0, |i| i + 1);
                subs.insert(at, Sub::new(b"VMAD", vec![5, 0, 2, 0, 0, 0]));
            }
            let mut t = fragments::read(*b"QUST", &subs)?;
            for alias in aliases {
                t.add_alias(*alias as i16, r.h.form_id)?;
            }
            fragments::write(*b"QUST", &mut subs, &t)?;
            s.put(q, Some(r.with_subs(&subs)));
            Ok(())
        })
    }

    /// Алиасы квеста: номер, имя, это локация?
    pub fn aliases(&self, q: Key) -> Vec<(i64, String, bool)> {
        let Ok((_, d)) = self.decode_winner(q) else { return vec![] };
        let mut v = vec![];
        for (list, loc) in [("ReferenceAlias", false), ("LocationAlias", true)] {
            for c in tree::find(&d.nodes, list).map(|n| n.children.as_slice()).unwrap_or_default() {
                let get = |k: &str| c.children.iter().find(|x| x.key == k).and_then(|x| x.val());
                if let (Some(Val::Int(i)), Some(Val::Str(n))) = (get("AliasID"), get("AliasName")) {
                    v.push((*i, n.clone(), loc));
                }
            }
        }
        v.sort();
        v
    }
    /// Имена свойств-алиасов, уже записанных в VMAD квеста: номер алиаса → имя свойства.
    pub fn alias_prop_names(&self, q: Key) -> Vec<(i64, String)> {
        let Ok((p, d)) = self.decode_winner(q) else { return vec![] };
        let Some(sc) = d.nodes.iter().find(|n| n.key == "Scripts") else { return vec![] };
        let mut out: Vec<(i64, String)> = vec![];
        for s in sc.children.iter().filter(|c| c.key == "Script") {
            for prop in s.children.iter().filter(|c| c.key == "Property") {
                let get = |k: &str| prop.children.iter().find(|c| c.key == k).and_then(|c| c.val());
                if let (Some(Val::Form(f)), Some(Val::Int(a))) = (get("Form"), get("Alias")) {
                    if *a >= 0 && self.global(p, *f) == Some(q) && !out.iter().any(|(id, _)| *id == *a) {
                        out.push((*a, prop.label.to_string()));
                    }
                }
            }
        }
        out
    }
    /// Свойства `Alias_…` скрипта фрагментов указывают на алиасы квеста.
    fn sync_alias_props(&mut self, q: Key, script: &str) -> Result<()> {
        let existing = self.alias_prop_names(q);
        for (id, name, _) in self.aliases(q) {
            // У переименованного алиаса свойство уже есть под старым именем: второе не нужно.
            if existing.iter().any(|(a, _)| *a == id) {
                continue;
            }
            let (_, d) = self.decode_winner(q)?;
            let all = &d.nodes.iter().find(|n| n.key == "Scripts").context(t!("нет блока скриптов"))?.children;
            let si = all.iter().position(|c| c.key == "Script" && c.label.eq_ignore_ascii_case(script)).context(t!("скрипт не добавлен"))?;
            let prop = format!("Alias_{}", name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>());
            if prop == "Alias_" || all[si].children.iter().any(|p| p.label.eq_ignore_ascii_case(&prop)) {
                continue;
            }
            let path = format!("Scripts.Script[{si}]");
            let at = format!("{path}.Property[{}]", all[si].children.len());
            self.apply_ops(q, &[EOp::AddProp(path, prop, 1), EOp::Set(format!("{at}.Form"), EVal::Form(Some(q))), EOp::Set(format!("{at}.Alias"), EVal::Val(Val::Int(id)))])?;
        }
        Ok(())
    }
    /// Изменения сразу у нескольких алиасов: переименования, удаления, новые копии шаблона.
    /// Возвращает номера добавленных алиасов. Всё — один шаг отмены.
    pub fn alias_group_edit(&mut self, q: Key, what: String, renames: &[(i64, String)], removes: &[i64], adds: &[(i64, String)]) -> Result<Vec<i64>> {
        self.txn(what, None, |s| {
            s.ensure_active(q)?;
            for (id, name) in renames {
                let (_, _, d) = s.decode(q, s.active.idx)?;
                let path = alias_path(&d, *id).with_context(|| tf!("у квеста нет алиаса с номером {id}"))?;
                s.apply_ops(q, &[EOp::Set(format!("{path}.AliasName"), EVal::Val(Val::Str(name.clone())))])?;
            }
            for id in removes {
                let (_, _, d) = s.decode(q, s.active.idx)?;
                let path = alias_path(&d, *id).with_context(|| tf!("у квеста нет алиаса с номером {id}"))?;
                s.apply_ops(q, &[EOp::Remove(path)])?;
            }
            let mut out = Vec::with_capacity(adds.len());
            for (template, name) in adds {
                out.push(clone_alias(s, q, *template, name)?);
            }
            Ok(out)
        })
    }
    /// Новая группа с нуля: первый алиас создаётся обычным образом, остальные — его копии.
    pub fn new_alias_group(&mut self, q: Key, what: String, loc: bool, names: &[String]) -> Result<Vec<i64>> {
        ensure!(!names.is_empty(), t!("группа не может быть пустой"));
        self.txn(what, None, |s| {
            s.ensure_active(q)?;
            let list = if loc { "LocationAlias" } else { "ReferenceAlias" };
            let (_, _, d) = s.decode(q, s.active.idx)?;
            let n = tree::find(&d.nodes, list).map_or(0, |x| x.children.len());
            s.apply_ops(q, &[EOp::Add(list.into()), EOp::Set(format!("{list}[{n}].AliasName"), EVal::Val(Val::Str(names[0].clone())))])?;
            let (_, _, d) = s.decode(q, s.active.idx)?;
            let first = tree::find(&d.nodes, list).and_then(|x| x.children.get(n)).and_then(|c| node_int(c, "AliasID")).context(t!("блок алиаса повреждён"))?;
            let mut out = vec![first];
            for name in &names[1..] {
                out.push(clone_alias(s, q, first, name)?);
            }
            Ok(out)
        })
    }

    // ───── пакеты ИИ ─────

    /// Входные данные шаблона пакета: номер, имя, открытое ли.
    pub fn template_inputs(&self, t: Key) -> Vec<(u8, String, bool)> {
        let Ok((_, d)) = self.decode_winner(t) else { return vec![] };
        let list = tree::find(&d.nodes, "DataInputs").map(|n| n.children.as_slice()).unwrap_or_default();
        list.iter()
            .filter_map(|c| {
                let get = |k: &str| c.children.iter().find(|x| x.key == k).and_then(|x| x.val());
                let Some(Val::Int(i)) = get("Index") else { return None };
                Some((*i as u8, get("Name").and_then(text).unwrap_or_default(), matches!(get("Public"), Some(Val::Int(1)))))
            })
            .collect()
    }
    /// Назначить пакету шаблон и скопировать из него открытые входные данные.
    pub fn apply_template(&mut self, pack: Key, template: Key) -> Result<()> {
        ensure!(self.sig_of(template) == Some(*b"PACK"), t!("шаблоном может быть только пакет"));
        ensure!(self.int_at(template, "PackData.Type") == Some(19), tf!("{} — не шаблон пакета", self.describe(template)));
        ensure!(pack != template, t!("пакет не может быть шаблоном самому себе"));
        self.txn(tf!("{}: шаблон пакета", self.describe(pack)), None, |s| {
            s.ensure_active(pack)?;
            // Копия в нумерации активного плагина; сам шаблон в плагин не попадает.
            let src = *s.versions(template).last().unwrap();
            let t = s.import(template, src)?.subs()?;
            let (values, next) = package_values(&t)?;
            let public: FxHashMap<u8, bool> = s.template_inputs(template).into_iter().map(|x| (x.0, x.2)).collect();
            let keep: Vec<&(Vec<Sub>, u8)> = values.iter().filter(|v| public.get(&v.1).copied().unwrap_or(true)).collect();
            s.apply_ops(pack, &[EOp::Set("PackData.Type".into(), EVal::Val(Val::Int(18))), EOp::Set("Counter.PackageTemplate".into(), EVal::Form(Some(template))), EOp::Set("Counter.DataInputCount".into(), EVal::Val(Val::Int(keep.len() as i64)))])?;
            let r = s.active.records[&pack].clone();
            let mut subs = r.subs()?;
            let at = subs.iter().position(|x| x.sig == *b"PKCU").context(t!("у пакета нет счётчиков"))? + 1;
            // Старые входные данные и дерево процедур заменяются целиком.
            let end = subs[at..].iter().position(|x| matches!(&x.sig, b"POBA" | b"POEA" | b"POCA")).map_or(subs.len(), |i| at + i);
            let mut new: Vec<Sub> = keep.iter().flat_map(|v| v.0.clone()).collect();
            new.extend(keep.iter().map(|v| Sub::new(b"UNAM", vec![v.1])));
            new.push(Sub::new(b"XNAM", vec![next]));
            subs.splice(at..end, new);
            s.put(pack, Some(r.with_subs(&subs)));
            Ok(())
        })
    }

    // ───── менеджер сюжетов ─────

    /// Узлы менеджера сюжетов: родитель → дети по порядку. Корни лежат под ключом `None`.
    pub fn story_tree(&self) -> StoryTree {
        let all: Vec<(Key, Option<Key>, Option<Key>)> = self
            .rows
            .par_iter()
            .filter(|r| r.alive && matches!(&r.sig, b"SMEN" | b"SMBN" | b"SMQN"))
            .map(|r| (r.key, self.form_of(r.key, "ParentNode"), self.form_of(r.key, "PreviousNode")))
            .collect();
        let known: FxHashSet<Key> = all.iter().map(|x| x.0).collect();
        let mut by: FxHashMap<Option<Key>, Vec<(Key, Option<Key>)>> = FxHashMap::default();
        for (k, p, prev) in all {
            by.entry(p.filter(|p| known.contains(p))).or_default().push((k, prev));
        }
        by.into_iter()
            .map(|(p, mut v)| {
                v.sort();
                let mut out: Vec<Key> = vec![];
                while !v.is_empty() {
                    let i = v.iter().position(|(_, p)| p.is_none_or(|p| out.contains(&p) || !v.iter().any(|x| x.0 == p))).unwrap_or(0);
                    let (k, prev) = v.remove(i);
                    let at = prev.and_then(|p| out.iter().position(|x| *x == p)).map_or(out.len(), |i| i + 1);
                    out.insert(at, k);
                }
                (p, out)
            })
            .collect()
    }
    pub fn story_quests(&self, node: Key) -> Vec<Key> {
        let Ok((p, d)) = self.decode_winner(node) else { return vec![] };
        let list = tree::find(&d.nodes, "Quests").map(|n| n.children.as_slice()).unwrap_or_default();
        list.iter().filter_map(|c| c.children.iter().find(|x| x.key == "Quest")).filter_map(|x| if let Some(Val::Form(f)) = x.val() { self.global(p, *f) } else { None }).collect()
    }
    pub fn new_story_node(&mut self, sig: Sig, edid: &str, parent: Key) -> Result<Key> {
        ensure!(matches!(&sig, b"SMBN" | b"SMQN"), t!("создать можно ветку или узел квестов"));
        ensure!(matches!(self.sig_of(parent), Some(s) if s == *b"SMEN" || s == *b"SMBN"), t!("узел добавляется в событие или ветку"));
        self.check_edid(edid)?;
        let last = self.story_tree().get(&Some(parent)).and_then(|v| v.last().copied());
        self.txn(tf!("Создать узел {edid}"), None, |s| {
            let k = s.create_in(sig, edid, None)?;
            s.apply_ops(k, &[EOp::Set("ParentNode".into(), EVal::Form(Some(parent))), EOp::Set("PreviousNode".into(), EVal::Form(last))])?;
            Ok(k)
        })
    }

    // ───── SEQ ─────

    /// Квесты, которые стартуют вместе с игрой: без файла SEQ их диалоги не работают до перезагрузки сохранения.
    pub fn seq_quests(&self) -> Vec<Key> {
        let me = self.active.idx;
        let on = |k: Key, p: u16| self.decode(k, p).ok().and_then(|(_, _, d)| if let Some(Val::Int(f)) = leaf(&d, "General.Flags") { Some(f & START_ENABLED != 0) } else { None }).unwrap_or(false);
        let mut v: Vec<Key> = self
            .active
            .records
            .iter()
            .filter(|(_, r)| r.h.sig == *b"QUST")
            .map(|x| *x.0)
            .filter(|&k| on(k, me))
            .filter(|&k| {
                // Чужой квест нужен в списке, только если флаг включили мы.
                let v = self.versions(k);
                v.len() < 2 || !on(k, v[v.len() - 2])
            })
            .collect();
        v.sort_unstable();
        v
    }
    /// Содержимое SEQ-файла: FormID в нумерации плагина.
    pub fn build_seq(&self) -> Vec<u8> {
        self.seq_quests().into_iter().map(|k| self.active.records[&k].h.form_id).flat_map(|f| f.to_le_bytes()).collect()
    }
}

pub(crate) fn text(v: &Val) -> Option<String> {
    match v {
        Val::Str(s) => Some(s.clone()),
        Val::LStr(_, t) => t.clone(),
        _ => None,
    }
}

fn node_int(n: &tree::Node, key: &str) -> Option<i64> {
    match n.children.iter().find(|c| c.key == key).and_then(|c| c.val()) {
        Some(Val::Int(i)) => Some(*i),
        _ => None,
    }
}

/// Путь алиаса в записи квеста: `ReferenceAlias[2]` или `LocationAlias[0]`.
fn alias_path(d: &Decoded, id: i64) -> Option<String> {
    for list in ["ReferenceAlias", "LocationAlias"] {
        let Some(n) = tree::find(&d.nodes, list) else { continue };
        if let Some(i) = n.children.iter().position(|c| node_int(c, "AliasID") == Some(id)) {
            return Some(format!("{list}[{i}]"));
        }
    }
    None
}

/// Скопировать алиас квеста с новым именем и номером, включая скрипты алиаса из VMAD.
fn clone_alias(s: &mut Session, q: Key, template: i64, name: &str) -> Result<i64> {
    let (_, _, d) = s.decode(q, s.active.idx)?;
    let mut info = None;
    for (list, loc) in [("ReferenceAlias", false), ("LocationAlias", true)] {
        let Some(ln) = tree::find(&d.nodes, list) else { continue };
        if let Some(c) = ln.children.iter().find(|c| node_int(c, "AliasID") == Some(template)) {
            info = Some((loc, ln.loc.sub_end, c.loc.sub, c.loc.sub_end));
            break;
        }
    }
    let (_, insert_at, from, to) = info.with_context(|| tf!("у квеста нет алиаса с номером {template}"))?;
    let r = s.active.records[&q].clone();
    let mut subs = r.subs()?;
    let mut copy = subs[from..to].to_vec();
    let alid = copy.iter_mut().find(|x| x.sig == *b"ALID").context(t!("блок алиаса повреждён"))?;
    let mut raw = name.as_bytes().to_vec();
    raw.push(0);
    alid.data = raw;
    subs.splice(insert_at..insert_at, copy);
    number_alias(&mut subs, insert_at);
    let new_id = u32at(&subs[insert_at].data, 0) as i64;
    ensure!(new_id <= i16::MAX as i64, t!("слишком много алиасов"));
    // Скрипты алиаса привязаны к его номеру — копируем и их.
    let scripts = d.nodes.iter().find(|n| n.key == "Scripts");
    let entries: Vec<&tree::Node> = scripts.map(|sc| {
        sc.children.iter().filter(|c| c.key == "AliasScripts" && node_int(c, "Alias") == Some(template)).collect()
    }).unwrap_or_default();
    if !entries.is_empty() {
        let vm = subs.iter().position(|x| x.sig == *b"VMAD").context(t!("блок алиасов повреждён"))?;
        let data = &mut subs[vm].data;
        // Счётчик блоков AliasScripts стоит перед первым блоком любого алиаса, а не только шаблона.
        let first = scripts.and_then(|sc| sc.children.iter().filter(|c| c.key == "AliasScripts").map(|n| n.loc.off).min()).context(t!("блок алиасов повреждён"))?;
        ensure!(first >= 2 && first <= data.len(), t!("блок алиасов повреждён"));
        let count = u16at(data, first - 2);
        let next = count.checked_add(entries.len() as u16).context(t!("слишком много скриптов алиасов"))?;
        let mut extra = Vec::new();
        for n in &entries {
            let a = n.children.iter().find(|c| c.key == "Alias").context(t!("свойство алиаса в скриптах не распознано"))?;
            let rel = a.loc.off.checked_sub(n.loc.off).filter(|_| a.loc.len == 2 && n.loc.off + n.loc.len <= data.len()).context(t!("свойство алиаса в скриптах не распознано"))?;
            let mut b = data[n.loc.off..n.loc.off + n.loc.len].to_vec();
            b[rel..rel + 2].copy_from_slice(&(new_id as i16).to_le_bytes());
            extra.extend(b);
        }
        data[first - 2..first].copy_from_slice(&next.to_le_bytes());
        data.extend(extra);
    }
    s.put(q, Some(r.with_subs(&subs)));
    Ok(new_id)
}

/// Входные данные пакета: подзаписи каждого значения с его номером и следующий свободный номер.
fn package_values(subs: &[Sub]) -> Result<(Vec<(Vec<Sub>, u8)>, u8)> {
    let at = subs.iter().position(|x| x.sig == *b"PKCU").context(t!("у шаблона нет счётчиков"))? + 1;
    let end = subs[at..].iter().position(|x| x.sig == *b"XNAM").context(t!("у шаблона нет конца входных данных"))? + at;
    let next = subs[end].data.first().copied().unwrap_or(0);
    let mut v: Vec<Vec<Sub>> = vec![];
    let mut idx = vec![];
    for s in &subs[at..end] {
        match &s.sig {
            b"ANAM" => v.push(vec![s.clone()]),
            b"UNAM" => idx.push(s.data.first().copied().unwrap_or(0)),
            _ => match v.last_mut() {
                Some(x) => x.push(s.clone()),
                None => bail!(t!("входные данные шаблона не распознаны")),
            },
        }
    }
    ensure!(v.len() == idx.len(), tf!("у шаблона значений {}, а номеров {}", v.len(), idx.len()));
    Ok((v.into_iter().zip(idx).collect(), next))
}

/// Функции условий, у которых первый параметр — номер алиаса.
const BY_ALIAS: [i64; 10] = [181, 360, 566, 567, 598, 600, 601, 604, 605, 608];

impl Session {
    /// Где используется алиас квеста: условия, действия сцен, цели, пакеты, другие алиасы, свойства скриптов.
    /// `refs` — готовый индекс ссылок; без него не видны записи, которые называют алиас чужого для них квеста.
    pub fn alias_uses(&self, q: Key, id: i64, refs: Option<&Refs>) -> Vec<(Key, String)> {
        let parts = self.quest_parts(q, refs);
        let mut keys: Vec<Key> = parts.topics.iter().flat_map(|t| self.children(*t)).chain(parts.scenes).chain(parts.packages).chain([q]).collect();
        keys.extend(refs.into_iter().flat_map(|r| r.of(q)).map(|x| x.1).chain(self.active_refs(q)));
        keys.sort_unstable();
        keys.dedup();
        keys.into_par_iter().flat_map_iter(|k| {
            let mut out = vec![];
            let Ok((p, d)) = self.decode_winner(k) else { return out.into_iter() };
            // Условия, пакеты и сцены чужих квестов называют свои алиасы, а не наши.
            let own = k == q || self.quest_of(k) == Some(q);
            uses(self, p, &d.nodes, "", q, id, own, &mut |t| out.push((k, t)));
            out.dedup();
            out.into_iter()
        }).collect()
    }
}
#[allow(clippy::too_many_arguments)]
fn uses(s: &Session, p: u16, nodes: &[tree::Node], script: &str, q: Key, id: i64, own: bool, out: &mut dyn FnMut(String)) {
    let int = |n: &tree::Node, k: &str| n.children.iter().find(|c| c.key == k).and_then(|c| if let Some(Val::Int(i)) = c.val() { Some(*i) } else { None });
    let form = |n: &tree::Node, k: &str| n.children.iter().find(|c| c.key == k).and_then(|c| if let Some(Val::Form(f)) = c.val() { s.global(p, *f) } else { None });
    for n in nodes {
        let is = |k: &str| int(n, k) == Some(id);
        match n.key {
            "Condition" if own => {
                let f = int(n, "Function").unwrap_or(-1);
                let def = crate::schema::schema().func(f as u16);
                let name = || def.map_or("?", |d| d.name);
                let by = |i: usize| def.is_some_and(|d| d.aliasable[i]) && int(n, "Op").unwrap_or(0) & 2 != 0;
                if (BY_ALIAS.contains(&f) || by(0)) && is("Param1") || by(1) && is("Param2") { out(tf!("условие {}", name())) }
                if int(n, "RunOn") == Some(5) && is("Param3") { out(tf!("условие {}: проверяется этот алиас", name())) }
            }
            "Property" if form(n, "Form") == Some(q) && is("Alias") => out(tf!("свойство {} скрипта {script}", n.label)),
            "Actors" | "Actions" if own => {
                for (i, a) in n.children.iter().enumerate() {
                    let what = if n.key == "Actors" { t!("актёр сцены").to_string() } else { tf!("действие сцены {}", i + 1) };
                    if int(a, "ActorID") == Some(id) { out(what.clone()) }
                    if int(a, "HeadtrackActorID") == Some(id) { out(tf!("{what}: смотрит на него")) }
                }
            }
            "Target" if own && is("Alias") => out(t!("цель квеста").into()),
            // Место и цель пакета: номер алиаса стоит там же, где в других случаях запись.
            "Location" | "VendorLocation" if own && matches!(int(n, "Type"), Some(8 | 9)) && (is("LocationValue") || is("Location")) => out(t!("место в пакете").into()),
            "Target" if own && int(n, "Type") == Some(4) && is("Target") => out(t!("цель в пакете").into()),
            "ReferenceAlias" | "LocationAlias" if own => {
                for a in &n.children {
                    let name = a.children.iter().find(|c| c.key == "AliasName").and_then(|c| c.val()).and_then(text).unwrap_or_default();
                    let near = |k: &str| int(a, k) == Some(id) || a.children.iter().find(|c| c.key == k).is_some_and(|c| int(c, "Alias") == Some(id));
                    if near("ForceIntoAliasWhenFilled") { out(tf!("алиас {name} передаёт сюда")) }
                    let outer = a.children.iter().any(|c| c.key == "Quest" && matches!(c.val(), Some(Val::Form(f)) if s.global(p, *f).is_some_and(|k| k != q)));
                    if near("Alias") || near("Alias3") || near("Alias4") || near("Alias2") && !outer { out(tf!("алиас {name} заполняется через него")) }
                    uses(s, p, &a.children, script, q, id, own, out);
                }
                continue;
            }
            _ => {}
        }
        let sc = if n.key == "Script" { &n.label } else { script };
        uses(s, p, &n.children, sc, q, id, own, out);
    }
}
