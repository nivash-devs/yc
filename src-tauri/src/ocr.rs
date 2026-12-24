//! Reads text out of pictures with the OCR that comes with the operating system.
use anyhow::Result;
use image::DynamicImage;

#[cfg(windows)]
pub fn read(image: &DynamicImage) -> Result<String> {
    use anyhow::Context;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .context("Windows has no text recognition language installed")?;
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
    let mut text = String::new();
    for line in result.Lines()? {
        text.push_str(&line.Text()?.to_string_lossy());
        text.push('\n');
    }
    Ok(text)
}

#[cfg(target_os = "macos")]
pub fn read(image: &DynamicImage) -> Result<String> {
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
        let mut text = String::new();
        if let Some(lines) = request.results() {
            for line in lines.iter() {
                if let Some(best) = line.topCandidates(1).firstObject() {
                    text.push_str(&best.string().to_string());
                    text.push('\n');
                }
            }
        }
        Ok(text)
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn read(_: &DynamicImage) -> Result<String> {
    anyhow::bail!("Reading pictures is not supported on this system")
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
