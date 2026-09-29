pub mod cache;
pub mod classify;
pub mod command;
pub mod identity;
mod names;

#[derive(Clone, Copy)]
pub struct Embedded {
    pub name: &'static str,
    pub hash: [u8; 32],
    pub payload: &'static [u8],
    pub original_size: usize,
    pub compressed: bool,
}

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

#[cfg(test)]
mod embedded_tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::fs;

    #[test]
    fn generated_payloads_extract_to_original_hashes() {
        let root =
            std::env::temp_dir().join(format!("mcrepl-embedded-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut entries = Vec::with_capacity(ARTIFACTS.len() + 1);
        entries.push(JAR);
        entries.extend_from_slice(ARTIFACTS);
        let paths = cache::install(&root, "Test", &entries).unwrap();
        for (entry, path) in entries.iter().zip(paths) {
            let actual: [u8; 32] = Sha256::digest(fs::read(path).unwrap()).into();
            assert_eq!(actual, entry.hash, "{}", entry.name);
        }
        fs::remove_dir_all(root).unwrap();
    }
}
