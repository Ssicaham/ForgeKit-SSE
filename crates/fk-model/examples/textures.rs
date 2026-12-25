//! Все ли текстуры папки читаются: `textures <папка>`.
fn main() {
    let mut dirs = vec![std::path::PathBuf::from(std::env::args().nth(1).unwrap())];
    let (mut n, mut bytes, mut bad, mut cut) = (0, 0usize, vec![], 0);
    while let Some(d) = dirs.pop() {
        for p in std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()) {
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dds")) {
                n += 1;
                let b = std::fs::read(&p).unwrap();
                match fk_model::dds::Texture::read(&b) {
                    Ok(t) => {
                        bytes += t.levels().iter().map(|x| x.3.len()).sum::<usize>();
                        cut += (t.mips < u32::from_le_bytes(b[28..32].try_into().unwrap()) as usize) as usize;
                    }
                    Err(e) => bad.push(format!("{e:#}  {}", p.display())),
                }
            }
        }
    }
    println!("текстур {n}, байт картинок {bytes}, уровней меньше обещанного у {cut}, не читается {}", bad.len());
    bad.iter().take(10).for_each(|b| println!("  {b}"));
}
