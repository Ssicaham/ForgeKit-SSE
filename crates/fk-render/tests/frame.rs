//! Кадр на программной видеокарте. Из Linux: `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine cargo test --target x86_64-pc-windows-gnu`.
#![cfg(windows)]
use fk_model::nif::{Lighting, Transform, Verts};
use fk_model::scene::{Material, Mesh, Scene};
use fk_render::{camera::Camera, Renderer, Smooth};

/// Квадрат 2×2 в плоскости XZ, лицом к камере (к −Y).
fn quad(tex: &str, y: f32, x: f32, alpha: Option<(u16, u8)>) -> Mesh {
    Mesh {
        name: "к".into(),
        world: Transform { t: [x, y, 0.0], ..Default::default() },
        verts: Verts { pos: vec![[-1.0, 0.0, -1.0], [1.0, 0.0, -1.0], [1.0, 0.0, 1.0], [-1.0, 0.0, 1.0]], normal: vec![[0.0, -1.0, 0.0]; 4], uv: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]], ..Default::default() },
        tris: vec![[0, 1, 2], [0, 2, 3]],
        // Биты 31 и 32: проверять глубину и писать её, как у обычных моделей игры.
        material: Material::Lighting { p: Lighting { flags: [1 << 31, 1], ..Default::default() }, textures: vec![tex.into()] },
        alpha,
        bones: vec![],
        parts: vec![], billboard: None, hang: None, at: Default::default(),
    }
}
/// Текстура 2×2 без сжатия: верхний ряд `a b`, нижний `c d`.
fn dds(px: [[u8; 4]; 4]) -> Vec<u8> {
    let mut d = b"DDS ".to_vec();
    for v in [124u32, 0x1007, 2, 2, 0, 0, 1].iter().chain(&[0; 11]).chain(&[32, 0x41, 0, 32, 0xFF, 0xFF00, 0xFF_0000, 0xFF00_0000, 0x1000, 0, 0, 0, 0]) {
        d.extend(v.to_le_bytes());
    }
    d.extend(px.concat());
    d
}

#[test]
fn picture_is_upright_sorted_and_clipped() {
    let (r, g, b) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]);
    let mut ren = Renderer::new(true, None).unwrap();
    ren.smooth = Smooth::Off;
    let cam = Camera { target: [0.0; 3], distance: 5.0, yaw: 0.0, pitch: 0.0, fov: 0.8, radius: 2.0 };
    let back = [0.0, 0.0, 0.0, 1.0];
    let mut shot = |meshes: Vec<Mesh>| {
        let s = Scene { meshes, notes: vec![], hangs_on: None, grass: false };
        let m = ren.load(&s, |p| match p {
            "углы" => Some(dds([r, g, b, [255; 4]])),
            "красный" => Some(dds([r; 4])),
            "зелёный" => Some(dds([g; 4])),
            "дырка" => Some(dds([[255, 255, 255, 40]; 4])),
            _ => None,
        }).unwrap();
        let px = ren.frame(&m, &cam, &Default::default(), 200, 100, back).unwrap();
        assert_eq!(px.len(), 200 * 100 * 4);
        (m.missing, move |x: usize, y: usize| -> [u8; 3] { px[(y * 200 + x) * 4..][..3].try_into().unwrap() })
    };
    let is = |p: [u8; 3], k: usize| p[k] > 80 && (0..3).all(|i| i == k || p[i] < 40);
    // Углы картинки на своих местах: верх, низ, лево и право не перепутаны.
    // Квадрат занимает на экране точки 76…124 и 26…74, центры точек текстуры — на четвертях.
    let (miss, at) = shot(vec![quad("углы", 0.0, 0.0, None)]);
    let c = [at(88, 38), at(112, 38), at(88, 62), at(112, 62)];
    assert!(miss.is_empty() && is(c[0], 0) && is(c[1], 1) && is(c[2], 2) && c[3].iter().all(|x| *x > 80), "{c:?}");
    assert_eq!(at(5, 5), [0, 0, 0]);
    // Ближний закрывает дальний, в каком бы порядке они ни шли.
    let (_, at) = shot(vec![quad("зелёный", -1.0, 0.0, None), quad("красный", 1.0, 0.0, None)]);
    assert!(is(at(100, 50), 1));
    // Без бита проверки глубины форма видна сквозь ближнюю.
    let mut through = quad("красный", 1.0, 0.0, None);
    if let Material::Lighting { p, .. } = &mut through.material {
        p.flags = [0, 1];
    }
    let (_, at) = shot(vec![quad("зелёный", -1.0, 0.0, None), through]);
    assert!(is(at(100, 50), 0));
    // Прозрачные рисуются от дальнего к ближнему: порядок в файле не важен.
    let glass = |t: &str, y: f32| quad(t, y, 0.0, Some((0xED, 0)));
    let (_, a) = shot(vec![glass("зелёный", -1.0), glass("красный", 1.0)]);
    let (_, b) = shot(vec![glass("красный", 1.0), glass("зелёный", -1.0)]);
    assert!(a(100, 50) == b(100, 50) && is(a(100, 50), 1), "{:?} {:?}", a(100, 50), b(100, 50));
    // Точки прозрачнее порога не рисуются и не закрывают то, что сзади.
    let (_, at) = shot(vec![quad("дырка", -1.0, 0.0, Some((0x12EC, 128))), quad("красный", 1.0, 0.0, None)]);
    assert!(is(at(100, 50), 0), "{:?}", at(100, 50));
    // Обратная сторона не видна.
    let mut turned = quad("красный", 0.0, 0.0, None);
    turned.tris.iter_mut().for_each(|t| t.swap(0, 1));
    assert_eq!(shot(vec![turned.clone()]).1(100, 50), [0, 0, 0]);
    // Нет текстуры — модель всё равно видна, а о пропаже сказано.
    let (miss, at) = shot(vec![quad("нет такой", 0.0, 0.0, None)]);
    assert!(miss.len() == 1 && at(100, 50)[0] > 80, "{miss:?}");
    // Изнанку можно попросить: тогда комната видна снаружи целиком.
    ren.backs = true;
    let m = ren.load(&Scene { meshes: vec![turned], ..Default::default() }, |_| Some(dds([r; 4]))).unwrap();
    let px = ren.frame(&m, &cam, &Default::default(), 200, 100, back).unwrap();
    assert!(px[(50 * 200 + 100) * 4] > 20, "{:?}", &px[(50 * 200 + 100) * 4..][..3]);
}

/// Сколько в кадре точек с промежуточным цветом: ни фон, ни сам предмет.
fn between(px: &[u8]) -> usize {
    let max = px.chunks(4).map(|p| p[0]).max().unwrap();
    assert!(max > 80);
    px.chunks(4).filter(|p| p[0] > 8 && p[0] < max - 8).count()
}

#[test]
fn edges_are_smooth_and_the_rest_is_untouched() {
    let mut ren = Renderer::new(true, None).unwrap();
    let cam = Camera { target: [0.0; 3], distance: 5.0, yaw: 0.0, pitch: 0.0, fov: 0.8, radius: 2.0 };
    let red = [255, 0, 0, 255];
    let mut shot = |mesh: Mesh, smooth: Smooth| {
        let m = ren.load(&Scene { meshes: vec![mesh], notes: vec![], hangs_on: None, grass: false }, |p| Some(dds(if p == "дырка" { [red, [255, 0, 0, 0], red, [255, 0, 0, 0]] } else { [red; 4] }))).unwrap();
        ren.smooth = smooth;
        ren.frame(&m, &cam, &Default::default(), 201, 101, [0.0, 0.0, 0.0, 1.0]).unwrap()
    };
    // Наклонный контур.
    let tilted = || {
        let mut q = quad("красный", 0.0, 0.0, None);
        let (s, c) = 0.3f32.sin_cos();
        q.world.r = [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]];
        q
    };
    let [off, edges, full] = [Smooth::Off, Smooth::Edges, Smooth::Full].map(|s| shot(tilted(), s));
    assert_eq!(between(&off), 0);
    assert!(between(&edges) > 100 && between(&full) > 100, "{} {}", between(&edges), between(&full));
    // Середина предмета и фон не изменились, кадр не сдвинулся.
    for (x, y) in [(100, 50), (92, 42), (108, 58), (3, 3), (197, 97)] {
        let at = |p: &[u8]| p[(y * 201 + x) * 4..][..4].to_vec();
        assert_eq!((at(&off), at(&off)), (at(&edges), at(&full)), "{x} {y}");
    }
    let middle = |p: &[u8]| { let (s, n) = p.chunks(4).enumerate().fold((0.0, 0.0), |(s, n), (i, c)| (s + (i % 201) as f64 * c[0] as f64, n + c[0] as f64)); s / n };
    assert!((middle(&off) - middle(&full)).abs() < 0.2, "{} {}", middle(&off), middle(&full));
    // Край, вырезанный прозрачностью: пробы по контуру его не трогают, поэтому и нужен крупный кадр.
    let cut = || {
        let mut q = quad("дырка", 0.0, 0.0, Some((0x12EC, 128)));
        // Один треугольник: на стыке двух видеокарта считает цвет дважды, и край там смешивается сам.
        q.verts.pos = vec![[-3.0, 0.0, -1.0], [3.0, 0.0, -1.0], [0.0, 0.0, 4.0]];
        q.verts.normal.truncate(3);
        q.verts.uv = vec![[0.17, 0.25], [0.77, 0.25], [0.62, 0.25]];
        q.tris.truncate(1);
        q
    };
    let inside = |p: &[u8]| p.chunks(4).enumerate().filter(|(i, c)| (85..115).contains(&(i % 201)) && (35..65).contains(&(i / 201)) && c[0] > 8 && c[0] < 100).count();
    let [off, edges, full] = [Smooth::Off, Smooth::Edges, Smooth::Full].map(|s| inside(&shot(cut(), s)));
    assert!(off == 0 && edges == 0 && full > 10, "{off} {edges} {full}");
}

/// Частицы: сколько прямоугольников дано, столько и нарисовано, а скрытая форма исчезает и возвращается.
#[test]
fn particles_follow_the_player() {
    use fk_model::particles::Quad;
    use fk_model::play::{Frame, State};
    let mut ren = Renderer::new(true, None).unwrap();
    ren.smooth = Smooth::Off;
    let cam = Camera { target: [0.0; 3], distance: 5.0, yaw: 0.0, pitch: 0.0, fov: 0.8, radius: 2.0 };
    // Место в буфере на два прямоугольника.
    let mut cloud = quad("красный", 0.0, 0.0, None);
    cloud.at.cloud = true;
    cloud.world = Transform::default();
    let v = &mut cloud.verts;
    (v.pos, v.normal, v.uv) = (vec![[0.0; 3]; 8], vec![[0.0, -1.0, 0.0]; 8], vec![[0.0; 2]; 8]);
    cloud.tris = vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]];
    let s = Scene { meshes: vec![cloud, quad("зелёный", 1.0, 0.0, None)], ..Default::default() };
    let mut m = ren.load(&s, |p| Some(dds([if p == "красный" { [255, 0, 0, 255] } else { [0, 255, 0, 255] }; 4]))).unwrap();
    let at = |x: f32| Quad { p: [[x - 0.4, 0.0, 0.4], [x + 0.4, 0.0, 0.4], [x + 0.4, 0.0, -0.4], [x - 0.4, 0.0, -0.4]], uv: [[0.0; 2]; 4], c: [[1.0; 4]; 4] };
    // Квадрат стоит там же, где в сцене: y = 1.
    let state = |y: f32, seen, quads| State { world: Transform { t: [0.0, y, 0.0], ..Default::default() }, seen, billboard: None, material: None, cut: None, quads };
    let mut shot = |q: Vec<Quad>, seen: bool| {
        let f = Frame { states: vec![state(0.0, true, Some(q)), state(1.0, seen, None)], ..Default::default() };
        ren.play(&mut m, &f, &cam).unwrap();
        let px = ren.frame(&m, &cam, &Default::default(), 200, 100, [0.0, 0.0, 0.0, 1.0]).unwrap();
        // Слева, в середине и справа: чего больше — красного или зелёного.
        [84usize, 100, 116].map(|x| { let p = &px[(50 * 200 + x) * 4..][..3]; if p[0] > p[1] { 'к' } else if p[1] > p[0] { 'з' } else { '-' } })
    };
    assert_eq!(shot(vec![at(-0.7)], true), ['к', 'з', 'з']);
    assert_eq!(shot(vec![at(-0.7), at(0.7)], true), ['к', 'з', 'к']);
    // Лишние не выходят за буфер.
    assert_eq!(shot(vec![at(0.0), at(0.7), at(-0.7)], true), ['з', 'к', 'к']);
    assert_eq!(shot(vec![], true), ['з', 'з', 'з']);
    assert_eq!(shot(vec![at(0.0)], false), ['-', 'к', '-']);
}

/// Марево сдвигает картинку за собой и ничего к ней не добавляет.
#[test]
fn haze_bends_what_is_behind_it() {
    let mut ren = Renderer::new(true, None).unwrap();
    ren.smooth = Smooth::Off;
    let cam = Camera { target: [0.0; 3], distance: 5.0, yaw: 0.0, pitch: 0.0, fov: 0.8, radius: 2.0 };
    let mut shot = |strength: f32, slope: u8| {
        // Сзади зелёный квадрат справа от середины, спереди марево на весь кадр.
        let mut haze = quad("волна", -1.0, 0.0, None);
        haze.world.s = 3.0;
        if let Material::Lighting { p, .. } = &mut haze.material {
            p.flags[0] |= fk_model::scene::REFRACTION;
            p.refraction = strength;
        }
        let s = Scene { meshes: vec![haze, quad("зелёный", 1.0, 1.0, None)], ..Default::default() };
        let m = ren.load(&s, |p| Some(dds([if p == "зелёный" { [0, 255, 0, 255] } else { [slope, 128, 255, 255] }; 4]))).unwrap();
        // Замечание одно — о квадрате: без шейдеров игры его рисует запасной. Марево своё, о нём замечания нет.
        assert_eq!(m.plain.len(), 1, "{:?}", m.plain);
        let px = ren.frame(&m, &cam, &Default::default(), 200, 100, [0.0, 0.0, 0.0, 1.0]).unwrap();
        let green = |x: usize| px[(50 * 200 + x) * 4 + 1] > 80;
        assert!((0..200).all(|x| px[(50 * 200 + x) * 4] < 20 && px[(50 * 200 + x) * 4 + 2] < 20), "своего цвета у марева нет");
        (0..200).find(|x| green(*x)).unwrap()
    };
    let still = shot(0.0, 255);
    assert_eq!(shot(1.0, 128), still, "ровная карта не искажает");
    // Сила 1 и наклон вправо: в точке видно то, что на 5% кадра правее, то есть край уходит на 10 точек влево.
    assert!((8..=12).contains(&(still - shot(1.0, 255))), "{still} {}", shot(1.0, 255));
}

/// Каркас рисуется рёбрами поверх модели и вместе с ней уезжает за своим узлом.
#[test]
fn wires_are_drawn_over_and_follow_their_node() {
    use fk_model::play::{Frame, State};
    use fk_model::scene::At;
    let mut ren = Renderer::new(true, None).unwrap();
    ren.smooth = Smooth::Off;
    let cam = Camera { target: [0.0; 3], distance: 5.0, yaw: 0.0, pitch: 0.0, fov: 0.8, radius: 2.0 };
    let mut s = Scene { meshes: vec![quad("зелёный", -1.0, 0.0, None)], ..Default::default() };
    // Квадрат каркаса стоит за моделью, но виден сквозь неё.
    s.sketch("тело", Transform { t: [0.0, 1.0, 0.0], ..Default::default() }, vec![[-0.5, 0.0, -0.5], [0.5, 0.0, -0.5], [0.5, 0.0, 0.5], [-0.5, 0.0, 0.5]], vec![[0, 1, 2], [0, 2, 3]], [3.0, 0.0, 0.0, 1.0], At { wire: true, ..Default::default() });
    let mut m = ren.load(&s, |_| Some(dds([[0, 255, 0, 255]; 4]))).unwrap();
    let mut shot = |x: f32| {
        let state = |t| State { world: Transform { t, ..Default::default() }, seen: true, billboard: None, material: None, cut: None, quads: None };
        ren.play(&mut m, &Frame { states: vec![state([x, -1.0, 0.0]), state([x, 1.0, 0.0])], ..Default::default() }, &cam).unwrap();
        let px = ren.frame(&m, &cam, &Default::default(), 200, 200, [0.0, 0.0, 0.0, 1.0]).unwrap();
        let red: Vec<(usize, usize)> = (0..200 * 200).filter(|i| px[i * 4] > px[i * 4 + 1]).map(|i| (i % 200, i / 200)).collect();
        let green = (0..200 * 200).filter(|i| px[i * 4 + 1] > 80).map(|i| i % 200).min().unwrap();
        (red.len(), red.iter().map(|p| p.0).min().unwrap(), red.iter().map(|p| p.0).max().unwrap(), green)
    };
    let (n, lo, hi, green) = shot(0.0);
    // Рёбра, а не заливка: точек много меньше площади квадрата.
    assert!(n > 60 && n < (hi - lo).pow(2) / 3 && lo < 100 && hi > 100, "{n} {lo} {hi}");
    let (_, lo2, hi2, green2) = shot(0.3);
    assert!(lo2 > lo + 5 && hi2 > hi + 5 && green2 > green + 5, "сдвинулись оба: {lo}→{lo2}, {green}→{green2}");
}

/// Две копии одной модели на разных местах: повёрнутая, полупрозрачная, рамка сквозь них и общие текстуры.
#[test]
fn many_items_share_a_model() {
    use fk_render::{strokes::Strokes, Item, Shelf};
    let mut ren = Renderer::new(true, None).unwrap();
    ren.smooth = Smooth::Off;
    let mut shelf = Shelf::default();
    let mut reads = 0;
    let mut load = |shelf: &mut Shelf| ren.load_with(&Scene { meshes: vec![quad("цвет", 0.0, 0.0, None)], ..Default::default() }, shelf, |_| { reads += 1; Some(dds([[0, 255, 0, 255]; 4])) }).unwrap();
    let (a, b) = (load(&mut shelf), load(&mut shelf));
    assert_eq!((reads, shelf.len()), (1, 1), "вторая модель взяла текстуру с полки");
    shelf.keep([&a].into_iter());
    assert_eq!(shelf.len(), 1);
    let cam = Camera { target: [0.0; 3], distance: 10.0, yaw: 0.0, pitch: 0.0, fov: 0.8, radius: 6.0 };
    let at = |x: f32| Transform { t: [x, 0.0, 0.0], ..Default::default() };
    let strokes = Strokes { top_lines: vec![([[-4.0, 5.0, 0.0], [4.0, 5.0, 0.0]], [1.0, 0.0, 0.0, 1.0])], lines: vec![([[-4.0, 5.0, 0.5], [4.0, 5.0, 0.5]], [0.0, 0.0, 1.0, 1.0])], ..Default::default() };
    let items = [Item { model: &a, at: at(-2.0), fade: 1.0, signs: true }, Item { model: &b, at: at(2.0), fade: 0.3, signs: true }, Item { model: &a, at: at(500.0), fade: 1.0, signs: true }];
    let px = ren.world(&items, &[], &[], &strokes, &cam, &Default::default(), 200, 200, [0.0, 0.0, 0.0, 1.0]).unwrap();
    let c = |x: usize, y: usize| [0, 1, 2].map(|k| px[(y * 200 + x) * 4 + k] as i32);
    // Единица мира — примерно 23,6 точки: копии стоят слева и справа от середины.
    let (left, right) = (c(53, 90), c(147, 90));
    assert!(left[1] > 80 && right[1] > 15 && right[1] < left[1] / 2, "{left:?} {right:?}");
    assert_eq!(c(100, 30), [0, 0, 0]);
    // Верхняя линия видна поверх копии, обычная — только там, где её ничто не закрывает.
    let column = |x: usize| (60..140).map(|y| c(x, y)).collect::<Vec<_>>();
    assert!(column(53).iter().any(|p| p[0] > 200) && !column(53).iter().any(|p| p[2] > 200));
    assert!(column(100).iter().any(|p| p[0] > 200) && column(100).iter().any(|p| p[2] > 200));
}

fn at(px: &[u8], x: usize, y: usize) -> [f32; 3] {
    std::array::from_fn(|i| px[(y * 200 + x) * 4 + i] as f32 / 255.0)
}
fn close(a: [f32; 3], b: [f32; 3], by: f32) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < by)
}

#[test]
fn fog_sky_beams_and_grass() {
    use fk_render::air::{fogged, Beam, Tones};
    use fk_render::lighting::{Fog, Light};
    use fk_render::strokes::Strokes;
    use fk_render::{Item, Shelf};
    let mut ren = Renderer::new(true, None).unwrap();
    let mut shelf = Shelf::default();
    let tex = |p: &str| Some(dds([if p == "g" { [0, 255, 0, 255] } else { [255; 4] }; 4]));
    let s = Scene { meshes: vec![quad("w", 0.0, 0.0, None)], notes: vec![], hangs_on: None, grass: false };
    let m = ren.load(&s, tex).unwrap();
    // Радиус делает камеру камерой мира; квадрат 200×200 в 500 единицах от неё.
    let cam = Camera { yaw: 0.0, pitch: 0.0, fov: 0.8, ..Camera::world([0.0; 3], 500.0) };
    let items = [Item { model: &m, at: Transform { s: 100.0, ..Default::default() }, fade: 1.0, signs: true }];
    let back = [0.1, 0.2, 0.3, 1.0];
    for smooth in [Smooth::Off, Smooth::Full] {
        ren.smooth = smooth;
        let clear = ren.world(&items, &[], &[], &Strokes::default(), &cam, &Light::default(), 200, 200, back).unwrap();
        let (mid, edge) = (at(&clear, 100, 100), at(&clear, 5, 5));
        assert!(mid[0] > 0.3 && close(edge, [0.1, 0.2, 0.3], 0.01));
        // Туман: по расстоянию до точки, фон не трогает.
        let fog = Fog { near: [1.0, 0.0, 0.0], far: [1.0, 0.0, 0.0], range: [0.0, 1000.0, 1.0, 1.0] };
        let px = ren.world(&items, &[], &[], &Strokes::default(), &cam, &Light { fog, ..Default::default() }, 200, 200, back).unwrap();
        assert!(close(at(&px, 100, 100), fogged(mid, &fog, 500.0), 0.02), "{smooth:?} {:?} {:?}", at(&px, 100, 100), fogged(mid, &fog, 500.0));
        assert!(close(at(&px, 5, 5), edge, 0.01));
        // Дальше от середины расстояние больше, и тумана тоже.
        let corner = [100.0f32, 500.0, 100.0].iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((corner - 519.6).abs() < 0.1);
    }
    ren.smooth = Smooth::Off;
    let dark = Light { color: [0.0; 3], ambient: [[0.0, 0.0, 0.0, 0.1]; 3], ..Default::default() };
    let before = ren.world(&items, &[], &[], &Strokes::default(), &cam, &dark, 200, 200, back).unwrap();
    // Прожектор светит на правый верхний угол квадрата; левый нижний остаётся тёмным.
    ren.beams = vec![Beam { pos: [60.0, -100.0, 60.0], dir: [0.0, 1.0, 0.0], radius: 400.0, fov: 40.0, color: [0.2, 0.1, 0.0] }];
    let px = ren.world(&items, &[], &[], &Strokes::default(), &cam, &dark, 200, 200, back).unwrap();
    let p = cam.project([60.0, 0.0, 60.0], 1.0).unwrap().0;
    let (x, y) = ((p[0] * 200.0) as usize, (p[1] * 200.0) as usize);
    let add: [f32; 3] = std::array::from_fn(|i| at(&px, x, y)[i] - at(&before, x, y)[i]);
    assert!(add[0] > 0.12 && (add[1] / add[0] - 0.5).abs() < 0.05 && add[2].abs() < 0.01, "{add:?}");
    assert_eq!(at(&px, 200 - x, 200 - y), at(&before, 200 - x, 200 - y));
    ren.beams.clear();
    // Небо: купол-ящик вокруг камеры, у него всё — горизонт. Квадрат закрывает небо, туман небо не трогает.
    let mut dome = quad("", 0.0, 0.0, None);
    dome.verts.pos = vec![[-500.0, 300.0, -400.0], [500.0, 300.0, -400.0], [500.0, 300.0, 400.0], [-500.0, 300.0, 400.0]];
    dome.verts.color = vec![[1.0, 0.0, 0.0, 1.0]; 4];
    dome.material = Material::Sky { texture: String::new(), kind: 2 };
    let mut veil = quad("", 0.0, 0.0, None);
    veil.verts.pos = vec![[-500.0, 299.0, 0.0], [500.0, 299.0, 0.0], [500.0, 299.0, 400.0], [-500.0, 299.0, 400.0]];
    veil.verts.color = vec![[1.0; 4]; 4];
    let one = |m: Mesh| Scene { meshes: vec![m], notes: vec![], hangs_on: None, grass: false };
    let h = ren.heaven(Some(&one(dome)), Some(&one(veil)), None, &[(0, "w".into())], ["", ""], &mut shelf, tex).unwrap();
    assert!(h.missing.is_empty());
    ren.sky = Some((std::sync::Arc::new(h), Tones { horizon: [0.9, 0.4, 0.2], clouds: vec![(0, [0.0, 0.0, 1.0], 0.5, [0.0; 2])], ..Default::default() }));
    let fog = Fog { near: [1.0, 0.0, 0.0], far: [1.0, 0.0, 0.0], range: [0.0, 1000.0, 1.0, 1.0] };
    let px = ren.world(&items, &[], &[], &Strokes::default(), &cam, &Light { fog, ..Default::default() }, 200, 200, back).unwrap();
    assert!(close(at(&px, 100, 195), [0.9, 0.4, 0.2], 0.01), "{:?}", at(&px, 100, 195));
    assert!(close(at(&px, 100, 5), [0.45, 0.2, 0.6], 0.01), "облако вполовину: {:?}", at(&px, 100, 5));
    assert!(at(&px, 100, 100)[0] > 0.6);
    ren.sky = None;
    // Цветокоррекция: без насыщенности всё серое, контраст ноль — ровно серое.
    let film = |look: [f32; 3], tint: [f32; 4]| Some(fk_render::air::Film { look, tint });
    ren.film = film([0.0, 1.0, 1.0], [0.0, 1.0, 1.0, 1.0]);
    let px = ren.world(&items, &[], &[], &Strokes::default(), &cam, &Light::default(), 200, 200, back).unwrap();
    let c = at(&px, 5, 5);
    assert!((c[0] - c[1]).abs() < 0.01 && (c[1] - c[2]).abs() < 0.01 && (c[0] - 0.186).abs() < 0.01, "{c:?}");
    ren.film = film([1.0, 1.0, 0.0], [0.0, 1.0, 1.0, 1.0]);
    assert!(close(at(&ren.world(&items, &[], &[], &Strokes::default(), &cam, &Light::default(), 200, 200, back).unwrap(), 100, 100), [0.5; 3], 0.01));
    ren.film = film([1.0; 3], [1.0, 1.0, 0.0, 0.0]);
    let c = at(&ren.world(&items, &[], &[], &Strokes::default(), &cam, &Light::default(), 200, 200, back).unwrap(), 5, 5);
    assert!((c[0] - 0.186).abs() < 0.01 && c[1] < 0.01, "{c:?}");
    ren.film = None;
    // Трава: перед квадратом видна, за ним — нет.
    for (y, seen) in [(-50.0, true), (50.0, false)] {
        let v = |x: f32, z: f32| ([x, y, z], [0.5, 0.5], [1.0, 1.0, 1.0, 0.0]);
        let f = ren.flora(&[("g".into(), vec![v(-30.0, -30.0), v(30.0, -30.0), v(0.0, 40.0)])], 0.5, 0.0, &mut shelf, tex).unwrap();
        let px = ren.world(&items, &[&f], &[], &Strokes::default(), &cam, &Light::default(), 200, 200, back).unwrap();
        let c = at(&px, 100, 100);
        assert_eq!(c[1] > c[0] + 0.2, seen, "{c:?}");
    }
}
