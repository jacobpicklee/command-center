//! Accounts in Windows Credential Manager, as `command-center:<game>:<name>`. It ignores case in names.

use crate::{Error, Game, Result, Token, failed, note};
use cc_base::wide;
use cc_net::Client;
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
};
use windows::core::{PCWSTR, PWSTR};

#[cfg(not(test))]
const PREFIX: &str = "command-center";
/// So that no test can reach an account of the user.
#[cfg(test)]
pub(crate) const PREFIX: &str = "command-center-test";

/// Signs in and keeps the token under `name`, replacing an account with the same name.
pub fn add_account(game: &dyn Game, name: &str, user: &str, password: &str) -> Result<()> {
    check_name(name)?;
    let net = Client::new()?;
    add(game.id(), name, || game.sign_in(&net, user, password), |token| game.sign_out(&net, token))
}

/// Forgets the token, here and on the server. Works without a connection; only the server does not hear of it then.
pub fn remove_account(game: &dyn Game, name: &str) -> Result<()> {
    remove(game.id(), name, |token| game.sign_out(&Client::new()?, token))
}

pub fn rename_account(game: &dyn Game, from: &str, to: &str) -> Result<()> {
    rename(game.id(), from, to)
}

/// What signs `name` in.
pub(crate) fn token(game: &str, name: &str) -> Result<Token> {
    check_name(name)?;
    read(game, name)?.ok_or(Error::SignedOut)
}

fn add(
    game: &str,
    name: &str,
    sign_in: impl FnOnce() -> Result<Token>,
    sign_out: impl FnOnce(&Token) -> Result<()>,
) -> Result<()> {
    let token = sign_in()?;
    write(game, name, &token).inspect_err(|_| {
        // Nobody could use this token any more, so it should not stay valid.
        if sign_out(&token).is_err() {
            note("a token that could not be kept is still valid on the server");
        }
    })
}

fn remove(game: &str, name: &str, sign_out: impl FnOnce(&Token) -> Result<()>) -> Result<()> {
    check_name(name)?;
    let token = read(game, name)?;
    delete(game, name)?;
    if let Some(token) = token
        && sign_out(&token).is_err()
    {
        note("the server did not hear that an account was removed");
    }
    Ok(())
}

fn rename(game: &str, from: &str, to: &str) -> Result<()> {
    check_name(to)?;
    let token = token(game, from)?;
    if from == to {
        return Ok(());
    }
    if from.to_lowercase() != to.to_lowercase() && exists(game, to)? {
        return failed("There is already an account with this name");
    }
    write(game, to, &token)?;
    delete(game, from)?;
    // Both names were the same one to Windows, for example if only the case changed.
    if !exists(game, to)? {
        write(game, to, &token)?;
    }
    Ok(())
}

fn check_name(name: &str) -> Result<()> {
    if name.trim().is_empty() {
        return failed("The account needs a name");
    }
    if name.chars().count() > 40 {
        return failed("The name can have at most 40 characters");
    }
    if name.chars().any(|c| c.is_control() || c == ':') {
        return failed("The name cannot contain a colon or special characters");
    }
    Ok(())
}

fn target(game: &str, name: &str) -> Vec<u16> {
    wide(&format!("{PREFIX}:{game}:{name}"))
}

pub(crate) fn write(game: &str, name: &str, token: &Token) -> Result<()> {
    let mut target = target(game, name);
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_mut_ptr()),
        CredentialBlobSize: token.0.len() as u32,
        CredentialBlob: token.0.as_ptr().cast_mut(), // only read
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    unsafe { CredWriteW(&credential, 0) }
        .or_else(|e| failed(format!("Windows could not keep the account: {}", e.message())))
}

/// The stored bytes, which are not necessarily ours or intact.
fn stored(game: &str, name: &str) -> Result<Option<Vec<u8>>> {
    let target = target(game, name);
    let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
    unsafe {
        match CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None, &mut credential) {
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => return Ok(None),
            Err(e) => return failed(format!("Windows could not read the account: {}", e.message())),
            Ok(()) => {}
        }
        let Some(found) = credential.as_ref() else { return Ok(None) };
        let bytes = if found.CredentialBlob.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(found.CredentialBlob, found.CredentialBlobSize as usize).to_vec()
        };
        CredFree(credential.cast_const().cast());
        Ok(Some(bytes))
    }
}

fn exists(game: &str, name: &str) -> Result<bool> {
    Ok(stored(game, name)?.is_some())
}

fn read(game: &str, name: &str) -> Result<Option<Token>> {
    Ok(stored(game, name)?.and_then(|bytes| String::from_utf8(bytes).ok()).and_then(Token::new))
}

pub(crate) fn delete(game: &str, name: &str) -> Result<()> {
    let target = target(game, name);
    match unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None) } {
        Err(e) if e.code() != ERROR_NOT_FOUND.to_hresult() => {
            failed(format!("Windows could not remove the account: {}", e.message()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game id of its own for each test. Its accounts are gone afterwards, also if the test fails.
    struct Accounts(String);

    impl Accounts {
        fn new(test: &str) -> Accounts {
            Accounts(format!("{test}-{}", std::process::id()))
        }
        fn add(&self, name: &str, token: &str) {
            add(&self.0, name, || Ok(secret(token)), |_| panic!("kept, so not signed out")).unwrap();
        }
        fn token(&self, name: &str) -> Option<String> {
            token(&self.0, name).ok().map(|t| t.0)
        }
    }

    impl Drop for Accounts {
        fn drop(&mut self) {
            for name in ["One", "Two", "Three"] {
                let _ = delete(&self.0, name);
            }
        }
    }

    fn secret(text: &str) -> Token {
        Token::new(text.into()).unwrap()
    }

    #[test]
    fn kept_replaced_renamed_removed() {
        let accounts = Accounts::new("round-trip");
        let game = accounts.0.as_str();
        assert_eq!(token(game, "One"), Err(Error::SignedOut));
        accounts.add("One", "invented-1");
        accounts.add("One", "invented-2");
        assert_eq!(accounts.token("One").as_deref(), Some("invented-2"));

        rename(game, "One", "Two").unwrap();
        assert_eq!((accounts.token("One"), accounts.token("Two").as_deref()), (None, Some("invented-2")));

        let mut told = None;
        remove(game, "Two", |token| {
            told = Some(token.0.clone());
            Ok(())
        })
        .unwrap();
        assert_eq!((accounts.token("Two"), told.as_deref()), (None, Some("invented-2")));
        remove(game, "Two", |_| panic!("there is nothing left to sign out")).unwrap();
    }

    #[test]
    fn a_new_case_keeps_the_account() {
        let accounts = Accounts::new("case");
        accounts.add("One", "invented");
        rename(&accounts.0, "One", "ONE").unwrap();
        assert_eq!(accounts.token("ONE").as_deref(), Some("invented"));
        rename(&accounts.0, "ONE", "ONE").unwrap();
        assert_eq!(accounts.token("ONE").as_deref(), Some("invented"));
    }

    #[test]
    fn renaming_never_overwrites() {
        let accounts = Accounts::new("taken");
        accounts.add("One", "invented-1");
        accounts.add("Two", "invented-2");
        assert!(rename(&accounts.0, "One", "two").is_err());
        assert_eq!(rename(&accounts.0, "Three", "One"), Err(Error::SignedOut));
        assert_eq!(accounts.token("One").as_deref(), Some("invented-1"));
        assert_eq!(accounts.token("Two").as_deref(), Some("invented-2"));
    }

    #[test]
    fn removing_works_offline_and_says_nothing_secret() {
        let accounts = Accounts::new("offline");
        accounts.add("One", "invented-secret");
        remove(&accounts.0, "One", |_| failed("No connection for One with invented-secret")).unwrap();
        assert_eq!(accounts.token("One"), None);
        let notes = crate::testing::NOTES.lock().unwrap().join("\n");
        assert!(notes.contains("did not hear") && !notes.contains("invented-secret") && !notes.contains("One"));
    }

    #[test]
    fn a_failed_sign_in_keeps_the_old_account() {
        let accounts = Accounts::new("refused");
        accounts.add("One", "invented");
        assert!(add(&accounts.0, "One", || failed("no"), |_| Ok(())).is_err());
        assert_eq!(accounts.token("One").as_deref(), Some("invented"));
    }

    #[test]
    fn a_damaged_token_means_signing_in_again() {
        let accounts = Accounts::new("damaged");
        write(&accounts.0, "One", &Token("two\r\nlines".into())).unwrap();
        assert_eq!(token(&accounts.0, "One"), Err(Error::SignedOut));
        remove(&accounts.0, "One", |_| panic!("not a token")).unwrap();
        assert!(!exists(&accounts.0, "One").unwrap());
    }

    #[test]
    fn names() {
        for good in ["A", "Ünï ✓", "two words", &"é".repeat(40)] {
            assert_eq!(check_name(good), Ok(()), "{good}");
        }
        for wrong in ["", "  ", "a:b", "a\nb", "a\0", "a\u{85}", &"é".repeat(41)] {
            assert!(check_name(wrong).is_err(), "{wrong:?}");
        }
    }
}
