//! The user's own profile.

use std::path::{Path, PathBuf};

use image::ImageDecoder;

use super::*;

/// Telegram's limit for each part of a name.
pub const NAME_MAX: usize = 64;

/// Side of the picture sent: what Telegram keeps at most.
const AVATAR_SIDE: u32 = 1280;

pub async fn set_name(first: String, last: String) -> Res<()> {
    functions::set_name(first, last, client()).await.map_err(err)
}

/// TDLib cuts a longer text silently, so it is refused here.
pub async fn set_bio(bio: String) -> Res<()> {
    let max = match functions::get_option("bio_length_max".into(), client()).await {
        Ok(enums::OptionValue::Integer(v)) if v.value > 0 => v.value as usize,
        _ => 70,
    };
    let len = bio.chars().count();
    if len > max {
        return Err(format!("The bio is too long: {len} characters, at most {max}"));
    }
    functions::set_bio(bio, client()).await.map_err(err)
}

/// The middle of a picture as a square JPEG, upright.
fn square_jpeg(path: &Path, to: &Path) -> Result<(), String> {
    let text = |e: image::ImageError| format!("Can't read the picture: {e}");
    let reader = image::ImageReader::open(path).and_then(|r| r.with_guessed_format()).map_err(|e| e.to_string())?;
    let mut decoder = reader.into_decoder().map_err(text)?;
    let orientation = decoder.orientation().map_err(text)?;
    let mut picture = image::DynamicImage::from_decoder(decoder).map_err(text)?;
    picture.apply_orientation(orientation);
    let side = picture.width().min(picture.height());
    let (x, y) = ((picture.width() - side) / 2, (picture.height() - side) / 2);
    let mut square = picture.crop_imm(x, y, side, side);
    if side > AVATAR_SIDE {
        square = square.resize_exact(AVATAR_SIDE, AVATAR_SIDE, image::imageops::FilterType::Lanczos3);
    }
    // JPEG has no transparency: white shows through, not black.
    let mut flat = image::RgbaImage::from_pixel(square.width(), square.height(), image::Rgba([255; 4]));
    image::imageops::overlay(&mut flat, &square.to_rgba8(), 0, 0);
    let file = std::fs::File::create(to).map_err(|e| e.to_string())?;
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::BufWriter::new(file), 92);
    image::DynamicImage::ImageRgba8(flat).to_rgb8().write_with_encoder(encoder).map_err(text)
}

pub async fn set_avatar(path: PathBuf) -> Res<()> {
    let to = std::env::temp_dir().join(format!("vimgram-avatar-{}.jpg", std::process::id()));
    let made = to.clone();
    tokio::task::spawn_blocking(move || square_jpeg(&path, &made)).await.map_err(|e| e.to_string())??;
    let photo = enums::InputChatPhoto::Static(types::InputChatPhotoStatic {
        photo: enums::InputFile::Local(types::InputFileLocal { path: to.to_string_lossy().into_owned() }),
    });
    let result = functions::set_profile_photo(photo, false, client()).await.map_err(err);
    let _ = std::fs::remove_file(to);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_avatar_is_the_middle_of_the_picture() {
        let dir = std::env::temp_dir().join(format!("vimgram-avatar-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("a.png"), dir.join("a.jpg"));
        // Red with a clear middle square.
        let picture = image::RgbaImage::from_fn(300, 100, |x, _| {
            if (100..200).contains(&x) { image::Rgba([0, 0, 0, 0]) } else { image::Rgba([255, 0, 0, 255]) }
        });
        picture.save(&from).unwrap();
        square_jpeg(&from, &to).unwrap();
        let made = image::open(&to).unwrap().to_rgb8();
        assert_eq!(made.dimensions(), (100, 100));
        assert!(made.get_pixel(50, 50).0.iter().all(|&c| c > 240));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
