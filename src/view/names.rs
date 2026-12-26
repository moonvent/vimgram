//! Colors of the names of people and chats: they only tell senders apart.
//! Your own name has the theme's accent; everyone else keeps one color, by
//! their id, from a palette of its own. The theme's success, warning and
//! danger are not used, so that no name looks like an error.

use iced::{Color, Theme};

use crate::tg::Sender;

/// OKLCH hues in degrees: orange, yellow, green, teal, cyan, blue, violet,
/// pink. Red (about 25) is left out.
const HUES: [f32; 8] = [55.0, 95.0, 135.0, 170.0, 210.0, 250.0, 300.0, 345.0];
const CHROMA: f32 = 0.13;
/// Lightness on a dark and on a light background.
const ON_DARK: f32 = 0.76;
const ON_LIGHT: f32 = 0.5;

/// `me` is your own user id, 0 until known.
pub fn sender_color(t: &Theme, sender: Sender, me: i64) -> Color {
    let accent = t.palette().primary;
    let id = match sender {
        Sender::User(id) if id == me => return accent,
        Sender::User(id) | Sender::Chat(id) => id,
    };
    let lightness = if t.extended_palette().is_dark { ON_DARK } else { ON_LIGHT };
    let hues = others(hue(accent));
    oklch(lightness, CHROMA, hues[(id.unsigned_abs() % hues.len() as u64) as usize])
}

/// The hues without the one closest to the accent, which is your own.
fn others(accent: f32) -> [f32; HUES.len() - 1] {
    let distance = |hue: f32| {
        let d = (hue - accent).abs() % 360.0;
        d.min(360.0 - d)
    };
    let own = (0..HUES.len()).min_by(|&a, &b| distance(HUES[a]).total_cmp(&distance(HUES[b]))).unwrap_or(0);
    std::array::from_fn(|i| HUES[if i < own { i } else { i + 1 }])
}

/// The OKLCH hue of a color, in degrees.
fn hue(color: Color) -> f32 {
    let [r, g, b, _] = color.into_linear();
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    b.atan2(a).to_degrees().rem_euclid(360.0)
}

/// A color sRGB can show: with less chroma when it has none that vivid.
fn oklch(lightness: f32, mut chroma: f32, hue: f32) -> Color {
    let (sin, cos) = hue.to_radians().sin_cos();
    loop {
        let (a, b) = (chroma * cos, chroma * sin);
        let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        let rgb = [
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
            -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        ];
        if chroma < 0.01 || rgb.iter().all(|c| (0.0..=1.0).contains(c)) {
            let [r, g, b] = rgb.map(|c| c.clamp(0.0, 1.0));
            return Color::from_linear_rgba(r, g, b, 1.0);
        }
        chroma *= 0.95;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: i64 = 42;

    #[test]
    fn your_name_has_the_accent_and_nobody_elses_does() {
        for t in Theme::ALL {
            let accent = t.palette().primary;
            assert_eq!(sender_color(t, Sender::User(ME), ME), accent);
            let mut seen: Vec<Color> = Vec::new();
            for id in 1000..1007 {
                let color = sender_color(t, Sender::User(id), ME);
                assert!(color != accent && !seen.contains(&color), "{t}: {id}");
                seen.push(color);
            }
        }
    }

    #[test]
    fn names_are_readable_and_not_red() {
        for t in Theme::ALL {
            let background = t.palette().background;
            for id in 0..7 {
                let color = sender_color(t, Sender::Chat(-id), ME);
                let contrast = color.relative_contrast(background);
                assert!(contrast >= 3.0, "{t}: {id} has a contrast of {contrast}");
                assert!((40.0..350.0).contains(&hue(color)), "{t}: {id} is red");
            }
        }
    }

    #[test]
    fn hue_goes_there_and_back() {
        for h in HUES {
            assert!((hue(oklch(ON_DARK, CHROMA, h)) - h).abs() < 1.0);
        }
        assert!(!others(248.0).contains(&250.0));
        assert!(!others(5.0).contains(&345.0));
    }
}
