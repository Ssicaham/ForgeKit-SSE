//! Язык интерфейса. Русский текст стоит прямо в исходниках, английский — в `en.txt`.
//!
//! - `t!("…")` — строка, `tf!("… {x}", y)` — строка с подстановками. Перевод обязателен: без него не собирается.
//! - `tr(…)` — для того, что известно только при работе: подписи полей из схемы, таблицы-константы.
pub use fk_lang_macros::{t, tf};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

static ENGLISH: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Russian,
    English,
}
pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}
pub fn lang() -> Lang {
    if english() { Lang::English } else { Lang::Russian }
}
pub fn set(l: Lang) {
    ENGLISH.store(l == Lang::English, Ordering::Relaxed);
}
/// Выбрать готовую строку; вызывается из `t!`.
pub fn pick(ru: &'static str, en: &'static str) -> &'static str {
    if english() { en } else { ru }
}

fn table() -> &'static HashMap<String, &'static str> {
    static T: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    T.get_or_init(|| include_str!("../en.txt").lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('\t')).map(|(a, b)| (plain(a), &*plain(b).leak())).collect())
}
fn plain(s: &str) -> String {
    if s.contains('\\') { s.replace("\\\\", "\u{1}").replace("\\n", "\n").replace("\\t", "\t").replace("\\r", "\r").replace("\\\"", "\"").replace('\u{1}', "\\") } else { s.to_string() }
}
/// Перевод по таблице во время работы. Чего в таблице нет, остаётся как есть.
pub fn tr(s: &'static str) -> &'static str {
    if english() { in_english(s).unwrap_or(s) } else { s }
}
pub fn in_english(s: &str) -> Option<&'static str> {
    table().get(s).copied()
}
/// Подпись из схемы записей. То же слово в окне может значить другое, поэтому сначала ищется строка с `@`.
pub fn label(s: &str) -> Option<&'static str> {
    if !russian(s) { return None }
    in_english(&format!("@{s}")).or_else(|| in_english(s))
}
/// Есть ли в строке русские буквы.
pub fn russian(s: &str) -> bool {
    s.chars().any(|c| matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё'))
}

/// Язык по языку Windows: русский — там, где его обычно читают, иначе английский.
pub fn by_system(locale: &str) -> Lang {
    let l = locale.to_lowercase();
    if ["ru", "uk", "be", "kk"].iter().any(|x| l.starts_with(x)) { Lang::Russian } else { Lang::English }
}
