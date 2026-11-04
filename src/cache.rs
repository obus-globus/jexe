use crate::{identity::hex, Embedded};
use brotli_decompressor::Decompressor;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub fn install(root: &Path, entries: &[Embedded]) -> io::Result<Vec<PathBuf>> {
    crate::names::validate(entries.iter().map(|entry| entry.name))
        .map_err(|message| io::Error::new(io::ErrorKind::InvalidInput, message))?;
    let combined: [u8; 32] = {
        let mut h = Sha256::new();
        for e in entries {
            h.update(e.hash);
            h.update(e.name.as_bytes());
        }
        h.finalize().into()
    };
    // A 128-bit content address names the directory: identical embedded files share it.
    let dir = root.join("mcREPL").join("apps").join(hex(&combined[..16]));
    fs::create_dir_all(&dir)?;
    entries.iter().map(|e| repair(&dir, e)).collect()
}

fn repair(dir: &Path, entry: &Embedded) -> io::Result<PathBuf> {
    let target = dir.join(entry.name);
    if fs::read(&target)
        .ok()
        .is_some_and(|b| Sha256::digest(&b).as_slice() == entry.hash)
    {
        return Ok(target);
    }
    let temp = dir.join(format!(".{}.{}.new", entry.name, std::process::id()));
    let decoded = decode(entry)?;
    {
        let mut f = fs::File::create(&temp)?;
        f.write_all(&decoded)?;
        f.sync_all()?;
    }
    atomic_replace(&temp, &target)?;
    let actual: [u8; 32] = Sha256::digest(fs::read(&target)?).into();
    if actual != entry.hash {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "cache hash mismatch",
        ));
    }
    Ok(target)
}

fn decode(entry: &Embedded) -> io::Result<Vec<u8>> {
    if !entry.compressed {
        return Ok(entry.payload.to_vec());
    }
    let mut decoded = Vec::with_capacity(entry.original_size);
    Decompressor::new(entry.payload, 64 * 1024).read_to_end(&mut decoded)?;
    if decoded.len() != entry.original_size {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "embedded payload size mismatch",
        ));
    }
    Ok(decoded)
}

#[cfg(windows)]
fn atomic_replace(temp: &Path, target: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let from: Vec<u16> = temp.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
    if unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn atomic_replace(temp: &Path, target: &Path) -> io::Result<()> {
    if target.exists() {
        fs::remove_file(target)?;
    }
    fs::rename(temp, target)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_colliding_names_before_creating_files() {
        let root =
            std::env::temp_dir().join(format!("mcrepl-collision-test-{}", std::process::id()));
        assert!(!root.exists());
        for other in ["shared.mcrepl", "SHARED.mcrepl"] {
            let entries = [
                Embedded {
                    name: "shared.mcrepl",
                    hash: Sha256::digest(b"first").into(),
                    payload: b"first",
                    original_size: 5,
                    compressed: false,
                },
                Embedded {
                    name: other,
                    hash: Sha256::digest(b"second").into(),
                    payload: b"second",
                    original_size: 6,
                    compressed: false,
                },
            ];
            let error = install(&root, &entries).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert!(error.to_string().contains("duplicate embedded filename"));
            assert!(!root.exists());
        }
    }

    #[test]
    fn repairs_corrupt_cached_content() {
        let root = std::env::temp_dir().join(format!("mcrepl-cache-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let data = b"correct";
        let e = Embedded {
            name: "x.jar",
            hash: Sha256::digest(data).into(),
            payload: data,
            original_size: data.len(),
            compressed: false,
        };
        let p = install(&root, &[e]).unwrap().remove(0);
        fs::write(&p, b"bad").unwrap();
        assert_eq!(
            fs::read(install(&root, &[e]).unwrap().remove(0)).unwrap(),
            data
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn installs_under_a_content_addressed_directory() {
        let root = std::env::temp_dir().join(format!("mcrepl-address-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let data = b"jar";
        let e = Embedded {
            name: "mcrepl.jar",
            hash: Sha256::digest(data).into(),
            payload: data,
            original_size: data.len(),
            compressed: false,
        };
        let combined: [u8; 32] = {
            let mut h = Sha256::new();
            h.update(e.hash);
            h.update(e.name.as_bytes());
            h.finalize().into()
        };
        let installed = install(&root, &[e]).unwrap().remove(0);
        let expected = root.join("mcREPL").join("apps").join(hex(&combined[..16]));
        assert_eq!(installed, expected.join("mcrepl.jar"));
        assert_eq!(expected.file_name().unwrap().to_string_lossy().len(), 32);
        fs::remove_dir_all(root).unwrap();
    }
}
