use super::*;
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Plane,
    Cube,
    Circle,
    Sphere,
    Ico,
    Cylinder,
    Cone,
    Torus,
}
use Shape::*;

impl Shape {
    pub const ALL: [Self; 8] = [Plane, Cube, Circle, Sphere, Ico, Cylinder, Cone, Torus];
    pub fn label(self) -> &'static str {
        match self {
            Plane => "Плоскость",
            Cube => "Куб",
            Circle => "Круг",
            Sphere => "UV-сфера",
            Ico => "Икосфера",
            Cylinder => "Цилиндр",
            Cone => "Конус",
            Torus => "Тор",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    Polygon,
    Fan,
    Open,
}

#[derive(Clone, Copy)]
pub struct Settings {
    pub shape: Shape,
    pub size: Vec3,
    pub radius: f32,
    pub top: f32,
    pub segments: u32,
    pub rings: u32,
    pub subdivisions: u32,
    pub tube: f32,
    pub cap: Cap,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            shape: Cube,
            size: Vec3::splat(2.),
            radius: 1.,
            top: 0.,
            segments: 32,
            rings: 16,
            subdivisions: 2,
            tube: 0.25,
            cap: Cap::Polygon,
        }
    }
}

impl Settings {
    pub fn build(self, name: &str) -> Result<Model> {
        let valid = |v: f32| (0.0001..=10000.).contains(&v);
        ensure!(
            self.size.to_array().into_iter().all(valid)
                && valid(self.radius)
                && valid(self.tube)
                && (0.0..=10000.).contains(&self.top),
            "Проверьте размеры примитива"
        );
        ensure!(
            (3..=256).contains(&self.segments)
                && (2..=256).contains(&self.rings)
                && (1..=5).contains(&self.subdivisions),
            "Недопустимое число сегментов"
        );
        let mut part = Part::new(name);
        let radius = self.radius;
        match self.shape {
            Plane | Cube => {
                let half = self.size * 0.5;
                for n in [Vec3::Y, -Vec3::Y, Vec3::X, -Vec3::X, Vec3::Z, -Vec3::Z] {
                    let a = if n.x == 0. { Vec3::X } else { Vec3::Y };
                    let b = n.cross(a);
                    let c = if self.shape == Plane { Vec3::ZERO } else { n };
                    grid(&mut part, 1, 1, |u, v| {
                        ((c + a * (u * 2. - 1.) + b * (v * 2. - 1.)) * half, n)
                    });
                    if self.shape == Plane {
                        break;
                    }
                }
            }
            Circle => cap(&mut part, self.segments, radius, 0., Vec3::Z, Cap::Polygon),
            Ico => icosphere(&mut part, radius, self.subdivisions - 1),
            Cylinder | Cone => {
                let h = self.size.y;
                let top = if self.shape == Cylinder {
                    radius
                } else {
                    self.top
                };
                grid(&mut part, self.segments, 1, |u, v| {
                    let (s, c) = (TAU * u).sin_cos();
                    let dir = Vec3::new(c, 0., s);
                    (
                        dir * (radius * (1. - v) + top * v) + Vec3::Y * (v - 0.5) * h,
                        (dir * h + Vec3::Y * (radius - top)).normalize(),
                    )
                });
                if self.cap != Cap::Open {
                    cap(
                        &mut part,
                        self.segments,
                        radius,
                        -h * 0.5,
                        -Vec3::Y,
                        self.cap,
                    );
                    if top > 0. {
                        cap(&mut part, self.segments, top, h * 0.5, Vec3::Y, self.cap);
                    }
                }
            }
            Sphere => grid(&mut part, self.segments, self.rings, |u, v| {
                let (s, c) = (TAU * u).sin_cos();
                let (sin, cos) = (PI * (v - 0.5)).sin_cos();
                let normal = if v == 0. || v == 1. {
                    Vec3::Y * sin
                } else {
                    Vec3::new(c * cos, sin, s * cos)
                };
                (normal * radius, normal)
            }),
            Torus => {
                ensure!(
                    self.rings >= 3 && self.tube < radius,
                    "Малый радиус должен быть меньше большого"
                );
                grid(&mut part, self.segments, self.rings, |u, v| {
                    let (s, c) = (TAU * u).sin_cos();
                    let (t, r) = (TAU * v).sin_cos();
                    let dir = Vec3::new(c, 0., s);
                    let normal = dir * r + Vec3::Y * t;
                    (dir * radius + normal * self.tube, normal)
                });
            }
        }
        Ok(Model {
            parts: vec![part],
            ..Default::default()
        })
    }
}

fn grid(part: &mut Part, cols: u32, rows: u32, sample: impl Fn(f32, f32) -> (Vec3, Vec3)) {
    for y in 0..=rows {
        for x in 0..=cols {
            let uv = Vec2::new(x as f32 / cols as f32, y as f32 / rows as f32);
            let (point, normal) = sample(uv.x, uv.y);
            let i = part.vertex(point, normal, Vec2::new(uv.x, 1. - uv.y));
            if x > 0 && y > 0 {
                let a = i - cols - 2;
                part.face(a, a + 1, i);
                part.face(a, i, i - 1);
            }
        }
    }
}

fn cap(part: &mut Part, n: u32, radius: f32, height: f32, normal: Vec3, style: Cap) {
    let offset = Vec3::Y * height;
    let start = part.vertices.len() as u32;
    for i in 0..n {
        let (s, c) = (TAU * i as f32 / n as f32).sin_cos();
        let dir = Vec3::X * c
            + if normal.z != 0. {
                Vec3::Y * s
            } else {
                Vec3::Z * s
            };
        part.vertex(
            offset + dir * radius,
            normal,
            Vec2::new(c, -s) * 0.5 + Vec2::splat(0.5),
        );
    }
    if style == Cap::Fan {
        let center = part.vertex(offset, normal, Vec2::splat(0.5));
        for i in 0..n {
            part.face(center, start + i, start + (i + 1) % n);
        }
    } else {
        for i in 1..n - 1 {
            part.face(start, start + i, start + i + 1);
        }
    }
}

fn icosphere(part: &mut Part, radius: f32, level: u32) {
    fn triangle(p: &mut Part, r: f32, [a, b, c]: [Vec3; 3], level: u32) {
        if level > 0 {
            let [ab, bc, ca] = [a + b, b + c, c + a].map(Vec3::normalize);
            for points in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] {
                triangle(p, r, points, level - 1);
            }
        } else {
            let mut u = [a, b, c].map(|n| 0.5 + n.z.atan2(n.x) / TAU);
            if u.iter().copied().reduce(f32::max).unwrap()
                - u.iter().copied().reduce(f32::min).unwrap()
                > 0.5
            {
                for x in &mut u {
                    if *x < 0.5 {
                        *x += 1.;
                    }
                }
            }
            let i = p.vertices.len() as u32;
            for (normal, x) in [a, b, c].into_iter().zip(u) {
                p.vertex(
                    normal * r,
                    normal,
                    Vec2::new(x, 0.5 - normal.y.clamp(-1., 1.).asin() / PI),
                );
            }
            p.face(i, i + 1, i + 2);
        }
    }
    let t = (1. + 5f32.sqrt()) * 0.5;
    let points = [
        [-1., t, 0.],
        [1., t, 0.],
        [-1., -t, 0.],
        [1., -t, 0.],
        [0., -1., t],
        [0., 1., t],
        [0., -1., -t],
        [0., 1., -t],
        [t, 0., -1.],
        [t, 0., 1.],
        [-t, 0., -1.],
        [-t, 0., 1.],
    ]
    .map(|v| Vec3::from(v).normalize());
    for face in [
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ] {
        triangle(part, radius, face.map(|i| points[i]), level);
    }
}
