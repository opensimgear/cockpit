//! Portable authenticated encryption for integration fixtures, never production keys.
use super::*;
#[cfg(test)]
use std::{path::PathBuf, sync::Arc};
struct Sealer;
impl NativeSealer for Sealer {
    fn available(&self)->Result<(),String>{Ok(())}
    fn seal(&self,bytes:&[u8])->Result<Vec<u8>,String>{let mut nonce=[0;12];getrandom::fill(&mut nonce).map_err(|_|"No randomness.")?;encrypt_with_key(bytes,&[5;32],nonce)}
    fn unseal(&self,bytes:&[u8])->Result<Vec<u8>,String>{decrypt_with_key(bytes,&[5;32])}
}

/// Authenticated fixture envelopes let host tests exercise recovery without
/// reading or creating any credentials in the user's platform store.
pub fn seal(bytes: &[u8]) -> Result<Vec<u8>, String> {
    Sealer.seal(bytes)
}

pub fn unseal(bytes: &[u8]) -> Result<Vec<u8>, String> {
    Sealer.unseal(bytes)
}

#[cfg(test)]
pub(crate) fn store(anchor:impl Into<PathBuf>)->SealedSqliteStore{SealedSqliteStore::with_sealer(anchor,Arc::new(Sealer))}
