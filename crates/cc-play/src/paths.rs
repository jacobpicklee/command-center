//! A server names the files. Nothing it says may lead out of the game's folder, or to one file by two names.

use crate::{GameFile, Result, failed, reason};
use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Where downloads wait, inside the game's folder.
pub const STAGING: &str = ".update";

/// Refuses the whole list if one path is wrong: who sent it cannot be trusted with the others either.
pub fn check(files: &[GameFile]) -> Result<()> {
    let mut names = HashSet::new();
    for file in files {
        if !is_safe(&file.path) {
            return failed(format!("The server lists a file that is not allowed: {}", shown(&file.path)));
        }
        if !names.insert(key(&file.path)) {
            return failed(format!("The server lists a file twice: {}", shown(&file.path)));
        }
    }
    for file in files {
        let key = key(&file.path);
        if key.match_indices('/').any(|(end, _)| names.contains(&key[..end])) {
            return failed(format!("The server lists a file inside of another file: {}", shown(&file.path)));
        }
    }
    Ok(())
}

/// The same for all names that Windows takes for the same file.
pub fn key(path: &str) -> String {
    path.to_uppercase()
}

/// Control characters escaped, and no longer than a line.
fn shown(path: &str) -> String {
    path.chars().take(80).collect::<String>().escape_debug().to_string()
}

fn is_safe(path: &str) -> bool {
    path.encode_utf16().count() <= 200
        && path.split('/').all(is_name)
        && path.split('/').next().is_some_and(|first| key(first) != key(STAGING))
}

/// Whether Windows takes it for the name of one file or folder, and for nothing else.
pub fn is_name(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with(['.', ' ']) // also `.` and `..`
        && !name.chars().any(|c| c.is_control() || r#"<>:"|?*\/"#.contains(c))
        && !is_device(name)
        && !is_short(name)
}

/// `NUL` and the like, which are devices in every folder and with any extension.
fn is_device(name: &str) -> bool {
    let name = name.split('.').next().unwrap_or(name).trim_end().to_uppercase();
    if matches!(name.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    let number = name.strip_prefix("COM").or_else(|| name.strip_prefix("LPT"));
    number.is_some_and(|n| n.chars().count() == 1 && n.contains(|c: char| c.is_ascii_digit() || "¹²³".contains(c)))
}

/// `UPDATE~1` is how Windows may also call `.update`, or any other file.
fn is_short(name: &str) -> bool {
    name.as_bytes().windows(2).any(|w| w[0] == b'~' && w[1].is_ascii_digit())
}

/// `path` must have passed `check`. One piece at a time, because `\\?\` paths do not take forward slashes.
pub fn join(root: &Path, path: &str) -> PathBuf {
    let mut full = root.to_path_buf();
    full.extend(path.split('/'));
    full
}

/// Creates the folders that `path` is in. Refuses if one of them is a link, as that leads somewhere else.
pub fn make_folders(root: &Path, path: &str) -> Result<()> {
    let mut folder = root.to_path_buf();
    let mut names: Vec<&str> = path.split('/').collect();
    names.pop();
    for name in names {
        folder.push(name);
        make_folder(&folder)?;
    }
    Ok(())
}

/// Creates one folder, unless it is there already and a real one.
pub fn make_folder(folder: &Path) -> Result<()> {
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    match fs::symlink_metadata(folder) {
        Ok(found) if found.file_type().is_symlink() => {
            failed(format!("The folder {name} in the game's folder is a link to somewhere else"))
        }
        Ok(found) if found.is_dir() => Ok(()),
        Ok(_) => failed(format!("{name} in the game's folder should be a folder but is a file")),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            fs::create_dir(folder).or_else(|e| failed(format!("Cannot create the folder {name}: {}", reason(&e))))
        }
        Err(e) => failed(format!("Cannot read the folder {name}: {}", reason(&e))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, file};

    fn list(paths: &[&str]) -> Result<()> {
        check(&paths.iter().map(|p| file(p, b"")).collect::<Vec<_>>())
    }

    #[test]
    fn normal_paths_pass() {
        let paths =
            ["Game.exe", "etc/a b.cfg", "resources/default/phase_3.5.mf", ".hidden", "a/.update", "Ünï/✓", "~x"];
        assert_eq!(list(&paths), Ok(()));
        for fine in ["COM", "COMX", "com10", "nullable", "console.txt", "a..b"] {
            assert_eq!(list(&[fine]), Ok(()), "{fine}");
        }
        assert_eq!(list(&[&"a".repeat(200)]), Ok(()));
    }

    #[test]
    fn nothing_leaves_the_folder() {
        for wrong in [
            "",
            ".",
            "..",
            "../a",
            "a/../b",
            "a/..",
            "/a",
            "a//b",
            "a/",
            "//server/share/a",
            r"a\b",
            r"..\a",
            r"\\?\C:\a",
            "C:/a",
            "C:a",
            "c:",
            "a:stream",
            "a/b:$DATA",
            ".. /a",
            "a /b",
            "a./b",
            "a.",
            "a ",
            "...",
            "a\0b",
            "a\nb",
            "a*",
            "a?",
            "a|b",
            "a<b",
            "a>b",
            "\"a\"",
        ] {
            assert!(list(&[wrong]).is_err(), "{wrong:?}");
            assert!(list(&["fine", wrong]).is_err(), "one is enough: {wrong:?}");
        }
        assert!(list(&[&"a".repeat(201)]).is_err());
    }

    #[test]
    fn no_devices() {
        for wrong in ["NUL", "nul.txt", "a/Con", "aux.tar.gz", "COM1", "com¹", "lpt9.x", "PRN .txt", "CONIN$", "com0"]
        {
            assert!(list(&[wrong]).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn not_into_the_staging_folder() {
        for wrong in [".update", ".update/a", ".UPDATE/a", ".Update/b/c", "UPDATE~1/a", "a/LONGNA~2.TXT"] {
            assert!(list(&[wrong]).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn one_name_for_each_file() {
        assert!(list(&["cgGL.dll", "cggl.dll"]).is_err());
        assert!(list(&["É/a", "é/A"]).is_err());
        assert!(list(&["a", "A/b/c"]).is_err());
        assert!(list(&["a/b/c", "A/B"]).is_err());
        assert_eq!(list(&["a/b", "a/c", "ab"]), Ok(()));
    }

    #[test]
    fn messages_stay_on_one_line() {
        let Err(e) = list(&["a\r\nb\u{7}"]) else { panic!() };
        assert!(!e.to_string().contains(|c: char| c.is_control()), "{e}");
    }

    #[test]
    fn links_are_refused() {
        let (inside, outside) = (Folder::new(), Folder::new());
        make_folders(inside.path(), "a/b/file").unwrap();
        make_folders(inside.path(), "a/b/file").unwrap();
        assert!(inside.path().join("a/b").is_dir() && !inside.path().join("a/b/file").exists());

        inside.link("out", outside.path());
        assert!(make_folders(inside.path(), "out/b/file").is_err());
        assert!(!outside.path().join("b").exists());

        inside.write("plain", b"");
        assert!(make_folders(inside.path(), "plain/file").is_err());
    }
}
