//! Streaming XXH64 + MD5 + SHA-1 over a single read.
//!
//! MD5 and SHA-1 can be paused and resumed through [`HashCheckpoint`]. XXH64
//! cannot (the crate exposes no state), so after a resume it only covers the
//! bytes read since then and the caller must recompute it from the full file.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use md5::digest::common::hazmat::{SerializableState, SerializedState};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use xxhash_rust::xxh64::Xxh64;

const READ_SIZE: usize = 4 * 1024 * 1024;

/// Which checksums to compute besides XXH64.
#[derive(Debug, Clone, Copy, Default)]
pub struct ExtraAlgos {
    pub md5: bool,
    pub sha1: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiDigest {
    pub xxh64: u64,
    pub md5: Option<String>,
    pub sha1: Option<String>,
}

impl MultiDigest {
    /// Big-endian lowercase hex, the form ASC MHL expects.
    pub fn xxh64_hex(&self) -> String {
        format!("{:016x}", self.xxh64)
    }
}

/// Paused MD5 and SHA-1 state, hex encoded so it fits in a JSON sidecar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HashCheckpoint {
    md5: String,
    sha1: String,
}

pub struct MultiHasher {
    xxh64: Xxh64,
    md5: Option<Md5>,
    sha1: Option<Sha1>,
}

impl MultiHasher {
    pub fn new(algos: ExtraAlgos) -> Self {
        Self {
            xxh64: Xxh64::new(0),
            md5: algos.md5.then(Md5::new),
            sha1: algos.sha1.then(Sha1::new),
        }
    }

    /// Continue from a checkpoint. `None` if it is malformed or does not cover
    /// the requested algorithms.
    pub fn resume(algos: ExtraAlgos, checkpoint: &HashCheckpoint) -> Option<Self> {
        if !(algos.md5 && algos.sha1) {
            return None;
        }
        Some(Self {
            xxh64: Xxh64::new(0),
            md5: Some(restore(&checkpoint.md5)?),
            sha1: Some(restore(&checkpoint.sha1)?),
        })
    }

    pub fn update(&mut self, data: &[u8]) {
        // A single digest is sequential, but the three streams are independent.
        // Borrow the same block until both sides finish, including at checkpoints.
        if data.len() >= 1024 * 1024 {
            if let (Some(md5), Some(sha1)) = (&mut self.md5, &mut self.sha1) {
                std::thread::scope(|scope| {
                    scope.spawn(|| {
                        sha1.update(data);
                        self.xxh64.update(data);
                    });
                    md5.update(data);
                });
                return;
            }
        }
        self.xxh64.update(data);
        if let Some(md5) = &mut self.md5 {
            md5.update(data);
        }
        if let Some(sha1) = &mut self.sha1 {
            sha1.update(data);
        }
    }

    /// `None` unless both MD5 and SHA-1 are active: without them a resumed
    /// prefix could not be verified.
    pub fn checkpoint(&self) -> Option<HashCheckpoint> {
        Some(HashCheckpoint {
            md5: to_hex(&self.md5.as_ref()?.serialize()),
            sha1: to_hex(&self.sha1.as_ref()?.serialize()),
        })
    }

    pub fn finish(self) -> MultiDigest {
        MultiDigest {
            xxh64: self.xxh64.digest(),
            md5: self.md5.map(|h| to_hex(&h.finalize())),
            sha1: self.sha1.map(|h| to_hex(&h.finalize())),
        }
    }
}

pub fn hash_reader_multi(mut reader: impl Read, algos: ExtraAlgos) -> io::Result<MultiDigest> {
    let mut hasher = MultiHasher::new(algos);
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => return Ok(hasher.finish()),
            Ok(n) => {
                hasher.update(&buf[..n]);
                if n == buf.len() && n < READ_SIZE {
                    buf.resize(READ_SIZE, 0);
                }
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
}

/// XXH64 of a whole file.
pub fn hash_file(path: impl AsRef<Path>) -> io::Result<u64> {
    hash_reader_multi(File::open(path)?, ExtraAlgos::default()).map(|digest| digest.xxh64)
}

fn restore<H: SerializableState>(hex: &str) -> Option<H> {
    let mut state = SerializedState::<H>::default();
    if !hex.is_ascii() || hex.len() != state.len() * 2 {
        return None;
    }
    for (i, byte) in state.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    H::deserialize(&state).ok()
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: ExtraAlgos = ExtraAlgos {
        md5: true,
        sha1: true,
    };

    #[test]
    fn matches_published_test_vectors() {
        let digest = hash_reader_multi(&b"abc"[..], ALL).unwrap();
        assert_eq!(digest.xxh64_hex(), "44bc2cf5ad770999");
        assert_eq!(digest.md5.unwrap(), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            digest.sha1.unwrap(),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
    }

    #[test]
    fn resumes_at_any_offset_after_a_json_round_trip() {
        let data: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
        let expected = hash_reader_multi(&data[..], ALL).unwrap();
        for split in [0, 1, 55, 63, 64, 65, 500, 1000] {
            let mut first = MultiHasher::new(ALL);
            first.update(&data[..split]);
            let json = serde_json::to_string(&first.checkpoint().unwrap()).unwrap();
            let mut rest = MultiHasher::resume(ALL, &serde_json::from_str(&json).unwrap()).unwrap();
            rest.update(&data[split..]);
            let digest = rest.finish();
            assert_eq!(digest.md5, expected.md5, "split {split}");
            assert_eq!(digest.sha1, expected.sha1, "split {split}");
        }
    }

    #[test]
    fn rejects_a_damaged_checkpoint() {
        let good = MultiHasher::new(ALL).checkpoint().unwrap();
        for md5 in ["", "zz", "ñ", &"g".repeat(good.md5.len())] {
            let bad = HashCheckpoint {
                md5: md5.to_string(),
                ..good.clone()
            };
            assert!(MultiHasher::resume(ALL, &bad).is_none());
        }
    }
}
