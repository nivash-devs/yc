//! Reads text out of pictures with the OCR that comes with the operating system.
use anyhow::Result;
use image::DynamicImage;

/// Text in one place on a page. `y` grows downwards.
#[derive(Clone, Debug)]
pub struct Piece {
    pub text: String,
    pub left: f32,
    pub right: f32,
    pub y: f32,
    pub height: f32,
}

#[cfg(windows)]
pub fn read(image: &DynamicImage) -> Result<Vec<Piece>> {
    use anyhow::Context;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    let engine =
        OcrEngine::TryCreateFromUserProfileLanguages().context("Windows has no text recognition language installed")?;
    let image = fit(image, OcrEngine::MaxImageDimension()?);
    let mut pixels = image.to_rgba8();
    for pixel in pixels.pixels_mut() {
        // Flatten transparency onto white, then swap to the BGRA order Windows wants
        let alpha = pixel.0[3] as u32;
        for channel in &mut pixel.0[..3] {
            *channel = ((*channel as u32 * alpha + 255 * (255 - alpha)) / 255) as u8;
        }
        pixel.0[3] = 255;
        pixel.0.swap(0, 2);
    }
    let writer = DataWriter::new()?;
    writer.WriteBytes(pixels.as_raw())?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer()?,
        BitmapPixelFormat::Bgra8,
        pixels.width() as i32,
        pixels.height() as i32,
    )?;
    let result = engine.RecognizeAsync(&bitmap)?.join()?;
    let mut pieces = Vec::new();
    for line in result.Lines()? {
        let mut words = Vec::new();
        for word in line.Words()? {
            words.push((word.Text()?.to_string_lossy(), word.BoundingRect()?));
        }
        // The middle of the whole line, since single words differ in height
        let top = words.iter().map(|(_, r)| r.Y).fold(f32::MAX, f32::min);
        let bottom = words.iter().map(|(_, r)| r.Y + r.Height).fold(f32::MIN, f32::max);
        let height = bottom - top;
        let first = pieces.len();
        for (text, place) in words {
            let right = place.X + place.Width;
            match pieces[first..].last_mut() {
                Some(Piece { text: before, right: end, .. }) if place.X - *end < 1.5 * height => {
                    before.push(' ');
                    before.push_str(&text);
                    *end = right;
                }
                _ => pieces.push(Piece { text, left: place.X, right, y: top + height / 2.0, height }),
            }
        }
    }
    Ok(pieces)
}

/// macOS reads text in any direction, but its places only make rows and columns once the page is upright.
#[cfg(target_os = "macos")]
pub fn read(image: &DynamicImage) -> Result<Vec<Piece>> {
    let (pieces, turn) = recognize(image)?;
    let upright = match turn {
        Turn::None => return Ok(pieces),
        Turn::Right => image.rotate90(),
        Turn::Around => image.rotate180(),
        Turn::Left => image.rotate270(),
    };
    Ok(recognize(&upright)?.0)
}

/// What brings a page upright, clockwise.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
enum Turn {
    None,
    Right,
    Around,
    Left,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl Turn {
    /// For text that runs this way, with `down` growing downwards.
    fn of(across: f64, down: f64) -> Self {
        match (across.abs() >= down.abs(), across >= 0.0, down >= 0.0) {
            (true, true, _) => Turn::None,
            (true, false, _) => Turn::Around,
            (false, _, true) => Turn::Left,
            (false, _, false) => Turn::Right,
        }
    }

    /// What most of the letters say, given each line's direction and length.
    fn most(lines: &[(Turn, usize)]) -> Self {
        let letters = |turn: Turn| lines.iter().filter(|(t, _)| *t == turn).map(|(_, n)| n).sum::<usize>();
        let all = [Turn::None, Turn::Right, Turn::Around, Turn::Left];
        let best = all.into_iter().max_by_key(|t| (letters(*t), *t == Turn::None)).unwrap_or(Turn::None);
        if letters(best) > 2 * letters(Turn::None) { best } else { Turn::None }
    }
}

#[cfg(target_os = "macos")]
fn recognize(image: &DynamicImage) -> Result<(Vec<Piece>, Turn)> {
    use objc2::AnyThread;
    use objc2::rc::autoreleasepool;
    use objc2_foundation::{NSArray, NSData, NSDictionary};
    use objc2_vision::{VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel};

    let image = fit(image, 8000);
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png)?;
    autoreleasepool(|_| {
        let data = NSData::with_bytes(png.get_ref());
        let handler =
            VNImageRequestHandler::initWithData_options(VNImageRequestHandler::alloc(), &data, &NSDictionary::new());
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        request.setUsesLanguageCorrection(true);
        let as_request: &VNRequest = &request;
        handler
            .performRequests_error(&NSArray::from_slice(&[as_request]))
            .map_err(|e| anyhow::anyhow!("macOS could not read the picture. {}", e.localizedDescription()))?;
        let mut pieces = Vec::new();
        let mut turns = Vec::new();
        if let Some(lines) = request.results() {
            for line in lines.iter() {
                if let Some(best) = line.topCandidates(1).firstObject() {
                    // Places come as parts of the picture, counted from its lower left corner
                    let place = unsafe { line.boundingBox() };
                    let (width, height) = (image.width() as f64, image.height() as f64);
                    // The corners follow the text, so its top edge points where it runs
                    let (start, end) = unsafe { (line.topLeft(), line.topRight()) };
                    let letters = best.string().length();
                    if letters > 2 {
                        turns.push((Turn::of((end.x - start.x) * width, (start.y - end.y) * height), letters));
                    }
                    pieces.push(Piece {
                        text: best.string().to_string(),
                        left: (place.origin.x * width) as f32,
                        right: ((place.origin.x + place.size.width) * width) as f32,
                        y: ((1.0 - place.origin.y - place.size.height / 2.0) * height) as f32,
                        height: (place.size.height * height) as f32,
                    });
                }
            }
        }
        Ok((pieces, Turn::most(&turns)))
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn read(_: &DynamicImage) -> Result<Vec<Piece>> {
    anyhow::bail!("Reading pictures is not supported on this system")
}

/// How much bigger than the picture the places are that `read` gives. Only for pictures that are not huge.
pub fn enlarged(image: &DynamicImage) -> f32 {
    if image.width().max(image.height()) < 1000 { 2.0 } else { 1.0 }
}

/// Shrinks pictures the OCR cannot take and enlarges tiny ones, which it reads badly.
#[cfg(any(windows, target_os = "macos"))]
fn fit(image: &DynamicImage, max: u32) -> std::borrow::Cow<'_, DynamicImage> {
    use std::borrow::Cow;
    let longest = image.width().max(image.height());
    if longest > max {
        Cow::Owned(image.resize(max, max, image::imageops::FilterType::Triangle))
    } else if longest < 1000 {
        let (w, h) = (image.width() * 2, image.height() * 2);
        Cow::Owned(image.resize(w, h, image::imageops::FilterType::CatmullRom))
    } else {
        Cow::Borrowed(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_turned_the_right_way() {
        assert_eq!(Turn::of(10.0, 1.0), Turn::None);
        assert_eq!(Turn::of(-10.0, 1.0), Turn::Around);
        // Text that runs down the page was turned to the right
        assert_eq!(Turn::of(1.0, 10.0), Turn::Left);
        assert_eq!(Turn::of(1.0, -10.0), Turn::Right);
        assert_eq!(Turn::most(&[(Turn::Left, 40), (Turn::None, 5)]), Turn::Left);
        assert_eq!(Turn::most(&[(Turn::Left, 5), (Turn::None, 40)]), Turn::None);
        assert_eq!(Turn::most(&[]), Turn::None);
    }
}
