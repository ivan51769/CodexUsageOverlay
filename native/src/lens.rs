//! Refraction of actual window pixels. Geometry and filter storage are reused
//! until the bar changes size or DPI. No clocks or animation state.
use crate::glass;

#[derive(Clone, Copy, Default)]
struct Ray {
    // Bilinear coordinates in the filtered window crop.
    index: u32,
    fx: u8,
    fy: u8,
    coverage: u8,
    rim: i8,
}

pub struct Lens {
    pub dpi: u32,
    width: usize,
    height: usize,
    step: usize,
    cols: usize,
    rows: usize,
    rays: Vec<Ray>,
    reduced: Vec<u32>,
    scratch: Vec<u32>,
}

fn channel(p: u32, shift: u32) -> i32 {
    ((p >> shift) & 255) as i32
}
fn rgb(r: i32, g: i32, b: i32) -> u32 {
    ((r.clamp(0, 255) as u32) << 16) | ((g.clamp(0, 255) as u32) << 8) | (b.clamp(0, 255) as u32)
}

fn map_rgb(f: impl Fn(u32) -> i32) -> u32 {
    rgb(f(16), f(8), f(0))
}

fn mix(a: u32, b: u32, amount: i32) -> u32 {
    map_rgb(|shift| (channel(a, shift) * (256 - amount) + channel(b, shift) * amount + 128) >> 8)
}

// Keep the full hue of a live pixel unless it would wash out the weakest
// text color. These conservative Rec. 709 bounds avoid per-pixel powf.
fn under_text(color: u32, dark: bool) -> u32 {
    let (r, g, b) = (channel(color, 16), channel(color, 8), channel(color, 0));
    if dark {
        let power = (54 * r * r + 183 * g * g + 19 * b * b) >> 8;
        if power > 72 * 72 {
            let scale = (72. * 256. / (power as f32).sqrt()) as i32;
            return mix(0, color, scale);
        }
    } else {
        let brightness = (54 * r + 183 * g + 19 * b) >> 8;
        if brightness < 199 {
            return mix(
                color,
                0xffffff,
                (199 - brightness) * 256 / (255 - brightness),
            );
        }
    }
    color
}

pub fn capsule_sample(r: f32, g: f32, b: f32, dark: bool, edge: f32) -> (f32, f32, f32) {
    let safe = under_text(rgb(r as i32, g as i32, b as i32), dark);
    let blend = |v, shift| v * edge + channel(safe, shift) as f32 * (1.0 - edge);
    (blend(r, 16), blend(g, 8), blend(b, 0))
}

fn five(line: &[u32], index: usize, span: usize, pos: usize, len: usize) -> u32 {
    // Separable binomial approximation to a Gaussian, with clamped shoulders.
    let left = index - span * pos.min(2);
    let right = index + span * (len - 1 - pos).min(2);
    let prev = if pos == 0 { index } else { index - span };
    let next = if pos + 1 == len { index } else { index + span };
    map_rgb(|s| {
        (channel(line[left], s)
            + 4 * channel(line[prev], s)
            + 6 * channel(line[index], s)
            + 4 * channel(line[next], s)
            + channel(line[right], s)
            + 8)
            >> 4
    })
}

impl Lens {
    pub fn new(width: usize, height: usize, dpi: u32) -> Self {
        let step = ((dpi + 24) / 48).clamp(2, 6) as usize;
        let (cols, rows) = (width.div_ceil(step), height.div_ceil(step));
        let mut lens = Self {
            dpi,
            width,
            height,
            step,
            cols,
            rows,
            rays: vec![Ray::default(); width * height],
            reduced: vec![0; cols * rows],
            scratch: vec![0; cols * rows],
        };
        for y in 0..height {
            for x in 0..width {
                lens.rays[y * width + x] = lens.ray(x, y, true);
            }
        }
        lens
    }

    fn ray(&self, x: usize, y: usize, refract: bool) -> Ray {
        let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
        let radius = self.height.min(self.width) as f32 * 0.5;
        let dx = x - x.clamp(radius, self.width as f32 - radius);
        let dy = y - self.height as f32 * 0.5;
        let dist = (dx * dx + dy * dy).sqrt();
        let edge = radius - dist;
        let coverage = ((edge + 0.5).clamp(0., 1.) * 255.).round() as u8;
        if coverage == 0 {
            return Ray::default();
        }
        // A flattened crown and a curved bevel. The distance-field gradient
        // gives the incident normal, Snell's law bends the ray toward it.
        // A finite optical thickness bounds the deflection at grazing angles.
        let scaled = (dist / radius).min(1.);
        let sin_i = 0.962 * scaled * scaled * scaled;
        let sin_t = sin_i / 1.48;
        let cos_i = (1. - sin_i * sin_i).sqrt();
        let cos_t = (1. - sin_t * sin_t).sqrt();
        let tangent = (sin_i * cos_t - cos_i * sin_t) / (cos_i * cos_t + sin_i * sin_t);
        let travel = if refract {
            1.04 * radius * tangent / dist.max(0.001)
        } else {
            0.
        };
        let sample = |p: f32, d: f32, len: usize| {
            let v = ((p - travel * d) / self.step as f32 - 0.5).clamp(0., (len - 1) as f32);
            (v as usize, (v.fract() * 255.).round() as u8)
        };
        let (sx, fx) = sample(x, dx, self.cols);
        let (sy, fy) = sample(y, dy, self.rows);
        let bevel = edge.max(0.) / (self.dpi as f32 / 96.).max(1.);
        let light = (-dy - 0.28 * dx) / dist.max(0.1);
        let rim = (light * 98. * (1. - bevel / 1.55).clamp(0., 1.)
            - light * 29. * (1. - (bevel - 2.1).abs() / 1.6).clamp(0., 1.)
            + light * 10. * scaled * scaled)
            .round()
            .clamp(-110., 110.) as i8;
        Ray {
            index: (sy * self.cols + sx) as u32,
            fx,
            fy,
            coverage,
            rim,
        }
    }

    pub fn filter(&mut self, src: &[u32]) {
        debug_assert_eq!(src.len(), self.width * self.height);
        let (w, h, s) = (self.width, self.height, self.step);
        for y in 0..self.rows {
            let bottom = ((y + 1) * s).min(h);
            for x in 0..self.cols {
                let right = ((x + 1) * s).min(w);
                let n = ((bottom - y * s) * (right - x * s)) as i32;
                let (mut r, mut g, mut b) = (0, 0, 0);
                for row in y * s..bottom {
                    for &p in &src[row * w + x * s..row * w + right] {
                        r += channel(p, 16);
                        g += channel(p, 8);
                        b += channel(p, 0);
                    }
                }
                self.reduced[y * self.cols + x] =
                    rgb((r + n / 2) / n, (g + n / 2) / n, (b + n / 2) / n);
            }
        }
        for i in 0..self.reduced.len() {
            self.scratch[i] = five(&self.reduced, i, 1, i % self.cols, self.cols);
        }
        for i in 0..self.scratch.len() {
            self.reduced[i] = five(&self.scratch, i, self.cols, i / self.cols, self.rows);
        }
    }

    fn sample(&self, ray: Ray) -> u32 {
        let i = ray.index as usize;
        let dx = usize::from(i % self.cols + 1 < self.cols);
        let j = if i + self.cols < self.reduced.len() {
            i + self.cols
        } else {
            i
        };
        let row = |k| mix(self.reduced[k], self.reduced[k + dx], i32::from(ray.fx));
        mix(row(i), row(j), i32::from(ray.fy))
    }

    // GDI has painted the small tile and hover masks. Replace their solid
    // fills before the glyph pass, so font smoothing sees the actual glass.
    pub fn material(&self, dst: &mut [u32], material: glass::Material, opacity: u8) {
        let card = material.palette().1;
        let card = ((card & 255) << 16) | (card & 0xff00) | (card >> 16);
        let (tint, shade) = if material.dark {
            (0x273141, 0x060d1a)
        } else {
            (0xf0f6ff, 0x365071)
        };
        for (p, &ray) in dst.iter_mut().zip(&self.rays) {
            if ray.coverage == 0 {
                *p = 0;
                continue;
            }
            let src = self.sample(ray);
            let luma = (channel(src, 16) * 54 + channel(src, 8) * 183 + channel(src, 0) * 19) >> 8;
            // Preserve more local contrast in a normal dark or light title
            // bar, including when there is no chroma for the lens to carry.
            let adjusted = if material.dark {
                7 + luma / 9 + luma.min(72) / 2
            } else {
                199 + luma / 12 + (luma - 173).max(0) * 3 / 8
            };
            let color = map_rgb(|s| adjusted + (channel(src, s) - luma) * 7 / 8);
            let density = match *p & 0x00ffffff {
                0 => 0,
                c if c == card => 15,
                _ => 55,
            };
            let tint_amount = (17 + density) * i32::from(opacity) / 100;
            let mut surface = mix(color, tint, tint_amount);
            let rim = i32::from(ray.rim);
            if rim > 0 {
                surface = mix(surface, 0xffffff, rim * 2);
            } else if rim < 0 {
                surface = mix(surface, shade, -rim);
            }
            *p = if rim.abs() > 24 {
                surface
            } else {
                under_text(surface, material.dark)
            };
        }
    }

    pub fn finish(&self, dst: &mut [u32]) {
        for (p, ray) in dst.iter_mut().zip(&self.rays) {
            let a = i32::from(ray.coverage);
            *p = match a {
                0 => 0,
                255 => 0xff000000 | *p,
                _ => ((a as u32) << 24) | map_rgb(|s| (channel(*p, s) * a + 127) / 255),
            };
        }
    }

    #[cfg(test)]
    pub fn inspect(&self, refract: bool) -> Vec<u32> {
        self.rays
            .iter()
            .enumerate()
            .map(|(i, &ray)| {
                let r = if refract {
                    ray
                } else {
                    self.ray(i % self.width, i / self.width, false)
                };
                if r.coverage > 0 {
                    0xff000000 | self.sample(r)
                } else {
                    0
                }
            })
            .collect()
    }
}

#[test]
fn neutral_hosts_retain_live_luminance_in_both_themes() {
    let mut lens = Lens::new(96, 28, 96);
    let mut dst = vec![0; 96 * 28];
    for dark in [true, false] {
        let mut last = None;
        for input in [0x000000, 0x202020, 0x404040, 0xc0c0c0, 0xffffff] {
            lens.filter(&vec![input; 96 * 28]);
            dst.fill(0);
            lens.material(
                &mut dst,
                glass::Material {
                    dark,
                    transparent: true,
                    high_contrast: false,
                },
                100,
            );
            let value = channel(dst[14 * 96 + 48], 8);
            assert!(
                last.is_none_or(|prev| prev < value),
                "neutral input was flattened"
            );
            last = Some(value);
        }
    }
}

#[test]
fn refracts_real_edges_but_preserves_flat_colors_and_the_optical_axis() {
    for (w, h, dpi) in [
        (720, 28, 96),
        (375, 35, 120),
        (1440, 56, 192),
        (900, 70, 120),
    ] {
        let mut lens = Lens::new(w, h, dpi);
        lens.filter(&vec![0x7151c0; w * h]);
        assert!(
            lens.inspect(true)
                .iter()
                .all(|&p| p == 0 || p == 0xff7151c0)
        );
        let lines: Vec<_> = (0..w * h)
            .map(|i| {
                if (i % w + i / w * 2) % 54 < 27 {
                    0x00ffffff
                } else {
                    0x00000000
                }
            })
            .collect();
        lens.filter(&lines);
        let flat = lens.inspect(false);
        let bent = lens.inspect(true);
        let mid = w * (h / 2);
        assert_eq!(&flat[mid + h..mid + w - h], &bent[mid + h..mid + w - h]);
        assert!(flat.iter().zip(&bent).filter(|(a, b)| a != b).count() > w * h / 5);
        assert_ne!(bent, lines);
    }
}

#[test]
fn both_themes_keep_alerts_and_reset_times_clear_over_saturated_inputs() {
    fn luminance(rgb: u32) -> f64 {
        let linear = |s| {
            let n = f64::from(channel(rgb, s)) / 255.;
            if n <= 0.04045 {
                n / 12.92
            } else {
                ((n + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
    }
    let mut lens = Lens::new(5, 5, 96);
    let mut minimum = 100.;
    for dark in [true, false] {
        let m = glass::Material {
            dark,
            transparent: true,
            high_contrast: false,
        };
        let (_, _, ink, muted, warning) = m.palette();
        let colors = [ink, muted, warning]
            .map(|bgr| luminance((bgr << 16 & 0xff0000) | (bgr & 0xff00) | (bgr >> 16)));
        for i in 0..4096 {
            let host = rgb((i >> 8) * 17, (i >> 4 & 15) * 17, (i & 15) * 17);
            lens.reduced.fill(host);
            for opacity in [35, 100] {
                let mut dst = [0; 25];
                lens.material(&mut dst, m, opacity);
                let base = luminance(dst[12]);
                for fg in colors {
                    let ratio = (base.max(fg) + 0.05) / (base.min(fg) + 0.05);
                    minimum = ratio.min(minimum);
                }
            }
        }
        println!("4096 inputs, dark={dark}, two tint levels, minimum contrast so far {minimum:.3}");
    }
    assert!(minimum >= 4.5, "insufficient contrast {minimum:.3}");
}
