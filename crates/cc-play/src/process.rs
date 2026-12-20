//! Which programs run.

use std::fs;
use std::path::Path;
use windows::Win32::Foundation::{ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{Owned, PWSTR, Result};

/// Whether any program from `folder` or a folder in it runs.
pub fn runs_in(folder: &Path) -> Result<bool> {
    let mut folders = vec![start_of(&folder.to_string_lossy())];
    // Windows reports where a program really is, also if `folder` is a link.
    folders.extend(fs::canonicalize(folder).map(|real| start_of(&real.to_string_lossy())));
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut buffer = vec![0; 32768];
    unsafe {
        let all = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut next = Process32FirstW(*all, &mut entry);
        while next.is_ok() {
            if exe_of(entry.th32ProcessID, &mut buffer)
                .is_some_and(|exe| folders.iter().any(|folder| exe.to_uppercase().starts_with(folder)))
            {
                return Ok(true);
            }
            next = Process32NextW(*all, &mut entry);
        }
        match next {
            Err(e) if e.code() != ERROR_NO_MORE_FILES.to_hresult() => Err(e),
            _ => Ok(false),
        }
    }
}

/// What the path of every program in `folder` starts with, in upper case.
fn start_of(folder: &str) -> String {
    let plain = match folder.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => folder.strip_prefix(r"\\?\").unwrap_or(folder).to_string(),
    };
    plain.replace('/', r"\").trim_end_matches('\\').to_uppercase() + r"\"
}

/// `None` for the few that Windows keeps to itself, which are no games.
fn exe_of(pid: u32, buffer: &mut [u16]) -> Option<String> {
    let mut length = buffer.len() as u32;
    unsafe {
        let process: Owned<HANDLE> = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length).ok()?;
    }
    Some(String::from_utf16_lossy(buffer.get(..length as usize)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn finds_this_test() {
        let exe = std::env::current_exe().unwrap();
        let folder = exe.parent().unwrap();
        assert!(runs_in(folder).unwrap());
        assert!(runs_in(folder.parent().unwrap()).unwrap(), "also further down");
        assert!(runs_in(Path::new(&folder.to_string_lossy().to_lowercase())).unwrap());
        let links = Folder::new();
        links.link("link", folder);
        assert!(runs_in(&links.path().join("link")).unwrap());
    }

    #[test]
    fn nothing_runs_in_an_empty_folder() {
        let folder = Folder::new();
        assert!(!runs_in(folder.path()).unwrap());
        assert!(!runs_in(&folder.path().join("missing")).unwrap());
    }

    #[test]
    fn a_similar_name_is_another_folder() {
        assert_eq!(start_of(r"\\?\C:\Games\One"), r"C:\GAMES\ONE\");
        assert_eq!(start_of("C:/Games/One/"), r"C:\GAMES\ONE\");
        assert_eq!(start_of(r"\\?\UNC\pc\share"), r"\\PC\SHARE\");
        assert!(!r"C:\GAMES\ONE-TEST\A.EXE".starts_with(&start_of(r"C:\Games\One")));
    }
}
