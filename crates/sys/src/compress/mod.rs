use std::io::{self, Read, Write};

#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(target_os = "windows")]
mod cabinet;
#[cfg(all(unix, not(target_vendor = "apple")))]
mod zlib;

pub const MAGIC: [u8; 3] = *b"OWZ";
pub const VERSION: u8 = 1;
pub const HEADER_LEN: usize = 5;
const INPUT_CHUNK: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    Deflate,
    XpressHuffman,
}

impl Algorithm {
    pub fn id(self) -> u8 {
        match self {
            Algorithm::Deflate => 1,
            Algorithm::XpressHuffman => 2,
        }
    }

    pub fn from_id(id: u8) -> Option<Self> {
        match id {
            1 => Some(Algorithm::Deflate),
            2 => Some(Algorithm::XpressHuffman),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Algorithm::Deflate => "deflate",
            Algorithm::XpressHuffman => "xpress-huffman",
        }
    }

    pub fn native() -> Self {
        if cfg!(target_os = "windows") { Algorithm::XpressHuffman } else { Algorithm::Deflate }
    }

    pub fn is_available(self) -> bool {
        self == Self::native()
    }
}

pub(crate) trait Engine {
    fn process(&mut self, input: &[u8], finish: bool, out: &mut Vec<u8>) -> io::Result<bool>;
}

fn unsupported(algorithm: Algorithm) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, format!("{} compression is not available on this OS", algorithm.name()))
}

fn native_encoder() -> io::Result<Box<dyn Engine>> {
    #[cfg(target_vendor = "apple")]
    return Ok(Box::new(apple::Stream::encoder()?));
    #[cfg(target_os = "windows")]
    return Ok(Box::new(cabinet::FrameEncoder::new()?));
    #[cfg(all(unix, not(target_vendor = "apple")))]
    return Ok(Box::new(zlib::Stream::encoder()?));
}

fn decoder_engine(algorithm: Algorithm) -> io::Result<Box<dyn Engine>> {
    if !algorithm.is_available() {
        return Err(unsupported(algorithm));
    }
    #[cfg(target_vendor = "apple")]
    return Ok(Box::new(apple::Stream::decoder()?));
    #[cfg(target_os = "windows")]
    return Ok(Box::new(cabinet::FrameDecoder::new()?));
    #[cfg(all(unix, not(target_vendor = "apple")))]
    return Ok(Box::new(zlib::Stream::decoder()?));
}

pub fn header(algorithm: Algorithm) -> [u8; HEADER_LEN] {
    [MAGIC[0], MAGIC[1], MAGIC[2], VERSION, algorithm.id()]
}

pub fn parse_header(bytes: &[u8]) -> io::Result<Algorithm> {
    if bytes.len() < HEADER_LEN || bytes[..3] != MAGIC {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not orbweave compressed data"));
    }
    if bytes[3] != VERSION {
        return Err(io::Error::new(io::ErrorKind::Unsupported, format!("compressed format version {}", bytes[3])));
    }
    Algorithm::from_id(bytes[4]).ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, format!("compression algorithm {}", bytes[4])))
}

pub struct Encoder<W: Write> {
    inner: W,
    engine: Box<dyn Engine>,
    scratch: Vec<u8>,
}

impl<W: Write> Encoder<W> {
    pub fn new(mut inner: W) -> io::Result<Self> {
        let engine = native_encoder()?;
        inner.write_all(&header(Algorithm::native()))?;
        Ok(Encoder { inner, engine, scratch: Vec::new() })
    }

    pub fn algorithm(&self) -> Algorithm {
        Algorithm::native()
    }

    pub fn finish(mut self) -> io::Result<W> {
        self.scratch.clear();
        self.engine.process(&[], true, &mut self.scratch)?;
        self.inner.write_all(&self.scratch)?;
        self.inner.flush()?;
        Ok(self.inner)
    }
}

impl<W: Write> Write for Encoder<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.scratch.clear();
        self.engine.process(buf, false, &mut self.scratch)?;
        self.inner.write_all(&self.scratch)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

pub struct Decoder<R: Read> {
    inner: R,
    algorithm: Algorithm,
    engine: Box<dyn Engine>,
    input: Vec<u8>,
    output: Vec<u8>,
    pos: usize,
    ended: bool,
}

impl<R: Read> Decoder<R> {
    pub fn new(mut inner: R) -> io::Result<Self> {
        let mut head = [0u8; HEADER_LEN];
        inner.read_exact(&mut head).map_err(|e| {
            if e.kind() == io::ErrorKind::UnexpectedEof {
                io::Error::new(io::ErrorKind::InvalidData, "compressed data is truncated")
            } else {
                e
            }
        })?;
        let algorithm = parse_header(&head)?;
        let engine = decoder_engine(algorithm)?;
        Ok(Decoder { inner, algorithm, engine, input: vec![0u8; INPUT_CHUNK], output: Vec::new(), pos: 0, ended: false })
    }

    pub fn algorithm(&self) -> Algorithm {
        self.algorithm
    }
}

impl<R: Read> Read for Decoder<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.pos < self.output.len() {
                let n = buf.len().min(self.output.len() - self.pos);
                buf[..n].copy_from_slice(&self.output[self.pos..self.pos + n]);
                self.pos += n;
                return Ok(n);
            }
            if self.ended || buf.is_empty() {
                return Ok(0);
            }
            self.output.clear();
            self.pos = 0;
            let n = loop {
                match self.inner.read(&mut self.input) {
                    Ok(n) => break n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            };
            let eof = n == 0;
            self.ended = self.engine.process(&self.input[..n], eof, &mut self.output)?;
            if eof && !self.ended {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "compressed stream ended early"));
            }
        }
    }
}

pub fn compress(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder = Encoder::new(Vec::with_capacity(data.len() / 2 + 64))?;
    encoder.write_all(data)?;
    encoder.finish()
}

pub fn decompress(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut decoder = Decoder::new(data)?;
    let mut out = Vec::new();
    decoder.read_to_end(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(len: usize) -> Vec<u8> {
        let text = b"orbweave keeps spaces, pinned tabs and folders. ";
        (0..len).map(|i| if i % 997 == 0 { (i % 251) as u8 } else { text[i % text.len()] }).collect()
    }

    #[test]
    fn header_carries_algorithm() {
        let packed = compress(b"hello").unwrap();
        assert_eq!(&packed[..3], b"OWZ");
        assert_eq!(parse_header(&packed).unwrap(), Algorithm::native());
        assert_eq!(Algorithm::from_id(Algorithm::Deflate.id()), Some(Algorithm::Deflate));
        assert_eq!(Algorithm::from_id(9), None);
    }

    #[test]
    fn round_trip_sizes() {
        for len in [0usize, 1, 100, 65_536, 300_000, 2_100_000] {
            let data = sample(len);
            let packed = compress(&data).unwrap();
            if len >= 65_536 {
                assert!(packed.len() < data.len() / 4, "len {len} packed {}", packed.len());
            }
            assert_eq!(decompress(&packed).unwrap(), data, "len {len}");
        }
    }

    #[test]
    fn streaming_writes_and_small_reads() {
        let data = sample(500_000);
        let mut encoder = Encoder::new(Vec::new()).unwrap();
        for piece in data.chunks(3_333) {
            encoder.write_all(piece).unwrap();
        }
        let packed = encoder.finish().unwrap();
        let mut decoder = Decoder::new(&packed[..]).unwrap();
        let mut out = Vec::new();
        let mut buf = [0u8; 777];
        loop {
            let n = decoder.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
        assert_eq!(out, data);
    }

    #[test]
    fn truncated_stream_is_an_error() {
        let packed = compress(&sample(100_000)).unwrap();
        assert!(decompress(&packed[..packed.len() / 2]).is_err());
        assert!(decompress(&packed[..3]).is_err());
    }

    #[test]
    fn unknown_or_foreign_algorithms_are_refused() {
        let mut packed = compress(b"abc").unwrap();
        packed[4] = 77;
        assert_eq!(decompress(&packed).unwrap_err().kind(), io::ErrorKind::Unsupported);
        let foreign = if Algorithm::native() == Algorithm::Deflate { Algorithm::XpressHuffman } else { Algorithm::Deflate };
        let mut other = header(foreign).to_vec();
        other.extend_from_slice(&[0, 0, 0, 0]);
        assert_eq!(decompress(&other).unwrap_err().kind(), io::ErrorKind::Unsupported);
    }

    struct Failing;

    impl Read for Failing {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "inner layer refused"))
        }
    }

    #[test]
    fn inner_read_errors_are_not_masked() {
        let err = Decoder::new(Failing).err().unwrap();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(Decoder::new(&b"OW"[..]).err().unwrap().kind(), io::ErrorKind::InvalidData);
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn deflate_payload_is_raw_rfc1951() {
        let mut stored = header(Algorithm::Deflate).to_vec();
        stored.extend_from_slice(&[0x01, 0x05, 0x00, 0xfa, 0xff]);
        stored.extend_from_slice(b"hello");
        assert_eq!(decompress(&stored).unwrap(), b"hello");
    }
}
