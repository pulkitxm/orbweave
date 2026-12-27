use std::cell::Cell;

const MAGIC: &[u8; 8] = b"bplist00";
const TRAILER_LEN: usize = 32;
const MAX_DEPTH: usize = 128;
const MAX_VISITS: usize = 1_000_000;
const MAX_CONTENT: usize = 256 << 20;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Date(f64),
    Data(Vec<u8>),
    String(String),
    Uid(u64),
    Array(Vec<Value>),
    Dict(Vec<(String, Value)>),
}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Dict(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }
}

struct Reader<'a> {
    data: &'a [u8],
    offsets: Vec<usize>,
    ref_size: usize,
    visits: Cell<usize>,
    room: Cell<usize>,
}

fn be_uint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0u64, |acc, b| (acc << 8) | u64::from(*b))
}

impl<'a> Reader<'a> {
    fn slice(&self, start: usize, len: usize) -> Result<&'a [u8], String> {
        start.checked_add(len).and_then(|end| self.data.get(start..end)).ok_or_else(|| "plist object runs past the end".to_owned())
    }

    fn length(&self, info: u8, pos: &mut usize) -> Result<usize, String> {
        if info != 0x0F {
            return Ok(info as usize);
        }
        let marker = *self.data.get(*pos).ok_or("plist length marker is missing")?;
        if marker >> 4 != 0x1 {
            return Err("plist extended length is not an integer".into());
        }
        let size = 1usize << (marker & 0x0F);
        let bytes = self.slice(*pos + 1, size)?;
        *pos += 1 + size;
        usize::try_from(be_uint(bytes)).map_err(|_| "plist length is too large".to_owned())
    }

    fn refs(&self, start: usize, count: usize) -> Result<Vec<usize>, String> {
        let bytes = self.slice(start, count.checked_mul(self.ref_size).ok_or("plist collection is too large")?)?;
        let visits = self.visits.get().checked_sub(count).ok_or("plist expands to too many objects")?;
        self.visits.set(visits);
        Ok(bytes.chunks(self.ref_size).map(|c| be_uint(c) as usize).collect())
    }

    fn content(&self, start: usize, len: usize) -> Result<&'a [u8], String> {
        let bytes = self.slice(start, len)?;
        let room = self.room.get().checked_sub(len).ok_or("plist expands to too many bytes")?;
        self.room.set(room);
        Ok(bytes)
    }

    fn object(&self, index: usize, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err("plist nests too deeply".into());
        }
        let start = *self.offsets.get(index).ok_or_else(|| format!("plist object {index} does not exist"))?;
        let marker = *self.data.get(start).ok_or("plist offset points past the end")?;
        let (kind, info) = (marker >> 4, marker & 0x0F);
        let mut pos = start + 1;
        Ok(match kind {
            0x0 => match info {
                0x0 => Value::Null,
                0x8 => Value::Bool(false),
                0x9 => Value::Bool(true),
                _ => return Err(format!("unknown plist marker {marker:#04x}")),
            },
            0x1 => {
                let size = 1usize << info;
                let bytes = self.slice(pos, size)?;
                let tail = &bytes[bytes.len().saturating_sub(8)..];
                Value::Int(be_uint(tail) as i64)
            }
            0x2 => {
                let size = 1usize << info;
                let bytes = self.slice(pos, size)?;
                match size {
                    4 => Value::Real(f64::from(f32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))),
                    8 => Value::Real(f64::from_bits(be_uint(bytes))),
                    _ => return Err("unsupported plist real size".into()),
                }
            }
            0x3 => Value::Date(f64::from_bits(be_uint(self.slice(pos, 8)?))),
            0x4 => {
                let len = self.length(info, &mut pos)?;
                Value::Data(self.content(pos, len)?.to_vec())
            }
            0x5 => {
                let len = self.length(info, &mut pos)?;
                Value::String(self.content(pos, len)?.iter().map(|b| *b as char).collect())
            }
            0x6 => {
                let len = self.length(info, &mut pos)?;
                let bytes = self.content(pos, len.checked_mul(2).ok_or("plist string is too large")?)?;
                let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                Value::String(String::from_utf16(&units).map_err(|_| "plist string is not valid UTF-16")?)
            }
            0x8 => Value::Uid(be_uint(self.slice(pos, info as usize + 1)?)),
            0xA | 0xC => {
                let len = self.length(info, &mut pos)?;
                let items = self.refs(pos, len)?;
                Value::Array(items.into_iter().map(|i| self.object(i, depth + 1)).collect::<Result<_, _>>()?)
            }
            0xD => {
                let len = self.length(info, &mut pos)?;
                let keys = self.refs(pos, len)?;
                let values = self.refs(pos + len * self.ref_size, len)?;
                let mut entries = Vec::with_capacity(len);
                for (k, v) in keys.into_iter().zip(values) {
                    let Value::String(key) = self.object(k, depth + 1)? else { return Err("plist dictionary key is not a string".into()) };
                    entries.push((key, self.object(v, depth + 1)?));
                }
                Value::Dict(entries)
            }
            _ => return Err(format!("unknown plist marker {marker:#04x}")),
        })
    }
}

pub fn parse_binary(data: &[u8]) -> Result<Value, String> {
    if data.len() < MAGIC.len() + TRAILER_LEN || &data[..8] != MAGIC {
        return Err("not a binary property list".into());
    }
    let trailer = &data[data.len() - TRAILER_LEN..];
    let offset_size = trailer[6] as usize;
    let ref_size = trailer[7] as usize;
    let count = usize::try_from(be_uint(&trailer[8..16])).map_err(|_| "plist object count is too large")?;
    let top = usize::try_from(be_uint(&trailer[16..24])).map_err(|_| "plist top object is out of range")?;
    let table = usize::try_from(be_uint(&trailer[24..32])).map_err(|_| "plist offset table is out of range")?;
    if !(1..=8).contains(&offset_size) || !(1..=8).contains(&ref_size) {
        return Err("plist trailer has invalid sizes".into());
    }
    let table_len = count.checked_mul(offset_size).ok_or("plist offset table is too large")?;
    let table_bytes = table.checked_add(table_len).and_then(|end| data.get(table..end)).ok_or("plist offset table runs past the end")?;
    let offsets = table_bytes.chunks(offset_size).map(|c| be_uint(c) as usize).collect();
    let reader = Reader { data, offsets, ref_size, visits: Cell::new(MAX_VISITS), room: Cell::new(MAX_CONTENT) };
    reader.object(top, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(objects: &[Vec<u8>], top: u64) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        let mut offsets = Vec::new();
        for object in objects {
            offsets.push(out.len() as u8);
            out.extend_from_slice(object);
        }
        let table = out.len() as u64;
        out.extend_from_slice(&offsets);
        out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 1]);
        out.extend_from_slice(&(objects.len() as u64).to_be_bytes());
        out.extend_from_slice(&top.to_be_bytes());
        out.extend_from_slice(&table.to_be_bytes());
        out
    }

    #[test]
    fn parses_a_small_dictionary() {
        let objects =
            vec![vec![0xD2, 1, 2, 3, 4], b"\x51a".to_vec(), b"\x51b".to_vec(), vec![0x10, 42], vec![0x62, 0x00, b'h', 0x00, 0xe9]];
        let value = parse_binary(&build(&objects, 0)).unwrap();
        assert_eq!(value.get("a"), Some(&Value::Int(42)));
        assert_eq!(value.get("b").and_then(Value::as_str), Some("h\u{e9}"));
    }

    #[test]
    fn rejects_cycles_garbage_and_bad_refs() {
        let cyclic = build(&[vec![0xA1, 0]], 0);
        assert!(parse_binary(&cyclic).is_err());
        assert!(parse_binary(b"bplist00").is_err());
        assert!(parse_binary(&build(&[vec![0xA1, 9]], 0)).is_err());
        assert!(parse_binary(&build(&[vec![0x5F, 0x10, 200]], 0)).is_err());
    }

    #[test]
    fn shared_references_cannot_explode() {
        let levels = 60u8;
        let mut objects: Vec<Vec<u8>> = (0..levels).map(|i| vec![0xA2, i + 1, i + 1]).collect();
        objects.push(vec![0x09]);
        let started = std::time::Instant::now();
        assert!(parse_binary(&build(&objects, 0)).unwrap_err().contains("too many"));
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }
}
