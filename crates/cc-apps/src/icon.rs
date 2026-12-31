//! Icons as the shell draws them, at the size asked for.

use std::path::Path;

use cc_base::Image;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::DeleteObject;
use windows::Win32::UI::Shell::{IShellItemImageFactory, SIIGBF_ICONONLY};
use windows::core::Interface;

use crate::App;
use crate::com::{Com, item_for_app, item_for_path};
use crate::helper::{self, Ask, Failed};

/// Blocks while the shell loads it, so call from a worker. `px` is capped at 512.
pub fn icon(app: &App, px: u32) -> Option<Image> {
    let ask = || Ask::App { kind: app.kind, id: app.id.clone(), px };
    from_helper(ask).unwrap_or_else(|| of_app(app, px))
}

/// The same for any file or folder.
pub fn icon_for_file(path: &Path, px: u32) -> Option<Image> {
    let ask = || Ask::File { path: path.to_string_lossy().into_owned(), px };
    from_helper(ask).unwrap_or_else(|| of_file(path, px))
}

/// What the helper found. `None` if there is none to ask, as in tests and examples: then it is read right here.
fn from_helper(ask: impl FnOnce() -> Ask) -> Option<Option<Image>> {
    match helper::picture(crate::launch::helper()?, &ask()) {
        Ok(image) => Some(image),
        Err(Failed::NoHelper(e)) => {
            cc_base::log!("an icon is read in this process: {e}");
            None
        }
        // Whatever ended the helper would be in this process next.
        Err(e) => {
            cc_base::log!("no icon: {e}");
            Some(None)
        }
    }
}

/// In this process.
pub(crate) fn of_app(app: &App, px: u32) -> Option<Image> {
    let _com = Com::init();
    let item = item_for_app(app).ok()?;
    render(&item.cast().ok()?, px)
}

pub(crate) fn of_file(path: &Path, px: u32) -> Option<Image> {
    let _com = Com::init();
    let item = item_for_path(path.to_str()?).ok()?;
    render(&item.cast().ok()?, px)
}

fn render(factory: &IShellItemImageFactory, px: u32) -> Option<Image> {
    let px = px.clamp(1, 512);
    let size = SIZE { cx: px as i32, cy: px as i32 };
    let bitmap = unsafe { factory.GetImage(size, SIIGBF_ICONONLY) }.ok()?;
    let image = Image::from_hbitmap(bitmap);
    unsafe {
        let _ = DeleteObject(bitmap.into());
    }
    let mut image = image?;
    fix_alpha(&mut image);
    Some(if image.w == px && image.h == px { image } else { fit(&image, px) })
}

/// The shell usually hands back premultiplied pixels, but some handlers give none or straight alpha.
fn fix_alpha(image: &mut Image) {
    let (pixels, _) = image.bgra.as_chunks_mut::<4>();
    if pixels.iter().all(|p| p[3] == 0) {
        for p in pixels {
            p[3] = 255;
        }
    } else if pixels.iter().any(|p| p[0].max(p[1]).max(p[2]) > p[3]) {
        image.premultiply();
    }
}

/// Scales into a `px` square, keeping the shape and centring. Averages the covered source pixels.
fn fit(src: &Image, px: u32) -> Image {
    let longest = src.w.max(src.h);
    let w = (src.w * px / longest).max(1);
    let h = (src.h * px / longest).max(1);
    let (left, top) = ((px - w) / 2, (px - h) / 2);
    let mut bgra = vec![0u8; (px * px * 4) as usize];
    // The source pixels that destination pixel `i` of `n` covers.
    let span = |i: u32, n: u32, len: u32| {
        let start = i * len / n;
        start..((i + 1) * len).div_ceil(n).max(start + 1)
    };
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            let mut count = 0;
            for sy in span(y, h, src.h) {
                for sx in span(x, w, src.w) {
                    let at = ((sy * src.w + sx) * 4) as usize;
                    for (s, &v) in sum.iter_mut().zip(src.bgra.iter().skip(at).take(4)) {
                        *s += v as u32;
                    }
                    count += 1;
                }
            }
            let at = (((top + y) * px + left + x) * 4) as usize;
            for (d, s) in bgra.iter_mut().skip(at).zip(sum) {
                *d = ((s + count / 2) / count) as u8;
            }
        }
    }
    Image { w: px, h: px, bgra }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn premultiplied(image: &Image) -> bool {
        image.bgra.as_chunks::<4>().0.iter().all(|p| p[..3].iter().all(|&c| c <= p[3]))
    }

    #[test]
    fn icons_come_in_the_size_asked_for() {
        let notepad = Path::new(r"C:\Windows\System32\notepad.exe");
        for px in [16, 24, 32, 37, 48, 256] {
            let image = icon_for_file(notepad, px).unwrap();
            assert_eq!((image.w, image.h, image.bgra.len()), (px, px, (px * px * 4) as usize));
            assert!(premultiplied(&image));
            let alphas = || image.bgra.iter().skip(3).step_by(4);
            assert!(alphas().any(|&a| a == 0), "keeps transparency at {px}");
            assert!(alphas().any(|&a| a == 255), "has solid pixels at {px}");
        }
        assert_eq!(icon_for_file(Path::new(r"C:\no\such\file.exe"), 32), None);
    }

    #[test]
    fn scales_and_centres() {
        let red = [0, 0, 255, 255];
        let wide = Image { w: 4, h: 2, bgra: red.repeat(8) };
        let out = fit(&wide, 2);
        assert_eq!(out.bgra, [red, red, [0; 4], [0; 4]].concat());
        assert_eq!(fit(&Image { w: 1, h: 1, bgra: red.to_vec() }, 3).bgra, red.repeat(9));
    }

    #[test]
    fn repairs_alpha() {
        let mut none = Image { w: 1, h: 1, bgra: vec![9, 9, 9, 0] };
        fix_alpha(&mut none);
        assert_eq!(none.bgra, [9, 9, 9, 255]);
        let mut straight = Image { w: 1, h: 1, bgra: vec![255, 0, 0, 128] };
        fix_alpha(&mut straight);
        assert_eq!(straight.bgra, [128, 0, 0, 128]);
    }
}
