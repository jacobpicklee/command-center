//! Renders a paint function to a PNG without any window, so a design can be checked by looking at it.

use crate::canvas::{Canvas, Dib, Gfx};
use crate::queue::Id;
use crate::theme::Color;
use crate::{Image, Rect, Result};
use std::path::Path;
use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::HSTRING;

/// A light desktop, so that anything too dark or too transparent shows.
pub const DESKTOP: Color = Color::hex(0xe8e6df);

/// Paints at `w` by `h` logical pixels with `hover` under the pointer. Returns the picture and the
/// clickable areas.
pub fn render(
    w: f32,
    h: f32,
    scale: f32,
    hover: Option<Id>,
    paint: impl FnOnce(&Canvas),
) -> Result<(Image, Vec<(Id, Rect)>)> {
    let dib = Dib::new((w * scale).ceil() as i32, (h * scale).ceil() as i32)?;
    let hits = Gfx::get()?.paint(&dib, scale, hover, None, paint)?;
    let len = (dib.w * dib.h * 4) as usize;
    let bgra = unsafe { std::slice::from_raw_parts(dib.bits, len) }.to_vec();
    Ok((Image { w: dib.w as u32, h: dib.h as u32, bgra }, hits))
}

/// Renders over `behind` and writes a PNG. COM must be initialised on this thread.
pub fn png(path: &Path, w: f32, h: f32, hover: Option<Id>, behind: Color, paint: impl FnOnce(&Canvas)) -> Result<()> {
    let (mut image, _) = render(w, h, 1.0, hover, paint)?;
    let under = [behind.b, behind.g, behind.r].map(|c| c * 255.0);
    for p in image.bgra.as_chunks_mut::<4>().0 {
        let rest = 1.0 - p[3] as f32 / 255.0;
        for (c, u) in p.iter_mut().zip(under) {
            *c = (*c as f32 + u * rest).round().min(255.0) as u8;
        }
        p[3] = 255;
    }
    write_png(path, &image)
}

pub fn write_png(path: &Path, image: &Image) -> Result<()> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path), GENERIC_WRITE.0)?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(windows::core::Error::empty)?;
        frame.Initialize(None)?;
        frame.SetSize(image.w, image.h)?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut format)?;
        frame.WritePixels(image.h, image.w * 4, &image.bgra)?;
        frame.Commit()?;
        encoder.Commit()
    }
}
