use windows::Win32::System::Com::{
    COINIT, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize,
};

/// COM on the current thread for as long as this lives. Declare it before any COM object, so it drops last.
pub struct Com(bool);

impl Com {
    pub fn mta() -> Com {
        cc_base::keep_mta();
        Self::init(COINIT_MULTITHREADED)
    }

    pub fn sta() -> Com {
        Self::init(COINIT_APARTMENTTHREADED)
    }

    /// A thread that already runs the other kind keeps it, and must not be uninitialized by us.
    fn init(kind: COINIT) -> Com {
        Com(unsafe { CoInitializeEx(None, kind) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}
