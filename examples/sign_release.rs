//! Signs installers so that SelaBar accepts them as updates.
//!
//! ```text
//! cargo run --example sign_release -- keygen <key file>
//! cargo run --example sign_release -- sign <version> <installer.exe>
//! ```
//!
//! `sign` reads the private key from `SELABAR_SIGNING_KEY` (for CI), or from
//! `%USERPROFILE%\.selabar-signing\release.key`. Keep a copy of that file somewhere safe: without
//! it, no new version can be installed through the updater.

use selabar_lib::backend::release_sig::{
    generate_key, public_key_of, sign, verify, RELEASE_PUBLIC_KEY,
};
use std::path::{Path, PathBuf};

fn private_key() -> Result<String, String> {
    if let Ok(k) = std::env::var("SELABAR_SIGNING_KEY") {
        if !k.trim().is_empty() {
            return Ok(k);
        }
    }
    let home = std::env::var("USERPROFILE").map_err(|e| e.to_string())?;
    let path = PathBuf::from(home).join(".selabar-signing").join("release.key");
    std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
}

fn run(args: &[&str]) -> Result<String, String> {
    match args {
        ["keygen", file] => {
            let path = Path::new(file);
            if path.exists() {
                return Err(format!("{file} sudah ada, tidak ditimpa"));
            }
            let (private, public) = generate_key()?;
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            std::fs::write(path, private).map_err(|e| e.to_string())?;
            Ok(format!("public key: {public}"))
        }
        ["sign", version, installer] => {
            let key = private_key()?;
            if public_key_of(&key)? != RELEASE_PUBLIC_KEY {
                return Err("kunci ini bukan pasangan public key di release_sig.rs".to_string());
            }
            let bytes = std::fs::read(installer).map_err(|e| format!("{installer}: {e}"))?;
            let name = Path::new(installer)
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("nama file tidak valid")?;
            let text = sign(&key, version, name, &bytes)?;
            verify(RELEASE_PUBLIC_KEY, &text, version, name, &bytes)?;
            let out = format!("{installer}.sig");
            std::fs::write(&out, text).map_err(|e| e.to_string())?;
            Ok(format!("ditandatangani: {out}"))
        }
        _ => Err("pakai: keygen <file> | sign <versi> <installer.exe>".to_string()),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(&args) {
        Ok(msg) => println!("{msg}"),
        Err(e) => {
            eprintln!("GAGAL: {e}");
            std::process::exit(1);
        }
    }
}
