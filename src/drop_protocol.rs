//! Optional FNRDP clipboard extension. Other RDP hosts keep their normal fallback.
pub const CAPABILITY: &str = "FNRDP Native Drop v1";
pub const REQUEST: &str = "FNRDP File Drop v1";
pub const CAPABILITY_ID: u32 = 0xc00e;
pub const REQUEST_ID: u32 = 0xc00f;
pub fn encode(x: i32, y: i32) -> Option<Vec<u8>> {
    if !(0..16384).contains(&x) || !(0..16384).contains(&y) {
        return None;
    }
    Some([x.to_le_bytes(), y.to_le_bytes()].concat())
}
pub fn decode(bytes: &[u8]) -> Option<(i32, i32)> {
    if bytes.len() != 8 {
        return None;
    }
    let x = i32::from_le_bytes(bytes[..4].try_into().ok()?);
    let y = i32::from_le_bytes(bytes[4..].try_into().ok()?);
    encode(x, y)?;
    Some((x, y))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_drop_coordinates_are_bounded_and_exact() {
        assert_eq!(decode(&encode(1200, 799).unwrap()), Some((1200, 799)));
        assert!(encode(-1, 0).is_none());
        assert!(encode(16384, 0).is_none());
        assert!(decode(&[0; 9]).is_none());
        assert!(decode(&[255; 8]).is_none());
    }
}
