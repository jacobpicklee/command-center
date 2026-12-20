//! What installers leave in the Start menu that nobody searches for.

use std::io::ErrorKind;
use std::path::Path;

const DOCUMENTS: &[&str] = &["chm", "hlp", "htm", "html", "md", "mht", "pdf", "rst", "rtf", "txt", "url"];

/// Uninstallers, help and licence files, and web links.
pub(crate) fn unwanted(name: &str, target: &str, args: &str) -> bool {
    let name = name.to_lowercase();
    let target = target.to_lowercase();
    let args = args.to_lowercase();
    if target.starts_with("http://") || target.starts_with("https://") || is_document(&target) {
        return true;
    }
    let file = target.rsplit('\\').next().unwrap_or_default();
    let stem = file.strip_suffix(".exe").unwrap_or(file);
    let numbered = stem.strip_prefix("unins").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    name == "uninstall"
        || name.starts_with("uninstall ")
        || numbered
        || matches!(stem, "uninstall" | "uninst" | "uninstaller")
        || (stem == "msiexec" && (args.contains("/x") || args.contains("/uninstall")))
        // A "Read Me" that is an editor opening a text file.
        || (matches!(stem, "write" | "notepad" | "wordpad") && is_document(args.trim().trim_matches('"')))
}

/// A shortcut left behind by a program that has been removed. Only a plain file path on a drive
/// that is there can prove it: URLs, virtual folders, network and unplugged drives are kept.
pub(crate) fn missing(target: &str) -> bool {
    let Some(root) = target.get(..3).filter(|r| r.ends_with(r":\")) else { return false };
    Path::new(root).exists() && std::fs::metadata(target).is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

fn is_document(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| DOCUMENTS.contains(&ext))
}

#[cfg(test)]
mod tests {
    use super::{missing, unwanted};

    #[test]
    fn only_a_vanished_file_is_missing() {
        assert!(missing(r"C:\no\such\program.exe"));
        for kept in [
            r"C:\Windows\explorer.exe",
            r"C:\Windows",
            r"\\server\share\app.exe",
            "steam://rungameid/1",
            "::{5399E694}",
            "",
        ] {
            assert!(!missing(kept), "{kept}");
        }
    }

    #[test]
    fn drops_clutter() {
        let cases = [
            ("Uninstall ShareX", r"C:\Program Files\ShareX\unins000.exe", ""),
            ("Uninstall", r"C:\Program Files\KDiff3\Uninstall.exe", ""),
            ("Remove it", r"C:\x\unins001.exe", ""),
            ("Uninstall Easy Connection to Screen", r"C:\Windows\SysWOW64\msiexec.exe", "/x {828B4DAF}"),
            ("7-Zip Help", r"C:\Program Files (x86)\7-Zip\7-zip.chm", ""),
            ("Git Release Notes", r"C:\Program Files\Git\ReleaseNotes.html", ""),
            ("Git FAQs", "https://gitforwindows.org/faq", ""),
            ("Sample UWP Apps", r"C:\Kits\UWPAppsSamples.url", ""),
            ("Read Me", r"C:\Users\x\Desktop\write.exe", "README.rst"),
            ("License", r"C:\Users\x\Desktop\write.exe", "LICENCE.TXT"),
        ];
        for (name, target, args) in cases {
            assert!(unwanted(name, target, args), "{name}");
        }
    }

    #[test]
    fn keeps_apps() {
        let cases = [
            ("MapleStory (2)", "steam://rungameid/216150", ""),
            ("File Explorer", "::{52205FD8-5DFB-447D-801A-D0B52F2E83E1}", ""),
            ("Services", r"C:\WINDOWS\system32\services.msc", ""),
            ("Revo Uninstaller", r"C:\Program Files\VS Revo\RevoUnin.exe", ""),
            ("Notepad", r"C:\Windows\notepad.exe", ""),
            ("Reset settings", r"C:\Program Files\Cheat Engine 7.5\ceregreset.exe", ""),
            ("Calculator", "", ""),
        ];
        for (name, target, args) in cases {
            assert!(!unwanted(name, target, args), "{name}");
        }
    }
}
