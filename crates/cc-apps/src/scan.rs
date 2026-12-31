//! Reads the installed apps: `shell:AppsFolder`, then Start menu shortcuts it leaves out.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use windows::Win32::Storage::EnhancedStorage::{
    PKEY_AppUserModel_ID, PKEY_Link_Arguments, PKEY_Link_TargetParsingPath,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, FOLDERID_CommonPrograms, FOLDERID_CommonStartup, FOLDERID_Programs,
    FOLDERID_Startup, FOLDERID_Windows, IEnumShellItems, IShellItem, IShellItem2, KF_FLAG_DEFAULT,
    SHGetKnownFolderItem, SHGetKnownFolderPath, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};
use windows::core::{GUID, Interface, Result};

use crate::com::{display_name, item_for_path, property};
use crate::filter::{missing, unwanted};
use crate::{App, AppKind};

const EXPLORER_AUMID: &str = "Microsoft.Windows.Explorer";

/// An app plus what only window matching needs.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub app: App,
    /// `System.AppUserModel.ID`, empty when it has none.
    pub aumid: String,
    pub has_args: bool,
}

/// Every app, sorted by name. Fails rather than return half a list. The helper reads it if there is one, a second
/// one if the first has failed.
pub(crate) fn scan_apart() -> Result<Vec<Entry>> {
    let Some(exe) = crate::launch::helper() else { return scan() };
    let mut last = None;
    for _ in 0..2 {
        match crate::helper::list(exe) {
            Ok(entries) => return Ok(entries),
            Err(crate::helper::Failed::NoHelper(e)) => {
                cc_base::log!("the app list is read in this process: {e}");
                return scan();
            }
            Err(e) => last = Some(e),
        }
    }
    let why = last.map(|e| e.to_string()).unwrap_or_default();
    Err(windows::core::Error::new(windows::Win32::Foundation::E_FAIL, why))
}

/// In this process.
pub(crate) fn scan() -> Result<Vec<Entry>> {
    let mut entries = apps_folder()?;
    start_menu(&mut entries);
    entries.sort_by_cached_key(|e| (e.app.name.to_lowercase(), e.app.id.clone()));
    Ok(entries)
}

fn apps_folder() -> Result<Vec<Entry>> {
    let folder: IShellItem = unsafe { SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)? };
    let items: IEnumShellItems = unsafe { folder.BindToHandler(None, &BHID_EnumItems)? };
    let windows = known_folder(&FOLDERID_Windows);
    let mut entries = Vec::with_capacity(300);
    let mut seen = HashSet::new();
    loop {
        let mut next = [None];
        unsafe { items.Next(&mut next, None)? };
        let [Some(item)] = next else { break };
        let Ok(item) = item.cast::<IShellItem2>() else { continue };
        let Some(name) = display_name(&item, SIGDN_NORMALDISPLAY) else { continue };
        let Some(id) = display_name(&item, SIGDN_PARENTRELATIVEPARSING) else { continue };
        let target = property(&item, &PKEY_Link_TargetParsingPath);
        let args = property(&item, &PKEY_Link_Arguments);
        if unwanted(&name, &target, &args) || missing(&target) || !seen.insert(id.clone()) {
            continue;
        }
        let aumid = property(&item, &PKEY_AppUserModel_ID);
        let exe =
            if aumid == EXPLORER_AUMID { windows.as_ref().map(|w| w.join("explorer.exe")) } else { exe_path(&target) };
        entries.push(Entry { app: App { id, name, exe, kind: AppKind::Shell }, aumid, has_args: has_args(&args) });
    }
    Ok(entries)
}

/// AppsFolder shows one entry per program, so a second shortcut under another name (another profile of an
/// app, say) is missing from it. Those are added by name; the shell's localized names cover Windows' own aliases.
fn start_menu(entries: &mut Vec<Entry>) {
    let startup: Vec<PathBuf> = [FOLDERID_Startup, FOLDERID_CommonStartup].iter().filter_map(known_folder).collect();
    let mut links = Vec::new();
    for dir in [FOLDERID_Programs, FOLDERID_CommonPrograms].iter().filter_map(known_folder) {
        collect_links(&dir, &startup, 8, &mut links);
    }

    let mut names: HashSet<String> = entries.iter().map(|e| e.app.name.to_lowercase()).collect();
    let aumids: HashSet<String> =
        entries.iter().filter(|e| !e.aumid.is_empty()).map(|e| e.aumid.to_lowercase()).collect();
    for link in links {
        let Some(path) = link.to_str() else { continue };
        let Ok(item) = item_for_path(path) else { continue };
        let Some(name) = display_name(&item, SIGDN_NORMALDISPLAY) else { continue };
        if names.contains(&name.to_lowercase()) {
            continue;
        }
        let target = property(&item, &PKEY_Link_TargetParsingPath);
        let args = property(&item, &PKEY_Link_Arguments);
        let aumid = property(&item, &PKEY_AppUserModel_ID);
        if unwanted(&name, &target, &args) || missing(&target) || aumids.contains(&aumid.to_lowercase()) {
            continue;
        }
        names.insert(name.to_lowercase());
        let app = App { id: path.to_owned(), name, exe: exe_path(&target), kind: AppKind::Shortcut };
        entries.push(Entry { app, aumid, has_args: has_args(&args) });
    }
}

fn collect_links(dir: &Path, skip: &[PathBuf], depth: u32, links: &mut Vec<PathBuf>) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let mut paths: Vec<_> = read.flatten().map(|e| (e.path(), e.file_type().is_ok_and(|t| t.is_dir()))).collect();
    paths.sort();
    for (path, is_dir) in paths {
        if is_dir {
            if depth > 0 && !skip.contains(&path) {
                collect_links(&path, skip, depth - 1, links);
            }
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
            links.push(path);
        }
    }
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    let text = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?;
    let path = String::from_utf16_lossy(unsafe { text.as_wide() });
    unsafe { CoTaskMemFree(Some(text.0.cast_const().cast())) };
    Some(PathBuf::from(path))
}

/// The target when it is a program on disk, not a document, URL or virtual folder.
fn exe_path(target: &str) -> Option<PathBuf> {
    let on_disk = target.get(1..3) == Some(r":\") || target.starts_with(r"\\");
    let is_exe = Path::new(target).extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    (on_disk && is_exe).then(|| PathBuf::from(target))
}

fn has_args(args: &str) -> bool {
    !args.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::com::Com;

    #[test]
    fn only_programs_on_disk_are_exes() {
        assert!(exe_path(r"C:\a\b.EXE").is_some());
        for other in ["", r"C:\WINDOWS\system32\services.msc", "steam://rungameid/1", "::{5399E694}", "é.exe"] {
            assert_eq!(exe_path(other), None, "{other}");
        }
    }

    #[test]
    fn reads_this_machine() {
        let _com = Com::init();
        let entries = scan().unwrap();
        let find = |name: &str| entries.iter().find(|e| e.app.name == name);
        assert!(entries.len() > 20, "{}", entries.len());
        // Present on every Windows 11 install.
        let explorer = find("File Explorer").expect("File Explorer");
        assert!(explorer.app.exe.as_ref().unwrap().ends_with("explorer.exe"));
        assert!(entries.iter().any(|e| e.aumid.starts_with("Microsoft.WindowsCalculator_")));
        let mut ids: Vec<_> = entries.iter().map(|e| &e.app.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), entries.len(), "ids are unique");
        assert!(entries.iter().all(|e| !e.app.name.is_empty() && !e.app.name.starts_with("Uninstall ")));
    }
}
