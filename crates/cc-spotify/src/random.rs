//! Chance, from Windows.

use crate::{Error, Result};
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};

pub fn bytes<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0u8; N];
    let status = unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    status.ok().map_err(|error| Error::Windows(error.message()))?;
    Ok(bytes)
}

/// 0 to `end - 1`, or 0.
pub fn below(end: usize) -> Result<usize> {
    Ok((u64::from_ne_bytes(bytes()?) % end.max(1) as u64) as usize)
}

pub fn shuffle<T>(list: &mut [T]) -> Result<()> {
    for i in (1..list.len()).rev() {
        list.swap(i, below(i + 1)?);
    }
    Ok(())
}
