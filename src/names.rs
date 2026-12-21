//! Maps keyed by a scene's names. A big scene has hundreds of thousands of them, and they are all
//! looked up at once when one scene takes the place of another: with the standard hasher (made to
//! withstand keys chosen by an attacker) a fifth of the frame that put a scene in place was hashing
//! names. A scene's names come from its own files: a plain multiplicative hasher does.

use std::hash::{BuildHasherDefault, Hasher};

/// A map keyed by names of a scene.
pub type NameMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<NameHasher>>;
/// A set of names of a scene.
pub type NameSet<K> = std::collections::HashSet<K, BuildHasherDefault<NameHasher>>;

#[derive(Default, Clone, Copy)]
pub struct NameHasher(u64);

const K: u64 = 0x517c_c1b7_2722_0a95;

impl NameHasher {
    /// A folded multiply: every bit of a word reaches every bit of what comes of it (a plain
    /// product carries only upwards, and names that end in counters met in the whole hash).
    #[inline]
    fn add(&mut self, word: u64) {
        let r = u128::from(self.0 ^ word) * u128::from(K);
        self.0 = (r as u64) ^ ((r >> 64) as u64);
    }
}

impl Hasher for NameHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            self.add(u64::from_le_bytes(c.try_into().unwrap_or_default()));
        }
        let rest = chunks.remainder();
        if !rest.is_empty() {
            let mut word = [0u8; 8];
            word[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(word));
        }
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add(u64::from(i));
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names of the kind a scene makes (a counter on the same stem) spread over the whole hash.
    #[test]
    fn numbered_names_do_not_collide() {
        let hash = |s: &str| {
            let mut h = NameHasher::default();
            std::hash::Hash::hash(s, &mut h);
            h.finish()
        };
        let mut seen = std::collections::HashSet::new();
        let mut low = std::collections::HashSet::new();
        for i in 0..200_000 {
            let h = hash(&format!("\u{b7}marg{i}"));
            assert!(seen.insert(h));
            low.insert(h & 0x3ffff);
        }
        // 200 000 into 262 144 places: ~140 000 taken when spread evenly.
        assert!(low.len() > 130_000, "{}", low.len());
    }
}
