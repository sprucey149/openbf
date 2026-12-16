//! The game's name hash, shared by the bake, the sim, the HUD and the tools.

/// FNV-1a-32 with every byte folded by OR 0x20, the way the original game
/// hashes chunk tags, sub-level names, PROP keys, class names, sound names
/// and Locl key paths. The fold only lower-cases ASCII letters; other bytes
/// can change too, and that is part of the rule.
pub fn fnv1a_lowercase(name: &str) -> u32 {
    fnv1a_lowercase_bytes(name.as_bytes())
}

/// The same hash over raw bytes.
pub fn fnv1a_lowercase_bytes(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5, |h, &b| {
        (h ^ u32::from(b | 0x20)).wrapping_mul(0x0100_0193)
    })
}

#[cfg(test)]
mod tests {
    use super::{fnv1a_lowercase, fnv1a_lowercase_bytes};

    #[test]
    fn matches_the_known_hashes() {
        assert_eq!(fnv1a_lowercase(""), 0x811c_9dc5);
        assert_eq!(fnv1a_lowercase("INFO"), 0x0FB4_0705);
        assert_eq!(fnv1a_lowercase("info"), fnv1a_lowercase_bytes(b"INFO"));
        assert_eq!(fnv1a_lowercase("game.infomsg.captured"), 0xdd27_9cfc);
    }
}
