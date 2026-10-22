//! Named recording devices over an optional, versioned FNRDP static channel.
//! Standard AUDIN remains available for other RDP implementations.
pub mod client;
use crate::json::J;
pub const LIMIT: usize = 32;
pub const MAX_PACKET: usize = 32768;
pub const HELLO: u8 = 1;
pub const INVENTORY: u8 = 2;
pub const ACTIVE: u8 = 3;
pub const PCM: u8 = 4;
pub const READY: u8 = 5;
pub fn packet(kind: u8, id: u32, body: &[u8]) -> Vec<u8> {
    let mut b = b"FMIC\x01".to_vec();
    b.push(kind);
    b.extend_from_slice(&id.to_le_bytes());
    b.extend_from_slice(body);
    b
}
pub fn parse(b: &[u8]) -> Option<(u8, u32, &[u8])> {
    if b.len() < 10 || b.len() > MAX_PACKET || &b[..5] != b"FMIC\x01" {
        return None;
    }
    Some((
        b[5],
        u32::from_le_bytes(b[6..10].try_into().ok()?),
        &b[10..],
    ))
}
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: u32,
    pub name: String,
    pub label: String,
    pub default: bool,
    pub output: bool,
}
pub fn inventory(b: &[u8]) -> Result<Vec<Device>, String> {
    let j = J::parse(b)?;
    let J::Array(rows) = j else {
        return Err("Invalid microphone inventory".into());
    };
    if rows.len() > LIMIT {
        return Err("Too many microphones".into());
    }
    let mut devices = Vec::new();
    for d in rows {
        let id = d["id"].int();
        let label = d["label"].str();
        if !matches!(d["id"],J::Number(n) if n.fract()==0.0)
            || id <= 0
            || id > u32::MAX as i64
            || label.is_empty()
            || label.len() > 256
            || label.chars().any(char::is_control)
            || devices.iter().any(|other: &Device| other.id == id as u32)
        {
            return Err("Invalid microphone identity".into());
        }
        devices.push(Device {
            id: id as u32,
            name: String::new(),
            label: label.into(),
            default: d["default"].bool(),
            output: d["output"].bool(),
        });
    }
    if [false, true].iter().any(|output| {
        devices
            .iter()
            .filter(|d| d.default && d.output == *output)
            .count()
            > 1
    }) {
        return Err("Multiple default microphones".into());
    }
    Ok(devices)
}
pub fn encode(devices: &[Device]) -> Vec<u8> {
    J::Array(
        devices
            .iter()
            .map(|d| {
                J::obj([
                    ("id", (d.id as i64).into()),
                    ("label", d.label.as_str().into()),
                    ("default", d.default.into()),
                    ("output", d.output.into()),
                ])
            })
            .collect(),
    )
    .encode()
    .into_bytes()
}
#[derive(Default)]
pub struct Fragments {
    bytes: Vec<u8>,
    expected: usize,
}
impl Fragments {
    pub fn push(&mut self, data: &[u8], total: usize, flags: u32) -> Option<Vec<u8>> {
        if flags & 1 != 0 {
            self.bytes.clear();
            self.expected = total;
        }
        if total != self.expected || total > MAX_PACKET || self.bytes.len() + data.len() > total {
            self.bytes.clear();
            self.expected = 0;
            return None;
        }
        self.bytes.extend_from_slice(data);
        if flags & 2 != 0 {
            self.expected = 0;
            if self.bytes.len() == total {
                return Some(std::mem::take(&mut self.bytes));
            }
            self.bytes.clear();
        }
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_duplicate_ids_multiple_defaults_and_bad_labels() {
        let d = Device {
            id: 1,
            name: "local".into(),
            label: "USB microphone".into(),
            default: true,
            output: false,
        };
        assert_eq!(
            inventory(&encode(std::slice::from_ref(&d))).unwrap()[0].label,
            d.label
        );
        assert!(inventory(&encode(&[d.clone(), d.clone()])).is_err());
        let mut other = d.clone();
        other.id = 2;
        assert!(inventory(&encode(&[d, other])).is_err());
        assert!(inventory(br#"[{"id":1,"label":"bad\nname"}]"#).is_err());
        assert!(inventory(b"{}").is_err());
    }
    #[test]
    fn fragmented_packets_reject_overflow_and_recover_at_next_first() {
        let mut f = Fragments::default();
        assert!(f.push(b"abc", MAX_PACKET + 1, 1).is_none());
        assert!(f.push(b"ab", 3, 1).is_none());
        assert!(f.push(b"cd", 3, 2).is_none());
        assert!(f.push(b"ab", 4, 1).is_none());
        assert_eq!(f.push(b"cd", 4, 2).unwrap(), b"abcd");
        let b = packet(PCM, 7, &[1, 2, 3, 4]);
        assert_eq!(parse(&b), Some((PCM, 7, &[1, 2, 3, 4][..])));
        assert!(parse(b"FMIC\x02abcd").is_none());
    }
}
