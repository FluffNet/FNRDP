//! System OpenSSL TLS over memory BIOs. Client pins the public key from the
//! already verified RDP TCP connection before sending its one-use tunnel cookie.
use std::{
    ffi::{CString, c_char, c_void},
    ptr,
};
#[link(name = "ssl")]
unsafe extern "C" {
    fn TLS_method() -> *const c_void;
    fn SSL_CTX_new(method: *const c_void) -> *mut c_void;
    fn SSL_CTX_free(ctx: *mut c_void);
    fn SSL_CTX_ctrl(ctx: *mut c_void, cmd: i32, value: i64, data: *mut c_void) -> i64;
    fn SSL_CTX_use_certificate_file(ctx: *mut c_void, path: *const c_char, kind: i32) -> i32;
    fn SSL_CTX_use_PrivateKey_file(ctx: *mut c_void, path: *const c_char, kind: i32) -> i32;
    fn SSL_CTX_check_private_key(ctx: *const c_void) -> i32;
    fn SSL_new(ctx: *mut c_void) -> *mut c_void;
    fn SSL_free(ssl: *mut c_void);
    fn SSL_set_bio(ssl: *mut c_void, read: *mut c_void, write: *mut c_void);
    fn SSL_set_accept_state(ssl: *mut c_void);
    fn SSL_set_connect_state(ssl: *mut c_void);
    fn SSL_do_handshake(ssl: *mut c_void) -> i32;
    fn SSL_is_init_finished(ssl: *const c_void) -> i32;
    fn SSL_get_error(ssl: *const c_void, result: i32) -> i32;
    fn SSL_read(ssl: *mut c_void, data: *mut c_void, size: i32) -> i32;
    fn SSL_write(ssl: *mut c_void, data: *const c_void, size: i32) -> i32;
    fn SSL_get1_peer_certificate(ssl: *const c_void) -> *mut c_void;
    fn X509_get0_pubkey(cert: *const c_void) -> *mut c_void;
    fn X509_free(cert: *mut c_void);
    fn i2d_PublicKey(key: *const c_void, out: *mut *mut u8) -> i32;
    fn BIO_s_mem() -> *const c_void;
    fn BIO_new(method: *const c_void) -> *mut c_void;
    fn BIO_free(bio: *mut c_void) -> i32;
    fn BIO_read(bio: *mut c_void, data: *mut c_void, size: i32) -> i32;
    fn BIO_write(bio: *mut c_void, data: *const c_void, size: i32) -> i32;
}
pub struct Tls {
    context: *mut c_void,
    ssl: *mut c_void,
    read: *mut c_void,
    write: *mut c_void,
    pin: Option<Vec<u8>>,
    checked: bool,
}
impl Tls {
    pub fn new(certificate: Option<(&str, &str)>, pin: Option<Vec<u8>>) -> Option<Self> {
        unsafe {
            let context = SSL_CTX_new(TLS_method());
            if context.is_null() {
                return None;
            }
            let mut tls = Self {
                context,
                ssl: ptr::null_mut(),
                read: ptr::null_mut(),
                write: ptr::null_mut(),
                pin,
                checked: false,
            };
            // MS-RDPEMT FECR uses TLS. Keep it on TLS 1.2 for Windows 10 mstsc
            // interoperability; unauthenticated plaintext is never accepted.
            if SSL_CTX_ctrl(context, 123, 0x303, ptr::null_mut()) == 0
                || SSL_CTX_ctrl(context, 124, 0x303, ptr::null_mut()) == 0
            {
                return None;
            }
            if let Some((certificate, key)) = certificate {
                let certificate = CString::new(certificate).ok()?;
                let key = CString::new(key).ok()?;
                if SSL_CTX_use_certificate_file(context, certificate.as_ptr(), 1) != 1
                    || SSL_CTX_use_PrivateKey_file(context, key.as_ptr(), 1) != 1
                    || SSL_CTX_check_private_key(context) != 1
                {
                    return None;
                }
            }
            tls.ssl = SSL_new(context);
            tls.read = BIO_new(BIO_s_mem());
            tls.write = BIO_new(BIO_s_mem());
            if tls.ssl.is_null() || tls.read.is_null() || tls.write.is_null() {
                BIO_free(tls.read);
                BIO_free(tls.write);
                tls.read = ptr::null_mut();
                tls.write = ptr::null_mut();
                return None;
            }
            SSL_set_bio(tls.ssl, tls.read, tls.write);
            if certificate.is_some() {
                SSL_set_accept_state(tls.ssl);
            } else {
                SSL_set_connect_state(tls.ssl);
            }
            Some(tls)
        }
    }
    fn retry(&self, result: i32) -> bool {
        matches!(unsafe { SSL_get_error(self.ssl, result) }, 2 | 3)
    }
    pub fn input(&mut self, bytes: &[u8]) -> bool {
        bytes.len() <= 65536
            && unsafe {
                BIO_write(self.read, bytes.as_ptr().cast(), bytes.len() as i32)
                    == bytes.len() as i32
            }
    }
    pub fn established(&mut self) -> bool {
        unsafe {
            if SSL_is_init_finished(self.ssl) != 1 {
                return false;
            }
            if self.checked {
                return true;
            }
            if let Some(expected) = &self.pin {
                let cert = SSL_get1_peer_certificate(self.ssl);
                if cert.is_null() {
                    return false;
                }
                let key = X509_get0_pubkey(cert);
                if key.is_null() {
                    X509_free(cert);
                    return false;
                }
                let size = i2d_PublicKey(key, ptr::null_mut());
                let mut bytes = vec![
                    0u8;
                    if (1..=16384).contains(&size) {
                        size as usize
                    } else {
                        0
                    }
                ];
                let mut at = bytes.as_mut_ptr();
                let matches =
                    !bytes.is_empty() && i2d_PublicKey(key, &mut at) == size && bytes == *expected;
                X509_free(cert);
                if !matches {
                    return false;
                }
            }
            self.checked = true;
            true
        }
    }
    pub fn pump(&mut self) -> Option<(Vec<u8>, Vec<u8>)> {
        unsafe {
            if SSL_is_init_finished(self.ssl) != 1 {
                let result = SSL_do_handshake(self.ssl);
                if result != 1 && !self.retry(result) {
                    return None;
                }
            }
            let mut plain = Vec::new();
            let mut bytes = [0u8; 16384];
            if SSL_is_init_finished(self.ssl) == 1 {
                if !self.established() {
                    return None;
                }
                loop {
                    let count = SSL_read(self.ssl, bytes.as_mut_ptr().cast(), bytes.len() as i32);
                    if count <= 0 {
                        if !self.retry(count) {
                            return None;
                        }
                        break;
                    }
                    plain.extend_from_slice(&bytes[..count as usize]);
                    if plain.len() > 4 * 1024 * 1024 {
                        return None;
                    }
                }
            }
            let mut encrypted = Vec::new();
            loop {
                let count = BIO_read(self.write, bytes.as_mut_ptr().cast(), bytes.len() as i32);
                if count <= 0 {
                    break;
                }
                encrypted.extend_from_slice(&bytes[..count as usize]);
                if encrypted.len() > 4 * 1024 * 1024 {
                    return None;
                }
            }
            Some((plain, encrypted))
        }
    }
    pub fn write(&mut self, bytes: &[u8]) -> bool {
        self.established()
            && bytes.len() <= 65536
            && unsafe {
                SSL_write(self.ssl, bytes.as_ptr().cast(), bytes.len() as i32) == bytes.len() as i32
            }
    }
}
impl Drop for Tls {
    fn drop(&mut self) {
        unsafe {
            if !self.ssl.is_null() {
                SSL_free(self.ssl);
            } else {
                BIO_free(self.read);
                BIO_free(self.write);
            }
            SSL_CTX_free(self.context);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tls_requires_the_tcp_servers_public_key_before_application_data() {
        use std::process::{Command, Stdio};
        let root = std::env::temp_dir().join(format!("fnrdp-udp-tls-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let key = root.join("key.pem");
        let cert = root.join("cert.pem");
        let result = Command::new("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-days",
                "1",
                "-subj",
                "/CN=fnrdp-udp-test",
                "-keyout",
            ])
            .arg(&key)
            .arg("-out")
            .arg(&cert)
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(result.success());
        let public = Command::new("openssl")
            .args(["rsa", "-in"])
            .arg(&key)
            .args(["-RSAPublicKey_out", "-outform", "DER"])
            .output()
            .unwrap();
        assert!(public.status.success());
        for correct in [true, false] {
            let mut pin = public.stdout.clone();
            if !correct {
                pin[16] ^= 1;
            }
            let mut server =
                Tls::new(Some((cert.to_str().unwrap(), key.to_str().unwrap())), None).unwrap();
            let mut client = Tls::new(None, Some(pin)).unwrap();
            let mut rejected = false;
            for _ in 0..32 {
                let Some((plain, encrypted)) = client.pump() else {
                    rejected = true;
                    break;
                };
                assert!(plain.is_empty());
                assert!(server.input(&encrypted));
                let Some((plain, encrypted)) = server.pump() else {
                    rejected = true;
                    break;
                };
                assert!(plain.is_empty());
                assert!(client.input(&encrypted));
                if client.established() && server.established() {
                    break;
                }
            }
            if correct {
                assert!(!rejected);
                assert!(client.established());
                assert!(client.write(b"verified graphics tunnel"));
                let (_, encrypted) = client.pump().unwrap();
                assert!(server.input(&encrypted));
                assert_eq!(server.pump().unwrap().0, b"verified graphics tunnel");
            } else {
                assert!(rejected);
                assert!(!client.write(b"secret session cookie"));
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
