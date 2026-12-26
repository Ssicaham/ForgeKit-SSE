//! Камера, которая смотрит на модель со стороны. Оси как в игре: X вправо, Y вперёд, Z вверх.
use fk_model::nif::Transform;
use fk_model::scene::{Billboard, Scene};

pub type M4 = [[f32; 4]; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub target: [f32; 3],
    pub distance: f32,
    /// Поворот вокруг вертикали и наклон, в радианах.
    pub yaw: f32,
    pub pitch: f32,
    /// Угол зрения; ноль — без перспективы.
    pub fov: f32,
    /// Размер модели: по нему ставится дальняя граница кадра.
    pub radius: f32,
}
/// Камера такого размера смотрит на мир, а не на отдельную модель: видно до этого расстояния.
pub const FAR: f32 = 300_000.0;

/// Границы вершин на их местах в модели.
pub fn bounds(s: &Scene) -> Option<([f32; 3], [f32; 3])> {
    let mut b: Option<([f32; 3], [f32; 3])> = None;
    for p in s.meshes.iter().flat_map(|m| m.placed()).filter(|p| p.iter().all(|x| x.is_finite())) {
        let (lo, hi) = b.get_or_insert((p, p));
        for i in 0..3 {
            (lo[i], hi[i]) = (lo[i].min(p[i]), hi[i].max(p[i]));
        }
    }
    b
}

impl Camera {
    /// Вся модель в кадре.
    pub fn around(s: &Scene) -> Camera {
        let (lo, hi) = bounds(s).unwrap_or(([-1.0; 3], [1.0; 3]));
        let r = (0..3).map(|i| (hi[i] - lo[i]).powi(2)).sum::<f32>().sqrt() / 2.0;
        let fov = 0.8f32;
        let mut c = Camera { target: std::array::from_fn(|i| (lo[i] + hi[i]) / 2.0), distance: r.max(0.01) / (fov / 2.0).sin(), yaw: 0.6, pitch: 0.35, fov, radius: r.max(0.01) };
        // Потолки и стены комнат видны только изнутри: ищем сторону, с которой есть на что смотреть.
        let faces: Vec<([f32; 3], bool)> = s.meshes.iter().flat_map(|m| {
            let p = m.placed();
            let both = m.material.two_sided() || m.billboard.is_some();
            m.tris.iter().map(|t| {
                let [a, b, c] = t.map(|i| p[i as usize]);
                let (u, w): ([f32; 3], [f32; 3]) = (std::array::from_fn(|i| b[i] - a[i]), std::array::from_fn(|i| c[i] - a[i]));
                ([u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]], both)
            }).collect::<Vec<_>>()
        }).collect();
        let seen = |yaw: f32, pitch: f32| {
            let f = Camera { yaw, pitch, ..c }.forward();
            let (mut on, mut all) = (0.0f64, 1e-12f64);
            for (n, both) in &faces {
                let d = (n[0] * f[0] + n[1] * f[1] + n[2] * f[2]) as f64;
                all += d.abs();
                on += if *both { d.abs() } else { (-d).max(0.0) };
            }
            on / all
        };
        // Существа и одежда смотрят по оси Y: их показываем спереди.
        let (mut yaw, mut back) = (0.6, 0.6 + std::f32::consts::PI);
        if s.meshes.iter().any(|m| !m.bones.is_empty()) {
            (yaw, back) = (std::f32::consts::PI - 0.5, -0.5);
        }
        let views = [(yaw, 0.35), (back, 0.35), (yaw, -0.35), (back, -0.35)].map(|v| (seen(v.0, v.1), v));
        // Обычный предмет замкнут, и у него с любой стороны видна половина.
        let best = views.iter().find(|v| v.0 > 0.3).or(views.iter().max_by(|a, b| a.0.total_cmp(&b.0))).unwrap().1;
        (c.yaw, c.pitch) = best;
        c
    }
    /// Облёт модели.
    pub fn turn(&mut self, yaw: f32, pitch: f32) {
        self.yaw = (self.yaw + yaw) % std::f32::consts::TAU;
        self.pitch = (self.pitch + pitch).clamp(-1.55, 1.55);
    }
    /// Облёт вокруг любой точки: она остаётся на своём месте в кадре.
    pub fn turn_about(&mut self, p: [f32; 3], yaw: f32, pitch: f32) {
        let (r, u, f) = self.axes();
        let v: [f32; 3] = std::array::from_fn(|i| self.target[i] - p[i]);
        let k = [dot(v, r), dot(v, u), dot(v, f)];
        self.turn(yaw, pitch);
        let (r, u, f) = self.axes();
        self.target = std::array::from_fn(|i| p[i] + r[i] * k[0] + u[i] * k[1] + f[i] * k[2]);
    }
    /// Ближе или дальше без предела: вплотную к цели камера едет вперёд вместе с ней.
    pub fn dolly(&mut self, by: f32) {
        const NEAR: f32 = 48.0;
        let new = (self.distance * (-by).exp()).min(120_000.0);
        if new < NEAR {
            let f = self.forward();
            self.target = std::array::from_fn(|i| self.target[i] + f[i] * (NEAR - new).max(8.0));
        }
        self.distance = new.max(NEAR);
    }
    /// Ближе к точке или дальше от неё: она остаётся на своём месте в кадре. Вплотную камера проходит сквозь неё.
    pub fn dolly_to(&mut self, p: [f32; 3], by: f32) {
        let k = (-by).exp();
        let (r, u, f) = self.axes();
        if self.fov <= 0.0 {
            let v: [f32; 3] = std::array::from_fn(|i| p[i] - self.target[i]);
            let (x, y) = (dot(v, r) * (1.0 - k), dot(v, u) * (1.0 - k));
            self.target = std::array::from_fn(|i| self.target[i] + r[i] * x + u[i] * y);
            self.distance = (self.distance * k).clamp(48.0, 120_000.0);
            return;
        }
        let e = self.eye();
        let v: [f32; 3] = std::array::from_fn(|i| p[i] - e[i]);
        let far = dot(v, v).sqrt().max(1e-3);
        // Шаг не становится нулевым у самой стены.
        let step = if by > 0.0 { (far * (1.0 - k)).max(by * 40.0) } else { (far.max(48.0) * (1.0 - k)).max(far - 120_000.0) };
        let e: [f32; 3] = std::array::from_fn(|i| e[i] + v[i] / far * step);
        self.distance = (self.distance - step * dot(v, f) / far).clamp(48.0, 120_000.0);
        self.target = std::array::from_fn(|i| e[i] + f[i] * self.distance);
    }
    /// Сдвиг в долях высоты кадра: точка под указателем остаётся под ним.
    pub fn pan(&mut self, x: f32, y: f32) {
        let k = self.span();
        let (r, u, _) = self.axes();
        self.target = std::array::from_fn(|i| self.target[i] + (u[i] * y - r[i] * x) * k);
    }
    /// Высота кадра в единицах игры на расстоянии цели.
    pub fn span(&self) -> f32 {
        2.0 * self.distance * (if self.fov > 0.0 { self.fov } else { 0.8 } / 2.0).tan()
    }
    /// Камера мира: смотрит на точку, видит далеко.
    pub fn world(target: [f32; 3], distance: f32) -> Camera {
        Camera { target, distance, yaw: 0.6, pitch: 0.5, fov: 1.0, radius: FAR / 8.0 }
    }
    /// Ближняя и дальняя границы кадра.
    fn range(&self) -> (f32, f32) {
        if self.radius >= FAR / 8.0 { (if self.fov > 0.0 { (self.distance * 0.01).clamp(1.0, 10.0) } else { -FAR / 2.0 }, FAR) } else { (self.distance * 0.01, self.distance + self.radius * 8.0) }
    }
    /// Луч из точки кадра (0…1 слева направо и сверху вниз): начало и направление.
    pub fn ray(&self, x: f32, y: f32, aspect: f32) -> ([f32; 3], [f32; 3]) {
        let (r, u, f) = self.axes();
        let (a, b) = ((x * 2.0 - 1.0) * aspect, 1.0 - y * 2.0);
        let e = self.eye();
        if self.fov > 0.0 {
            let k = (self.fov / 2.0).tan();
            (e, unit(std::array::from_fn(|i| f[i] + (r[i] * a + u[i] * b) * k)).unwrap_or(f))
        } else {
            let k = self.span() / 2.0;
            // Без перспективы видно и то, что за спиной камеры.
            (std::array::from_fn(|i| self.target[i] + (r[i] * a + u[i] * b) * k - f[i] * FAR / 2.0), f)
        }
    }
    /// Точка мира → место в кадре (0…1) и глубина; `None` — позади камеры.
    pub fn project(&self, p: [f32; 3], aspect: f32) -> Option<([f32; 2], f32)> {
        let m = self.matrix(aspect);
        let v: [f32; 4] = std::array::from_fn(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3]);
        (v[3] > 1e-3).then(|| ([v[0] / v[3] * 0.5 + 0.5, 0.5 - v[1] / v[3] * 0.5], v[2] / v[3]))
    }
    /// Больше нуля — ближе.
    pub fn zoom(&mut self, by: f32, home: &Camera) {
        self.distance = (self.distance * (-by).exp()).clamp(home.distance * 0.02, home.distance * 6.0);
    }
    /// Та же камера, поставленная в начало координат: шейдеры игры считают места от неё.
    pub fn centered(&self) -> Camera {
        Camera { target: self.forward().map(|x| x * self.distance), ..*self }
    }
    pub fn eye(&self) -> [f32; 3] {
        let d = self.forward();
        std::array::from_fn(|i| self.target[i] - d[i] * self.distance)
    }
    pub fn forward(&self) -> [f32; 3] {
        [self.yaw.sin() * self.pitch.cos(), self.yaw.cos() * self.pitch.cos(), -self.pitch.sin()]
    }
    /// Оси камеры в мире: вправо, вверх, вперёд.
    pub fn axes(&self) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let f = self.forward();
        let x = [self.yaw.cos(), -self.yaw.sin(), 0.0];
        (x, [x[1] * f[2] - x[2] * f[1], x[2] * f[0] - x[0] * f[2], x[0] * f[1] - x[1] * f[0]], f)
    }
    /// Место формы на узле, который поворачивается к камере.
    ///
    /// Какой осью смотрит узел, посчитано по моделям игры: у видов 0–4 плоскости лежат к камере осью +Z, у вида 5 — −Y.
    /// Предположение: виды 0 и 3 («наименьший поворот») ставятся ровно по камере, как 2 и 4.
    pub fn face(&self, b: &Billboard) -> Transform {
        let n = &b.node;
        let own = |i: usize| [n.r[0][i], n.r[1][i], n.r[2][i]];
        let (right, up, f) = self.axes();
        let back = f.map(|x| -x);
        let eye = self.eye();
        let to_eye = unit(std::array::from_fn(|i| eye[i] - n.t[i])).unwrap_or(back);
        // Направление на камеру без составляющей вдоль оси вращения; камера точно на оси — узел остаётся как есть.
        let around = |axis: [f32; 3]| {
            let k = dot(to_eye, axis);
            unit(std::array::from_fn(|i| to_eye[i] - axis[i] * k))
        };
        let (y, z) = match b.mode {
            1 | 9 => (own(1), around(own(1)).unwrap_or(own(2))),
            5 => (around(own(2)).map_or(own(1), |v| v.map(|x| -x)), own(2)),
            3 | 4 => (unit(cross(to_eye, right)).unwrap_or(up), to_eye),
            _ => (up, back),
        };
        let x = cross(y, z);
        Transform { t: n.t, s: n.s, r: std::array::from_fn(|i| [x[i], y[i], z[i]]) }.then(&b.local)
    }
    /// Мир → экран; вектор-столбец справа, глубина 0…1.
    pub fn matrix(&self, aspect: f32) -> M4 {
        let ((x, u, f), e) = (self.axes(), self.eye());
        let dot = |a: [f32; 3]| a[0] * e[0] + a[1] * e[1] + a[2] * e[2];
        let (n, z) = self.range();
        let row = |a: [f32; 3], k: f32, d: f32| [a[0] * k, a[1] * k, a[2] * k, -dot(a) * k + d];
        if self.fov <= 0.0 {
            let (h, q) = (2.0 / self.span(), 1.0 / (z - n));
            return [row(x, h / aspect, 0.0), row(u, h, 0.0), row(f, q, -n * q), [0.0, 0.0, 0.0, 1.0]];
        }
        let h = 1.0 / (self.fov / 2.0).tan();
        let q = z / (z - n);
        [row(x, h / aspect, 0.0), row(u, h, 0.0), row(f, q, -n * q), row(f, 1.0, 0.0)]
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: [f32; 3]) -> Option<[f32; 3]> {
    let l = dot(a, a).sqrt();
    (l > 1e-4).then(|| a.map(|x| x / l))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn target_is_centered_and_axes_are_right() {
        let c = Camera { target: [10.0, -5.0, 3.0], distance: 100.0, yaw: 0.0, pitch: 0.0, fov: 0.8, radius: 20.0 };
        let m = c.matrix(1.5);
        let at = |p: [f32; 3]| { let v: [f32; 4] = std::array::from_fn(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3]); [v[0] / v[3], v[1] / v[3], v[2] / v[3]] };
        let o = at(c.target);
        assert!(o[0].abs() < 1e-5 && o[1].abs() < 1e-5 && (0.0..1.0).contains(&o[2]), "{o:?}");
        assert!(at([11.0, -5.0, 3.0])[0] > 0.0 && at([10.0, -5.0, 4.0])[1] > 0.0 && at([10.0, 0.0, 3.0])[2] > o[2]);
    }
    #[test]
    fn wheel_moves_to_the_point_under_the_cursor() {
        for fov in [1.0, 0.0] {
            let mut c = Camera { fov, ..Camera::world([100.0, 50.0, 0.0], 800.0) };
            let p = [-120.0, 260.0, 40.0];
            let was = c.project(p, 1.5).unwrap().0;
            for by in [0.3, 0.5, -0.4, 0.2] {
                c.dolly_to(p, by);
                let now = c.project(p, 1.5).unwrap().0;
                assert!((0..2).all(|i| (now[i] - was[i]).abs() < 1e-3), "{fov}: {now:?} вместо {was:?}");
            }
            assert!(c.distance < 800.0);
        }
        // Сквозь стену камера проходит, а не застревает перед ней.
        let mut c = Camera { yaw: 0.0, pitch: 0.0, ..Camera::world([0.0, 0.0, 0.0], 100.0) };
        for _ in 0..40 { let e = c.eye(); if e[1] < 0.0 { c.dolly_to([0.0; 3], 0.2) } }
        assert!(c.eye()[1] >= 0.0);
    }
    #[test]
    fn camera_flies_around_the_chosen_point() {
        let mut c = Camera::world([100.0, 50.0, 0.0], 700.0);
        let p = [250.0, -80.0, 40.0];
        let was = c.project(p, 1.5).unwrap().0;
        c.turn_about(p, 0.7, -0.2);
        let now = c.project(p, 1.5).unwrap().0;
        assert!((0..2).all(|i| (was[i] - now[i]).abs() < 1e-3) && c.yaw != 0.6, "{was:?} {now:?}");
        let eye = c.eye();
        (0..60).for_each(|_| c.dolly(0.2));
        let gone = (0..3).map(|i| (c.eye()[i] - eye[i]) * c.forward()[i]).sum::<f32>();
        assert!(gone > 900.0 && c.distance >= 48.0, "камера проходит сквозь цель и летит дальше: {gone}");
    }
    #[test]
    fn rays_and_points_agree() {
        for fov in [1.0, 0.0] {
            let c = Camera { fov, yaw: 2.2, pitch: 0.7, ..Camera::world([5000.0, -3000.0, 200.0], 900.0) };
            for p in [[5100.0, -2900.0, 150.0], [4800.0, -3300.0, 260.0], c.target] {
                let ([x, y], z) = c.project(p, 1.6).unwrap();
                assert!((0.0..1.0).contains(&z), "{z}");
                let (o, d) = c.ray(x, y, 1.6);
                // Расстояние от точки до луча.
                let v: [f32; 3] = std::array::from_fn(|i| p[i] - o[i]);
                let k = dot(v, d);
                let off = (0..3).map(|i| (v[i] - d[i] * k).powi(2)).sum::<f32>().sqrt();
                assert!(k > 0.0 && off < 0.6, "угол {fov}: мимо на {off}");
            }
            // Ближняя точка перекрывает дальнюю.
            let (near, far): ([f32; 3], [f32; 3]) = (std::array::from_fn(|i| c.target[i] - c.forward()[i] * 50.0), std::array::from_fn(|i| c.target[i] + c.forward()[i] * 50.0));
            assert!(c.project(near, 1.0).unwrap().1 < c.project(far, 1.0).unwrap().1);
        }
        let c = Camera::world([0.0; 3], 100.0);
        assert!(c.project(std::array::from_fn(|i| c.eye()[i] - c.forward()[i] * 10.0), 1.0).is_none());
    }
    #[test]
    fn mouse_moves_the_model_with_it() {
        let home = Camera { target: [0.0; 3], distance: 10.0, yaw: 0.4, pitch: 0.2, fov: 0.8, radius: 3.0 };
        let at = |c: &Camera, p: [f32; 3]| { let m = c.matrix(1.0); let v: [f32; 4] = std::array::from_fn(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3]); [v[0] / v[3], v[1] / v[3]] };
        // Четверть высоты вправо и вниз — это половина единицы на экране.
        let mut c = home;
        c.pan(0.25, 0.25);
        let q = at(&c, [0.0; 3]);
        assert!((q[0] - 0.5).abs() < 1e-3 && (q[1] + 0.5).abs() < 1e-3, "{q:?}");
        // Ближняя к камере точка едет за указателем вправо и вниз.
        let near: [f32; 3] = std::array::from_fn(|i| -home.forward()[i] * 2.0);
        let mut c = home;
        c.turn(0.1, 0.1);
        let q = at(&c, near);
        assert!(q[0] > 0.0 && q[1] < 0.0, "{q:?}");
        let mut c = home;
        c.zoom(100.0, &home);
        assert!(c.distance > 0.1 && c.distance < home.distance);
        c.turn(0.0, 100.0);
        assert!(c.matrix(1.0).iter().flatten().all(|x| x.is_finite()));
    }    #[test]
    fn one_sided_wall_is_seen_from_its_face() {
        use fk_model::nif::{Lighting, Verts};
        use fk_model::scene::{Material, Mesh};
        let wall = |up: bool| Scene { meshes: vec![Mesh { name: String::new(), world: Transform::default(), verts: Verts { pos: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], ..Default::default() }, tris: vec![if up { [0, 1, 2] } else { [0, 2, 1] }], material: Material::Lighting { p: Lighting::default(), textures: vec![] }, alpha: None, bones: vec![], parts: vec![], billboard: None, hang: None, at: Default::default() }], notes: vec![], hangs_on: None, grass: false };
        assert!(Camera::around(&wall(true)).pitch > 0.0, "пол виден сверху");
        assert!(Camera::around(&wall(false)).pitch < 0.0, "потолок виден снизу");
    }    #[test]
    fn glows_turn_to_the_camera() {
        // Узел сдвинут и лежит на боку: его «вверх» (Y) — это верх мира.
        let node = Transform { t: [3.0, -2.0, 1.0], s: 2.0, r: [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]] };
        let c = Camera { target: [0.0; 3], distance: 20.0, yaw: 0.9, pitch: 0.4, fov: 0.8, radius: 1.0 };
        let to = |axis: [f32; 3], mode| {
            let t = c.face(&Billboard { node, mode, local: Transform::default() });
            assert_eq!((t.t, t.s), (node.t, node.s));
            // Поворот без зеркала и растяжения.
            let col = |i: usize| [t.r[0][i], t.r[1][i], t.r[2][i]];
            let z = cross(col(0), col(1));
            assert!((0..3).all(|i| (z[i] - col(2)[i]).abs() < 1e-5) && (dot(z, z) - 1.0).abs() < 1e-5, "вид {mode}");
            t.rot(axis)
        };
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4);
        let (_, up, f) = c.axes();
        let eye = c.eye();
        let e = unit(std::array::from_fn(|i| eye[i] - node.t[i])).unwrap();
        for mode in [0, 2] {
            assert!(near(to([0.0, 0.0, 1.0], mode), f.map(|x| -x)) && near(to([0.0, 1.0, 0.0], mode), up));
        }
        for mode in [3, 4] {
            assert!(near(to([0.0, 0.0, 1.0], mode), e));
        }
        // Вращение вокруг своей оси: ось на месте, лицо — к камере настолько, насколько она позволяет.
        let flat = unit([e[0], e[1], 0.0]).unwrap();
        assert!(near(to([0.0, 1.0, 0.0], 1), [0.0, 0.0, 1.0]) && near(to([0.0, 0.0, 1.0], 1), flat));
        let side = unit([e[0], 0.0, e[2]]).unwrap();
        assert!(near(to([0.0, 0.0, 1.0], 5), [0.0, -1.0, 0.0]) && near(to([0.0, -1.0, 0.0], 5), side));
    }    #[test]
    fn light_comes_from_behind_the_viewer() {
        use crate::lighting::Light;
        let base = Camera { target: [0.0; 3], distance: 5.0, yaw: 0.6, pitch: 0.35, fov: 0.8, radius: 1.0 };
        let old = Light::default();
        assert!(Light::behind(&base).dir.iter().zip(old.dir).all(|(a, b)| (a - b).abs() < 1e-6));
        // С любой стороны свет падает на модель одинаково: угол между ним и взглядом не меняется.
        let angle = |c: &Camera| dot(Light::behind(c).dir, c.forward());
        for yaw in [-2.0, 0.0, 1.5, 2.6, 3.7] {
            let c = Camera { yaw, ..base };
            assert!((angle(&c) - angle(&base)).abs() < 1e-5 && angle(&c) < 0.0, "{yaw}");
        }
        assert!(Light::behind(&Camera { pitch: -0.35, ..base }).dir[2] < 0.0, "потолок освещён снизу");
    }
}
