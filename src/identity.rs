#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct ProcessIdentity {
    pub pid: u32,
    /// Windows FILETIME ticks (100 ns since 1601 UTC).
    pub creation_time: u64,
}

impl ProcessIdentity {
    pub fn key(&self, jar_hash: &[u8; 32]) -> String {
        format!("{}-{:016x}-{}", self.pid, self.creation_time, hex(jar_hash))
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identity_distinguishes_pid_reuse() {
        let h = [7; 32];
        assert_ne!(
            ProcessIdentity {
                pid: 42,
                creation_time: 1
            }
            .key(&h),
            ProcessIdentity {
                pid: 42,
                creation_time: 2
            }
            .key(&h)
        );
    }
}
