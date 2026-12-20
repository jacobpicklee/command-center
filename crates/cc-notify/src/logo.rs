//! A toast's logo, from a file on this PC. Nothing is ever downloaded, and no network path is opened: that would
//! hand the sender's server our credentials.

use std::path::{Component, Path, PathBuf, Prefix};

use cc_base::{Image, from_wide};
use windows::Win32::Foundation::{E_INVALIDARG, ERROR_SUCCESS, GENERIC_READ};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory, IWICPalette, WICBitmapDitherTypeNone,
    WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
};
use windows::core::{HSTRING, IUnknown, PCWSTR, PWSTR, Result, w};

use crate::activate::install_folder;

const SIZE: u32 = 32;
const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_PIXELS: u64 = 16_000_000;

/// `family` is the sender's package family name, empty for an unpackaged app.
pub fn load(src: &str, aumid: &str, family: &str) -> Option<Image> {
    let path = find(src, aumid, family)?;
    if std::fs::metadata(&path).ok()?.len() > MAX_FILE {
        return None;
    }
    decode(&path).ok()
}

/// Where an image `src` points: https://learn.microsoft.com/uwp/schemas/tiles/toastschema/element-image
#[derive(Debug, PartialEq)]
enum Source {
    File(PathBuf),
    /// Inside the app's install folder.
    Package(PathBuf),
    /// Inside the app's `LocalState`.
    Data(PathBuf),
    Web,
}

fn source(src: &str) -> Option<Source> {
    let src = src.trim();
    if is_local(Path::new(src)) {
        return Some(Source::File(src.into()));
    }
    let (scheme, rest) = src.split_once(':')?;
    let path = rest.split(['?', '#']).next()?;
    // What stands after // names a server for file:, and a package for ms-appx:.
    let (host, path) = match path.strip_prefix("//") {
        Some(rest) => rest.split_once('/').unwrap_or((rest, "")),
        None => ("", path),
    };
    let path = PathBuf::from(unescape(path)?.trim_start_matches('/'));
    let inside = path.components().all(|c| matches!(c, Component::Normal(_)));
    match scheme.to_ascii_lowercase().as_str() {
        "file" if host.is_empty() && is_local(&path) => Some(Source::File(path)),
        "ms-appx" if inside => Some(Source::Package(path)),
        "ms-appdata" if host.is_empty() && inside => {
            path.strip_prefix("local").or_else(|_| path.strip_prefix("Local")).ok().map(|p| Source::Data(p.into()))
        }
        "http" | "https" => Some(Source::Web),
        _ => None,
    }
}

fn find(src: &str, aumid: &str, family: &str) -> Option<PathBuf> {
    let local = |dir: &str| Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(dir));
    let (path, root) = match source(src)? {
        Source::File(path) => (path, None),
        Source::Package(_) | Source::Data(_) if family.is_empty() => return None,
        Source::Package(path) => {
            let root = install_folder(aumid)?;
            (root.join(path), Some(root))
        }
        Source::Data(path) => {
            let root = local("Packages")?.join(family).join("LocalState");
            (root.join(path), Some(root))
        }
        // Windows already downloaded it to draw the toast. We only read that copy.
        Source::Web => (downloaded(src.trim())?, Some(local(r"Microsoft\Windows\Notifications\wpnidm")?)),
    };
    if !is_local(&path) {
        return None;
    }
    // Resolved, so a link cannot lead out of the sender's folder or onto the network.
    let path = path.canonicalize().ok()?;
    let allowed = root.is_none_or(|root| root.canonicalize().is_ok_and(|root| path.starts_with(root)));
    (allowed && is_local(&path) && path.is_file()).then_some(path)
}

/// Absolute and on a drive letter.
fn is_local(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else { return false };
    path.is_absolute() && matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
}

fn unescape(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [c, tail @ ..] = rest {
        let hex = |b: &u8| char::from(*b).to_digit(16);
        (rest, _) = match tail {
            [a, b, after @ ..] if *c == b'%' && hex(a).is_some() && hex(b).is_some() => {
                (after, out.push((hex(a)? * 16 + hex(b)?) as u8))
            }
            _ => (tail, out.push(*c)),
        };
    }
    String::from_utf8(out).ok().filter(|s| !s.contains('\0'))
}

/// Windows records each downloaded toast image as a key with its `Url` and `LocalPath`.
fn downloaded(url: &str) -> Option<PathBuf> {
    let mut key = HKEY::default();
    let path = w!(r"Software\Microsoft\Windows\CurrentVersion\PushNotifications\wpnidm");
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path, None, KEY_READ, &mut key) } != ERROR_SUCCESS {
        return None;
    }
    let mut found = None;
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        let buffer = Some(PWSTR(name.as_mut_ptr()));
        if unsafe { RegEnumKeyExW(key, index, buffer, &mut len, None, None, None, None) } != ERROR_SUCCESS {
            break;
        }
        let name = PCWSTR(name.as_ptr());
        let entry = reg_string(key, name, w!("Url")).unwrap_or_default();
        if entry.strip_prefix("wpnidm:").unwrap_or(&entry) == url {
            found = reg_string(key, name, w!("LocalPath"));
            break;
        }
    }
    let _ = unsafe { RegCloseKey(key) };
    found.map(PathBuf::from)
}

pub fn reg_string(key: HKEY, sub: PCWSTR, value: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 2048];
    let mut size = size_of_val(&buf) as u32;
    let data = Some(buf.as_mut_ptr().cast());
    let status = unsafe { RegGetValueW(key, sub, value, RRF_RT_REG_SZ, None, data, Some(&mut size)) };
    (status == ERROR_SUCCESS).then(|| from_wide(&buf))
}

/// Decodes at no more than 32 px on the longer side. WIC works row by row, so a big picture stays out of memory.
fn decode(path: &Path) -> Result<Image> {
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None::<&IUnknown>, CLSCTX_INPROC_SERVER)?;
        let path = HSTRING::from(path);
        let decoder = wic.CreateDecoderFromFilename(&path, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
            return Err(E_INVALIDARG.into());
        }
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let (w, h) = fit(w, h);
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&converter, w, h, WICBitmapInterpolationModeFant)?;
        let mut bgra = vec![0; (w * h * 4) as usize];
        scaler.CopyPixels(std::ptr::null(), w * 4, &mut bgra)?;
        Ok(Image { w, h, bgra })
    }
}

fn fit(w: u32, h: u32) -> (u32, u32) {
    let long = w.max(h);
    if long <= SIZE {
        return (w, h);
    }
    let scale = |side: u32| ((u64::from(side) * u64::from(SIZE) / u64::from(long)) as u32).max(1);
    (scale(w), scale(h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::com::Com;

    #[test]
    fn sources() {
        let file = |p: &str| Some(Source::File(p.into()));
        assert_eq!(source(r" C:\a b\c.png "), file(r"C:\a b\c.png"));
        assert_eq!(source("file:///C:/a%20b/c%C3%A9.png?x=1"), file("C:/a b/cé.png"));
        assert_eq!(source("FILE:C:/a.png"), file("C:/a.png"));
        assert_eq!(source("ms-appx:///Assets/logo.png"), Some(Source::Package("Assets/logo.png".into())));
        assert_eq!(source("ms-appdata:///local/x/y.png"), Some(Source::Data("x/y.png".into())));
        assert_eq!(source("https://example.com/a.png?s=1"), Some(Source::Web));
    }

    #[test]
    fn refuses_network_and_escapes() {
        for src in [
            "",
            "logo.png",
            r"\\server\share\a.png",
            "//server/share/a.png",
            "file://server/share/a.png",
            "file:////server/share/a.png",
            "file:///%5C%5Cserver%5Cshare%5Ca.png",
            r"\\?\UNC\server\share\a.png",
            "C:a.png",
            "ms-appx:///../../a.png",
            "ms-appx:///C:/a.png",
            "ms-appx:///%5C%5Cserver%5Cshare%5Ca.png",
            "ms-appdata:///local/../../a.png",
            "ms-appdata:///roaming/a.png",
            "file:///C:/a%00.png",
            "data:image/png;base64,AAAA",
        ] {
            assert_eq!(source(src), None, "{src}");
        }
    }

    #[test]
    fn unescapes() {
        assert_eq!(unescape("100%").as_deref(), Some("100%"));
        assert_eq!(unescape("%zz%41").as_deref(), Some("%zzA"));
        assert_eq!(unescape("é%C3%A9").as_deref(), Some("éé"));
        assert_eq!(unescape("%FF"), None);
    }

    #[test]
    fn fits() {
        assert_eq!(fit(16, 16), (16, 16));
        assert_eq!(fit(256, 256), (32, 32));
        assert_eq!(fit(400, 200), (32, 16));
        assert_eq!(fit(10_000, 1), (32, 1));
    }

    /// A 1-bit bitmap, all white: many pixels in a small file.
    fn bmp(w: u32, h: u32) -> Vec<u8> {
        let pixels = w.div_ceil(32) * 4 * h;
        let mut out = b"BM".to_vec();
        for n in [62 + pixels, 0, 62, 40, w, h, 1 | 1 << 16, 0, pixels, 0, 0, 2, 0, 0, 0x00FF_FFFF] {
            out.extend(n.to_le_bytes());
        }
        out.resize((62 + pixels) as usize, 0xFF);
        out
    }

    #[test]
    fn loads_files() {
        let _com = Com::mta();
        let dir = std::env::temp_dir().join(format!("cc-notify-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, data: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, data).unwrap();
            path.to_string_lossy().into_owned()
        };
        let load = |src: &str| load(src, "", "");
        let small = load(&write("small.bmp", &bmp(20, 10)));
        let big = load(&write("big.bmp", &bmp(4000, 2000)));
        let huge = load(&write("huge.bmp", &bmp(5000, 5000)));
        let broken = load(&write("broken.png", b"\x89PNG not really"));
        let missing = load(&dir.join("missing.png").to_string_lossy());
        let folder = load(&dir.to_string_lossy());
        std::fs::remove_dir_all(&dir).unwrap();

        assert!(small.is_some_and(|i| (i.w, i.h) == (20, 10) && i.bgra.iter().all(|&b| b == 255)));
        assert!(big.is_some_and(|i| (i.w, i.h, i.bgra.len()) == (32, 16, 32 * 16 * 4)));
        assert_eq!([huge, broken, missing, folder], [None, None, None, None]);
        assert_eq!(load("https://example.com/never-downloaded.png"), None);
    }
}
