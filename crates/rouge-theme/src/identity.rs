use crate::Rgba;

pub const IDENTITY_SLOTS: usize = HUES.len();

#[must_use]
pub fn identity(slot: usize, dark: bool) -> Rgba {
    let hue = HUES[slot % IDENTITY_SLOTS];
    let (lightness, chroma) = if dark { DARK } else { LIGHT };
    oklch(lightness, chroma, hue)
}

#[must_use]
pub fn identity_slot(id: &str) -> usize {
    let hash = id.bytes().fold(0usize, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(usize::from(byte))
    });
    hash % IDENTITY_SLOTS
}

fn oklch(lightness: f32, chroma: f32, hue: f32) -> Rgba {
    let mut chroma = chroma;
    loop {
        if let Some(rgb) = linear_srgb(lightness, chroma, hue) {
            return encode(rgb);
        }
        chroma -= GAMUT_STEP;
        if chroma <= 0.0 {
            return encode(linear_srgb(lightness, 0.0, hue).unwrap_or([lightness; 3]));
        }
    }
}

fn linear_srgb(lightness: f32, chroma: f32, hue: f32) -> Option<[f32; 3]> {
    let (green_red, blue_yellow) = (
        chroma * hue.to_radians().cos(),
        chroma * hue.to_radians().sin(),
    );
    let long = (lightness + 0.396_337_78 * green_red + 0.215_803_76 * blue_yellow).powi(3);
    let medium = (lightness - 0.105_561_346 * green_red - 0.063_854_17 * blue_yellow).powi(3);
    let short = (lightness - 0.089_484_18 * green_red - 1.291_485_5 * blue_yellow).powi(3);
    let rgb = [
        4.076_741_7 * long - 3.307_711_6 * medium + 0.230_969_94 * short,
        -1.268_438 * long + 2.609_757_4 * medium - 0.341_319_38 * short,
        -0.004_196_086_3 * long - 0.703_418_6 * medium + 1.707_614_7 * short,
    ];
    rgb.iter()
        .all(|channel| (0.0..=1.0).contains(channel))
        .then_some(rgb)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "each channel is clamped to one byte"
)]
fn encode([r, g, b]: [f32; 3]) -> Rgba {
    let gamma = |channel: f32| {
        let channel = channel.clamp(0.0, 1.0);
        let encoded = if channel <= 0.003_130_8 {
            channel * 12.92
        } else {
            1.055 * channel.powf(1.0 / 2.4) - 0.055
        };
        (encoded * 255.0).round() as u8
    };
    Rgba::new(gamma(r), gamma(g), gamma(b), u8::MAX)
}

const HUES: [f32; 8] = [10.0, 85.0, 125.0, 155.0, 210.0, 255.0, 290.0, 330.0];
const LIGHT: (f32, f32) = (0.5, 0.14);
const DARK: (f32, f32) = (0.8, 0.1);
const GAMUT_STEP: f32 = 0.005;
