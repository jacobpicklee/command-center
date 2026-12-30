//! The sign-in in Windows Credential Manager, as `command-center:spotify:<client id>`. Only the token that gets others.

use crate::auth::plain;
use cc_base::{log, wide};
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
};
use windows::core::{PCWSTR, PWSTR};

pub fn place(client_id: &str) -> String {
    format!("command-center:spotify:{client_id}")
}

/// If it cannot be kept, only the next start has to ask again.
pub fn write(place: &str, refresh: &str) {
    let mut target = wide(place);
    let mut text = refresh.as_bytes().to_vec();
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_mut_ptr()),
        CredentialBlobSize: text.len() as u32,
        CredentialBlob: text.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    if let Err(e) = unsafe { CredWriteW(&credential, 0) } {
        log!("the sign-in to Spotify is not kept: {}", e.message());
    }
}

/// `None` also if what is stored there is not ours.
pub fn read(place: &str) -> Option<String> {
    let target = wide(place);
    let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
    let bytes = unsafe {
        CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None, &mut credential).ok()?;
        let found = credential.as_ref()?;
        let bytes = if found.CredentialBlob.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(found.CredentialBlob, found.CredentialBlobSize as usize).to_vec()
        };
        CredFree(credential.cast_const().cast());
        bytes
    };
    String::from_utf8(bytes).ok().filter(|text| plain(text))
}

pub fn delete(place: &str) {
    let target = wide(place);
    if let Err(e) = unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None) }
        && e.code() != ERROR_NOT_FOUND.to_hresult()
    {
        log!("the sign-in to Spotify is not removed: {}", e.message());
    }
}
