#[path = "src/names.rs"]
mod names;

use brotli::CompressorWriter;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    println!("cargo:rerun-if-env-changed=MCREPL_PRODUCT_NAME");
    println!("cargo:rerun-if-env-changed=MCREPL_JAR");
    println!("cargo:rerun-if-env-changed=MCREPL_ARTIFACTS");
    println!("cargo:rerun-if-env-changed=MCREPL_ICON");

    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let inputs = root.join("inputs");
    let jar = resolve(
        &root,
        env::var_os("MCREPL_JAR")
            .map(PathBuf::from)
            .unwrap_or_else(|| inputs.join("mcrepl.jar")),
    );
    let artifacts = match env::var_os("MCREPL_ARTIFACTS") {
        Some(value) => env::split_paths(&value)
            .map(|p| resolve(&root, p))
            .collect::<Vec<_>>(),
        None => {
            // Watching the directory reruns discovery when a bundle is added or removed.
            println!("cargo:rerun-if-changed={}", inputs.display());
            let mut found = fs::read_dir(&inputs)
                .expect("read inputs directory")
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("mcrepl"))
                })
                .collect::<Vec<_>>();
            found.sort();
            found
        }
    };
    assert!(jar.is_file(), "mcREPL JAR not found: {}", jar.display());
    assert!(
        !artifacts.is_empty(),
        "no .mcrepl artifacts; set MCREPL_ARTIFACTS to a platform path-list"
    );
    for path in std::iter::once(&jar).chain(artifacts.iter()) {
        assert!(
            path.is_file(),
            "embedded input not found: {}",
            path.display()
        );
        println!("cargo:rerun-if-changed={}", path.display());
    }

    let names: Vec<_> = std::iter::once(&jar)
        .chain(artifacts.iter())
        .map(|path| path.file_name().unwrap().to_string_lossy())
        .collect();
    names::validate(names.iter().map(|name| name.as_ref()))
        .unwrap_or_else(|message| panic!("{message}"));
    println!("cargo:rerun-if-changed=src/names.rs");

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut source = String::from("pub static JAR: Embedded = ");
    source.push_str(&entry(&jar, &out));
    source.push_str(";\npub static ARTIFACTS: &[Embedded] = &[\n");
    for artifact in &artifacts {
        source.push_str(&format!("    {},\n", entry(artifact, &out)));
    }
    source.push_str("];\n");
    fs::write(out.join("embedded.rs"), source).unwrap();
    let product = env::var("MCREPL_PRODUCT_NAME").unwrap_or_else(|_| "mcREPL JEXE".into());
    println!("cargo:rustc-env=MCREPL_PRODUCT_NAME={product}");
    if env::var("CARGO_CFG_WINDOWS").is_ok() {
        windows_resources(&root, &out, &product);
    }
}

fn windows_resources(root: &Path, out: &Path, product: &str) {
    let icon = resolve(
        root,
        env::var_os("MCREPL_ICON")
            .map(PathBuf::from)
            .unwrap_or_else(|| "icon.ico".into()),
    );
    assert!(icon.is_file(), "icon not found: {}", icon.display());
    println!("cargo:rerun-if-changed={}", icon.display());
    // Resource-script strings escape backslashes as \\ and quotes by doubling them.
    let escape = |s: &str| s.replace('\\', "\\\\").replace('"', "\"\"");
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let mut parts = version
        .split(['.', '-', '+'])
        .map(|part| part.parse::<u16>().unwrap_or(0));
    let numeric = [0; 4].map(|_| parts.next().unwrap_or(0));
    let numeric = format!(
        "{},{},{},{}",
        numeric[0], numeric[1], numeric[2], numeric[3]
    );
    let mut rc = String::from("#pragma code_page(65001)\n");
    rc.push_str(&format!("1 ICON \"{}\"\n", escape(&icon.to_string_lossy())));
    let manifest_path = out.join("app.manifest");
    fs::write(
        &manifest_path,
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
 <application xmlns="urn:schemas-microsoft-com:asm.v3">
  <windowsSettings>
   <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
   <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
  </windowsSettings>
 </application>
</assembly>"#,
    )
    .unwrap();
    rc.push_str(&format!(
        "1 24 \"{}\"\n",
        escape(&manifest_path.to_string_lossy())
    ));
    rc.push_str(&format!(
        "1 VERSIONINFO\nFILEVERSION {numeric}\nPRODUCTVERSION {numeric}\nBEGIN\n BLOCK \"StringFileInfo\"\n BEGIN\n  BLOCK \"040904b0\"\n  BEGIN\n   VALUE \"FileDescription\", \"{}\\0\"\n   VALUE \"ProductName\", \"{}\\0\"\n   VALUE \"FileVersion\", \"{version}\\0\"\n   VALUE \"ProductVersion\", \"{version}\\0\"\n   VALUE \"OriginalFilename\", \"mcrepl-jexe.exe\\0\"\n  END\n END\n BLOCK \"VarFileInfo\" BEGIN VALUE \"Translation\", 0x409, 1200 END\nEND\n",
        escape(product), escape(product)
    ));
    let rc_path = out.join("app.rc");
    let res_path = out.join("app.res");
    fs::write(&rc_path, rc).unwrap();
    let compiled = Command::new(resource_compiler())
        .arg("/nologo")
        .arg(format!("/fo{}", res_path.display()))
        .arg(&rc_path)
        .status()
        .is_ok_and(|s| s.success())
        || Command::new("windres.exe")
            .arg("-i")
            .arg(&rc_path)
            .args(["-O", "coff", "-o"])
            .arg(&res_path)
            .status()
            .is_ok_and(|s| s.success());
    if compiled {
        println!(
            "cargo:rustc-link-arg-bin=mcrepl-jexe={}",
            res_path.display()
        );
    } else {
        println!("cargo:warning=No Windows resource compiler found; EXE metadata/icon omitted");
    }
}

/// `rc.exe` from PATH when present (a Developer prompt), else from the newest installed
/// Windows 10/11 SDK, which covers plain shells.
fn resource_compiler() -> PathBuf {
    let on_path = env::var_os("PATH")
        .is_some_and(|path| env::split_paths(&path).any(|dir| dir.join("rc.exe").is_file()));
    if on_path {
        return "rc.exe".into();
    }
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => "x64",
    };
    let kits = env::var_os("ProgramFiles(x86)")
        .map(|dir| Path::new(&dir).join("Windows Kits").join("10").join("bin"));
    let mut versions: Vec<PathBuf> = kits
        .and_then(|bin| fs::read_dir(bin).ok())
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|dir| dir.join(arch).join("rc.exe").is_file())
        .collect();
    versions.sort_by_key(|dir| {
        dir.file_name()
            .and_then(|name| name.to_str())
            .map(|name| {
                name.split('.')
                    .map(|n| n.parse::<u32>().unwrap_or(0))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    });
    versions
        .pop()
        .map(|dir| dir.join(arch).join("rc.exe"))
        .unwrap_or_else(|| "rc.exe".into())
}

fn resolve(root: &Path, path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        root.join(path)
    }
}
fn entry(path: &Path, out: &Path) -> String {
    let bytes = fs::read(path).unwrap();
    let hash: [u8; 32] = Sha256::digest(&bytes).into();
    let mut encoded = Vec::new();
    {
        let mut encoder = CompressorWriter::new(&mut encoded, 64 * 1024, 11, 22);
        encoder.write_all(&bytes).unwrap();
    }
    let (payload, compressed) = if encoded.len() < bytes.len() {
        (encoded.as_slice(), true)
    } else {
        (bytes.as_slice(), false)
    };
    let payload_path = out.join(format!("{}.payload", hex(&hash)));
    fs::write(&payload_path, payload).unwrap();
    let name = path.file_name().unwrap().to_string_lossy();
    format!(
        "Embedded {{ name: {name:?}, hash: {hash:?}, payload: include_bytes!({payload_path:?}), original_size: {}, compressed: {compressed} }}",
        bytes.len()
    )
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
