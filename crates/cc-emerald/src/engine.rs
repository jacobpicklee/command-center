//! The emulator, a library called through its C interface. Only the helper process loads it.

use crate::{GAME, LIBRARY, PICTURE};
use cc_base::wide;
use std::ffi::{CString, c_char, c_void};
use std::path::Path;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{PCSTR, PCWSTR};

const VERSION: u32 = 1;
/// What the cartridge keeps, with room for its clock.
const MOST_SAVE: usize = 0x2_0000 + 64;

macro_rules! api {
    ($($name:ident: $symbol:literal, fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        struct Api { $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }

        impl Api {
            /// `None` if one is missing.
            fn load(library: HMODULE) -> Option<Api> {
                Some(Api { $($name: unsafe {
                    let found = GetProcAddress(library, PCSTR(concat!($symbol, "\0").as_ptr()))?;
                    std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "C" fn($($arg),*) $(-> $ret)?,
                    >(found)
                },)* })
            }
        }
    };
}

api! {
    version: "emerald_version", fn() -> u32;
    open: "emerald_open", fn(*const c_char) -> *mut c_void;
    close: "emerald_close", fn(*mut c_void);
    run: "emerald_run", fn(*mut c_void, u32);
    picture: "emerald_picture", fn(*mut c_void, *mut u8);
    memory: "emerald_memory", fn(*mut c_void, *mut usize) -> *mut u8;
    save: "emerald_save", fn(*mut c_void, *mut u8, usize) -> usize;
    use_save: "emerald_use_save", fn(*mut c_void, *const u8, usize) -> bool;
    state_size: "emerald_state_size", fn(*mut c_void) -> usize;
    state: "emerald_state", fn(*mut c_void, *mut u8) -> bool;
    use_state: "emerald_use_state", fn(*mut c_void, *const u8) -> bool;
}

/// A console with the game in it.
pub struct Engine {
    api: Api,
    game: *mut c_void,
}

impl Engine {
    /// `files` has the library and the game.
    pub fn open(files: &Path) -> Result<Engine, String> {
        let path = wide(&files.join(LIBRARY).to_string_lossy());
        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
        let library = unsafe { LoadLibraryExW(PCWSTR(path.as_ptr()), None, flags) }
            .map_err(|e| format!("{LIBRARY} cannot be loaded: {}", e.message()))?;
        let api = Api::load(library)
            .filter(|api| unsafe { (api.version)() } == VERSION)
            .ok_or_else(|| format!("{LIBRARY} is another version"))?;
        let path = CString::new(files.join(GAME).to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        let game = unsafe { (api.open)(path.as_ptr()) };
        if game.is_null() { Err(format!("{GAME} cannot be opened")) } else { Ok(Engine { api, game }) }
    }

    pub fn run(&mut self, frames: u32) {
        unsafe { (self.api.run)(self.game, frames) }
    }

    pub fn picture(&self, to: &mut [u8; PICTURE]) {
        unsafe { (self.api.picture)(self.game, to.as_mut_ptr()) }
    }

    /// The game's work memory.
    pub fn memory(&mut self) -> &mut [u8] {
        let mut size = 0;
        let at = unsafe { (self.api.memory)(self.game, &mut size) };
        if at.is_null() { &mut [] } else { unsafe { std::slice::from_raw_parts_mut(at, size) } }
    }

    /// What the cartridge keeps now.
    pub fn save(&self) -> Vec<u8> {
        let mut save = vec![0; MOST_SAVE];
        let size = unsafe { (self.api.save)(self.game, save.as_mut_ptr(), save.len()) };
        save.truncate(size);
        save
    }

    /// Starts the game again with this in the cartridge.
    pub fn use_save(&mut self, save: &[u8]) -> bool {
        unsafe { (self.api.use_save)(self.game, save.as_ptr(), save.len()) }
    }

    /// The whole machine as it is now, without what the cartridge keeps.
    pub fn state(&self) -> Option<Vec<u8>> {
        let mut state = vec![0; unsafe { (self.api.state_size)(self.game) }];
        unsafe { (self.api.state)(self.game, state.as_mut_ptr()) }.then_some(state)
    }

    pub fn use_state(&mut self, state: &[u8]) -> bool {
        let fits = state.len() == unsafe { (self.api.state_size)(self.game) };
        fits && unsafe { (self.api.use_state)(self.game, state.as_ptr()) }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { (self.api.close)(self.game) }
    }
}
