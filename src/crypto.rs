//! System OpenSSL bindings. No Rust cryptography implementation or crypto crates.
use std::ffi::{c_char, c_int, c_void};
use std::ptr;
#[link(name = "crypto")]
unsafe extern "C" {
    fn OPENSSL_cleanse(data: *mut c_void, len: usize);
    fn RAND_bytes(data: *mut u8, len: c_int) -> c_int;
    fn SHA256(data: *const u8, len: usize, out: *mut u8) -> *mut u8;
    fn EVP_MD_CTX_new() -> *mut c_void;
    fn EVP_MD_CTX_free(ctx: *mut c_void);
    fn EVP_sha256() -> *const c_void;
    fn EVP_DigestInit_ex(ctx: *mut c_void, digest: *const c_void, engine: *mut c_void) -> c_int;
    fn EVP_DigestUpdate(ctx: *mut c_void, data: *const c_void, length: usize) -> c_int;
    fn EVP_DigestFinal_ex(ctx: *mut c_void, output: *mut u8, length: *mut u32) -> c_int;
    fn EVP_PBE_scrypt(
        password: *const c_char,
        len: usize,
        salt: *const u8,
        saltlen: usize,
        n: u64,
        r: u64,
        p: u64,
        maxmem: u64,
        out: *mut u8,
        keylen: usize,
    ) -> c_int;
    fn EVP_CIPHER_CTX_new() -> *mut c_void;
    fn EVP_CIPHER_CTX_free(ctx: *mut c_void);
    fn EVP_aes_256_gcm() -> *const c_void;
    fn EVP_EncryptInit_ex(
        ctx: *mut c_void,
        cipher: *const c_void,
        engine: *mut c_void,
        key: *const u8,
        iv: *const u8,
    ) -> c_int;
    fn EVP_DecryptInit_ex(
        ctx: *mut c_void,
        cipher: *const c_void,
        engine: *mut c_void,
        key: *const u8,
        iv: *const u8,
    ) -> c_int;
    fn EVP_EncryptUpdate(
        ctx: *mut c_void,
        out: *mut u8,
        len: *mut c_int,
        data: *const u8,
        size: c_int,
    ) -> c_int;
    fn EVP_DecryptUpdate(
        ctx: *mut c_void,
        out: *mut u8,
        len: *mut c_int,
        data: *const u8,
        size: c_int,
    ) -> c_int;
    fn EVP_EncryptFinal_ex(ctx: *mut c_void, out: *mut u8, len: *mut c_int) -> c_int;
    fn EVP_DecryptFinal_ex(ctx: *mut c_void, out: *mut u8, len: *mut c_int) -> c_int;
    fn EVP_CIPHER_CTX_ctrl(ctx: *mut c_void, kind: c_int, len: c_int, data: *mut c_void) -> c_int;
}
pub fn erase(bytes: &mut [u8]) {
    if !bytes.is_empty() {
        unsafe {
            OPENSSL_cleanse(bytes.as_mut_ptr().cast(), bytes.len());
        }
    }
}
#[derive(Default)]
pub struct Secret(pub Vec<u8>);
impl Drop for Secret {
    fn drop(&mut self) {
        erase(&mut self.0);
    }
}
impl Secret {
    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or("")
    }
}
pub fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut value = [0u8; N];
    if unsafe { RAND_bytes(value.as_mut_ptr(), N as c_int) } != 1 {
        return Err("Could not generate secure randomness.".into());
    }
    Ok(value)
}
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    unsafe {
        SHA256(bytes.as_ptr(), bytes.len(), out.as_mut_ptr());
    }
    out
}
pub fn sha256_reader(mut reader: impl std::io::Read) -> Result<[u8; 32], String> {
    struct Digest(*mut c_void);
    impl Drop for Digest {
        fn drop(&mut self) {
            unsafe { EVP_MD_CTX_free(self.0) }
        }
    }
    let ctx = Digest(unsafe { EVP_MD_CTX_new() });
    if ctx.0.is_null() || unsafe { EVP_DigestInit_ex(ctx.0, EVP_sha256(), ptr::null_mut()) } != 1 {
        return Err("Could not initialize SHA-256.".into());
    }
    let mut block = [0u8; 65536];
    loop {
        let length = reader.read(&mut block).map_err(|e| e.to_string())?;
        if length == 0 {
            break;
        }
        if unsafe { EVP_DigestUpdate(ctx.0, block.as_ptr().cast(), length) } != 1 {
            return Err("Could not update SHA-256.".into());
        }
    }
    let mut result = [0; 32];
    let mut length = 0;
    if unsafe { EVP_DigestFinal_ex(ctx.0, result.as_mut_ptr(), &mut length) } != 1 || length != 32 {
        return Err("Could not finish SHA-256.".into());
    }
    Ok(result)
}
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
pub fn derive(master: &[u8], salt: &[u8]) -> Vec<u8> {
    if master.is_empty() || master.len() > 16384 || salt.len() != 16 {
        return Vec::new();
    }
    let mut key = vec![0; 32];
    if unsafe {
        EVP_PBE_scrypt(
            master.as_ptr().cast(),
            master.len(),
            salt.as_ptr(),
            salt.len(),
            32768,
            8,
            1,
            64 * 1024 * 1024,
            key.as_mut_ptr(),
            32,
        )
    } != 1
    {
        erase(&mut key);
        key.clear();
    }
    key
}
struct Cipher(*mut c_void);
impl Drop for Cipher {
    fn drop(&mut self) {
        unsafe {
            EVP_CIPHER_CTX_free(self.0);
        }
    }
}
pub fn encrypt(
    key: &[u8],
    nonce: &[u8],
    aad: &[u8],
    plain: &[u8],
) -> Result<(Vec<u8>, [u8; 16]), String> {
    if key.len() != 32 || nonce.len() != 12 || plain.len() > 4 * 1024 * 1024 {
        return Err("Invalid encryption parameters.".into());
    }
    let ctx = Cipher(unsafe { EVP_CIPHER_CTX_new() });
    let mut out = vec![0; plain.len() + 16];
    let mut tag = [0; 16];
    let (mut n, mut finaln) = (0, 0);
    let ok = unsafe {
        !ctx.0.is_null()
            && EVP_EncryptInit_ex(
                ctx.0,
                EVP_aes_256_gcm(),
                ptr::null_mut(),
                key.as_ptr(),
                nonce.as_ptr(),
            ) == 1
            && EVP_EncryptUpdate(
                ctx.0,
                ptr::null_mut(),
                &mut n,
                aad.as_ptr(),
                aad.len() as c_int,
            ) == 1
            && EVP_EncryptUpdate(
                ctx.0,
                out.as_mut_ptr(),
                &mut n,
                plain.as_ptr(),
                plain.len() as c_int,
            ) == 1
            && EVP_EncryptFinal_ex(ctx.0, out.as_mut_ptr().add(n as usize), &mut finaln) == 1
            && EVP_CIPHER_CTX_ctrl(ctx.0, 0x10, 16, tag.as_mut_ptr().cast()) == 1
    };
    if !ok {
        return Err("Could not encrypt the password vault.".into());
    }
    out.truncate((n + finaln) as usize);
    Ok((out, tag))
}
pub fn decrypt(
    key: &[u8],
    nonce: &[u8],
    aad: &[u8],
    cipher: &[u8],
    tag: &[u8],
) -> Result<Secret, String> {
    if key.len() != 32 || nonce.len() != 12 || tag.len() != 16 || cipher.len() > 4 * 1024 * 1024 {
        return Err("Invalid decryption parameters.".into());
    }
    let ctx = Cipher(unsafe { EVP_CIPHER_CTX_new() });
    let mut plain = Secret(vec![0; cipher.len() + 16]);
    let mut tag = tag.to_vec();
    let (mut n, mut finaln) = (0, 0);
    let ok = unsafe {
        !ctx.0.is_null()
            && EVP_DecryptInit_ex(
                ctx.0,
                EVP_aes_256_gcm(),
                ptr::null_mut(),
                key.as_ptr(),
                nonce.as_ptr(),
            ) == 1
            && EVP_DecryptUpdate(
                ctx.0,
                ptr::null_mut(),
                &mut n,
                aad.as_ptr(),
                aad.len() as c_int,
            ) == 1
            && EVP_DecryptUpdate(
                ctx.0,
                plain.0.as_mut_ptr(),
                &mut n,
                cipher.as_ptr(),
                cipher.len() as c_int,
            ) == 1
            && EVP_CIPHER_CTX_ctrl(ctx.0, 0x11, 16, tag.as_mut_ptr().cast()) == 1
            && EVP_DecryptFinal_ex(ctx.0, plain.0.as_mut_ptr().add(n as usize), &mut finaln) == 1
    };
    if !ok {
        return Err("The master password is incorrect, or the vault is damaged.".into());
    }
    plain.0.truncate((n + finaln) as usize);
    Ok(plain)
}
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::new();
    for b in bytes.chunks(3) {
        let n = ((b[0] as u32) << 16)
            | (((*b.get(1).unwrap_or(&0)) as u32) << 8)
            | (*b.get(2).unwrap_or(&0) as u32);
        out.push(BASE64[((n >> 18) & 63) as usize] as char);
        out.push(BASE64[((n >> 12) & 63) as usize] as char);
        out.push(if b.len() > 1 {
            BASE64[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if b.len() > 2 {
            BASE64[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}
pub fn unbase64(s: &str) -> Result<Vec<u8>, String> {
    let bytes = s.as_bytes();
    if bytes.len() % 4 != 0 {
        return Err("Invalid base64.".into());
    }
    let mut out = Vec::new();
    for (i, c) in bytes.chunks(4).enumerate() {
        let mut n = 0u32;
        let mut padding = 0;
        for (j, b) in c.iter().enumerate() {
            n <<= 6;
            if *b == b'=' {
                if j < 2 || i + 1 != bytes.len() / 4 {
                    return Err("Invalid base64.".into());
                }
                padding += 1;
            } else {
                if padding > 0 {
                    return Err("Invalid base64.".into());
                }
                n |= BASE64
                    .iter()
                    .position(|x| x == b)
                    .ok_or("Invalid base64.")? as u32;
            }
        }
        if padding > 2 || (padding == 1 && n & 0xff != 0) || (padding == 2 && n & 0xffff != 0) {
            return Err("Invalid base64.".into());
        }
        out.push((n >> 16) as u8);
        if padding < 2 {
            out.push((n >> 8) as u8);
        }
        if padding == 0 {
            out.push(n as u8);
        }
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn system_crypto() {
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let key = derive(b"master password", &[2; 16]);
        let (c, t) = encrypt(&key, &[3; 12], b"metadata", b"password").unwrap();
        assert_eq!(
            decrypt(&key, &[3; 12], b"metadata", &c, &t).unwrap().0,
            b"password"
        );
        assert!(decrypt(&key, &[3; 12], b"changed", &c, &t).is_err());
        for s in [b"".as_slice(), b"a", b"ab", b"abc", b"abcde"] {
            assert_eq!(unbase64(&base64(s)).unwrap(), s);
        }
        for s in ["x", "ab=c", "abcd====", "!!!!", "a===", "AB=="] {
            assert!(unbase64(s).is_err());
        }
    }
}
