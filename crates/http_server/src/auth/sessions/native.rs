//! Only the fixed-size C bridge is trusted. Each borrowed buffer is valid
//! for the entire synchronous call and no pointer escapes it.
use super::{Error, Token};

unsafe extern "C" {
    safe fn pack_session_random(out: &mut [u8; 32]) -> i32;
    safe fn pack_session_digest(token: &[u8; 64], out: &mut [u8; 32]) -> i32;
    safe fn pack_session_equal(a: &[u8; 32], b: &[u8; 32]) -> i32;
}

pub(super) fn generate() -> Result<Token, Error> {
    let mut random = [0; 32];
    if pack_session_random(&mut random) != 1 {
        return Err(Error::Crypto);
    }
    Ok(Token::encode(random))
}

#[derive(Clone, Copy)]
pub(super) struct Digest([u8; 32]);

impl Digest {
    pub(super) fn hash(token: &[u8]) -> Result<Self, Error> {
        let bytes: &[u8; 64] = token.try_into().map_err(|_| Error::Crypto)?;
        let mut out = [0; 32];
        if pack_session_digest(bytes, &mut out) != 1 {
            return Err(Error::Crypto);
        }
        Ok(Self(out))
    }

    pub(super) fn matches(&self, other: &Self) -> bool {
        pack_session_equal(&self.0, &other.0) == 1
    }
}
