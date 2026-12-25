//! Сходится ли разбор анимаций: `anims <папка>`. Печатает только числа.
use fk_model::hkx::Hkx;
use std::collections::BTreeMap;
fn main() {
    let mut dirs = vec![std::path::PathBuf::from(std::env::args().nth(1).unwrap())];
    let (mut files, mut clips, mut tracks, mut skeletons, mut poses, mut jump, mut long) = (0, 0, 0, 0, 0usize, 0usize, 0usize);
    let mut bad: BTreeMap<String, (usize, String)> = BTreeMap::new();
    while let Some(d) = dirs.pop() {
        for p in std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()) {
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("hkx")) {
                files += 1;
                match Hkx::read(&std::fs::read(&p).unwrap()) {
                    Ok(h) => {
                        skeletons += h.skeletons.len();
                        for c in &h.clips {
                            clips += 1;
                            tracks += c.bones.len();
                            let step = c.duration / (c.frames.max(2) - 1) as f32;
                            let mut old: Option<Vec<fk_model::hkx::Pose>> = None;
                            for f in 0..c.frames {
                                let now = c.at(f as f32 * step);
                                if let Some(o) = &old {
                                    for (a, b) in o.iter().zip(&now) {
                                        poses += 1;
                                        // Соседние кадры не должны расходиться больше чем на четверть оборота.
                                        jump += (a.q.iter().zip(b.q).map(|(x, y)| x * y).sum::<f32>().abs() < 0.92) as usize;
                                        long += b.t.iter().any(|x| !x.is_finite() || x.abs() > 1e5) as usize;
                                    }
                                }
                                old = Some(now);
                            }
                        }
                    }
                    Err(e) => bad.entry(format!("{e:#}").chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect()).or_insert((0, format!("{e:#}"))).0 += 1,
                }
            }
        }
    }
    println!("файлов {files}, движений {clips}, дорожек {tracks}, скелетов {skeletons}; поз {poses}, рывков {jump}, странных мест {long}");
    bad.iter().for_each(|(k, (n, e))| println!("{n} × {k}  напр. {e}"));
}
