//! Список свойств скриптов в одну строку: имя|свойство:тип|…
fn main() {
    for f in std::env::args().skip(1) {
        if let Ok(s) = std::fs::read(&f).map_err(Into::into).and_then(|b| fk_core::pex::parse(&b)) {
            println!("{}|{}", s.name, s.props.iter().map(|p| format!("{}:{}", p.name, p.ty)).collect::<Vec<_>>().join("|"));
        }
    }
}
