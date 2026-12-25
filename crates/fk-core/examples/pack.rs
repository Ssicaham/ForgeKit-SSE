//! Упаковать папку в архив: `cargo run --example pack -- <папка> <архив.bsa> [0 — без сжатия]`.
use fk_core::bsa::{write, From};
fn walk(d: &std::path::Path, base: &std::path::Path, v: &mut Vec<(String, From)>) {
    for e in std::fs::read_dir(d).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() { walk(&p, base, v) } else { v.push((p.strip_prefix(base).unwrap().to_string_lossy().replace('/', "\\"), From::File(p))) }
    }
}
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (dir, mut v) = (std::path::PathBuf::from(&a[0]), vec![]);
    walk(&dir, &dir, &mut v);
    println!("{:?}", write(a[1].as_ref(), &v, a.get(2).is_none_or(|x| x != "0"), &|_| true));
}
