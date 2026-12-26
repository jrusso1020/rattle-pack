//! OpenSSL 3 libcrypto ABI. No fallback provider or homegrown crypto.
use super::{Error, Token};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null;

#[link(name = "crypto")]
unsafe extern "C" {
    fn RAND_priv_bytes(buf: *mut u8, num: c_int) -> c_int;
    fn EVP_Q_digest(
        ctx: *mut c_void,
        name: *const c_char,
        properties: *const c_char,
        data: *const c_void,
        len: usize,
        out: *mut u8,
        written: *mut usize,
    ) -> c_int;
    fn CRYPTO_memcmp(a: *const c_void, b: *const c_void, len: usize) -> c_int;
}

pub(super) fn generate() -> Result<Token, Error> {
    let mut random = [0u8; 32];
    // SAFETY: the entire requested output buffer is writable for this call.
    if unsafe { RAND_priv_bytes(random.as_mut_ptr(), random.len() as c_int) } != 1 {
        return Err(Error::Crypto);
    }
    let mut token = Token([0; 64]);
    let hex = b"0123456789abcdef";
    for (chunk, byte) in token.0.as_chunks_mut::<2>().0.iter_mut().zip(random) {
        chunk[0] = hex[(byte >> 4) as usize];
        chunk[1] = hex[(byte & 15) as usize];
    }
    Ok(token)
}

pub(super) struct Digest([u8; 32]);

impl Digest {
    pub(super) fn hash(token: &[u8]) -> Result<Self, Error> {
        let mut out = [0; 32];
        let mut written = 0;
        // SAFETY: default context and properties accept null. SHA256 writes
        // 32 bytes. Input, output and length are separate live buffers.
        let ok = unsafe {
            EVP_Q_digest(
                std::ptr::null_mut(),
                c"SHA256".as_ptr(),
                null(),
                token.as_ptr().cast(),
                token.len(),
                out.as_mut_ptr(),
                &mut written,
            )
        };
        if ok != 1 || written != out.len() {
            return Err(Error::Crypto);
        }
        Ok(Self(out))
    }

    pub(super) fn matches(&self, other: &Self) -> bool {
        // SAFETY: both inputs are readable for exactly 32 bytes.
        unsafe {
            CRYPTO_memcmp(
                self.0.as_ptr().cast(),
                other.0.as_ptr().cast(),
                self.0.len(),
            ) == 0
        }
    }
}
