//! The sign-ins in Windows Credential Manager, one for each Discord account, as `command-center:discord:<its id>`.

use crate::Token;
use cc_base::{log, wide};
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
};
use windows::core::{PCWSTR, PWSTR};

pub fn place(user: &str) -> String {
    format!("command-center:discord:{user}")
}

/// If it cannot be kept, only the next start has to ask again.
pub fn write(name: &str, token: &Token) {
    let mut target = wide(name);
    let mut text = token.pack().into_bytes();
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_mut_ptr()),
        CredentialBlobSize: text.len() as u32,
        CredentialBlob: text.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    if let Err(e) = unsafe { CredWriteW(&credential, 0) } {
        log!("the sign-in to Discord is not kept: {}", e.message());
    }
}

/// `None` also if what is stored there is not ours.
pub fn read(name: &str) -> Option<Token> {
    let target = wide(name);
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
    Token::unpack(&bytes)
}

pub fn delete(name: &str) {
    let target = wide(name);
    if let Err(e) = unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None) }
        && e.code() != ERROR_NOT_FOUND.to_hresult()
    {
        log!("the sign-in to Discord is not removed: {}", e.message());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gone afterwards, also if the test fails.
    struct Name(String);

    impl Drop for Name {
        fn drop(&mut self) {
            delete(&self.0);
        }
    }

    #[test]
    fn kept_replaced_and_removed() {
        let name = Name(format!("command-center-test:discord-{}", std::process::id()));
        assert!(read(&name.0).is_none());
        for access in ["invented-1", "invented-2"] {
            write(&name.0, &Token::invented(access));
            assert_eq!(read(&name.0).unwrap().secret(), access);
        }
        delete(&name.0);
        assert!(read(&name.0).is_none());
    }
}
