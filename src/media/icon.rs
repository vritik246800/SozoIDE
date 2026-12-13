//! Windows icons and cursors (`.ico`, `.cur`; F03, TODO 2.1.5). The `image` crate refuses an
//! icon whose directory says one size and whose picture has another — common in icons made by
//! web tools — and does not know cursors at all (E94). Here the largest picture inside is found
//! by its own header, a PNG is decoded as a PNG and a BMP through a directory of one entry
//! written with its real size. Everything is bounded: the at most 65 535 entries the header
//! can count, each inside the file, and the `image` limits of every picture.

use anyhow::{Context, Result, bail, ensure};
use image::{DynamicImage, ImageFormat, ImageReader};

/// Whether `path` is an icon or a cursor, by its extension.
pub fn is_icon(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| matches!(extension.to_ascii_lowercase().as_str(), "ico" | "cur"))
}

/// The largest picture of an icon or a cursor.
pub fn decode(bytes: &[u8], limits: image::Limits) -> Result<DynamicImage> {
    let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let long =
        |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    ensure!(bytes.len() >= 6 && word(0) == 0, "Not an icon");
    ensure!(matches!(word(2), 1 | 2), "Not an icon or a cursor");
    let count = usize::from(word(4));
    ensure!(count > 0, "The icon has no pictures in it");
    ensure!(bytes.len() >= 6 + 16 * count, "The icon is cut short");
    let best = (0..count)
        .filter_map(|entry| {
            let at = 6 + 16 * entry;
            let (size, offset) = (long(at + 8) as usize, long(at + 12) as usize);
            let data = bytes.get(offset..offset.checked_add(size)?)?;
            let (width, height) = picture_size(data)?;
            Some((u64::from(width) * u64::from(height), data, width, height))
        })
        .max_by_key(|(area, ..)| *area)
        .context("No picture of the icon is inside the file")?;
    let (_, data, width, height) = best;
    let mut reader = if data.starts_with(PNG) {
        ImageReader::with_format(std::io::Cursor::new(data.to_vec()), ImageFormat::Png)
    } else {
        // A directory of one entry, of the size the picture says.
        let side = |pixels: u32| -> Result<u8> {
            match pixels {
                1..=255 => Ok(pixels as u8),
                256 => Ok(0),
                _ => bail!("An icon picture of {pixels} pixels is not one Windows makes"),
            }
        };
        let mut single = vec![0, 0, 1, 0, 1, 0, side(width)?, side(height)?, 0, 0, 1, 0];
        single.extend(word_at(data, 14).to_le_bytes());
        single.extend((data.len() as u32).to_le_bytes());
        single.extend(22u32.to_le_bytes());
        single.extend_from_slice(data);
        ImageReader::with_format(std::io::Cursor::new(single), ImageFormat::Ico)
    };
    reader.limits(limits);
    reader
        .decode()
        .context("The icon's picture could not be read")
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Width and height of a PNG (its `IHDR`) or of a BMP inside an icon (its header, whose height
/// counts the mask too).
fn picture_size(data: &[u8]) -> Option<(u32, u32)> {
    let long = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
    };
    if data.starts_with(PNG) {
        let big = |at: usize| -> Option<u32> {
            Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
        };
        return Some((big(16)?, big(20)?)).filter(|(w, h)| *w > 0 && *h > 0);
    }
    let (header, width, height) = (long(0)?, long(4)? as i32, long(8)? as i32);
    (header >= 40 && width > 0 && height > 1).then_some((width as u32, height as u32 / 2))
}

fn word_at(data: &[u8], at: usize) -> u16 {
    data.get(at..at + 2)
        .map_or(0, |bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An icon (`kind` 1) or a cursor (2) of BMP entries `(pixels, bits)`, as Windows writes
    /// them: the header, the palette, the colours and the AND mask.
    fn icon(kind: u16, entries: &[(u32, u16)]) -> Vec<u8> {
        let images: Vec<(u32, u16, Vec<u8>)> = entries
            .iter()
            .map(|&(size, bits)| {
                let mut image = Vec::new();
                image.extend(40u32.to_le_bytes());
                image.extend((size as i32).to_le_bytes());
                image.extend((size as i32 * 2).to_le_bytes());
                image.extend(1u16.to_le_bytes());
                image.extend(bits.to_le_bytes());
                image.extend([0u8; 24]);
                if bits <= 8 {
                    for index in 0..(1u32 << bits) {
                        image.extend([(index * 37) as u8, (index * 91) as u8, 9, 0]);
                    }
                }
                let row = ((size * u32::from(bits)).div_ceil(32) * 4) as usize;
                for y in 0..size as usize {
                    image.extend((0..row).map(|x| ((x + y) * 7) as u8 | 0x80));
                }
                image.extend(vec![0u8; (size.div_ceil(32) * 4 * size) as usize]);
                (size, bits, image)
            })
            .collect();
        let mut file = [0u16, kind, images.len() as u16]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<_>>();
        let mut offset = 6 + 16 * images.len() as u32;
        for (size, bits, image) in &images {
            let side = if *size >= 256 { 0 } else { *size as u8 };
            file.extend([side, side, 0, 0]);
            file.extend(1u16.to_le_bytes());
            file.extend(bits.to_le_bytes());
            file.extend((image.len() as u32).to_le_bytes());
            file.extend(offset.to_le_bytes());
            offset += image.len() as u32;
        }
        for (_, _, image) in images {
            file.extend(image);
        }
        file
    }

    /// An icon of one PNG, its directory entry saying the size as Windows would (0 for 256
    /// and more).
    fn png_icon(pixels: u32) -> Vec<u8> {
        let picture = image::RgbaImage::from_pixel(pixels, pixels, image::Rgba([1, 2, 3, 128]));
        let mut png = Vec::new();
        picture
            .write_to(&mut std::io::Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let side = if pixels >= 256 { 0 } else { pixels as u8 };
        let mut file = vec![0, 0, 1, 0, 1, 0, side, side, 0, 0, 1, 0, 32, 0];
        file.extend((png.len() as u32).to_le_bytes());
        file.extend(22u32.to_le_bytes());
        file.extend(png);
        file
    }

    fn size(bytes: &[u8]) -> Result<(u32, u32)> {
        decode(bytes, image::Limits::default()).map(|picture| (picture.width(), picture.height()))
    }

    #[test]
    fn every_kind_of_ico_opens_as_a_picture() {
        for bits in [1, 4, 8, 24, 32] {
            assert_eq!(
                size(&icon(1, &[(32, bits)])).unwrap(),
                (32, 32),
                "{bits} bits"
            );
        }
        // Several sizes: the largest, 256 written as 0.
        assert_eq!(
            size(&icon(1, &[(16, 32), (48, 32), (256, 32), (32, 8)])).unwrap(),
            (256, 256)
        );
        // A PNG inside, with an alpha channel.
        let png = png_icon(64);
        let picture = decode(&png, image::Limits::default()).unwrap().to_rgba8();
        assert_eq!((picture.width(), picture.get_pixel(0, 0)[3]), (64, 128));
        // The directory says another size than the picture (web tools): the picture wins.
        let mut wrong = png_icon(64);
        (wrong[6], wrong[7]) = (32, 32);
        assert_eq!(size(&wrong).unwrap(), (64, 64));
        let mut wrong = icon(1, &[(32, 32)]);
        (wrong[6], wrong[7]) = (16, 16);
        assert_eq!(size(&wrong).unwrap(), (32, 32));
        // A 512-pixel PNG, which no directory byte can say.
        assert_eq!(size(&png_icon(512)).unwrap(), (512, 512));
        // A cursor.
        assert_eq!(size(&icon(2, &[(32, 32)])).unwrap(), (32, 32));
        assert!(is_icon(std::path::Path::new("a.CUR")) && is_icon(std::path::Path::new("b.ico")));
        assert!(!is_icon(std::path::Path::new("ico")));
    }

    #[test]
    fn hostile_icons_say_why_and_never_panic() {
        // No pictures, cut short, not an icon, empty.
        let mut none = icon(1, &[(32, 32)]);
        (none[4], none[5]) = (0, 0);
        assert!(size(&none).unwrap_err().to_string().contains("no pictures"));
        let whole = icon(1, &[(32, 32)]);
        for cut in [0, 3, 6, 21, 40, 100, whole.len() - 1] {
            assert!(size(&whole[..cut]).is_err(), "cut at {cut}");
        }
        assert!(size(b"GIF89a....").is_err());
        // A huge count says the directory is cut short.
        let mut many = icon(1, &[(32, 32)]);
        (many[4], many[5]) = (0xFF, 0xFF);
        assert!(size(&many).is_err());
        // An offset past the end, or one that overflows: no picture inside.
        let mut away = icon(1, &[(32, 32)]);
        away[18..22].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(size(&away).unwrap_err().to_string().contains("No picture"));
        // A declared size far over the limits.
        let mut huge = icon(1, &[(32, 32)]);
        huge[22 + 4..22 + 8].copy_from_slice(&100_000i32.to_le_bytes());
        huge[22 + 8..22 + 12].copy_from_slice(&200_000i32.to_le_bytes());
        assert!(size(&huge).is_err());
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(100);
        assert!(decode(&png_icon(512), limits).is_err());
    }
}
