use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP,
    ReleaseDC,
};
use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, HICON, ICONINFO};

/// A small picture any thread can hold: premultiplied BGRA, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
}

impl Image {
    /// Copies an icon. The caller still owns `icon`.
    pub fn from_hicon(icon: HICON) -> Option<Image> {
        if icon.is_invalid() {
            return None;
        }
        let mut info = ICONINFO::default();
        unsafe { GetIconInfo(icon, &mut info) }.ok()?;
        let _color = Owned(info.hbmColor);
        let _mask = Owned(info.hbmMask);
        if info.hbmColor.is_invalid() {
            return monochrome(info.hbmMask);
        }
        let mut image = read(info.hbmColor)?;
        if image.bgra.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
            // No alpha channel: the mask decides what is see-through (white = transparent).
            let mask = read(info.hbmMask)?;
            for (p, m) in image.bgra.as_chunks_mut::<4>().0.iter_mut().zip(mask.bgra.as_chunks::<4>().0) {
                p[3] = if m[0] == 0 { 255 } else { 0 };
            }
        }
        image.premultiply();
        Some(image)
    }

    /// Copies a 32-bit bitmap whose alpha is already premultiplied, as the shell returns.
    pub fn from_hbitmap(bitmap: HBITMAP) -> Option<Image> {
        read(bitmap)
    }

    pub fn premultiply(&mut self) {
        for p in self.bgra.as_chunks_mut::<4>().0 {
            let a = p[3] as u32;
            for c in &mut p[..3] {
                *c = (*c as u32 * a / 255) as u8;
            }
        }
    }
}

struct Owned(HBITMAP);
impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteObject(self.0.into());
            }
        }
    }
}

/// Black and white icons stack the AND mask on top of the XOR mask in one bitmap.
fn monochrome(mask: HBITMAP) -> Option<Image> {
    let both = read(mask)?;
    let h = both.h / 2;
    let half = (both.w * h * 4) as usize;
    let (and, xor) = both.bgra.split_at(half);
    let mut bgra = Vec::with_capacity(half);
    for (a, x) in and.as_chunks::<4>().0.iter().zip(xor.as_chunks::<4>().0) {
        let alpha = if a[0] == 0 || x[0] != 0 { 255 } else { 0 };
        bgra.extend_from_slice(&[x[0] & alpha, x[1] & alpha, x[2] & alpha, alpha]);
    }
    Some(Image { w: both.w, h, bgra })
}

fn read(bitmap: HBITMAP) -> Option<Image> {
    let mut bm = BITMAP::default();
    let size = size_of::<BITMAP>() as i32;
    if unsafe { GetObjectW(bitmap.into(), size, Some((&raw mut bm).cast())) } == 0 {
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) {
        return None;
    }
    let mut header = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    let lines = unsafe {
        let dc = GetDC(None);
        let n = GetDIBits(dc, bitmap, 0, h as u32, Some(bgra.as_mut_ptr().cast()), &mut header, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        n
    };
    (lines == h).then_some(Image { w: w as u32, h: h as u32, bgra })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{IDI_APPLICATION, IDI_SHIELD, LoadIconW};

    #[test]
    fn reads_system_icons() {
        for id in [IDI_APPLICATION, IDI_SHIELD] {
            let icon = unsafe { LoadIconW(None, id) }.unwrap();
            let image = Image::from_hicon(icon).unwrap();
            assert_eq!(image.bgra.len(), (image.w * image.h * 4) as usize);
            assert!(image.bgra.as_chunks::<4>().0.iter().any(|p| p[3] == 255), "some opaque pixels");
            assert!(image.bgra.as_chunks::<4>().0.iter().all(|p| p[..3].iter().all(|&c| c <= p[3])), "premultiplied");
        }
    }

    #[test]
    fn invalid_icon_is_none() {
        assert!(Image::from_hicon(HICON::default()).is_none());
    }
}
