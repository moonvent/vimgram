//! UI typefaces and emoji rendering.
//!
//! iced draws text with cosmic-text + swash, which renders bitmap (CBDT)
//! and COLRv0 color fonts but not COLRv1. Fedora and others now ship Noto
//! Color Emoji only as COLRv1, so every emoji came out as blank space. Faces
//! that can't be drawn are dropped from the font database and a drawable
//! emoji font is loaded instead.

use std::borrow::Cow;
use std::path::PathBuf;

use iced::Font;
use iced::advanced::graphics::text::{cosmic_text::fontdb, font_system};

const DYSLEXIC: &str = "OpenDyslexic";
const DYSLEXIC_FONTS: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/OpenDyslexic-Regular.otf"),
    include_bytes!("../assets/fonts/OpenDyslexic-Bold.otf"),
    include_bytes!("../assets/fonts/OpenDyslexic-Italic.otf"),
    include_bytes!("../assets/fonts/OpenDyslexic-Bold-Italic.otf"),
];

pub struct Typeface {
    pub family: String,
    system: String,
    /// Every family installed, sorted, for `:font` completion.
    pub families: Vec<String>,
}

impl Typeface {
    /// The family from the config, else Inter when installed, else the
    /// system's; also names a requested family that isn't installed.
    pub fn startup(requested: Option<&str>) -> (Self, Option<String>) {
        let mut fonts = font_system().write().expect("Write font system");
        let db = fonts.raw().db_mut();
        let system = db.family_name(&fontdb::Family::SansSerif).to_owned();
        let chosen = requested.and_then(|name| resolve_family(db, name, &system));
        let unknown = requested.filter(|_| chosen.is_none()).map(str::to_owned);
        let family = chosen.or_else(|| find_family(db, "Inter")).unwrap_or_else(|| system.clone());
        db.set_sans_serif_family(family.clone());
        let mut families: Vec<String> = db.faces().flat_map(|face| &face.families).map(|(family, _)| family.clone()).collect();
        families.sort_unstable_by_key(|f| f.to_lowercase());
        families.dedup();
        (Self { family, system, families }, unknown)
    }

    /// Switch to `name` (`dyslexic` and `default` too) while running;
    /// `None` when no such family is installed.
    pub fn set(&mut self, name: &str) -> Option<&str> {
        let mut fonts = font_system().write().expect("Write font system");
        let family = resolve_family(fonts.raw().db(), name, &self.system)?;
        fonts.raw().db_mut().set_sans_serif_family(family.clone());
        // iced reshapes every paragraph once the font system's version
        // changes, and only loading a font raises it: an empty one loads
        // nothing.
        fonts.load_font(Cow::Owned(Vec::new()));
        self.family = family;
        Some(&self.family)
    }
}

fn resolve_family(db: &fontdb::Database, name: &str, system: &str) -> Option<String> {
    let name = match name.to_lowercase().as_str() {
        "default" | "system" => return Some(system.to_owned()),
        "dyslexic" => DYSLEXIC,
        _ => name,
    };
    find_family(db, name)
}

fn find_family(db: &fontdb::Database, name: &str) -> Option<String> {
    let wanted = name.to_lowercase();
    db.faces()
        .flat_map(|face| &face.families)
        .find(|(family, _)| family.to_lowercase() == wanted)
        .map(|(family, _)| family.clone())
}

/// The color emoji font loaded by `setup`. Emoji have to ask for it: plain
/// fonts like DejaVu Sans have outline versions of some (😁, 😎, ❤, ⚡)
/// that would be picked first.
pub const EMOJI: Font = Font::with_name("Noto Color Emoji");

/// Starts an emoji (variation selectors, ZWJ sequences, skin tones and
/// keycaps continue one).
fn emoji_start(c: char, next: Option<char>) -> bool {
    matches!(c as u32, 0x1F000..=0x1FAFF | 0x2300..=0x23FF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x3030 | 0x303D | 0x3297 | 0x3299)
        || next == Some('\u{FE0F}')
}

fn emoji_continues(c: char) -> bool {
    matches!(c as u32, 0x200D | 0xFE0E | 0xFE0F | 0x20E3 | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F)
}

/// Split text into runs of emoji (`true`) and everything else.
pub fn emoji_runs(text: &str) -> Vec<(&str, bool)> {
    let mut runs: Vec<(&str, bool)> = Vec::new();
    let mut start = 0;
    let mut in_emoji = false;
    let mut prev = None;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let next = chars.peek().map(|&(_, n)| n);
        // A ZWJ joins whatever follows into the same emoji.
        let joined = prev == Some('\u{200D}');
        let emoji = emoji_start(c, next) || (in_emoji && (emoji_continues(c) || joined));
        prev = Some(c);
        if emoji != in_emoji && i > start {
            runs.push((&text[start..i], in_emoji));
            start = i;
        }
        in_emoji = emoji;
    }
    if start < text.len() {
        runs.push((&text[start..], in_emoji));
    }
    runs
}

/// Where `scripts/fetch-emoji.sh` puts Noto Color Emoji (CBDT).
pub fn emoji_font_path() -> PathBuf {
    crate::config::dirs().data_dir().join("fonts/NotoColorEmoji.ttf")
}

/// The copy shipped with a packaged build: `fonts\` next to `bin\`.
fn bundled_font_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.parent()?.join("fonts/NotoColorEmoji.ttf"))
}

/// Load UI fonts and fix emoji before the first frame.
pub fn setup() -> Result<(), String> {
    let mut fonts = font_system().write().map_err(|_| "font system poisoned".to_string())?;
    for bytes in DYSLEXIC_FONTS {
        fonts.load_font(Cow::Borrowed(bytes));
    }

    let path = emoji_font_path();
    let bytes = std::fs::read(&path)
        .or_else(|e| bundled_font_path().and_then(|p| std::fs::read(p).ok()).ok_or(e))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    remove_undrawable(fonts.raw().db_mut());
    fonts.load_font(bytes.into());
    Ok(())
}

/// Remove color fonts that only have COLRv1 glyphs (no outlines, no
/// bitmaps, no COLRv0 layers): cosmic-text picks them for emoji and then
/// draws nothing.
pub fn remove_undrawable(db: &mut fontdb::Database) -> usize {
    let ids: Vec<fontdb::ID> = db
        .faces()
        .filter(|face| face.families.iter().any(|(name, _)| name.contains("Emoji")))
        .map(|face| face.id)
        .collect();
    let mut removed = 0;
    for id in ids {
        let undrawable = db
            .with_face_data(id, colrv1_only)
            .unwrap_or(false);
        if undrawable {
            db.remove_face(id);
            removed += 1;
        }
    }
    removed
}

fn colrv1_only(data: &[u8], index: u32) -> bool {
    let Some(tables) = tables(data, index) else {
        return false;
    };
    let find = |tag: &[u8; 4]| tables.iter().find(|(t, _)| t == tag).map(|(_, offset)| *offset);
    if find(b"CBDT").is_some() || find(b"sbix").is_some() {
        return false;
    }
    match find(b"COLR") {
        Some(offset) => read_u16(data, offset) == Some(1),
        None => false,
    }
}

fn read_u16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn read_u32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// Table tags and offsets of an OpenType font (or one face of a collection).
fn tables(data: &[u8], index: u32) -> Option<Vec<([u8; 4], usize)>> {
    let start = if data.get(..4)? == b"ttcf" {
        read_u32(data, 12 + 4 * index as usize)? as usize
    } else {
        0
    };
    let count = read_u16(data, start + 4)? as usize;
    (0..count)
        .map(|i| {
            let record = start + 12 + 16 * i;
            let tag: [u8; 4] = data.get(record..record + 4)?.try_into().ok()?;
            Some((tag, read_u32(data, record + 8)? as usize))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::advanced::graphics::text::cosmic_text::{
        Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent,
    };

    #[test]
    fn bundled_typeface_shapes_without_system_fonts() {
        let mut db = fontdb::Database::new();
        for bytes in DYSLEXIC_FONTS {
            db.load_font_data(bytes.to_vec());
        }
        assert_eq!(resolve_family(&db, "DySlExIc", "System").as_deref(), Some(DYSLEXIC));
        assert_eq!(resolve_family(&db, "oPeNdYsLeXiC", "System").as_deref(), Some(DYSLEXIC));
        assert_eq!(resolve_family(&db, "DEFAULT", "System").as_deref(), Some("System"));
        assert_eq!(resolve_family(&db, "Inter", "System"), None);

        let size = crate::view::TEXT;
        let shape = |fonts: &mut FontSystem, text: &str, attrs: Attrs<'_>| {
            let mut buffer = Buffer::new(fonts, Metrics::new(size, size * 1.5));
            buffer.set_text(fonts, text, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(fonts, false);
            let glyph = &buffer.layout_runs().next().unwrap().glyphs[0];
            assert_ne!(glyph.glyph_id, 0, "{text}");
            (glyph.font_id, glyph.w)
        };
        db.set_sans_serif_family(DYSLEXIC);
        let mut fonts = FontSystem::new_with_locale_and_db("en-US".into(), db);
        for weight in [fontdb::Weight::NORMAL, fontdb::Weight::BOLD] {
            for style in [fontdb::Style::Normal, fontdb::Style::Italic] {
                let (id, _) = shape(&mut fonts, "Я", Attrs::new().weight(weight).style(style));
                let face = fonts.db().face(id).unwrap();
                assert_eq!(face.style, style);
                assert_eq!(face.weight.0 >= fontdb::Weight::BOLD.0, weight == fontdb::Weight::BOLD);
            }
        }
        let (_, ch) = shape(&mut fonts, "0", Attrs::new());
        eprintln!("{DYSLEXIC} at {size} px: {ch:.3} px/ch");

        let mut fonts = FontSystem::new();
        if let Some(inter) = find_family(fonts.db(), "Inter") {
            fonts.db_mut().set_sans_serif_family(inter);
            let (_, ch) = shape(&mut fonts, "0", Attrs::new());
            eprintln!("Inter at {size} px: {ch:.3} px/ch");
        }
    }

    #[test]
    fn reads_table_directory() {
        // Minimal font header with one COLR table (version 1) and no bitmaps.
        let mut font = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        font.extend_from_slice(b"COLR");
        font.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 28, 0, 0, 0, 2]);
        font.extend_from_slice(&[0, 1]);
        assert!(colrv1_only(&font, 0));
        font[28..30].copy_from_slice(&[0, 0]);
        assert!(!colrv1_only(&font, 0));
    }

    #[test]
    fn splits_emoji_runs() {
        assert_eq!(emoji_runs("hi 😁!"), [("hi ", false), ("😁", true), ("!", false)]);
        assert_eq!(emoji_runs("❤‍🔥 👨‍💻👍🏽"), [("❤‍🔥", true), (" ", false), ("👨‍💻👍🏽", true)]);
        assert_eq!(emoji_runs("1️⃣ ok"), [("1️⃣", true), (" ok", false)]);
        assert_eq!(emoji_runs("plain"), [("plain", false)]);
        assert!(emoji_runs("").is_empty());
    }

    /// Emoji that plain fonts also have as outlines come out in color when
    /// they ask for the emoji font.
    #[test]
    fn outline_emoji_use_the_color_font() {
        let Ok(bytes) = std::fs::read(emoji_font_path()) else {
            eprintln!("skipped: emoji font missing (scripts/fetch-emoji.sh)");
            return;
        };
        let mut fonts = FontSystem::new();
        remove_undrawable(fonts.db_mut());
        fonts.db_mut().load_font_data(bytes);
        let mut cache = SwashCache::new();
        let attrs = Attrs::new().family(Family::Name("Noto Color Emoji"));
        for emoji in ["😁", "😎", "❤", "⚡"] {
            let mut buffer = Buffer::new(&mut fonts, Metrics::new(14.0, 18.0));
            buffer.set_text(&mut fonts, emoji, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(&mut fonts, false);
            let glyph = buffer.layout_runs().next().unwrap().glyphs[0].physical((0.0, 0.0), 1.0);
            let image = cache.get_image_uncached(&mut fonts, glyph.cache_key).expect("emoji glyph");
            assert_eq!(image.content, SwashContent::Color, "{emoji}");
        }
    }

    /// With the fix, an emoji rasterizes to a color bitmap instead of nothing.
    #[test]
    fn emoji_render_in_color() {
        let path = emoji_font_path();
        let Ok(bytes) = std::fs::read(&path) else {
            eprintln!("skipped: {} missing (scripts/fetch-emoji.sh)", path.display());
            return;
        };
        let mut fonts = FontSystem::new();
        remove_undrawable(fonts.db_mut());
        fonts.db_mut().load_font_data(bytes);

        let mut buffer = Buffer::new(&mut fonts, Metrics::new(32.0, 40.0));
        buffer.set_text(&mut fonts, "🎤", &Attrs::new(), Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fonts, false);
        let mut cache = SwashCache::new();
        let glyph = buffer.layout_runs().next().unwrap().glyphs[0].physical((0.0, 0.0), 1.0);
        let image = cache.get_image_uncached(&mut fonts, glyph.cache_key).expect("emoji glyph");
        assert_eq!(image.content, SwashContent::Color);
        assert!(image.placement.width > 0);
    }
}
