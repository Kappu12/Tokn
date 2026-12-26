//! Composite the window tint, soft highlight and sampled backdrop before rounding.
use super::*;

#[derive(Default)]
pub struct Backdrop {
    frost: Option<Frost>,
    cached: Option<(i32, i32, u8, Buffer)>,
}

impl Backdrop {
    pub fn new(frost: Option<Frost>) -> Self {
        Self {
            frost,
            cached: None,
        }
    }

    pub unsafe fn paint(&mut self, target: &Buffer, w: i32, h: i32, opacity: u8) {
        if let Some((cw, ch, alpha, base)) = &self.cached
            && (*cw, *ch, *alpha) == (w, h, opacity)
        {
            BitBlt(target.dc, 0, 0, w, h, base.dc, 0, 0, SRCCOPY);
            return;
        }
        let base = Buffer::new(target.dc, w, h);
        if base.bits.is_null() {
            let brush = CreateSolidBrush(0x0029201e);
            FillRect(
                target.dc,
                &windows_sys::Win32::Foundation::RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                },
                brush,
            );
            DeleteObject(brush);
            return;
        }
        let pixels = std::slice::from_raw_parts_mut(base.bits, (w * h) as usize);
        render(pixels, w as usize, opacity, self.frost.as_ref());
        BitBlt(target.dc, 0, 0, w, h, base.dc, 0, 0, SRCCOPY);
        self.cached = Some((w, h, opacity, base));
    }
}

// Interleaved gradient noise. Share one sub-level offset between channels so
// dark ramps have no colour speckle and stay still across consecutive repaints.
fn dither(x: usize, y: usize) -> f32 {
    (52.982_918 * (0.067_110_56 * x as f32 + 0.005_837_15 * y as f32).fract()).fract()
}

fn render(pixels: &mut [u32], width: usize, opacity: u8, frost: Option<&Frost>) {
    let h = pixels.len() / width;
    let frost = frost.filter(|_| opacity < 100);
    let alpha = if frost.is_some() {
        opacity as f32 / 100.
    } else {
        1.
    };
    for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
        let v = (y as f32 + 0.5) / h as f32;
        // Same slate ramp and 185-point top light as the original two brushes.
        let glow = (1. - (y as f32 + 0.5) * 390. / (185. * width as f32)).max(0.) * 22. / 255.;
        let tint = [
            (41. - 20. * v) * alpha * (1. - glow) + 184. * glow,
            (49. - 25. * v) * alpha * (1. - glow) + 213. * glow,
            (62. - 30. * v) * alpha * (1. - glow) + 250. * glow,
        ];
        let mix = (1. - alpha) * (1. - glow);
        for (x, pixel) in row.iter_mut().enumerate() {
            let under = frost.map_or([0.; 3], |f| f.at((x as f32 + 0.5) / width as f32, v));
            let noise = dither(x, y);
            let channel = |i: usize| (tint[i] + under[i] * mix + noise) as u32;
            *pixel = 0xff000000 | (channel(0) << 16) | (channel(1) << 8) | channel(2);
        }
    }
}

// Sample only the panel footprint when opening. GDI downsamples directly
// into a tiny color grid; there is no full-resolution desktop bitmap.
pub struct Frost {
    colors: Vec<u32>,
    width: i32,
    height: i32,
}
impl Frost {
    pub unsafe fn sample(x: i32, y: i32, w: i32, h: i32) -> Option<Self> {
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return None;
        }
        let width = 24;
        let height = (h * width / w.max(1)).clamp(16, 60);
        let grid = Buffer::new(screen, width, height);
        SetStretchBltMode(grid.dc, HALFTONE);
        SetBrushOrgEx(grid.dc, 0, 0, null_mut());
        let ok = StretchBlt(grid.dc, 0, 0, width, height, screen, x, y, w, h, SRCCOPY);
        ReleaseDC(null_mut(), screen);
        if ok == 0 || grid.bits.is_null() {
            return None;
        }
        GdiFlush();
        let data = std::slice::from_raw_parts(grid.bits, (width * height) as usize);
        let mut colors = vec![0u32; data.len()];
        // Binomial weights in both axes soften the already averaged cells.
        let weights = [1u32, 4, 6, 4, 1];
        for row in 0..height {
            for col in 0..width {
                let mut rgb = [0u32; 3];
                for (j, wy) in weights.iter().enumerate() {
                    let sy = (row + j as i32 - 2).clamp(0, height - 1);
                    for (i, wx) in weights.iter().enumerate() {
                        let sx = (col + i as i32 - 2).clamp(0, width - 1);
                        let px = data[(sy * width + sx) as usize];
                        for (k, v) in rgb.iter_mut().enumerate() {
                            *v += ((px >> (8 * k)) & 255) * wx * wy;
                        }
                    }
                }
                colors[(row * width + col) as usize] =
                    0xff000000 | ((rgb[2] >> 8) << 16) | ((rgb[1] >> 8) << 8) | (rgb[0] >> 8);
            }
        }
        Some(Self {
            colors,
            width,
            height,
        })
    }

    fn at(&self, u: f32, v: f32) -> [f32; 3] {
        let x = u * (self.width - 1) as f32;
        let y = v * (self.height - 1) as f32;
        let w = self.width as usize;
        let i = y as usize * w + x as usize;
        let [a, b, c, d] = [
            self.colors[i],
            self.colors[i + 1],
            self.colors[i + w],
            self.colors[i + w + 1],
        ];
        [16, 8, 0].map(|shift: u32| {
            let channel = |n: u32| ((n >> shift) & 255) as f32;
            let top = channel(a) + (channel(b) - channel(a)) * x.fract();
            let bottom = channel(c) + (channel(d) - channel(c)) * x.fract();
            top + (bottom - top) * y.fract()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lowering_opacity_uses_the_original_sample_after_an_opaque_frame() {
        let frost = Frost {
            width: 2,
            height: 2,
            colors: vec![0xffffffff; 4],
        };
        let mut pixels = vec![0; 8 * 8];
        let mut opaque = pixels.clone();
        render(&mut opaque, 8, 100, None);
        render(&mut pixels, 8, 100, Some(&frost));
        assert_eq!(pixels, opaque);
        render(&mut pixels, 8, 75, Some(&frost));
        assert!(pixels.iter().zip(opaque).all(|(&p, original)| p > original));
    }

    #[test]
    fn dark_ramp_keeps_fractional_steps_at_125_percent() {
        let (width, height) = (488, 948);
        let frost = Frost {
            width: 24,
            height: 46,
            colors: vec![0xff17191d; 24 * 46],
        };
        let mut pixels = vec![0; width * height];
        for opacity in [75, 94, 95, 100] {
            render(&mut pixels, width, opacity, Some(&frost));
            let blue =
                |row: &[u32]| row.iter().map(|p| (p & 255) as f32).sum::<f32>() / width as f32;
            let rows: Vec<_> = pixels.chunks_exact(width).map(blue).collect();
            // The dark lower half advances less than 1/30 of a level per row.
            assert!(rows.windows(2).all(|p| (p[0] - p[1]).abs() < 0.25));
            assert!(rows[400] - rows[900] > 11.);
            let mut again = vec![0; pixels.len()];
            render(&mut again, width, opacity, Some(&frost));
            assert_eq!(pixels, again);
        }
    }
}
