//! Text recognition for the viewer's "Extract text", with the OCR engine built into Windows 10 and
//! 11 (Windows.Media.Ocr). It runs on the controller's worker thread and on this computer only:
//! nothing is uploaded.

use pasteroll_app::TextRecognizer;
use pasteroll_core::image::{downscale, Rgba};
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::{IOcrEngineStatics, OcrEngine};
use windows::Storage::Streams::DataWriter;
use windows::Win32::System::Com::{
    CoIncrementMTAUsage, CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED,
};

pub struct WinOcr;

// Each capture can run on a different short-lived thread. Keep the MTA alive
// as long as the process-wide WinRT caches used by DataWriter and SoftwareBitmap.
struct Apartment(std::marker::PhantomData<*mut ()>);

impl Apartment {
    fn enter() -> windows::core::Result<Self> {
        static MTA: std::sync::OnceLock<windows::core::Result<()>> = std::sync::OnceLock::new();
        unsafe {
            MTA.get_or_init(|| CoIncrementMTAUsage().map(|_| ()))
                .clone()?;
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        Ok(Self(std::marker::PhantomData))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

// The beta.26 fault was the indirect call through windows-rs's cached
// IOcrEngineStatics. Acquire a fresh reference for both calls on this worker.
fn open_engine() -> windows::core::Result<(OcrEngine, u32)> {
    use windows::core::{factory, Interface, Type};
    let api = factory::<OcrEngine, IOcrEngineStatics>()?;
    let mut raw = std::ptr::null_mut();
    let mut max = 0;
    // Same ABI as the generated OcrEngine methods. The factory stays alive
    // through both calls and from_abi takes ownership of the returned reference.
    unsafe {
        (api.vtable().TryCreateFromUserProfileLanguages)(api.as_raw(), &mut raw).ok()?;
        let engine = OcrEngine::from_abi(raw)?;
        if (api.vtable().MaxImageDimension)(api.as_raw(), &mut max).is_err() {
            max = 10_000;
        }
        Ok((engine, max.max(100)))
    }
}

/// Pixel cap for OCR input buffers so giant multi-column screenshots (e.g. 7600x8800 = 66.9 MP,
/// where each side is still <= `MaxImageDimension`) are downscaled before allocating BGRA + WinRT
/// buffers rather than spiking >1 GB under `DieOnOom`.
pub const OCR_MAX_PIXELS: u64 = 16 * 1024 * 1024;

fn ocr_target_bounds(width: u32, height: u32, max_side: u32) -> Option<(u32, u32)> {
    let pixels = u64::from(width) * u64::from(height);
    if width <= max_side && height <= max_side && pixels <= OCR_MAX_PIXELS {
        return None;
    }
    let fit_side = (f64::from(max_side) / f64::from(width))
        .min(f64::from(max_side) / f64::from(height))
        .min(1.0);
    let fit_px = if pixels > OCR_MAX_PIXELS {
        (OCR_MAX_PIXELS as f64 / pixels as f64).sqrt()
    } else {
        1.0
    };
    let scale = fit_side.min(fit_px);
    let target_w = ((f64::from(width) * scale).floor() as u32).clamp(1, max_side);
    let target_h = ((f64::from(height) * scale).floor() as u32).clamp(1, max_side);
    Some((target_w, target_h))
}

/// BGRA bytes of the picture laid on white: transparent pixels would otherwise read as black,
/// and dark text on a transparent background would vanish.
fn on_white(img: &Rgba) -> Vec<u8> {
    let mut out = Vec::with_capacity(img.pixels.len());
    for p in img.pixels.chunks_exact(4) {
        let a = u32::from(p[3]);
        let mix = |c: u8| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
        out.extend_from_slice(&[mix(p[2]), mix(p[1]), mix(p[0]), 255]);
    }
    out
}

impl TextRecognizer for WinOcr {
    fn recognize(&self, img: &Rgba) -> Result<String, String> {
        use zeroize::Zeroize;
        let _apartment = Apartment::enter()
            .map_err(|e| format!("Cannot initialize Windows OCR ({}).", e.message()))?;
        let (engine, max) = open_engine().map_err(|_| {
            "Text recognition needs a language with OCR support (Settings, Time & language, Language)."
                .to_owned()
        })?;
        let mut small = ocr_target_bounds(img.width, img.height, max)
            .map(|(tw, th)| downscale(img, tw, th));
        let work = small.as_ref().unwrap_or(img);
        let (work_w, work_h) = (work.width, work.height);
        let fail = |e: windows::core::Error| format!("Text recognition failed ({}).", e.message());
        let writer = DataWriter::new().map_err(fail)?;
        let mut bgra = on_white(work);
        let write_res = writer.WriteBytes(&bgra);
        bgra.zeroize();
        if let Some(s) = small.as_mut() {
            s.pixels.zeroize();
        }
        write_res.map_err(fail)?;
        let buffer = writer.DetachBuffer().map_err(fail)?;
        let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            work_w as i32,
            work_h as i32,
            BitmapAlphaMode::Premultiplied,
        )
        .map_err(fail)?;
        let result = engine
            .RecognizeAsync(&bitmap)
            .map_err(fail)?
            .join()
            .map_err(fail)?;
        let lines = result.Lines().map_err(fail)?;
        let mut text = String::new();
        for i in 0..lines.Size().map_err(fail)? {
            let line = lines.GetAt(i).map_err(fail)?;
            text.push_str(&line.Text().map_err(fail)?.to_string_lossy());
            text.push('\n');
        }
        Ok(text.trim_end().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a Windows OCR language pack"]
    fn recognize_on_successive_short_lived_workers() {
        for _ in 0..40 {
            std::thread::spawn(|| {
                let img = Rgba {
                    width: 256,
                    height: 128,
                    pixels: vec![255; 256 * 128 * 4],
                };
                assert_eq!(WinOcr.recognize(&img).unwrap(), "");
            })
            .join()
            .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }

    #[test]
    fn large_multicolumn_images_are_bounded_by_ocr_pixel_budget() {
        assert_eq!(ocr_target_bounds(1920, 1080, 10_000), None);
        // 7600x8800 = 66.88M pixels: both sides <= 10,000, but exceeds OCR_MAX_PIXELS (16 MiPx)
        let (tw, th) = ocr_target_bounds(7600, 8800, 10_000).expect("must downscale >16 MiPx image");
        assert!(tw <= 10_000 && th <= 10_000);
        assert!(u64::from(tw) * u64::from(th) <= OCR_MAX_PIXELS);
        assert!(tw > 3500 && th > 4000, "preserves high OCR legibility ({tw}x{th})");
    }

    #[test]
    fn transparency_is_laid_on_white() {
        let img = Rgba {
            width: 2,
            height: 1,
            pixels: vec![10, 20, 30, 255, 0, 0, 0, 0],
        };
        assert_eq!(on_white(&img), vec![30, 20, 10, 255, 255, 255, 255, 255]);
    }
}
