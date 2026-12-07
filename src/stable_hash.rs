use std::hash::Hasher;

/// Deterministic SipHash-1-3 (k0 = 0, k1 = 0) matching Rust's historical
/// `DefaultHasher` output while remaining independent of future stdlib changes.
pub struct StableHasher {
    v0: u64,
    v1: u64,
    v2: u64,
    v3: u64,
    tail: u64,
    tail_len: usize,
    length: usize,
}

impl Default for StableHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl StableHasher {
    pub const fn new() -> Self {
        Self {
            v0: 0x736f_6d65_7073_6575,
            v1: 0x646f_7261_6e64_6f6d,
            v2: 0x6c79_6765_6e65_7261,
            v3: 0x7465_6462_7974_6573,
            tail: 0,
            tail_len: 0,
            length: 0,
        }
    }

    pub fn write_text(&mut self, value: &str) {
        self.write(value.as_bytes());
        self.write(&[0xff]);
    }

    #[inline]
    fn round(&mut self) {
        self.v0 = self.v0.wrapping_add(self.v1);
        self.v1 = self.v1.rotate_left(13);
        self.v1 ^= self.v0;
        self.v0 = self.v0.rotate_left(32);
        self.v2 = self.v2.wrapping_add(self.v3);
        self.v3 = self.v3.rotate_left(16);
        self.v3 ^= self.v2;
        self.v0 = self.v0.wrapping_add(self.v3);
        self.v3 = self.v3.rotate_left(21);
        self.v3 ^= self.v0;
        self.v2 = self.v2.wrapping_add(self.v1);
        self.v1 = self.v1.rotate_left(17);
        self.v1 ^= self.v2;
        self.v2 = self.v2.rotate_left(32);
    }

    #[inline]
    fn compress(&mut self, block: u64) {
        self.v3 ^= block;
        self.round();
        self.v0 ^= block;
    }
}

impl Hasher for StableHasher {
    fn write(&mut self, bytes: &[u8]) {
        self.length = self.length.wrapping_add(bytes.len());
        let mut rest = bytes;
        if self.tail_len > 0 {
            let take = (8 - self.tail_len).min(rest.len());
            for &byte in &rest[..take] {
                self.tail |= u64::from(byte) << (self.tail_len * 8);
                self.tail_len += 1;
            }
            rest = &rest[take..];
            if self.tail_len == 8 {
                let block = self.tail;
                self.tail = 0;
                self.tail_len = 0;
                self.compress(block);
            }
        }
        let mut chunks = rest.chunks_exact(8);
        for chunk in &mut chunks {
            let block = u64::from_le_bytes(chunk.try_into().expect("8-byte chunk"));
            self.compress(block);
        }
        for &byte in chunks.remainder() {
            self.tail |= u64::from(byte) << (self.tail_len * 8);
            self.tail_len += 1;
        }
    }

    fn finish(&self) -> u64 {
        let mut state = Self {
            v0: self.v0,
            v1: self.v1,
            v2: self.v2,
            v3: self.v3,
            tail: self.tail,
            tail_len: self.tail_len,
            length: self.length,
        };
        let last = ((state.length as u64 & 0xff) << 56) | state.tail;
        state.compress(last);
        state.v2 ^= 0xff;
        state.round();
        state.round();
        state.round();
        state.v0 ^ state.v1 ^ state.v2 ^ state.v3
    }
}

#[cfg(test)]
mod tests {
    use super::StableHasher;
    use std::hash::{DefaultHasher, Hash, Hasher};

    #[test]
    fn matches_siphash_1_3_for_existing_keys() {
        for sample in [
            "",
            "https://example.invalid/live/101.m3u8",
            "https://provider.invalid:8080/live/user/pass/42.ts",
        ] {
            let mut legacy = DefaultHasher::new();
            sample.hash(&mut legacy);
            let mut stable = StableHasher::new();
            stable.write_text(sample);
            assert_eq!(stable.finish(), legacy.finish());
        }

        let mut legacy = DefaultHasher::new();
        for field in ["https://tv.invalid", "alice", "secret", "", ""] {
            field.hash(&mut legacy);
        }
        let mut stable = StableHasher::new();
        for field in ["https://tv.invalid", "alice", "secret", "", ""] {
            stable.write_text(field);
        }
        assert_eq!(stable.finish(), legacy.finish());
    }
}
