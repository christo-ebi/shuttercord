//! Draws the simulated camera's photos, live view panorama and movie frames.
//!
//! Every picture is computed here from noise and simple shapes: no photograph or
//! outside artwork is involved. The results are committed in `src/sim_photos`, so
//! this only has to run again after a change to a scene:
//!
//! ```sh
//! cargo run --release -p fx-transport --example sim_photos
//! ```
//!
//! With a directory as argument it also writes the movie's frames there; the
//! `ffmpeg` command that makes `sim_movie.mov` of them is printed at the end.

use std::{f32::consts::PI, fs, path::Path};

use fx_transport::sim::{PHOTOS, film_simulation_of, is_upright};
use image::{Rgb, RgbImage, codecs::jpeg::JpegEncoder, imageops};

type C = [f32; 3];
/// A gradient: positions from 0 to 1 and their colours.
type Stops<'a> = &'a [(f32, u32)];

// ---- Maths and noise ----

fn hex(v: u32) -> C {
    [v >> 16, v >> 8, v].map(|c| (c & 255) as f32 / 255.0)
}
fn mix(a: C, b: C, t: f32) -> C {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}
fn mul(a: C, k: f32) -> C {
    a.map(|c| c * k)
}
/// Light on top of a colour: never darker, never harshly clipped.
fn screen(a: C, b: C, k: f32) -> C {
    std::array::from_fn(|i| 1.0 - (1.0 - a[i].min(1.0)) * (1.0 - (b[i] * k).clamp(0.0, 1.0)))
}
fn step(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ seed.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}
fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (u, v) = (step(0.0, 1.0, x - xi), step(0.0, 1.0, y - yi));
    let h = |a, b| hash(xi as i32 + a, yi as i32 + b, seed);
    lerp(lerp(h(0, 0), h(1, 0), u), lerp(h(0, 1), h(1, 1), u), v)
}
/// Fractal noise, about 0–1 around 0.5.
fn fbm(mut x: f32, mut y: f32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm) = (0.0, 0.5, 0.0);
    for o in 0..octaves {
        sum += amp * noise(x, y, seed + o * 131);
        norm += amp;
        amp *= 0.5;
        (x, y) = (x * 1.6 + y * 1.2 + 7.3, y * 1.6 - x * 1.2 + 3.1);
    }
    sum / norm
}
/// Sharp-crested fractal noise, for rock.
fn ridged(mut x: f32, mut y: f32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm) = (0.0, 0.5, 0.0);
    for o in 0..octaves {
        let n = 1.0 - (2.0 * noise(x, y, seed + o * 77) - 1.0).abs();
        sum += amp * n * n;
        norm += amp;
        amp *= 0.5;
        (x, y) = (x * 1.7 + y * 1.1 + 1.7, y * 1.7 - x * 1.1 + 9.2);
    }
    sum / norm
}
fn grad(t: f32, stops: Stops) -> C {
    for w in stops.windows(2) {
        if t < w[1].0 {
            return mix(
                hex(w[0].1),
                hex(w[1].1),
                step(0.0, 1.0, (t - w[0].0) / (w[1].0 - w[0].0)),
            );
        }
    }
    hex(stops[stops.len() - 1].1)
}
/// A smooth 0–1 mask of a disc.
fn disc(x: f32, y: f32, cx: f32, cy: f32, r: f32, soft: f32) -> f32 {
    1.0 - step(r - soft, r + soft, (x - cx).hypot(y - cy))
}
fn ellipse(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    ((x - cx) / rx).hypot((y - cy) / ry)
}
/// Inside a triangle or other convex polygon given clockwise on screen.
fn inside(x: f32, y: f32, pts: &[(f32, f32)]) -> bool {
    (0..pts.len()).all(|i| {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0) >= 0.0
    })
}

// ---- Things several scenes share ----

/// How far a row of conifers reaches above its ground line at `x`.
fn pines(x: f32, spacing: f32, tall: f32, seed: u32, y_up: f32) -> bool {
    let cell = (x / spacing).floor() as i32;
    (cell - 2..=cell + 2).any(|c| {
        let h = tall * (0.45 + 0.55 * hash(c, 1, seed));
        let cx = (c as f32 + 0.2 + 0.6 * hash(c, 2, seed)) * spacing;
        if y_up > h || y_up < 0.0 {
            return false;
        }
        let t = 1.0 - y_up / h; // 0 at the tip
        // Branches: each tier starts narrow and flares.
        let tier = (t * 9.0 + hash(c, 3, seed)).fract();
        let ragged = 0.75 + 0.5 * noise(x * 40.0 / tall, y_up * 60.0 / tall, seed);
        (x - cx).abs() < h * (0.02 + 0.20 * t * (0.55 + 0.6 * tier)) * ragged
    })
}

fn stars(x: f32, y: f32, seed: u32, density: f32) -> f32 {
    let g = 90.0;
    let (cx, cy) = ((x * g).floor(), (y * g).floor());
    let h = hash(cx as i32, cy as i32, seed);
    if h > density {
        return 0.0;
    }
    let px = (cx + 0.2 + 0.6 * hash(cx as i32, cy as i32, seed + 1)) / g;
    let py = (cy + 0.2 + 0.6 * hash(cx as i32, cy as i32, seed + 2)) / g;
    let b = hash(cx as i32, cy as i32, seed + 3);
    disc(x, y, px, py, 0.0009 + 0.0013 * b * b * b, 0.0008) * (0.35 + 0.65 * b)
}

/// Where a point `d` below the horizon lies on flat ground: across, and away.
fn surface(x: f32, d: f32) -> (f32, f32) {
    let away = 1.0 / (d + 0.05);
    ((x - 0.6) * away, away)
}

/// Water from `hz` down: the scene above mirrored, broken up by ripples.
fn water(x: f32, y: f32, hz: f32, seed: u32, rough: f32, above: &dyn Fn(f32, f32) -> C) -> C {
    let d = y - hz;
    let near = d / (1.0 - hz);
    let (u, v) = surface(x, d);
    let wave = fbm(u * 2.2, v * 9.0, 3, seed) - 0.5;
    let fine = noise(u * 7.0, v * 34.0, seed + 5) - 0.5;
    let push = rough * (0.02 + 0.22 * near);
    above(
        x + (wave * 0.6 + fine * 0.3) * push,
        (hz - d * 0.92 + (wave * 1.2 + fine * 0.7) * push).min(hz - 0.002),
    )
}

/// Streaks of light on water below a sun or moon at `sx`.
fn glitter(x: f32, y: f32, hz: f32, sx: f32, seed: u32) -> f32 {
    let d = (y - hz).max(0.0);
    let width = 0.03 + d * 0.38;
    let fall = (-((x - sx) / width).powi(2)).exp();
    let (u, v) = surface(x, d);
    let n = 0.6 * noise(u * 3.4, v * 15.0, seed) + 0.4 * noise(u * 9.0, v * 38.0, seed + 1);
    fall * step(0.50, 0.70, n + fall * 0.14)
}

/// Blurred discs of light.
fn bokeh(x: f32, y: f32, cells: f32, size: f32, density: f32, seed: u32, cols: &[u32]) -> C {
    let mut out = [0.0; 3];
    let (cx, cy) = ((x * cells).floor() as i32, (y * cells).floor() as i32);
    for i in cx - 1..=cx + 1 {
        for j in cy - 1..=cy + 1 {
            if hash(i, j, seed) > density {
                continue;
            }
            let px = (i as f32 + hash(i, j, seed + 1)) / cells;
            let py = (j as f32 + hash(i, j, seed + 2)) / cells;
            let r = size / cells * (0.45 + 0.55 * hash(i, j, seed + 3));
            let d = (x - px).hypot(y - py) / r;
            let edge = (1.0 - step(0.93, 1.0, d)) * (0.55 + 0.45 * step(0.5, 0.95, d));
            let c = hex(cols[(hash(i, j, seed + 4) * cols.len() as f32) as usize % cols.len()]);
            out = screen(out, c, edge * (0.25 + 0.6 * hash(i, j, seed + 5)));
        }
    }
    out
}

fn clouds(x: f32, y: f32, seed: u32, stretch: f32) -> f32 {
    let warp = fbm(x * 1.5, y * 3.0, 3, seed + 40) * 0.6;
    fbm(x * 2.0 + warp, y * stretch + warp, 6, seed)
}

/// One picture: `x` runs from 0 to `a` (width over height), `y` from 0 (top) to 1.
struct Shot {
    a: f32,
    v: usize,
    seed: u32,
}

impl Shot {
    fn at(&self, frac: f32) -> f32 {
        self.a * frac
    }

    fn lake_sunset(&self, x: f32, y: f32) -> C {
        let pal: [Stops; 3] = [
            &[
                (0.0, 0x2A2350),
                (0.3, 0x7A3A72),
                (0.6, 0xDB5C66),
                (0.85, 0xFB9A55),
                (1.0, 0xFFD58A),
            ],
            &[
                (0.0, 0x24406E),
                (0.4, 0x7C7FA8),
                (0.7, 0xE8A9A0),
                (1.0, 0xFFE0B0),
            ],
            &[
                (0.0, 0x31255A),
                (0.28, 0x86407A),
                (0.55, 0xE0606A),
                (0.82, 0xFF9C52),
                (1.0, 0xFFDC8C),
            ],
        ];
        let hz = 0.60;
        let (sx, sy) = (self.at(0.66), hz - 0.075);
        let above = |x: f32, y: f32| {
            let mut c = grad(y / hz, pal[self.v]);
            let cl = step(0.50, 0.70, clouds(x, y, self.seed, 9.0)) * step(-0.1, 0.25, y);
            let lit = mix(hex(0x5B2F63), hex(0xFFB27A), step(0.1, 0.55, y));
            c = mix(c, lit, cl * 0.75);
            let d = (x - sx).hypot(y - sy);
            c = screen(c, hex(0xFF9A4A), 0.75 * (-d * 5.0).exp());
            c = screen(c, hex(0xFFE9B0), 1.2 * (-d * 22.0).exp());
            c = mix(c, hex(0xFFF6DC), disc(x, y, sx, sy, 0.034, 0.003));
            for (k, (h, col)) in [(0.15, 0xA1506B), (0.10, 0x6B3458), (0.055, 0x3A1D40)]
                .into_iter()
                .enumerate()
            {
                let n = fbm(
                    x * (2.0 + k as f32 * 1.4) + 9.0 * k as f32,
                    0.0,
                    6,
                    self.seed + 20,
                );
                let top = hz - h * (0.25 + 1.3 * (n - 0.2));
                if y > top {
                    let warm = 0.55 * (-(x - sx).abs() * 4.0).exp() / (1.0 + k as f32);
                    c = mix(hex(col), hex(0xFFA266), warm);
                }
            }
            c
        };
        let mut c = if y < hz {
            above(x, y)
        } else {
            let r = water(x, y, hz, self.seed + 3, 0.6, &above);
            let r = mix(r, hex(0x2A1838), 0.22 + 0.5 * (y - hz) / (1.0 - hz));
            screen(
                r,
                hex(0xFFC47A),
                0.95 * glitter(x, y, hz, sx, self.seed + 9),
            )
        };
        // A rowing boat, and reeds along the near bank.
        let (bx, by) = (self.at(0.27), 0.735);
        let hull = ((x - bx) / 0.085).abs();
        let top = by - 0.006 - 0.014 * hull * hull;
        if hull < 1.0 && y > top && y < by + 0.018 * (1.0 - hull.powi(4)) {
            c = hex(0x1A0E1C);
        }
        c = mix(
            c,
            hex(0x1A0E1C),
            0.55 * disc(x, (y - by - 0.03) * 3.0, bx, 0.0, 0.075, 0.02),
        );
        for i in 0..70 {
            let h = |k| hash(i, k, self.seed + 60);
            let side = if i % 3 == 0 {
                1.0 - 0.22 * h(0)
            } else {
                0.36 * h(0) * h(0)
            };
            let tall = 0.10 + 0.24 * h(1);
            let t = (1.02 - y) / tall;
            if (0.0..1.0).contains(&t) {
                let px = self.at(side) + (h(2) - 0.5) * 0.10 * t * t;
                let head = if h(3) > 0.6 && t > 0.80 && t < 0.97 {
                    0.005
                } else {
                    0.0
                };
                if (x - px).abs() < 0.0026 * (1.1 - t) + head {
                    c = hex(0x140A17);
                }
            }
        }
        c
    }

    fn sea(&self, x: f32, y: f32) -> C {
        let pal: [(Stops, u32, u32); 3] = [
            (
                &[(0.0, 0x2E7CC0), (0.7, 0x8CC7EC), (1.0, 0xD8EEF6)],
                0x2A9DB5,
                0x0B3F66,
            ),
            (
                &[(0.0, 0x4B6F96), (0.6, 0x9FB8CB), (1.0, 0xE6E2D6)],
                0x5C8E98,
                0x1D3E52,
            ),
            (
                &[(0.0, 0x1F6FBF), (0.7, 0x7FC4F0), (1.0, 0xDDF3FA)],
                0x33B0C0,
                0x074A78,
            ),
        ];
        let (sky, shallow, deep) = pal[self.v];
        let hz = 0.52;
        let above = |x: f32, y: f32| {
            let c = grad(y / hz, sky);
            let n = clouds(x, y, self.seed, 4.5);
            let m = step(0.47, 0.64, n + 0.10 * step(0.1, 0.5, y));
            let shade = clouds(x + 0.02, y + 0.035, self.seed, 4.5);
            let cloud = mix(hex(0xFFFFFF), hex(0xA9BED0), step(0.55, 0.85, shade));
            mix(c, cloud, m * 0.92)
        };
        let mut c = if y < hz {
            above(x, y)
        } else {
            let d = (y - hz) / (1.0 - hz);
            let base = mix(hex(deep), hex(shallow), step(0.2, 1.1, d));
            let sky = water(x, y, hz, self.seed + 3, 0.9, &above);
            let mut c = mix(base, sky, 0.42 * (1.0 - d) + 0.08);
            let (u, v) = surface(x, y - hz);
            let w = fbm(u * 3.0, v * 11.0, 4, self.seed + 8);
            c = mix(c, hex(deep), step(0.50, 0.75, w) * 0.6);
            screen(c, hex(0xFFFFFF), step(0.66, 0.80, 1.0 - w) * 0.75)
        };
        // A headland and a sailing boat.
        let n = fbm(x * 5.0, 0.0, 5, self.seed + 30);
        let land = hz - (0.10 * step(self.at(0.62), self.a, x) * (0.5 + n)).max(0.0);
        if y < hz && y > land && x > self.at(0.63) {
            c = mix(hex(0x5D8495), hex(0x3F6B66), step(hz - 0.09, hz, y));
        }
        let (bx, by, s) = (self.at(0.33), hz + 0.075, 0.21);
        let p = |px: f32, py: f32| (bx + px * s, by + py * s);
        if inside(x, y, &[p(0.02, -1.0), p(0.44, -0.10), p(0.02, -0.10)]) {
            c = mix(hex(0xFFFFFF), hex(0xDCE4EA), (x - bx) / (0.4 * s));
        } else if inside(x, y, &[p(-0.02, -0.88), p(-0.02, -0.10), p(-0.34, -0.10)]) {
            c = hex([0xE4573D, 0xE8B23A, 0xF06A4A][self.v]);
        } else if inside(
            x,
            y,
            &[
                p(-0.42, -0.06),
                p(0.52, -0.06),
                p(0.36, 0.09),
                p(-0.30, 0.09),
            ],
        ) {
            c = mix(hex(0xF7F3EA), hex(0x27415A), step(0.0, 0.05, (y - by) / s));
        } else if (x - bx).abs() < 0.0022 && y > by - 1.04 * s && y < by {
            c = hex(0x4A3B30);
        } else if y > by + 0.018 && y < by + 0.16 {
            let w = (noise(x * 14.0, y * 130.0, self.seed) - 0.5) * 0.05;
            let half = 0.055 * (1.0 - (y - by) / 0.18);
            if (x + w - bx - 0.01).abs() < half {
                c = mix(c, hex(0xFFFFFF), 0.38);
            }
        }
        c
    }

    fn misty_hills(&self, x: f32, y: f32) -> C {
        let pal = [
            (0xF3E9D2, 0xBFD9CF, 0x0D2B1D),
            (0xE9EEF2, 0xB4C8D6, 0x10283A),
            (0xFFF0CF, 0xC5DEC4, 0x0C3020),
        ][self.v];
        let (sx, sy) = (self.at(0.30), 0.20);
        let d = (x - sx).hypot(y - sy);
        let mut c = mix(hex(pal.1), hex(pal.0), 1.0 - step(0.0, 0.6, d));
        c = screen(c, hex(0xFFF6DC), 0.9 * (-d * 9.0).exp());
        for k in 0..7 {
            let t = k as f32 / 6.0;
            let n = fbm(
                x * lerp(1.9, 1.0, t) + 5.0 * k as f32,
                k as f32,
                4,
                self.seed,
            );
            let ground = 0.30 + 0.60 * t.powf(1.15) - (0.30 - 0.05 * t) * (n - 0.42);
            let tall = lerp(0.012, 0.17, t * t);
            let hill =
                y > ground || (k > 1 && pines(x, tall * 0.34, tall, self.seed + k * 9, ground - y));
            if hill {
                let near = hex(pal.2);
                let far = mix(hex(pal.1), hex(0x4F8C74), 0.45);
                let tex = 0.90 + 0.22 * fbm(x * 40.0, y * 55.0, 3, self.seed + 4);
                let body = mul(mix(far, near, t.powf(0.75)), tex);
                // Mist pools at the foot of each hill.
                let mist = step(0.0, 0.20, y - ground) * (0.85 - 0.75 * t);
                let drift = 0.6 + 0.8 * fbm(x * 2.0, y * 7.0, 4, self.seed + 70 + k);
                c = mix(body, mix(hex(pal.0), hex(pal.1), 0.35), mist * drift);
            }
        }
        // Light falling through the haze.
        let ang = (x - sx).atan2(y - sy + 0.35);
        let ray = step(0.45, 0.8, noise(ang * 13.0, 0.0, self.seed + 90));
        screen(c, hex(0xFFEFC4), ray * 0.16 * (1.0 - step(0.2, 0.95, y)))
    }

    fn portrait(&self, x: f32, y: f32) -> C {
        let pal: [(Stops, &[u32]); 3] = [
            (
                &[
                    (0.0, 0x5B4668),
                    (0.45, 0xD98663),
                    (0.75, 0xF6B56C),
                    (1.0, 0x6A3B34),
                ],
                &[0xFFD9A0, 0xFFB070, 0xFFF0CC],
            ),
            (
                &[(0.0, 0x132340), (0.5, 0x3E3A6E), (1.0, 0x1A1830)],
                &[0xFF7AA8, 0x7AC8FF, 0xFFD38A],
            ),
            (
                &[
                    (0.0, 0x8A5A4E),
                    (0.4, 0xE89A66),
                    (0.7, 0xFFC87C),
                    (1.0, 0x7A4638),
                ],
                &[0xFFE2A8, 0xFFBE7A, 0xFFF3D2],
            ),
        ];
        let (sky, lights) = pal[self.v];
        let mut c = grad(y, sky);
        c = screen(c, bokeh(x, y, 5.0, 0.62, 0.55, self.seed, lights), 0.60);
        c = screen(c, bokeh(x, y, 9.0, 0.60, 0.45, self.seed + 8, lights), 0.42);
        let (cx, cy) = (self.at(0.50), 0.42);
        let glow = (-(x - cx + 0.12).hypot(y - cy + 0.06) * 3.2).exp();
        c = screen(c, hex(lights[2]), glow * 0.7);
        // Seen from behind, against the light: hair up in a bun, scarf, shoulders.
        let strands = (noise(x * 120.0, y * 14.0, self.seed) - 0.5) * 0.02;
        let head = ellipse(x, y, cx, cy, 0.112, 0.145);
        let bun = ellipse(x, y, cx + 0.03, cy - 0.165, 0.062, 0.055);
        let neck = if y > cy { (x - cx).abs() / 0.062 } else { 9.0 };
        let sh = 0.70 + 0.9 * ((x - cx).abs() - 0.05).max(0.0).powi(2) - 0.02;
        let slope = if (x - cx).abs() < 0.33 {
            sh
        } else {
            sh + ((x - cx).abs() - 0.33).powi(2) * 9.0
        };
        let scarf = ellipse(x, y, cx, 0.655, 0.135, 0.068);
        let shape = [
            (1.0 - head) * 0.12,
            (1.0 - bun) * 0.055,
            if y < 0.72 { (1.0 - neck) * 0.06 } else { -1.0 },
            y - slope,
            (1.0 - scarf) * 0.07,
        ]
        .into_iter()
        .fold(f32::MIN, f32::max)
            + strands * 0.35 * step(0.60, 0.5, y);
        if shape > 0.0 {
            let mut body = if scarf < 1.0 {
                let fold = noise(x * 9.0 + y * 34.0, y * 30.0, self.seed + 2);
                mix(
                    hex([0x8E2F33, 0x2F5E8E, 0x9C3A2E][self.v]),
                    hex(0x2A1218),
                    0.35 + fold * 0.6,
                )
            } else if y > slope && head > 1.0 {
                let knit = 0.85 + 0.3 * noise(x * 90.0, y * 60.0, self.seed + 3);
                mul(hex([0x3A2A33, 0x1D2438, 0x3E2B2B][self.v]), knit)
            } else {
                let hair = 0.6 + 0.9 * noise(x * 110.0 + y * 20.0, y * 9.0, self.seed + 4);
                mul(hex([0x3A211C, 0x20182A, 0x4A2A1E][self.v]), hair)
            };
            // The rim the backlight draws round the edge.
            let rim = (-shape * 85.0).exp();
            body = screen(body, hex(lights[1]), rim * 1.0);
            c = mix(c, body, step(0.0, 0.004, shape));
        }
        c
    }

    fn city_night(&self, x: f32, y: f32) -> C {
        let pal: [Stops; 3] = [
            &[
                (0.0, 0x070B24),
                (0.55, 0x1B2458),
                (0.85, 0x5B3A78),
                (1.0, 0xC4627A),
            ],
            &[(0.0, 0x04101E), (0.6, 0x0D3350), (1.0, 0x3B7C8C)],
            &[
                (0.0, 0x0A0C2C),
                (0.5, 0x2A2568),
                (0.8, 0x81408A),
                (1.0, 0xF0806E),
            ],
        ];
        let hz = 0.70;
        let above = |x: f32, y: f32| {
            let mut c = grad(y / hz, pal[self.v]);
            c = screen(c, [1.0; 3], stars(x, y, self.seed, 0.05) * (1.0 - y / hz));
            let (mx, my) = (self.at(0.78), 0.16);
            c = screen(
                c,
                hex(0xCFD8FF),
                0.45 * (-(x - mx).hypot(y - my) * 11.0).exp(),
            );
            c = mix(c, hex(0xF6F0DE), disc(x, y, mx, my, 0.036, 0.002));
            for k in 0..3 {
                let w = [0.075, 0.095, 0.125][k];
                let i = (x / w + k as f32 * 0.37).floor();
                let fx = x / w + k as f32 * 0.37 - i;
                let h = |n| hash(i as i32, n, self.seed + 10 * k as u32);
                let mid = (i + 0.5 - k as f32 * 0.37) * w;
                let centre = 1.0 - ((mid / self.a - 0.45) * 1.7).powi(2);
                let mut tall = ([0.44, 0.34, 0.20][k]) * (0.35 + 0.75 * h(0)) * centre.max(0.4);
                let gap = 0.04 + 0.10 * h(1);
                if fx < gap || fx > 1.0 - gap * 0.4 {
                    continue;
                }
                if h(2) > 0.6 {
                    // A stepped crown, sometimes with a mast.
                    if (fx - 0.5).abs() < 0.22 {
                        tall += 0.035;
                    }
                    if (fx - 0.5).abs() < 0.018 && h(3) > 0.4 {
                        tall += 0.10;
                    }
                }
                let up = hz - y;
                if up > tall {
                    continue;
                }
                let base = [0x2C2C5C, 0x181B40, 0x0B0E26][k];
                c = mix(hex(base), hex(0x7A4A80), 0.25 * step(0.2, 0.0, up));
                let (nx, ny) = (7.0 + (h(4) * 4.0).floor(), 0.0165);
                let (wx, wy) = ((fx * nx).floor(), (up / ny).floor());
                let (ax, ay) = ((fx * nx).fract(), (up / ny).fract());
                let lit = hash(
                    wx as i32 + i as i32 * 31,
                    wy as i32,
                    self.seed + 5 + k as u32,
                );
                if lit > 0.52
                    && (0.22..0.80).contains(&ax)
                    && (0.25..0.78).contains(&ay)
                    && up < tall - 0.02
                    && (fx - 0.5).abs() < 0.42
                {
                    let warm = [0xFFD58A, 0xFFB45E, 0xFFF0C8, 0x9FD4FF][(lit * 97.0) as usize % 4];
                    c = mix(c, hex(warm), 0.45 + 0.5 * (lit * 13.0).fract());
                }
            }
            c
        };
        if y < hz - 0.004 {
            return above(x, y);
        }
        if y < hz + 0.004 {
            let lamp = step(0.25, 0.05, ((x * 22.0).fract() - 0.5).abs());
            return mix(hex(0x0A0B1C), hex(0xFFCB80), lamp);
        }
        let r = water(x, y, hz, self.seed + 2, 0.75, &above);
        // Lights smear downwards on the river.
        let mut smear = [0.0; 3];
        for s in 0..8 {
            let q = above(
                x + (noise(x * 30.0, y * 90.0, self.seed) - 0.5) * 0.012,
                hz - 0.01 - (y - hz) * 0.35 - s as f32 * 0.022,
            );
            smear = std::array::from_fn(|i| smear[i] + q[i] / 8.0);
        }
        mix(
            mix(r, smear, 0.6),
            hex(0x060818),
            0.18 + 0.55 * (y - hz) / (1.0 - hz),
        )
    }

    fn street_bokeh(&self, x: f32, y: f32) -> C {
        let cols: [&[u32]; 3] = [
            &[0xFFB347, 0xFF6B4A, 0xFFE0A0, 0x5CC8FF, 0xFF4F88],
            &[0x59D0FF, 0x7A7CFF, 0xFF66C4, 0xB6F0FF],
            &[0xFFC05A, 0xFF7A3C, 0xFFE6B0, 0x47D7C0, 0xFF5C7A],
        ];
        let mut c = grad(y, &[(0.0, 0x0B1026), (0.55, 0x2A1C3C), (1.0, 0x0D0A18)]);
        for (k, (cells, size)) in [(9.0, 0.7), (6.0, 0.85), (4.0, 0.72)]
            .into_iter()
            .enumerate()
        {
            let s = self.seed + 30 * k as u32;
            let band = (-((y - 0.42) / 0.30).powi(2)).exp();
            let b = bokeh(x, y, cells, size, 0.62, s, cols[self.v]);
            c = screen(c, b, 0.95 * band);
            let wet = bokeh(x, (1.0 - y) * 0.55, cells, size * 0.9, 0.5, s, cols[self.v]);
            c = screen(c, wet, 0.35 * step(0.62, 0.85, y));
        }
        // An umbrella in the rain, in focus.
        let (ux, uy, r) = (self.at(0.42), 0.50, 0.215);
        let (dx, dy) = ((x - ux) / r, (y - uy) / (r * 0.62));
        let scallop = 0.10 * (1.0 - ((dx * 2.0).rem_euclid(1.0) * 2.0 - 1.0).powi(2));
        if dx.abs() < 1.0 && dx.hypot(dy) < 1.0 && dy < -scallop {
            let rib =
                ((dx / (1.0 - (dy * 0.9).powi(2)).max(0.05).sqrt()).asin_safe() * 2.6).fract();
            let red = hex([0xD8323C, 0xE8B02E, 0x1E9C9A][self.v]);
            c = mix(
                red,
                mul(red, 0.42),
                0.55 * rib.abs() + 0.4 * step(-0.9, 0.0, dy),
            );
            c = screen(c, hex(0xFFE4C0), 0.5 * step(0.86, 1.0, dx.hypot(dy)));
        } else {
            // A long coat, wider at the hem; boots below it.
            let t = (y - 0.565) / 0.27;
            let half = lerp(0.050, 0.086, t) * step(-0.12, 0.10, t);
            let coat = if t < 1.0 {
                1.0 - (x - ux).abs() / half.max(0.001)
            } else {
                -1.0
            };
            let head = ellipse(x, y, ux + 0.004, 0.520, 0.034, 0.043);
            let legs = y > 0.83 && y < 0.945 && ((x - ux).abs() - 0.027).abs() < 0.015;
            let m = coat.max((1.0 - head) * 0.5);
            if m > 0.0 || legs {
                let rim = (-m.max(0.0) * 9.0).exp();
                c = screen(hex(0x0E0C18), hex(cols[self.v][0]), 0.55 * rim);
            }
        }
        let rain = noise(x * 210.0 + y * 24.0, y * 7.0, self.seed + 77);
        screen(c, hex(0xCFE0FF), 0.20 * step(0.84, 0.97, rain))
    }

    fn autumn(&self, x: f32, y: f32) -> C {
        let pal: [&[u32]; 3] = [
            &[0xF6C453, 0xE8862E, 0xC4461F, 0xFFE08A],
            &[0xB9CF5A, 0x6FA544, 0x3E7A3A, 0xE8F09A],
            &[0xFFCB4F, 0xF08A24, 0xD2491C, 0xFFE79A],
        ];
        let p = pal[self.v];
        let (gx, gy) = (self.at(0.52), 0.40);
        let glow = (-(x - gx).hypot((y - gy) * 0.8) * 2.6).exp();
        let mut c = mix(mul(hex(p[2]), 0.42), hex(p[3]), glow * 1.15);
        c = screen(c, bokeh(x, y, 12.0, 0.8, 0.7, self.seed, p), 0.38);
        let ground = 0.70;
        if y > ground {
            // The path, and leaves on either side of it.
            let d = (y - ground) / (1.0 - ground);
            let path = ((x - gx - 0.05 * (d * 3.0).sin()) / (0.05 + 0.34 * d)).abs();
            let s = 60.0 / (0.25 + d);
            let leaf = noise(x * s * 0.55, d * s * 1.1, self.seed + 6);
            let tint = hash((x * s) as i32, (d * s * 2.0) as i32, self.seed + 7);
            let floor = mix(hex(p[1]), hex(p[2]), leaf * 1.3);
            let floor = mix(floor, hex(p[0]), step(0.7, 0.95, tint) * 0.8);
            let way = mix(hex(0x8C6A4C), hex(p[3]), 0.5 * (1.0 - d));
            c = mix(
                way,
                mul(floor, 0.55 + 0.5 * leaf),
                step(0.75, 1.15, path + leaf * 0.35),
            );
            c = screen(c, hex(p[3]), 0.55 * glow);
        }
        for k in 0..3 {
            let depth = k as f32 / 2.0;
            let gap = lerp(0.10, 0.36, depth);
            let i = (x / gap).floor() as i32;
            for i in i - 1..=i + 1 {
                let h = |n| hash(i, n, self.seed + 50 + k);
                let cx = (i as f32 + 0.15 + 0.7 * h(0)) * gap;
                if (cx - gx).abs() < lerp(0.07, 0.20, depth) {
                    continue;
                }
                let foot = lerp(0.70, 0.96, depth) + 0.02 * h(1);
                let w = lerp(0.007, 0.034, depth) * (0.7 + 0.6 * h(2));
                let bend = (y * 4.0 + h(3) * 6.0).sin() * w * 0.4;
                let flare = 1.0 + 1.4 * step(foot - 0.09, foot, y);
                let t = (x - cx - bend) / (w * flare);
                if y < foot && t.abs() < 1.0 {
                    let bark = noise(x * 90.0, y * 12.0, self.seed + 60);
                    let side = step(-1.0, 1.0, if cx < gx { t } else { -t });
                    let trunk = mix(hex(0x1E120E), hex(0x7A4A2C), side * 0.7 * (0.4 + bark));
                    c = mix(trunk, hex(p[1]), 0.55 * (1.0 - depth));
                }
            }
        }
        // The canopy hangs over the top.
        let n = fbm(x * 7.0, y * 7.0, 5, self.seed + 80);
        let hang = n - 0.16 - 0.95 * y + 0.40 * ((x - gx) / self.a).abs();
        let light = 0.45 + 0.9 * noise(x * 24.0, y * 24.0, self.seed + 82);
        c = mix(
            c,
            mul(hex(p[2]), 0.30 + 0.35 * light),
            step(0.07, 0.16, hang),
        );
        // Leaves: small pointed ovals, each at its own angle, thinning at the edge.
        for layer in 0..3 {
            let g = 44.0 - 7.0 * layer as f32;
            let (gx, gy) = ((x * g).floor() as i32, (y * g).floor() as i32);
            for i in gx - 1..=gx + 1 {
                for j in gy - 1..=gy + 1 {
                    let h = |k| hash(i, j, self.seed + 90 + 10 * layer + k);
                    if h(0) > step(-0.03, 0.12, hang) {
                        continue;
                    }
                    let (px, py) = (x * g - i as f32 - h(1), y * g - j as f32 - h(2));
                    let (s, k) = (h(3) * PI).sin_cos();
                    let (u, v) = (px * k + py * s, py * k - px * s);
                    if v.abs() < 0.36 * (1.0 - (u / 0.78).powi(2)) {
                        let tint = mix(hex(p[(h(4) * 3.99) as usize]), hex(p[2]), 0.25);
                        let lit = light * (0.70 + 0.45 * h(5)) * if v > 0.0 { 1.0 } else { 0.88 };
                        c = screen(mul(tint, lit), hex(p[3]), glow * 0.30);
                    }
                }
            }
        }
        c
    }

    fn snow_peak(&self, x: f32, y: f32) -> C {
        let pal: [(Stops, u32, u32); 3] = [
            (&[(0.0, 0x2E5F9E), (1.0, 0xCFE2F0)], 0xFFFFFF, 0x7E9CC4),
            (
                &[(0.0, 0x35386E), (0.6, 0xB06A8C), (1.0, 0xF7B59A)],
                0xFFC2A0,
                0x64608E,
            ),
            (&[(0.0, 0x1F4F94), (1.0, 0xBFDCF2)], 0xFFFDF6, 0x7296C6),
        ];
        let (sky, light, shade) = pal[self.v];
        let mut c = grad(y / 0.7, sky);
        let n = clouds(x, y, self.seed + 3, 7.0);
        c = mix(c, hex(0xFFFFFF), 0.55 * step(0.54, 0.74, n));
        let px = self.at(0.56);
        let shape = |x: f32, k: f32| 0.17 + 0.62 * k * (x - px).abs().powf(0.92);
        let edge = (fbm(x * 9.0, 2.0, 5, self.seed) - 0.5) * 0.12;
        let far = 0.42 + (fbm(x * 3.2, 5.0, 6, self.seed + 9) - 0.5) * 0.42;
        if y > far {
            let s = ridged(x * 7.0, y * 7.0, 4, self.seed + 8);
            c = mix(mix(hex(shade), hex(light), s * 0.8), grad(1.0, sky), 0.45);
        }
        let top = shape(x, if x < px { 0.95 } else { 1.15 }) + edge;
        if y > top {
            // Lit from the left: compare the height field with itself, shifted.
            let h = |x: f32, y: f32| {
                ridged(x * 3.4 + y * 1.2, y * 2.6, 6, self.seed + 1)
                    + 0.8
                        * (1.0 - (x - px).abs() * 1.2)
                        * (0.5 + 0.5 * ((x - px) * 5.0 + y * 3.0).sin())
            };
            let slope = (h(x + 0.006, y + 0.002) - h(x - 0.006, y - 0.002)) * 6.5;
            let lit = step(
                -0.55,
                0.55,
                slope + lerp(0.14, -0.24, step(-0.07, 0.07, x - px + edge)),
            );
            c = mix(hex(shade), hex(light), lit);
            let bare = ridged(x * 6.0 + y * 3.0, y * 3.2, 5, self.seed + 30);
            let line = step(0.60, 0.80, bare + 0.42 * (y - 0.38));
            c = mix(c, mix(hex(0x33405A), hex(0x7C7A80), lit), line * 0.85);
        }
        let mist = step(0.50, 0.74, y) * (0.5 + 0.7 * fbm(x * 2.5, y * 6.0, 4, self.seed + 5));
        c = mix(c, grad(1.0, sky), mist * 0.75);
        for (k, (base, tall, col)) in [
            (0.80, 0.07, 0x4C6C86),
            (0.89, 0.13, 0x27465C),
            (1.0, 0.22, 0x0F2433),
        ]
        .into_iter()
        .enumerate()
        {
            let g = base - 0.10 * (fbm(x * 2.2 + 3.0 * k as f32, 0.0, 3, self.seed + 12) - 0.4);
            if y > g {
                let w = fbm(x * 6.0, y * 16.0, 3, self.seed + 14);
                c = mix(hex(light), hex(shade), 0.25 + 0.7 * w);
            }
            if pines(
                x,
                tall * 0.36,
                tall,
                self.seed + 40 + k as u32,
                g + 0.02 - y,
            ) {
                let snow = noise(x * 60.0, y * 70.0, self.seed + 15);
                c = mix(hex(col), hex(light), 0.55 * step(0.62, 0.85, snow));
            }
        }
        c
    }

    fn flower(&self, x: f32, y: f32) -> C {
        let (cols, bg): ([u32; 3], [u32; 3]) = [
            (
                [0xFF5C8A, 0xB3125C, 0xFFC1D4],
                [0x12291F, 0x3C6B3E, 0x9CC46A],
            ),
            (
                [0xFFB01F, 0xE0560F, 0xFFE58A],
                [0x10222C, 0x2F6470, 0x8FC7B8],
            ),
            (
                [0xFF5F9A, 0xA80F66, 0xFFC8DC],
                [0x14231C, 0x3F7044, 0xB8D67A],
            ),
        ][self.v];
        let mut c = grad(
            y + 0.2 * noise(x * 2.0, y * 2.0, self.seed),
            &[(0.0, bg[1]), (1.0, bg[0])],
        );
        c = screen(
            c,
            bokeh(x, y, 4.5, 0.7, 0.5, self.seed, &[bg[1], bg[2]]),
            0.55,
        );
        let (cx, cy) = (self.at(0.48), 0.47);
        // The stem, out of focus.
        if y > cy {
            let sx = cx + 0.10 * (y - cy).powi(2) * 3.0;
            c = mix(c, hex(0x4E7F3C), 1.0 - step(0.010, 0.030, (x - sx).abs()));
        }
        let (dx, dy) = (x - cx, (y - cy) * 1.08);
        let (r, th) = (dx.hypot(dy), dy.atan2(dx));
        // A dahlia: rings of petals, the outer ones first, each over the last.
        let rings = 9;
        for k in 0..rings {
            let t = k as f32 / (rings - 1) as f32;
            let reach = lerp(0.40, 0.065, t.powf(0.85));
            let count = lerp(17.0, 8.0, t).round();
            let turn = k as f32 * 0.5 + hash(k, 0, self.seed) * 0.3;
            let pos = th / (2.0 * PI) * count + turn;
            // Neighbouring petals overlap: draw the even ones, then the odd ones.
            for odd in 0..2 {
                let i = ((pos - odd as f32) / 2.0).round() * 2.0 + odd as f32;
                let off = pos - i;
                let id = i.rem_euclid(count) as i32;
                let len = reach * (0.92 + 0.16 * hash(id, k + 3, self.seed));
                let q = r / len;
                let wide =
                    0.86 * (q * 2.4).min(1.0).powf(0.6) * (1.0 - q.powf(4.5)).max(0.0).sqrt();
                if q < 1.0 && off.abs() < wide {
                    let e = off / wide;
                    let vein = noise(e * 9.0 + id as f32 * 5.0, q * 3.0, self.seed + k as u32);
                    let mut p = mix(hex(cols[1]), hex(cols[0]), step(0.15, 0.85, q));
                    p = mix(p, hex(cols[2]), step(0.72, 1.05, q + 0.12 * vein) * 0.75);
                    p = mul(p, 0.62 + 0.42 * (1.0 - e * e) + 0.14 * vein);
                    // Light from the upper left.
                    p = mul(p, 0.92 + 0.20 * -(dx * 0.7 + dy * 0.9) / 0.4);
                    c = mix(c, p, 1.0 - step(0.90, 1.0, e.abs()) * 0.6);
                }
            }
            // The next ring's shadow.
            let inner = lerp(
                0.40,
                0.065,
                (((k + 1) as f32) / (rings - 1) as f32).min(1.0).powf(0.85),
            );
            if k + 1 < rings {
                c = mix(
                    c,
                    mul(hex(cols[1]), 0.45),
                    0.55 * (1.0 - step(inner * 0.7, inner * 1.16, r)),
                );
            }
        }
        mix(c, hex(0xFFD766), 0.8 * disc(x, y, cx, cy, 0.016, 0.012))
    }

    fn dunes(&self, x: f32, y: f32) -> C {
        let pal: [(Stops, u32, u32); 3] = [
            (&[(0.0, 0x3F7FB8), (1.0, 0xF4DDB8)], 0xF0B66C, 0x8A4A2C),
            (
                &[(0.0, 0x3A2C5E), (0.6, 0xC4607A), (1.0, 0xFFC08A)],
                0xF08C5A,
                0x4A2440,
            ),
            (&[(0.0, 0x2F78B8), (1.0, 0xFBE3BC)], 0xF6B45E, 0x94482A),
        ];
        let (sky, light, dark) = pal[self.v];
        let mut c = grad(y / 0.5, sky);
        let (sx, sy) = (self.at(0.22), 0.20);
        let d = (x - sx).hypot(y - sy);
        c = screen(c, hex(0xFFF0C8), 0.8 * (-d * 9.0).exp());
        c = mix(c, hex(0xFFFBEA), disc(x, y, sx, sy, 0.034, 0.003));
        for k in 0..5 {
            let t = k as f32 / 4.0;
            let f = lerp(2.4, 0.95, t);
            let crest = |x: f32| {
                let n = noise(x * f + 7.0 * k as f32, 0.5, self.seed);
                let s = 1.0 - (2.0 * n - 1.0).abs().powf(0.85);
                0.45 + 0.42 * t - (0.10 + 0.17 * t) * s
            };
            let top = crest(x);
            if y > top {
                let down = y - top;
                let rise = (crest(x - 0.02) - crest(x + 0.02)) * 12.0;
                // The crest line winds down the dune and splits sun from shade.
                let wind =
                    down * (2.0 + 1.2 * (k as f32).sin()) + 0.10 * (down * 16.0 + k as f32).sin();
                let split = (crest(x - wind - 0.02) - crest(x - wind + 0.02)) * 26.0;
                let sun = step(-0.35, 0.35, split * 0.75 + rise * 0.25 + 0.12);
                let wav = noise(x * 5.0, y * 5.0, self.seed + 5) * 5.0;
                let ripple = ((y * lerp(300.0, 120.0, t) + x * 40.0 + wav * 4.0).sin() * 0.5 + 0.5)
                    * 0.10
                    * (0.3 + t);
                c = mix(hex(dark), hex(light), sun * (0.92 - ripple) + ripple * 0.6);
                c = mix(c, grad(1.0, sky), 0.62 * (1.0 - t).powf(1.4));
                c = screen(c, hex(0xFFE3B0), 0.35 * (-down * 160.0).exp());
            }
        }
        // A small caravan crossing the middle dune.
        for i in 0..5 {
            let px = self.at(0.54) + i as f32 * 0.052;
            let py = 0.655 + 0.012 * (i as f32 * 1.1).sin();
            let (u, v) = ((x - px) / 0.024, (y - py) / 0.024);
            let body = ellipse(u, v, 0.0, 0.0, 0.62, 0.30) < 1.0
                || ellipse(u, v, 0.0, -0.32, 0.22, 0.26) < 1.0;
            let leg = v > 0.0
                && v < 1.0
                && [-0.45, -0.28, 0.28, 0.45]
                    .iter()
                    .any(|l| (u - l).abs() < 0.055);
            let neck = (u + 0.72 + 0.25 * v).abs() < 0.09 && v > -0.75 && v < 0.1;
            let head = ellipse(u, v, -0.68, -0.74, 0.22, 0.11) < 1.0;
            if body || leg || neck || head {
                c = hex(0x2E1A1C);
            }
        }
        c
    }

    fn aurora(&self, x: f32, y: f32) -> C {
        let cols = [
            [0x3CF2A0, 0x4AA8FF, 0xB05CFF],
            [0x7CFFCB, 0xFF6FB5, 0x7A5CFF],
            [0x45F5A5, 0x38C8E8, 0xC060FF],
        ][self.v];
        let hz = 0.74;
        let above = |x: f32, y: f32| {
            let mut c = grad(y / hz, &[(0.0, 0x050A20), (0.6, 0x0B2340), (1.0, 0x1D5060)]);
            c = screen(c, [0.95, 0.97, 1.0], stars(x, y, self.seed, 0.11));
            for k in 0..3 {
                let kf = k as f32;
                let fold = fbm(x * 1.5 + kf * 4.0, kf, 3, self.seed + k) - 0.5;
                let base = 0.40 + 0.09 * kf + 0.62 * fold + 0.05 * (x * 6.0 + kf * 2.0).sin();
                let up = base - y;
                let ray = 0.35 + 0.65 * fbm(x * 15.0 + fold * 6.0, y * 0.5, 4, self.seed + 9 + k);
                let height = 0.32 * (0.6 + 0.8 * noise(x * 7.0, kf, self.seed + 5));
                let glow = if up > 0.0 {
                    (-up / height * 2.4).exp()
                } else {
                    (up * 34.0).exp()
                };
                let tint = mix(
                    hex(cols[0]),
                    hex(cols[1 + (k as usize % 2)]),
                    step(0.05, 0.36, up),
                );
                c = screen(c, tint, glow * ray * (1.0 - 0.20 * kf));
            }
            let m = 0.70 - 0.34 * (fbm(x * 2.6, 1.0, 6, self.seed + 31) - 0.25);
            if y > m {
                let s = ridged(x * 7.0, y * 7.0, 4, self.seed + 33);
                c = mix(
                    hex(0x0A1B2C),
                    hex(0x5F93A4),
                    0.55 * s * (1.0 - step(0.0, 0.2, y - m)),
                );
            }
            if pines(x, 0.021, 0.075, self.seed + 35, hz - y) {
                c = hex(0x03090F);
            }
            c
        };
        let mut c = if y < hz {
            above(x, y)
        } else {
            mix(
                water(x, y, hz, self.seed + 2, 0.22, &above),
                hex(0x02080F),
                0.28,
            )
        };
        // A lit tent on the near shore.
        let shore = 0.93 - 0.035 * (fbm(x * 3.0, 0.0, 4, self.seed + 44) - 0.5);
        let (tx, ty) = (self.at(0.30), 0.925);
        c = screen(
            c,
            hex(0xFFA040),
            0.55 * (-(x - tx).hypot(y - ty + 0.03) * 13.0).exp(),
        );
        if y > shore {
            c = mix(
                hex(0x04080C),
                hex(0x8A5A2C),
                0.55 * (-(x - tx).abs() * 11.0).exp(),
            );
        }
        if inside(
            x,
            y,
            &[
                (tx, ty - 0.085),
                (tx + 0.085, ty + 0.012),
                (tx - 0.085, ty + 0.012),
            ],
        ) {
            let fade = (x - tx).hypot(y - ty + 0.01) / 0.085;
            c = mix(hex(0xFFE39A), hex(0xE8742A), fade);
            if (x - tx).abs() < 0.0022 {
                c = hex(0x8A3A14);
            }
        }
        c
    }

    fn beach_from_above(&self, x: f32, y: f32) -> C {
        let deep = [0x0B6FA0, 0x0F5C78, 0x0A78B0][self.v];
        let turq = [0x35C9C4, 0x5CC2A8, 0x40D6CE][self.v];
        let n = fbm(x * 1.7, y * 1.7, 4, self.seed) - 0.5;
        // Distance from the waterline, across the frame.
        let d = (x / self.a) * 1.05 + (y - 0.5) * 0.42 + n * 0.30 - 0.50;
        let mut c;
        if d < 0.0 {
            let o = -d;
            c = grad(o / 0.55, &[(0.0, 0xBDEFE0), (0.25, turq), (1.0, deep)]);
            let caustic = 1.0 - (2.0 * fbm(x * 13.0, y * 13.0, 3, self.seed + 3) - 1.0).abs();
            c = screen(c, [1.0; 3], 0.30 * step(0.86, 1.0, caustic));
            let reef = fbm(x * 5.0, y * 5.0, 4, self.seed + 6);
            c = mix(
                c,
                hex(0x0C4F62),
                0.6 * step(0.56, 0.72, reef) * step(0.18, 0.35, o),
            );
            for (at, w) in [(0.035, 0.020), (0.125, 0.014), (0.215, 0.009)] {
                let lace = fbm(x * 24.0, y * 24.0, 4, self.seed + 8);
                let line = o - at - (fbm(x * 5.0, y * 5.0, 3, self.seed + 9) - 0.5) * 0.045;
                let foam = (-(line / w).powi(2)).exp() + 0.6 * step(0.05, 0.0, line.abs()) * lace;
                c = mix(
                    c,
                    [1.0; 3],
                    step(0.35, 0.75, foam * (0.6 + 0.8 * lace)) * 0.95,
                );
            }
        } else {
            let grain = fbm(x * 60.0, y * 60.0, 3, self.seed + 4);
            c = mix(hex(0xF3DCB0), hex(0xE4C08A), grain);
            c = mix(hex(0xC49A68), c, step(0.0, 0.075, d));
            c = mix([1.0; 3], c, step(0.0, 0.014, d + (grain - 0.5) * 0.012));
        }
        let cols = [0xE8463C, 0x2C7FC0, 0xF2B632, 0xF4F1E8, 0x2FA58A];
        for i in 0..14 {
            let h = |k| hash(i, k, self.seed + 21);
            let (cx, cy) = (self.at(0.60 + 0.38 * h(0)), 0.05 + 0.90 * h(1));
            let cn = fbm(cx * 1.7, cy * 1.7, 4, self.seed) - 0.5;
            if (cx / self.a) * 1.05 + (cy - 0.5) * 0.42 + cn * 0.30 - 0.50 < 0.13 {
                continue;
            }
            // Skip an umbrella that would overlap an earlier one.
            if (0..i).any(|j| {
                let g = |k| hash(j, k, self.seed + 21);
                (self.at(0.60 + 0.38 * g(0)) - cx).hypot(0.05 + 0.90 * g(1) - cy) < 0.105
            }) {
                continue;
            }
            let r = 0.042;
            c = mix(
                c,
                mul(c, 0.55),
                disc(x, y, cx + 0.022, cy + 0.026, r, 0.004),
            );
            let towel = (x - cx - 0.058).abs() < 0.016 && (y - cy + 0.01).abs() < 0.034;
            if towel {
                c = hex(cols[(i as usize + 1) % 5]);
            }
            let q = (x - cx).hypot(y - cy);
            if q < r {
                let slice = ((y - cy).atan2(x - cx) / PI * 4.0 + 8.0).floor() as i32 % 2;
                let base = if slice == 0 {
                    cols[i as usize % 5]
                } else {
                    0xFFFBF2
                };
                let base = if base == 0xF4F1E8 { 0xF08A5A } else { base };
                c = mul(hex(base), 1.02 - 0.25 * ((x - cx + y - cy) / r).max(0.0));
            }
        }
        c
    }

    fn balloons(&self, x: f32, y: f32) -> C {
        let pal: [Stops; 3] = [
            &[(0.0, 0x5C8FC8), (0.5, 0xF2B8A8), (1.0, 0xFFE2B0)],
            &[(0.0, 0x4A4C8C), (0.5, 0xC87A9C), (1.0, 0xFFC49A)],
            &[
                (0.0, 0x4C93D0),
                (0.45, 0xBFD0DC),
                (0.75, 0xFFD0A8),
                (1.0, 0xFFE8BC),
            ],
        ];
        let mut c = grad(y / 0.75, pal[self.v]);
        c = mix(
            c,
            hex(0xFFF1E0),
            0.5 * step(0.52, 0.72, clouds(x, y, self.seed, 8.0)),
        );
        for k in 0..5 {
            let t = k as f32 / 4.0;
            let n = fbm(
                x * lerp(4.0, 2.0, t) + 3.0 * k as f32,
                0.0,
                5,
                self.seed + 4,
            );
            let top = 0.68 + 0.27 * t - 0.17 * (n - 0.35);
            if y > top {
                let col = mix(
                    hex(0xE0A59A),
                    hex([0x3E3A58, 0x2C2348, 0x38425A][self.v]),
                    t.powf(0.8),
                );
                let fog = step(0.0, 0.11, y - top) * (0.75 - 0.4 * t);
                c = mix(col, hex(0xFFDDC0), fog);
            }
        }
        let sets = [
            [0xE4473C, 0xFFD24A, 0x2C6FB0],
            [0x7A3FA0, 0xFF9C4A, 0xF4E8D8],
            [0x1F8A8A, 0xFFF0D8, 0xE8553C],
            [0xF2A02C, 0xC8323C, 0xFFF3DC],
            [0x3C5FB8, 0xF6C23C, 0xF4EEE4],
        ];
        // Far to near.
        for (i, (fx, cy, r)) in [
            (0.90, 0.47, 0.030),
            (0.10, 0.50, 0.036),
            (0.56, 0.52, 0.042),
            (0.80, 0.24, 0.074),
            (0.33, 0.30, 0.155),
        ]
        .into_iter()
        .enumerate()
        {
            let cx = self.at(fx + 0.05 * (hash(i as i32, 0, self.seed) - 0.5));
            let (u, v) = ((x - cx) / r, (y - cy) / r);
            // Round above, drawn in to the mouth below.
            let half = if v < 0.15 {
                (1.0 - ((v - 0.15) / 1.15).powi(2)).max(0.0).sqrt()
            } else {
                lerp(1.0, 0.20, step(0.0, 1.0, (v - 0.15) / 1.30).powf(1.05))
            };
            let set = sets[(i + self.v * 2) % 5];
            let haze = (0.55 - r * 4.0).max(0.0);
            if v > -1.0 && v < 1.42 && u.abs() < half {
                let e = (u / half).asin_safe() / PI * 8.0 + 8.5;
                let mut b = hex(set[e.floor() as usize % 2]);
                if (-0.22..0.22).contains(&(v - 0.05 + 0.10 * ((e.fract() - 0.5).abs() - 0.25))) {
                    b = hex(set[2]);
                }
                let sun = 0.62 + 0.45 * (-u * 0.65 - v * 0.35 + 0.45).clamp(0.0, 1.0);
                b = mul(
                    b,
                    sun * (1.0 - 0.25 * step(0.42, 0.5, (e.fract() - 0.5).abs())),
                );
                c = mix(b, hex(0xF6C8B0), haze);
            } else if (1.62..1.90).contains(&v) && u.abs() < 0.17 {
                c = mix(hex(0x6A4326), hex(0xF6C8B0), haze);
            } else if (1.42..1.62).contains(&v) && (u.abs() - 0.16).abs() < 0.018 {
                c = mix(hex(0x4A3020), hex(0xF6C8B0), haze);
            }
        }
        c
    }

    fn lighthouse(&self, x: f32, y: f32) -> C {
        let pal: [Stops; 3] = [
            &[
                (0.0, 0x1B2B5C),
                (0.5, 0x6C5C96),
                (0.85, 0xF08C7C),
                (1.0, 0xFFC890),
            ],
            &[(0.0, 0x10263E), (0.6, 0x3A6680), (1.0, 0xB8C8BC)],
            &[
                (0.0, 0x182A60),
                (0.45, 0x5E5AA0),
                (0.8, 0xE8799A),
                (1.0, 0xFFC48E),
            ],
        ];
        let hz = 0.66;
        let above = |x: f32, y: f32| {
            let mut c = grad(y / hz, pal[self.v]);
            c = screen(
                c,
                [1.0; 3],
                stars(x, y, self.seed, 0.05) * (0.8 - 2.0 * y).max(0.0),
            );
            let n = clouds(x, y, self.seed, 8.0);
            mix(
                c,
                mix(hex(0x5A4C80), hex(0xFFB0A0), y / hz),
                0.75 * step(0.52, 0.72, n),
            )
        };
        let mut c = if y < hz {
            above(x, y)
        } else {
            let d = (y - hz) / (1.0 - hz);
            let mut c = mix(
                water(x, y, hz, self.seed + 2, 0.8, &above),
                hex(0x14284A),
                0.30 + 0.35 * d,
            );
            let (u, v) = surface(x, y - hz);
            let w = fbm(u * 3.0, v * 11.0, 4, self.seed + 8);
            c = screen(c, hex(0xFFE0D8), 0.5 * step(0.62, 0.78, w));
            c
        };
        let tx = self.at(0.68);
        let (lamp, foot) = (0.235, 0.62);
        // The beam sweeps left, spreading and fading.
        for side in [-1.0f32, 1.0] {
            let bx = (x - tx) * side;
            if bx > 0.0 {
                let off = (y - lamp + bx * 0.13 * -side).abs() / (0.010 + bx * 0.085);
                c = screen(
                    c,
                    hex(0xFFF0B8),
                    0.62 * (-off * off * 1.8).exp() * (-bx * 1.5).exp(),
                );
            }
        }
        // The headland.
        let n = fbm(x * 6.0, 1.0, 5, self.seed + 14);
        let cliff = 0.60 + 0.02 * n + 1.7 * (self.at(0.50) - x).max(0.0) + 0.05 * (n - 0.5);
        if y > cliff {
            let rock = ridged(x * 6.0 + y * 2.0, y * 4.0, 5, self.seed + 15);
            c = mix(hex(0x141628), hex(0x7E5F78), rock * 0.75);
            let turf = step(0.045, 0.0, y - cliff + (rock - 0.5) * 0.03);
            c = mix(c, hex(0x33503E), turf * 0.85);
            let foam = fbm(x * 18.0, y * 24.0, 4, self.seed + 17);
            c = mix(
                c,
                hex(0xE8E0F0),
                step(0.52, 0.72, foam) * step(0.90, 0.99, y) * 0.9,
            );
        }
        let t = (y - lamp - 0.03) / (foot - lamp - 0.03);
        let half = lerp(0.024, 0.041, t);
        if (0.0..1.0).contains(&t) && (x - tx).abs() < half {
            let red = (t * 5.0).floor() as i32 % 2 == 1;
            let base = hex(if red {
                [0xC83A3A, 0x2C5C8C, 0xD23C44][self.v]
            } else {
                0xF4ECE4
            });
            let round = 1.0 - 0.62 * step(-0.6, 1.0, (x - tx) / half);
            c = mul(base, round);
            if (x - tx + 0.004).abs() < 0.0055 && ((t * 5.0).fract() - 0.5).abs() < 0.13 {
                c = hex(0x2A2038);
            }
        }
        let (u, v) = (x - tx, y - lamp);
        if u.abs() < 0.033 && (0.022..0.032).contains(&v) {
            c = hex(0x22203A);
        } else if u.abs() < 0.018 && (-0.020..0.022).contains(&v) {
            c = if (u.abs() - 0.009).abs() < 0.0012 {
                hex(0x5A4030)
            } else {
                hex(0xFFF3C0)
            };
        } else if (-0.046..-0.020).contains(&v) && u.abs() < 0.024 * (v + 0.046) / 0.026 {
            c = hex(0xA8323A);
        }
        c = screen(c, hex(0xFFE9A0), 0.9 * (-u.hypot(v) * 26.0).exp());
        // A keeper's cottage beside it.
        let (hx, hy) = (tx + 0.115, foot - 0.012);
        if (x - hx).abs() < 0.052 && y < hy + 0.03 && y > hy - 0.035 {
            c = hex(0xCFC0C4);
            if ((x - hx).abs() - 0.024).abs() < 0.009 && (y - hy + 0.008).abs() < 0.011 {
                c = hex(0xFFCB6A);
            }
        } else if inside(
            x,
            y,
            &[
                (hx - 0.035, hy - 0.068),
                (hx + 0.035, hy - 0.068),
                (hx + 0.060, hy - 0.033),
                (hx - 0.060, hy - 0.033),
            ],
        ) {
            c = hex(0x5A3040);
        }
        c
    }

    fn lavender(&self, x: f32, y: f32) -> C {
        let (bloom, bright, leaf) = [
            (0x6A3FA8, 0xC79BF0, 0x34502E),
            (0xC83A4A, 0xFF9A8A, 0x3C6A34),
            (0x7040B8, 0xD0A2FF, 0x38562E),
        ][self.v];
        let hz = 0.44;
        let (sx, sy) = (self.at(0.70), hz - 0.055);
        let mut c = grad(
            y / hz,
            &[
                (0.0, 0x5B86C4),
                (0.45, 0xD9A6B8),
                (0.8, 0xFFC68C),
                (1.0, 0xFFE4B0),
            ],
        );
        let n = clouds(x, y, self.seed, 9.0);
        c = mix(c, hex(0xFFD9C0), 0.7 * step(0.52, 0.72, n));
        let d = (x - sx).hypot(y - sy);
        c = screen(c, hex(0xFFC46A), 0.9 * (-d * 7.0).exp());
        c = mix(c, hex(0xFFFBE8), disc(x, y, sx, sy, 0.028, 0.003));
        for (k, (h, col)) in [(0.07, 0xB08AA8), (0.035, 0x6E6484)]
            .into_iter()
            .enumerate()
        {
            let top = hz - h * (0.3 + 1.3 * fbm(x * 2.6 + 4.0 * k as f32, 0.0, 5, self.seed + 6));
            if y > top {
                c = mix(hex(col), hex(0xFFC890), 0.5 * (-(x - sx).abs() * 4.0).exp());
            }
        }
        if y > hz {
            let z = y - hz;
            let depth = z / (1.0 - hz);
            let u = (x - self.at(0.42)) / (z + 0.012);
            let row = (u * 1.75).rem_euclid(1.0);
            let q = 1.0 - ((row - 0.5).abs() * 2.0); // 1 on the ridge of a row
            // Plants stay the same size on the ground, so they shrink with distance.
            let g = 1.0 / (z + 0.03);
            let tuft = fbm(u * 26.0, g * 5.0, 3, self.seed + 10);
            let top = step(0.22, 0.50, q + (tuft - 0.5) * 0.55);
            let flower = mix(
                hex(bloom),
                hex(bright),
                step(0.42, 0.75, tuft) * (0.4 + 0.6 * q),
            );
            let gap = mix(hex(leaf), hex(0x8A6A4A), 0.4 * tuft);
            let near = mix(mul(gap, 0.55 + 0.4 * tuft), flower, top);
            let far = mix(hex(bloom), hex(bright), 0.45);
            c = mix(far, near, step(0.0, 0.14, depth));
            c = screen(
                c,
                hex(0xFFB878),
                0.60 * (-(x - sx).abs() * 2.2).exp() * (1.0 - depth).powi(3),
            );
        }
        // One tree and a stone hut on the horizon.
        let (tx, ty) = (self.at(0.25), hz - 0.095);
        let leaves = ellipse(x, y, tx, ty, 0.088, 0.078)
            + (fbm(x * 26.0, y * 26.0, 4, self.seed + 12) - 0.5) * 0.75;
        if leaves < 1.0 {
            let l = noise(x * 60.0, y * 60.0, self.seed + 13);
            c = mix(
                hex(0x1E2C24),
                hex(0x8A8A44),
                (0.25 + 0.7 * l) * step(-0.09, 0.09, x - tx),
            );
        } else if (x - tx).abs() < 0.0055 && y > ty && y < hz + 0.012 {
            c = hex(0x241C1C);
        }
        let hx = self.at(0.25) + 0.17;
        if (x - hx).abs() < 0.034 && y < hz + 0.010 && y > hz - 0.026 {
            c = mix(hex(0x9A7C74), hex(0xF6C49A), step(-0.03, 0.03, x - hx));
        } else if inside(
            x,
            y,
            &[
                (hx, hz - 0.056),
                (hx + 0.042, hz - 0.025),
                (hx - 0.042, hz - 0.025),
            ],
        ) {
            c = hex(0x9C4C3C);
        }
        c
    }

    fn coffee(&self, x: f32, y: f32) -> C {
        // Planks, lit from the top left.
        let wood = [
            (0x8A5A3A, 0x4E2E1E),
            (0x5E6468, 0x34383C),
            (0xA8764A, 0x643C24),
        ][self.v];
        let plank = (y * 5.0).floor();
        let px = x + hash(plank as i32, 0, self.seed) * 5.0;
        let grain = fbm(
            px * 2.2,
            y * 60.0 + 3.0 * fbm(px * 2.0, y * 5.0, 3, self.seed),
            4,
            self.seed + 2,
        );
        let mut c = mix(hex(wood.0), hex(wood.1), 0.15 + 0.9 * grain);
        c = mul(c, 0.86 + 0.24 * hash(plank as i32, 1, self.seed));
        c = mul(
            c,
            1.0 - 0.55 * step(0.47, 0.5, ((y * 5.0).fract() - 0.5).abs()),
        );
        let (cx, cy) = (self.at(0.50), 0.52);
        let shadow = disc(x, y, cx + 0.045, cy + 0.055, 0.40, 0.07);
        c = mix(c, mul(c, 0.35), shadow);
        let (dx, dy) = (x - cx, y - cy);
        let (r, side) = (dx.hypot(dy), (-(dx + dy) / dx.hypot(dy).max(0.001)) / 1.42);
        let china = hex([0xF3EEE6, 0x2F6F78, 0xE9EEF0][self.v]);
        if r < 0.40 {
            // Saucer: a raised rim, a dip, then the cup's own shadow.
            let ring = ((r - 0.375) / 0.022).clamp(-1.0, 1.0);
            c = mul(
                china,
                0.86 + 0.13 * side * ring - 0.10 * step(0.36, 0.30, r),
            );
            c = mul(
                c,
                1.0 - 0.45 * disc(x, y, cx + 0.03, cy + 0.04, 0.285, 0.03),
            );
        }
        // Handle.
        let (hx, hy) = (dx * 0.80 - dy * 0.60, dx * 0.60 + dy * 0.80);
        if hx > 0.20 && hx < 0.355 && hy.abs() < 0.026 {
            c = mul(china, 0.95 - 0.35 * step(-0.02, 0.026, hy));
        }
        if r < 0.262 {
            c = mul(china, 0.97 + 0.06 * side);
            if r < 0.240 {
                c = mul(china, 0.70 - 0.22 * side);
            }
            if r < 0.226 {
                // Crema, with a rosetta poured into it.
                let swirl = fbm(x * 9.0, y * 9.0, 4, self.seed + 6);
                c = mix(
                    hex(0xB06A30),
                    hex(0x6A3214),
                    step(0.10, 0.23, r) * 0.85 + 0.3 * (swirl - 0.5),
                );
                let (u, v) = (dx / 0.17, dy / 0.18);
                let leaf = (u
                    / (0.95 * (1.0 - v * v).max(0.0).sqrt() * (0.75 + 0.35 * v)).max(0.01))
                .abs();
                let bands = (v * 17.0 + u.abs() * 9.0 + (swirl - 0.5) * 1.6).sin();
                let mut milk =
                    step(-0.25, 0.25, bands) * step(1.0, 0.82, leaf) * step(1.0, 0.9, v.abs());
                milk = milk.max(step(0.055, 0.025, u.abs()) * step(1.0, 0.9, v.abs()));
                let heart = ellipse(u, v, 0.0, -0.78, 0.30, 0.22);
                milk = milk.max(step(1.05, 0.9, heart));
                c = mix(c, hex(0xFBEBD0), milk * 0.95);
                c = mul(
                    c,
                    1.0 - 0.45 * step(0.200, 0.226, r) * step(-0.4, 0.8, side),
                );
            }
        }
        // A spoon on the saucer and a few beans on the table.
        let (sx, sy) = (dx * 0.42 + dy * 0.91, -dx * 0.91 + dy * 0.42);
        let bowl = ellipse(sx, sy, -0.19, -0.325, 0.052, 0.034);
        if bowl < 1.0
            || (sx > -0.15
                && sx < 0.26
                && (sy + 0.325).abs() < 0.0075 + 0.010 * step(0.12, 0.26, sx))
        {
            let shine = noise(sx * 16.0, sy * 40.0, self.seed + 8);
            c = mix(hex(0x8C9298), hex(0xF8FAFC), 0.25 + 0.75 * shine);
            if bowl < 0.8 {
                c = mix(hex(0xE8ECF0), hex(0x7A828A), step(-0.35, -0.30, sy));
            }
        }
        for i in 0..11 {
            let h = |k| hash(i, k, self.seed + 31);
            let (bx, by) = (self.at(0.04 + 0.92 * h(0)), 0.05 + 0.9 * h(1));
            if (bx - cx).hypot(by - cy) < 0.47 {
                continue;
            }
            let (s, k) = (h(2) * PI).sin_cos();
            let (u, v) = ((x - bx) * k + (y - by) * s, (y - by) * k - (x - bx) * s);
            c = mul(c, 1.0 - 0.5 * disc(u, v * 1.3, 0.006, 0.010, 0.030, 0.010));
            let e = ellipse(u, v, 0.0, 0.0, 0.031, 0.021);
            if e < 1.0 {
                c = mix(hex(0x7A4424), hex(0x2C150C), 0.25 + 0.7 * e);
                if (v - 0.004 * (u * 110.0).sin()).abs() < 0.0024 {
                    c = hex(0x180A06);
                }
            }
        }
        screen(c, hex(0xFFE8C0), 0.22 * (-(x * 1.2 + y * 1.6)).exp())
    }

    fn colour(&self, scene: Scene, x: f32, y: f32) -> C {
        match scene {
            Scene::LakeSunset => self.lake_sunset(x, y),
            Scene::Sea => self.sea(x, y),
            Scene::MistyHills => self.misty_hills(x, y),
            Scene::Portrait => self.portrait(x, y),
            Scene::CityNight => self.city_night(x, y),
            Scene::StreetBokeh => self.street_bokeh(x, y),
            Scene::Autumn => self.autumn(x, y),
            Scene::SnowPeak => self.snow_peak(x, y),
            Scene::Flower => self.flower(x, y),
            Scene::Dunes => self.dunes(x, y),
            Scene::Aurora => self.aurora(x, y),
            Scene::Beach => self.beach_from_above(x, y),
            Scene::Balloons => self.balloons(x, y),
            Scene::Lighthouse => self.lighthouse(x, y),
            Scene::Lavender => self.lavender(x, y),
            Scene::Coffee => self.coffee(x, y),
        }
    }
}

trait AsinSafe {
    fn asin_safe(self) -> f32;
}
impl AsinSafe for f32 {
    fn asin_safe(self) -> f32 {
        self.clamp(-1.0, 1.0).asin()
    }
}

#[derive(Clone, Copy)]
enum Scene {
    LakeSunset,
    Sea,
    MistyHills,
    Portrait,
    CityNight,
    StreetBokeh,
    Autumn,
    SnowPeak,
    Flower,
    Dunes,
    Aurora,
    Beach,
    Balloons,
    Lighthouse,
    Lavender,
    Coffee,
}

/// The three days on the card, oldest photo first. The gallery shows them the
/// other way round, so the last one is what Home opens with.
const DAYS: [[Scene; 16]; 3] = {
    use Scene::*;
    [
        [
            Coffee,
            Dunes,
            Lighthouse,
            Beach,
            SnowPeak,
            Portrait,
            MistyHills,
            CityNight,
            Balloons,
            Sea,
            Lavender,
            Aurora,
            Flower,
            LakeSunset,
            StreetBokeh,
            Autumn,
        ],
        [
            Lavender,
            Portrait,
            Beach,
            Aurora,
            Sea,
            Coffee,
            LakeSunset,
            StreetBokeh,
            Lighthouse,
            Balloons,
            Dunes,
            Flower,
            CityNight,
            Autumn,
            SnowPeak,
            MistyHills,
        ],
        [
            StreetBokeh,
            Coffee,
            Lavender,
            Dunes,
            Aurora,
            Lighthouse,
            Beach,
            Flower,
            Balloons,
            SnowPeak,
            Autumn,
            CityNight,
            Portrait,
            MistyHills,
            Sea,
            LakeSunset,
        ],
    ]
};

// ---- Developing and saving ----

/// The look of the film simulation the photo's maker notes name.
fn develop(c: C, film: (u16, u16)) -> C {
    let c = c.map(|v| v.clamp(0.0, 1.0));
    let mono = |r: f32, g: f32, b: f32| {
        let l = c[0] * r + c[1] * g + c[2] * b;
        lerp(l, step(0.0, 1.0, l), 0.45)
    };
    let sat = |k: f32, contrast: f32| {
        let l = c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11;
        c.map(|v| {
            let v = (l + (v - l) * k).clamp(0.0, 1.0);
            lerp(v, step(0.0, 1.0, v), contrast)
        })
    };
    match film {
        (0x300, _) => [mono(0.30, 0.59, 0.11); 3],
        (0x301, _) => [mono(0.65, 0.30, 0.05); 3],
        (0x302, _) => [mono(0.45, 0.50, 0.05); 3],
        (0x303, _) => [mono(0.15, 0.75, 0.10); 3],
        (0x310, _) => {
            let l = mono(0.30, 0.59, 0.11);
            [l.powf(0.80), l.powf(1.02) * 0.93, l.powf(1.30) * 0.78]
        }
        (_, 0x200) => sat(1.18, 0.30),
        (_, 0x120) => sat(1.02, -0.10),
        (_, 0x500) => sat(0.92, -0.05),
        (_, 0x501) => sat(0.95, 0.20),
        (_, 0x600) => sat(0.86, 0.22),
        _ => sat(1.05, 0.10),
    }
}

/// Render `w`×`h` pixels, each the mean of 3×3 samples, with a slight vignette
/// and a touch of grain that hides banding in the skies.
fn render(w: u32, h: u32, film: (u16, u16), colour: impl Fn(f32, f32) -> C) -> RgbImage {
    const N: u32 = 3;
    RgbImage::from_fn(w, h, |px, py| {
        let mut sum = [0.0; 3];
        for s in 0..N * N {
            let x = (px as f32 + (0.5 + (s % N) as f32) / N as f32) / h as f32;
            let y = (py as f32 + (0.5 + (s / N) as f32) / N as f32) / h as f32;
            let c = colour(x, y);
            sum = std::array::from_fn(|i| sum[i] + c[i].clamp(0.0, 1.0));
        }
        let c = mul(sum, 1.0 / (N * N) as f32);
        let (u, v) = (px as f32 / w as f32 - 0.5, py as f32 / h as f32 - 0.5);
        let c = develop(mul(c, 1.0 - 0.38 * (u * u + v * v)), film);
        let g = (hash(px as i32, py as i32, 5) - 0.5) * 0.008;
        Rgb(c.map(|v| ((v + g) * 255.0).round().clamp(0.0, 255.0) as u8))
    })
}

fn save(img: &RgbImage, path: &Path, quality: u8) {
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(img)
        .expect("JPEG encode");
    fs::write(path, out).expect("write picture");
}

/// Like the camera's own thumbnails: 160×120, the 3:2 picture between black bands.
fn thumbnail(img: &RgbImage) -> RgbImage {
    let h = 160 * img.height() / img.width();
    let small = imageops::resize(img, 160, h, imageops::FilterType::Triangle);
    let mut out = RgbImage::new(160, 120);
    imageops::replace(&mut out, &small, 0, (120 - h as i64) / 2);
    out
}

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/sim_photos");
    fs::create_dir_all(&dir).expect("create src/sim_photos");
    let next = std::sync::atomic::AtomicU32::new(0);
    let workers =
        std::thread::available_parallelism().map_or(4, |n| n.get().saturating_sub(2).max(1));
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= PHOTOS {
                        break;
                    }
                    let day = i as usize / 16;
                    let upright = is_upright(i);
                    let (w, h) = if upright { (640, 960) } else { (960, 640) };
                    let shot = Shot {
                        a: w as f32 / h as f32,
                        v: day,
                        seed: 1000 + 97 * i,
                    };
                    let scene = DAYS[day][i as usize % 16];
                    let mut img =
                        render(w, h, film_simulation_of(i), |x, y| shot.colour(scene, x, y));
                    if upright {
                        // Stored as the sensor saw it, lying on its side.
                        img = imageops::rotate270(&img);
                    }
                    save(&img, &dir.join(format!("{:02}.jpg", i + 1)), 76);
                    save(
                        &thumbnail(&img),
                        &dir.join(format!("{:02}t.jpg", i + 1)),
                        80,
                    );
                }
            });
        }
    });

    // Live view: a picture wider than the frame, for the simulator to pan across.
    let wide = Shot {
        a: 960.0 / 374.0,
        v: 0,
        seed: 4242,
    };
    let pan = render(960, 374, (0, 0), |x, y| wide.misty_hills(x, y));
    save(&pan, &dir.join("live.jpg"), 85);

    // The movie: 3 s of a sunset at the lake, the camera moving slowly in.
    if let Some(out) = std::env::args().nth(1) {
        let out = Path::new(&out);
        fs::create_dir_all(out).expect("create the frame directory");
        let shot = Shot {
            a: 16.0 / 9.0,
            v: 2,
            seed: 5560,
        };
        let big = render(1280, 720, (0, 0), |x, y| shot.lake_sunset(x, y));
        for n in 0..45u32 {
            let w = 1280 - 6 * n;
            let h = w * 9 / 16;
            let (x, y) = ((1280 - w) * 2 / 3, (720 - h) / 2);
            let part = imageops::crop_imm(&big, x, y, w, h).to_image();
            let f = imageops::resize(&part, 640, 360, imageops::FilterType::Triangle);
            save(&f, &out.join(format!("{n:02}.jpg")), 95);
        }
        println!(
            "ffmpeg -y -framerate 15 -i {}/%02d.jpg -c:v libx264 -profile:v baseline \
             -pix_fmt yuv420p -crf 26 -map_metadata -1 crates/fx-transport/src/sim_movie.mov",
            out.display()
        );
    }
}
