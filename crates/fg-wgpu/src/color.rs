/// Color utilities: HSL conversion, degree-based palette, and golden-angle hue distribution.

use std::sync::atomic::{AtomicU32, Ordering};

/// Global node color (R, G, B) and glow alpha, stored as f32 bits in AtomicU32.
static NODE_R: AtomicU32 = AtomicU32::new(0x3F4C_CCCD); // 0.8
static NODE_G: AtomicU32 = AtomicU32::new(0x3F59_999A); // 0.85
static NODE_B: AtomicU32 = AtomicU32::new(0x3F80_0000); // 1.0
static NODE_ALPHA: AtomicU32 = AtomicU32::new(0x3F80_0000); // 1.0
/// Generation counter — bumped on each `set_node_color` call.
static NODE_COLOR_GEN: AtomicU32 = AtomicU32::new(0);

/// Set the global node color from JS. Values in 0.0..1.0.
pub fn set_node_color(r: f32, g: f32, b: f32, alpha: f32) {
    NODE_R.store(r.to_bits(), Ordering::Relaxed);
    NODE_G.store(g.to_bits(), Ordering::Relaxed);
    NODE_B.store(b.to_bits(), Ordering::Relaxed);
    NODE_ALPHA.store(alpha.to_bits(), Ordering::Relaxed);
    NODE_COLOR_GEN.fetch_add(1, Ordering::Relaxed);
}

/// Read current node base color.
pub fn node_base_color() -> [f32; 3] {
    [
        f32::from_bits(NODE_R.load(Ordering::Relaxed)),
        f32::from_bits(NODE_G.load(Ordering::Relaxed)),
        f32::from_bits(NODE_B.load(Ordering::Relaxed)),
    ]
}

/// Read current glow alpha peak.
pub fn node_glow_alpha() -> f32 {
    f32::from_bits(NODE_ALPHA.load(Ordering::Relaxed))
}

/// Read current generation counter.
pub fn node_color_generation() -> u32 {
    NODE_COLOR_GEN.load(Ordering::Relaxed)
}

/// Convert HSL to RGB (h in 0..1, s in 0..1, l in 0..1).
pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    if s == 0.0 {
        return [l, l, l];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue_to_rgb = |t: f32| -> f32 {
        let t = ((t % 1.0) + 1.0) % 1.0;
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [hue_to_rgb(h + 1.0 / 3.0), hue_to_rgb(h), hue_to_rgb(h - 1.0 / 3.0)]
}

/// Compute node color from degree.
///
/// Monochrome blue theme: low degree → dim blue, high degree → bright cyan-white.
/// All nodes share the same blue hue family for a cohesive neural-network look.
pub fn degree_color(degree: u32, max_degree: u32, _cluster: usize) -> [f32; 3] {
    #[expect(clippy::cast_precision_loss, reason = "degree fits in f32")]
    let t = if max_degree > 0 {
        (degree as f32 / max_degree as f32).sqrt()
    } else {
        0.0
    };

    let base = node_base_color();
    // Slight brightness variation by degree.
    let r = base[0] + t * 0.05;
    let g = base[1] + t * 0.1;
    let b = base[2] + t * 0.1;

    [r.min(1.0), g.min(1.0), b.min(1.0)]
}

/// Simple pseudo-random f32 in `[0, 1)` from a seed index.
pub fn pseudo_random(seed: u32) -> f32 {
    // xorshift-style hash.
    let mut x = seed.wrapping_mul(2_654_435_761);
    x ^= x >> 16;
    x = x.wrapping_mul(2_246_822_507);
    x ^= x >> 13;
    x = x.wrapping_mul(3_266_489_917);
    x ^= x >> 16;
    #[expect(clippy::cast_precision_loss, reason = "hash value fits in f32 range")]
    let f = (x & 0x00FF_FFFF) as f32 / 16_777_216.0;
    f
}
