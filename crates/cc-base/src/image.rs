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

    /// At most `px` on the longer side, and never enlarged. Averages, which looks better than letting Direct2D skip
    /// pixels, and keeps only what is shown.
    pub fn shrink(self, px: u32) -> Image {
        let longest = self.w.max(self.h);
        if longest <= px || px == 0 || self.bgra.len() != (self.w * self.h * 4) as usize {
            return self;
        }
        let scale = longest as f32 / px as f32;
        let size = |side: u32| ((side as f32 / scale).round() as u32).max(1);
        let (w, h) = (size(self.w), size(self.h));
        let across: Vec<_> = (0..w).map(|x| cover(x, w, self.w)).collect();
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let down = cover(y, h, self.h);
            for columns in &across {
                let (mut sum, mut total) = ([0.0f32; 4], 0.0);
                for &(sy, wy) in &down {
                    for &(sx, wx) in columns {
                        let at = ((sy * self.w + sx) * 4) as usize;
                        for (s, v) in sum.iter_mut().zip(&self.bgra[at..at + 4]) {
                            *s += *v as f32 * wx * wy;
                        }
                        total += wx * wy;
                    }
                }
                bgra.extend(sum.map(|s| (s / total).round() as u8));
            }
        }
        Image { w, h, bgra }
    }
}

/// The source pixels under pixel `i` of `n`, and how much of each.
fn cover(i: u32, n: u32, from: u32) -> Vec<(u32, f32)> {
    let scale = from as f32 / n as f32;
    let (start, end) = (i as f32 * scale, ((i + 1) as f32 * scale).min(from as f32));
    (start as u32..(end.ceil() as u32).min(from))
        .map(|p| (p, end.min(p as f32 + 1.0) - start.max(p as f32)))
        .filter(|(_, weight)| *weight > 0.0)
        .collect()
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
    fn shrinking_averages_and_keeps_the_shape() {
        let image = |w: u32, h: u32, f: fn(u32) -> u8| Image { w, h, bgra: (0..w * h * 4).map(|i| f(i / 4)).collect() };
        let half = image(4, 4, |p| if p % 2 == 0 { 200 } else { 100 }).shrink(2);
        assert_eq!((half.w, half.h), (2, 2));
        assert!(half.bgra.iter().all(|&v| v == 150), "{:?}", half.bgra);
        let odd = image(32, 32, |_| 77).shrink(24);
        assert_eq!((odd.w, odd.h, odd.bgra.len()), (24, 24, 24 * 24 * 4));
        assert!(odd.bgra.iter().all(|&v| v == 77));
        let wide = image(256, 100, |_| 255).shrink(24);
        assert_eq!((wide.w, wide.h), (24, 9));
        assert_eq!(image(16, 16, |_| 1).shrink(24).w, 16, "never enlarged");
    }

    #[test]
    fn invalid_icon_is_none() {
        assert!(Image::from_hicon(HICON::default()).is_none());
    }
}
