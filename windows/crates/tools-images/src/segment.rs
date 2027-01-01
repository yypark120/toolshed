//! Salient-object segmentation: "which pixels are the subject". Used by Remove Background (a large
//! model, downloaded once) and by Crop Images (a tiny one that is part of the app).

use crate::codec;
use crate::ml::Model;
use image::{DynamicImage, GrayImage, Luma};
use rayon::prelude::*;
use toolshed_kit::{bail, Result};

#[derive(Debug, Clone, Copy)]
pub struct Shape {
    /// The square the network takes.
    pub side: u32,
    pub mean: [f32; 3],
    pub std: [f32; 3],
    /// The output is logits: squash them; otherwise it is stretched to 0…1.
    pub sigmoid: bool,
}

pub const U2NET: Shape = Shape { side: 320, mean: [0.485, 0.456, 0.406], std: [0.229, 0.224, 0.225], sigmoid: false };
pub const ISNET: Shape = Shape { side: 1024, mean: [0.5, 0.5, 0.5], std: [1.0, 1.0, 1.0], sigmoid: false };
pub const BIREFNET: Shape = Shape { side: 1024, mean: [0.485, 0.456, 0.406], std: [0.229, 0.224, 0.225], sigmoid: true };

pub struct Mask {
    /// `side` × `side`, 0…1.
    pub values: Vec<f32>,
    pub side: u32,
    /// The strongest response before stretching: low means the network found nothing.
    pub peak: f32,
}

pub fn mask(model: &mut Model, shape: Shape, image: &DynamicImage) -> Result<Mask> {
    let side = shape.side;
    // The network takes a square; the picture is squeezed into it, as it was during training.
    let small = codec::resize(image, side, side)?.to_rgb8();
    let n = (side * side) as usize;
    // Scale by the brightest value, as the reference code does.
    let top = small.as_raw().iter().copied().max().unwrap_or(255).max(1) as f32;
    let mut input = vec![0f32; 3 * n];
    for (i, p) in small.pixels().enumerate() {
        for c in 0..3 {
            input[c * n + i] = (p[c] as f32 / top - shape.mean[c]) / shape.std[c];
        }
    }
    let output = model.output_names().into_iter().next().unwrap_or_default();
    let mut out = model.run(&[1, 3, side as i64, side as i64], &input, &[&output])?;
    let mut values = out.pop().unwrap_or_default();
    if values.len() < n {
        bail!("The model gave an unexpected answer.");
    }
    values.truncate(n);
    if shape.sigmoid {
        for v in &mut values {
            *v = 1.0 / (1.0 + (-*v).exp());
        }
    }
    for v in &mut values {
        if !v.is_finite() {
            *v = 0.0;
        }
    }
    let peak = values.iter().copied().fold(0f32, f32::max);
    if !shape.sigmoid {
        let low = values.iter().copied().fold(f32::INFINITY, f32::min);
        let range = (peak - low).max(1e-6);
        for v in &mut values {
            *v = (*v - low) / range;
        }
    }
    Ok(Mask { values, side, peak })
}

impl Mask {
    /// The share of the picture that is clearly subject.
    pub fn coverage(&self) -> f32 {
        self.values.iter().filter(|v| **v > 0.5).count() as f32 / self.values.len().max(1) as f32
    }

    /// The box around the subject, as fractions (x0, y0, x1, y1) from the top left.
    pub fn bounds(&self) -> Option<(f64, f64, f64, f64)> {
        let side = self.side as usize;
        let (mut x0, mut y0, mut x1, mut y1) = (side, side, 0usize, 0usize);
        for (i, v) in self.values.iter().enumerate() {
            if *v > 0.5 {
                let (x, y) = (i % side, i / side);
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
        let s = side as f64;
        (x1 > x0 && y1 > y0).then(|| (x0 as f64 / s, y0 as f64 / s, x1 as f64 / s, y1 as f64 / s))
    }

    /// The mask at the picture's own size, with its edges pulled onto the picture's edges (a fast
    /// guided filter), so hair and outlines stay sharp although the network worked much smaller.
    pub fn refined(&self, image: &DynamicImage) -> Result<GrayImage> {
        let (w, h) = (image.width(), image.height());
        let gray: GrayImage = GrayImage::from_raw(
            self.side,
            self.side,
            self.values.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect(),
        )
        .unwrap_or_else(|| GrayImage::new(self.side, self.side));
        let full = codec::resize(&DynamicImage::ImageLuma8(gray), w, h)?.to_luma8();
        // Nothing to sharpen when the picture is no bigger than what the network saw.
        if w.max(h) <= self.side {
            return Ok(full);
        }

        // Solve "mask = a · brightness + b" in small windows of a reduced copy, then apply the
        // smooth a and b to the full-size brightness.
        let guide = image.to_luma8();
        let scale = (self.side as f64 / w.max(h) as f64).min(1.0);
        let (sw, sh) = (((w as f64 * scale).round() as u32).max(1), ((h as f64 * scale).round() as u32).max(1));
        let small_guide = codec::resize(&DynamicImage::ImageLuma8(guide.clone()), sw, sh)?.to_luma8();
        let small_mask = codec::resize(&DynamicImage::ImageLuma8(full.clone()), sw, sh)?.to_luma8();
        let i: Vec<f32> = small_guide.as_raw().iter().map(|v| *v as f32 / 255.0).collect();
        let p: Vec<f32> = small_mask.as_raw().iter().map(|v| *v as f32 / 255.0).collect();
        let (sw, sh) = (sw as usize, sh as usize);
        let radius = (sw.max(sh) / 128).max(2);
        let mean_i = box_mean(&i, sw, sh, radius);
        let mean_p = box_mean(&p, sw, sh, radius);
        let corr_ii = box_mean(&i.iter().map(|v| v * v).collect::<Vec<_>>(), sw, sh, radius);
        let corr_ip = box_mean(&i.iter().zip(&p).map(|(a, b)| a * b).collect::<Vec<_>>(), sw, sh, radius);
        let mut a = vec![0f32; sw * sh];
        let mut b = vec![0f32; sw * sh];
        for k in 0..sw * sh {
            let var = corr_ii[k] - mean_i[k] * mean_i[k];
            a[k] = (corr_ip[k] - mean_i[k] * mean_p[k]) / (var + 1e-4);
            b[k] = mean_p[k] - a[k] * mean_i[k];
        }
        let a = box_mean(&a, sw, sh, radius);
        let b = box_mean(&b, sw, sh, radius);

        let mut out = full;
        let (fx, fy) = (sw as f32 / w as f32, sh as f32 / h as f32);
        out.par_chunks_mut(w as usize).enumerate().for_each(|(y, row)| {
            let gy = ((y as f32 + 0.5) * fy - 0.5).clamp(0.0, (sh - 1) as f32);
            let (y0, ty) = (gy as usize, gy.fract());
            let y1 = (y0 + 1).min(sh - 1);
            for (x, value) in row.iter_mut().enumerate() {
                let coarse = *value as f32 / 255.0;
                // Only the uncertain band around the edge is touched; solid areas stay solid.
                if !(0.02..=0.98).contains(&coarse) {
                    continue;
                }
                let gx = ((x as f32 + 0.5) * fx - 0.5).clamp(0.0, (sw - 1) as f32);
                let (x0, tx) = (gx as usize, gx.fract());
                let x1 = (x0 + 1).min(sw - 1);
                let sample = |v: &[f32]| {
                    let top = v[y0 * sw + x0] * (1.0 - tx) + v[y0 * sw + x1] * tx;
                    let bottom = v[y1 * sw + x0] * (1.0 - tx) + v[y1 * sw + x1] * tx;
                    top * (1.0 - ty) + bottom * ty
                };
                let Luma([g]) = *guide.get_pixel(x as u32, y as u32);
                let q = sample(&a) * g as f32 / 255.0 + sample(&b);
                *value = (q.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        });
        Ok(out)
    }
}

/// The mean over a (2r+1)² window, clipped at the edges.
fn box_mean(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut sum = vec![0f64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0f64;
        for x in 0..w {
            row += v[y * w + x] as f64;
            sum[(y + 1) * (w + 1) + x + 1] = sum[y * (w + 1) + x + 1] + row;
        }
    }
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
            let total = sum[y1 * (w + 1) + x1] - sum[y0 * (w + 1) + x1] - sum[y1 * (w + 1) + x0] + sum[y0 * (w + 1) + x0];
            out[y * w + x] = (total / ((x1 - x0) * (y1 - y0)) as f64) as f32;
        }
    }
    out
}
