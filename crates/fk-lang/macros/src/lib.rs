//! `t!("строка")` и `tf!("строка {x}", y)`: русский текст остаётся в исходнике, английский берётся из `en.txt`.
//! Нет перевода — программа не соберётся; подстановки в обоих текстах проверяет сам компилятор.
use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};
use std::collections::HashMap;
use std::sync::OnceLock;

const TABLE: &str = include_str!("../../en.txt");

/// Строка таблицы: русский текст, табуляция, перевод. Переводы строк и кавычки записаны как в исходнике.
fn table() -> &'static HashMap<String, String> {
    static T: OnceLock<HashMap<String, String>> = OnceLock::new();
    T.get_or_init(|| TABLE.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('\t')).map(|(a, b)| (plain(a), plain(b))).collect())
}
fn plain(s: &str) -> String {
    let (mut o, mut it) = (String::with_capacity(s.len()), s.chars());
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some('n') => o.push('\n'),
                Some('t') => o.push('\t'),
                Some('r') => o.push('\r'),
                Some(c) => o.push(c),
                None => {}
            },
            c => o.push(c),
        }
    }
    o
}
/// Содержимое литерала исходника. Перенос строки после `\` съедает отступ.
fn value(l: &str) -> Option<String> {
    if let Some(r) = l.strip_prefix('r') {
        let n = r.chars().take_while(|c| *c == '#').count();
        return Some(r.get(n + 1..r.len() - n - 1)?.to_string());
    }
    let b = l.strip_prefix('"')?.strip_suffix('"')?;
    let mut o = String::new();
    let mut it = b.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' { o.push(c); continue }
        match it.next()? {
            'n' => o.push('\n'),
            't' => o.push('\t'),
            'r' => o.push('\r'),
            '0' => o.push('\0'),
            '\n' => while it.peek().is_some_and(|c| c.is_whitespace()) { it.next(); },
            'u' => {
                it.next();
                let h: String = it.by_ref().take_while(|c| *c != '}').collect();
                o.push(char::from_u32(u32::from_str_radix(&h, 16).ok()?)?);
            }
            c => o.push(c),
        }
    }
    Some(o)
}
fn fail(span: Span, t: &str) -> TokenStream {
    let mut l = Literal::string(t);
    l.set_span(span);
    let at = |mut t: TokenTree| { t.set_span(span); t };
    [at(Ident::new("compile_error", span).into()), at(Punct::new('!', Spacing::Alone).into()), at(Group::new(Delimiter::Brace, TokenTree::from(l).into()).into())].into_iter().collect()
}
fn path(names: &[&str]) -> Vec<TokenTree> {
    names.iter().flat_map(|n| [Punct::new(':', Spacing::Joint).into(), Punct::new(':', Spacing::Alone).into(), TokenTree::from(Ident::new(n, Span::call_site()))]).collect()
}
fn both(input: &TokenStream) -> Result<(Literal, Literal, TokenStream), TokenStream> {
    let mut it = input.clone().into_iter();
    let first = it.next();
    // Литерал, пришедший из другого макроса, бывает обёрнут в невидимую группу.
    let lit = match first {
        Some(TokenTree::Literal(l)) => l,
        Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::None => match g.stream().into_iter().next() { Some(TokenTree::Literal(l)) => l, _ => return Err(fail(Span::call_site(), "ожидалась строка")) },
        _ => return Err(fail(Span::call_site(), "ожидалась строка")),
    };
    let Some(ru) = value(&lit.to_string()) else { return Err(fail(lit.span(), "строка не разобрана")) };
    let en = match table().get(&ru) {
        Some(e) => e.clone(),
        None if !ru.chars().any(|c| ('а'..='я').contains(&c) || ('А'..='Я').contains(&c) || c == 'ё' || c == 'Ё') => ru.clone(),
        None => return Err(fail(lit.span(), &format!("нет перевода в crates/fk-lang/en.txt: {ru}"))),
    };
    let make = |t: &str| { let mut l = Literal::string(t); l.set_span(lit.span()); l };
    Ok((make(&ru), make(&en), it.collect()))
}

/// Готовая строка на языке интерфейса.
#[proc_macro]
pub fn t(input: TokenStream) -> TokenStream {
    let (ru, en, rest) = match both(&input) { Ok(x) => x, Err(e) => return e };
    if !rest.is_empty() { return fail(ru.span(), "для подстановок есть tf!") }
    let args: TokenStream = [ru.into(), Punct::new(',', Spacing::Alone).into(), TokenTree::from(en)].into_iter().collect();
    path(&["fk_lang", "pick"]).into_iter().chain([Group::new(Delimiter::Parenthesis, args).into()]).collect()
}
/// То же, что `format!`, на языке интерфейса.
#[proc_macro]
pub fn tf(input: TokenStream) -> TokenStream {
    let (ru, en, rest) = match both(&input) { Ok(x) => x, Err(e) => return e };
    let call = |l: Literal| -> TokenStream {
        let args: TokenStream = TokenStream::from(TokenTree::from(l)).into_iter().chain(rest.clone()).collect();
        path(&["std", "format"]).into_iter().chain([Punct::new('!', Spacing::Alone).into(), Group::new(Delimiter::Parenthesis, args).into()]).collect()
    };
    let block = |s: TokenStream| TokenTree::from(Group::new(Delimiter::Brace, s));
    let word = |w: &str| TokenTree::from(Ident::new(w, Span::call_site()));
    let ask: Vec<TokenTree> = path(&["fk_lang", "english"]).into_iter().chain([Group::new(Delimiter::Parenthesis, TokenStream::new()).into()]).collect();
    // Скобки вокруг: выражение можно ставить куда угодно, даже перед точкой.
    let all: TokenStream = [word("if")].into_iter().chain(ask).chain([block(call(en)), word("else"), block(call(ru))]).collect();
    TokenTree::from(Group::new(Delimiter::Parenthesis, all)).into()
}
