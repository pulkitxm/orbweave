use std::ffi::c_void;

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    fn CC_SHA1(data: *const c_void, len: u32, md: *mut u8) -> *mut u8;
    fn CC_SHA256(data: *const c_void, len: u32, md: *mut u8) -> *mut u8;
    fn CC_SHA384(data: *const c_void, len: u32, md: *mut u8) -> *mut u8;
    fn CC_SHA512(data: *const c_void, len: u32, md: *mut u8) -> *mut u8;
    fn CC_MD5(data: *const c_void, len: u32, md: *mut u8) -> *mut u8;
}

#[cfg(target_vendor = "apple")]
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut out = [0u8; 20];
    let len = u32::try_from(data.len()).expect("sha1 input over 4 GiB");
    unsafe { CC_SHA1(data.as_ptr().cast(), len, out.as_mut_ptr()) };
    out
}

#[cfg(target_vendor = "apple")]
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let len = u32::try_from(data.len()).expect("sha256 input over 4 GiB");
    unsafe { CC_SHA256(data.as_ptr().cast(), len, out.as_mut_ptr()) };
    out
}

#[cfg(target_vendor = "apple")]
pub fn sha384(data: &[u8]) -> [u8; 48] {
    let mut out = [0u8; 48];
    let len = u32::try_from(data.len()).expect("sha384 input over 4 GiB");
    unsafe { CC_SHA384(data.as_ptr().cast(), len, out.as_mut_ptr()) };
    out
}

#[cfg(target_vendor = "apple")]
pub fn sha512(data: &[u8]) -> [u8; 64] {
    let mut out = [0u8; 64];
    let len = u32::try_from(data.len()).expect("sha512 input over 4 GiB");
    unsafe { CC_SHA512(data.as_ptr().cast(), len, out.as_mut_ptr()) };
    out
}

#[cfg(target_vendor = "apple")]
pub fn md5(data: &[u8]) -> [u8; 16] {
    let mut out = [0u8; 16];
    let len = u32::try_from(data.len()).expect("md5 input over 4 GiB");
    unsafe { CC_MD5(data.as_ptr().cast(), len, out.as_mut_ptr()) };
    out
}

#[cfg(target_os = "windows")]
#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptHash(
        algorithm: *mut c_void,
        secret: *const u8,
        secret_len: u32,
        input: *const u8,
        input_len: u32,
        output: *mut u8,
        output_len: u32,
    ) -> i32;
}

#[cfg(target_os = "windows")]
fn bcrypt_hash<const N: usize>(handle: usize, data: &[u8]) -> [u8; N] {
    let mut out = [0u8; N];
    let len = u32::try_from(data.len()).expect("hash input over 4 GiB");
    let status = unsafe { BCryptHash(handle as *mut c_void, std::ptr::null(), 0, data.as_ptr(), len, out.as_mut_ptr(), N as u32) };
    assert!(status >= 0, "BCryptHash failed: {status:#x}");
    out
}

#[cfg(target_os = "windows")]
pub fn sha1(data: &[u8]) -> [u8; 20] {
    bcrypt_hash(0x31, data)
}

#[cfg(target_os = "windows")]
pub fn sha256(data: &[u8]) -> [u8; 32] {
    bcrypt_hash(0x41, data)
}

#[cfg(target_os = "windows")]
pub fn sha384(data: &[u8]) -> [u8; 48] {
    bcrypt_hash(0x51, data)
}

#[cfg(target_os = "windows")]
pub fn sha512(data: &[u8]) -> [u8; 64] {
    bcrypt_hash(0x61, data)
}

#[cfg(target_os = "windows")]
pub fn md5(data: &[u8]) -> [u8; 16] {
    bcrypt_hash(0x21, data)
}

#[cfg(all(unix, not(target_vendor = "apple")))]
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_checksum_new(kind: i32) -> *mut c_void;
    fn g_checksum_update(checksum: *mut c_void, data: *const u8, len: isize);
    fn g_checksum_get_digest(checksum: *mut c_void, buffer: *mut u8, len: *mut usize);
    fn g_checksum_free(checksum: *mut c_void);
}

#[cfg(all(unix, not(target_vendor = "apple")))]
fn glib_hash<const N: usize>(kind: i32, data: &[u8]) -> [u8; N] {
    let mut out = [0u8; N];
    let mut len = N;
    unsafe {
        let ck = g_checksum_new(kind);
        assert!(!ck.is_null(), "g_checksum_new failed");
        g_checksum_update(ck, data.as_ptr(), data.len() as isize);
        g_checksum_get_digest(ck, out.as_mut_ptr(), &mut len);
        g_checksum_free(ck);
    }
    assert_eq!(len, N);
    out
}

#[cfg(all(unix, not(target_vendor = "apple")))]
pub fn sha1(data: &[u8]) -> [u8; 20] {
    glib_hash(1, data)
}

#[cfg(all(unix, not(target_vendor = "apple")))]
pub fn sha256(data: &[u8]) -> [u8; 32] {
    glib_hash(2, data)
}

#[cfg(all(unix, not(target_vendor = "apple")))]
pub fn sha384(data: &[u8]) -> [u8; 48] {
    glib_hash(4, data)
}

#[cfg(all(unix, not(target_vendor = "apple")))]
pub fn sha512(data: &[u8]) -> [u8; 64] {
    glib_hash(3, data)
}

#[cfg(all(unix, not(target_vendor = "apple")))]
pub fn md5(data: &[u8]) -> [u8; 16] {
    glib_hash(0, data)
}

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    fn CC_SHA256_Init(ctx: *mut [u32; 26]) -> i32;
    fn CC_SHA256_Update(ctx: *mut [u32; 26], data: *const c_void, len: u32) -> i32;
    fn CC_SHA256_Final(md: *mut u8, ctx: *mut [u32; 26]) -> i32;
}

#[cfg(target_vendor = "apple")]
pub struct Sha256 {
    ctx: Box<[u32; 26]>,
}

#[cfg(target_vendor = "apple")]
impl Sha256 {
    pub fn new() -> Self {
        let mut ctx = Box::new([0u32; 26]);
        unsafe { CC_SHA256_Init(&mut *ctx) };
        Sha256 { ctx }
    }

    pub fn update(&mut self, data: &[u8]) {
        for chunk in data.chunks(1 << 30) {
            unsafe { CC_SHA256_Update(&mut *self.ctx, chunk.as_ptr().cast(), chunk.len() as u32) };
        }
    }

    pub fn finish(mut self) -> [u8; 32] {
        let mut out = [0u8; 32];
        unsafe { CC_SHA256_Final(out.as_mut_ptr(), &mut *self.ctx) };
        out
    }
}

#[cfg(target_os = "windows")]
#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptCreateHash(
        algorithm: *mut c_void,
        hash: *mut *mut c_void,
        object: *mut u8,
        object_len: u32,
        secret: *const u8,
        secret_len: u32,
        flags: u32,
    ) -> i32;
    fn BCryptHashData(hash: *mut c_void, input: *const u8, input_len: u32, flags: u32) -> i32;
    fn BCryptFinishHash(hash: *mut c_void, output: *mut u8, output_len: u32, flags: u32) -> i32;
    fn BCryptDestroyHash(hash: *mut c_void) -> i32;
}

#[cfg(target_os = "windows")]
pub struct Sha256 {
    handle: *mut c_void,
}

#[cfg(target_os = "windows")]
unsafe impl Send for Sha256 {}

#[cfg(target_os = "windows")]
impl Sha256 {
    pub fn new() -> Self {
        let mut handle = std::ptr::null_mut();
        let status = unsafe { BCryptCreateHash(0x41 as *mut c_void, &mut handle, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0) };
        assert!(status >= 0, "BCryptCreateHash failed: {status:#x}");
        Sha256 { handle }
    }

    pub fn update(&mut self, data: &[u8]) {
        for chunk in data.chunks(1 << 30) {
            let status = unsafe { BCryptHashData(self.handle, chunk.as_ptr(), chunk.len() as u32, 0) };
            assert!(status >= 0, "BCryptHashData failed: {status:#x}");
        }
    }

    pub fn finish(self) -> [u8; 32] {
        let mut out = [0u8; 32];
        let status = unsafe { BCryptFinishHash(self.handle, out.as_mut_ptr(), 32, 0) };
        assert!(status >= 0, "BCryptFinishHash failed: {status:#x}");
        out
    }
}

#[cfg(target_os = "windows")]
impl Drop for Sha256 {
    fn drop(&mut self) {
        unsafe { BCryptDestroyHash(self.handle) };
    }
}

#[cfg(all(unix, not(target_vendor = "apple")))]
pub struct Sha256 {
    checksum: *mut c_void,
}

#[cfg(all(unix, not(target_vendor = "apple")))]
unsafe impl Send for Sha256 {}

#[cfg(all(unix, not(target_vendor = "apple")))]
impl Sha256 {
    pub fn new() -> Self {
        let checksum = unsafe { g_checksum_new(2) };
        assert!(!checksum.is_null(), "g_checksum_new failed");
        Sha256 { checksum }
    }

    pub fn update(&mut self, data: &[u8]) {
        for chunk in data.chunks(1 << 30) {
            unsafe { g_checksum_update(self.checksum, chunk.as_ptr(), chunk.len() as isize) };
        }
    }

    pub fn finish(self) -> [u8; 32] {
        let mut out = [0u8; 32];
        let mut len = 32usize;
        unsafe { g_checksum_get_digest(self.checksum, out.as_mut_ptr(), &mut len) };
        assert_eq!(len, 32);
        out
    }
}

#[cfg(all(unix, not(target_vendor = "apple")))]
impl Drop for Sha256 {
    fn drop(&mut self) {
        unsafe { g_checksum_free(self.checksum) };
    }
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl std::io::Write for Sha256 {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn sha256_file(path: &std::path::Path) -> std::io::Result<[u8; 32]> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hasher.finish())
}

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 15) as usize] as char);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_known_vector() {
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[test]
    fn sha256_known_vector() {
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }

    #[test]
    fn longer_and_older_hashes_match_known_vectors() {
        assert_eq!(
            hex(&sha384(b"abc")),
            "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
        );
        assert_eq!(
            hex(&sha512(b"abc")),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        assert_eq!(hex(&md5(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(&md5(b"message digest")), "f96b697d7cb7938d525a2f31aaf161d0");
    }

    #[test]
    fn streaming_sha256_equals_one_shot() {
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 31 % 251) as u8).collect();
        for split in [0usize, 1, 63, 64, 65, 4096, 299_999, 300_000] {
            let mut hasher = Sha256::new();
            hasher.update(&data[..split]);
            hasher.update(&data[split..]);
            assert_eq!(hasher.finish(), sha256(&data), "split at {split}");
        }
        assert_eq!(hex(&Sha256::new().finish()), hex(&sha256(b"")));
    }

    #[test]
    fn many_small_updates_and_files_hash_like_one_shot() {
        let mut hasher = Sha256::default();
        for _ in 0..1000 {
            hasher.update(b"abc");
        }
        assert_eq!(hasher.finish(), sha256(&b"abc".repeat(1000)));
        let path = std::env::temp_dir().join(format!("ow-hash-{}", crate::random_u64()));
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(hex(&sha256_file(&path).unwrap()), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        std::fs::remove_file(path).unwrap();
    }
}
