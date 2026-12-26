//! A picture on its way to the clipboard and into a file. Slow, so for a worker with COM ready.

use cc_core::{Dib, Result};
use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::Foundation::{E_OUTOFMEMORY, GENERIC_WRITE, GlobalFree, HANDLE, HGLOBAL, HWND, SYSTEMTIME};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat24bppBGR, IWICImagingFactory,
    WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_DIB;
use windows::Win32::UI::Shell::{FOLDERID_Screenshots, KF_FLAG_CREATE, SHGetKnownFolderPath};
use windows::core::{Error, HSTRING};

/// Rows converted at a time, so that no second copy of the whole picture is needed.
const ROWS: usize = 64;

/// The user's own Screenshots folder, which may have been moved.
pub fn screenshots_folder() -> Result<PathBuf> {
    let text = unsafe { SHGetKnownFolderPath(&FOLDERID_Screenshots, KF_FLAG_CREATE, None) }?;
    let path = PathBuf::from(String::from_utf16_lossy(unsafe { text.as_wide() }));
    unsafe { CoTaskMemFree(Some(text.0.cast_const().cast())) };
    Ok(path)
}

/// Without the colon, which no file name may have. The second try gets " (2)", and so on.
fn name(t: &SYSTEMTIME, attempt: u32) -> String {
    let date = format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay);
    let again = if attempt > 1 { format!(" ({attempt})") } else { String::new() };
    format!("Screenshot {date} {:02}{:02}{:02}{again}.png", t.wHour, t.wMinute, t.wSecond)
}

/// Makes an empty file that was not there before, so that nobody else can take the name.
fn new_file(folder: &Path, time: &SYSTEMTIME) -> std::io::Result<PathBuf> {
    for attempt in 1..1000 {
        let path = folder.join(name(time, attempt));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

pub fn file(picture: &Dib, folder: &Path, time: &SYSTEMTIME) -> Result<PathBuf> {
    let path = new_file(folder, time)?;
    if let Err(e) = png(picture, &path) {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

fn png(picture: &Dib, path: &Path) -> Result<()> {
    let (w, h) = (picture.w as u32, picture.h as u32);
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path), GENERIC_WRITE.0)?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(Error::empty)?;
        frame.Initialize(None)?;
        frame.SetSize(w, h)?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;
        let mut rows = Vec::with_capacity(w as usize * 3 * ROWS);
        for part in picture.bytes().chunks(w as usize * 4 * ROWS) {
            rows.clear();
            rows.extend(part.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]));
            frame.WritePixels((part.len() / 4) as u32 / w, w * 3, &rows)?;
        }
        frame.Commit()?;
        encoder.Commit()
    }
}

/// Memory for the clipboard, ours until the clipboard has taken it.
struct Global(HGLOBAL);

impl Drop for Global {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { GlobalFree(Some(self.0)) };
        }
    }
}

struct Clipboard;

impl Clipboard {
    /// `owner` is a window of ours. Other programs may be busy with the clipboard for a moment.
    fn open(owner: HWND) -> Result<Clipboard> {
        let mut tries = 0;
        loop {
            match unsafe { OpenClipboard(Some(owner)) } {
                Ok(()) => return Ok(Clipboard),
                Err(e) if tries >= 20 => return Err(e),
                Err(_) => std::thread::sleep(Duration::from_millis(25)),
            }
            tries += 1;
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

pub fn clipboard(picture: &Dib, owner: HWND) -> Result<()> {
    let mut data = global(picture)?;
    let _open = Clipboard::open(owner)?;
    unsafe {
        EmptyClipboard()?;
        SetClipboardData(CF_DIB.0 as u32, Some(HANDLE(data.0.0)))?;
    }
    data.0 = HGLOBAL::default();
    Ok(())
}

/// The picture as `CF_DIB`: a header, then rows from the bottom up, each padded to four bytes. Without alpha, which
/// some programs would take for see-through.
fn global(picture: &Dib) -> Result<Global> {
    let (w, h) = (picture.w as usize, picture.h as usize);
    let (head, stride) = (size_of::<BITMAPINFOHEADER>(), (w * 3).next_multiple_of(4));
    let info = BITMAPINFOHEADER {
        biSize: head as u32,
        biWidth: picture.w,
        biHeight: picture.h,
        biPlanes: 1,
        biBitCount: 24,
        biCompression: BI_RGB.0,
        biSizeImage: (stride * h) as u32,
        ..Default::default()
    };
    unsafe {
        let memory = Global(GlobalAlloc(GMEM_MOVEABLE, head + stride * h)?);
        let to = GlobalLock(memory.0).cast::<u8>();
        if to.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        std::ptr::copy_nonoverlapping((&raw const info).cast::<u8>(), to, head);
        let rows = std::slice::from_raw_parts_mut(to.add(head), stride * h);
        for (to, from) in rows.chunks_exact_mut(stride).zip(picture.bytes().chunks_exact(w * 4).rev()) {
            let (pixels, rest) = to.split_at_mut(w * 3);
            pixels.as_chunks_mut::<3>().0.iter_mut().zip(from.as_chunks::<4>().0).for_each(|(t, f)| {
                *t = [f[0], f[1], f[2]];
            });
            rest.fill(0);
        }
        let _ = GlobalUnlock(memory.0);
        Ok(memory)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::Image;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::Win32::System::Memory::GlobalSize;

    const TIME: SYSTEMTIME = SYSTEMTIME {
        wYear: 2026,
        wMonth: 3,
        wDayOfWeek: 0,
        wDay: 9,
        wHour: 7,
        wMinute: 5,
        wSecond: 30,
        wMilliseconds: 0,
    };

    /// Every pixel another colour, taller than one batch of rows.
    fn picture() -> Dib {
        let mut dib = Dib::new(5, ROWS as i32 + 3).unwrap();
        for (i, p) in dib.bytes_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *p = [i as u8, (i / 256) as u8, 200, 255];
        }
        dib
    }

    #[test]
    fn files_are_exact_and_never_replaced() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let folder = std::env::temp_dir().join(format!("cc-screenshots-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let dib = picture();
        let first = file(&dib, &folder, &TIME).unwrap();
        let second = file(&dib, &folder, &TIME).unwrap();
        let names = [&first, &second].map(|p| p.file_name().unwrap().to_string_lossy().into_owned());
        assert_eq!(names, ["Screenshot 2026-03-09 070530.png", "Screenshot 2026-03-09 070530 (2).png"]);
        for path in [first, second] {
            let read = Image::from_file(&path, 1000).unwrap();
            assert_eq!((read.w, read.h), (5, ROWS as u32 + 3));
            assert!(read.bgra == dib.bytes(), "the pixels come back as they were");
        }
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(file(&dib, &folder, &TIME).is_err(), "a folder that is gone is an error, not a panic");
    }

    #[test]
    fn the_clipboard_gets_rows_from_the_bottom_up() {
        let dib = picture();
        let memory = global(&dib).unwrap();
        let rows = dib.h as usize;
        unsafe {
            assert!(GlobalSize(memory.0) >= 40 + 16 * rows);
            let all = std::slice::from_raw_parts(GlobalLock(memory.0).cast::<u8>(), 40 + 16 * rows);
            let last = (rows - 1) * 5;
            assert_eq!(all[40..46], [last as u8, (last / 256) as u8, 200, (last + 1) as u8, (last / 256) as u8, 200]);
            assert_eq!(all[55], 0, "padding");
            assert_eq!(all[40 + 16 * (rows - 1)..][..3], [0, 0, 200]);
            let _ = GlobalUnlock(memory.0);
        }
    }
}
