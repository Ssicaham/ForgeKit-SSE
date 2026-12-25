fn main() {
    let (mut ok, mut bad) = (0, 0);
    for f in std::env::args().skip(1) {
        let s = fk_core::strings::decode(&std::fs::read(&f).unwrap());
        let (r, e) = fk_core::papyrus_ast::parse(&s);
        if r.is_some() && e.is_empty() { ok += 1 } else { bad += 1; if bad < 25 { println!("{f}:{:?}", e.first().map(|d| (d.line, d.col, &d.msg))) } }
    }
    println!("разобрано {ok}, с ошибками {bad}");
}
