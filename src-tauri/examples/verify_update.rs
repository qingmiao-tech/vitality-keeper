//! Release-only verifier, using the same minisign library and public key as Tauri.
use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use std::{env, error::Error, fs, path::Path};

fn decode(value: &str) -> Result<String, Box<dyn Error>> {
    Ok(String::from_utf8(STANDARD.decode(value.trim())?)?)
}

fn verify(path: &Path, key: &PublicKey) -> Result<(), Box<dyn Error>> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid artifact name")?;
    let sig = fs::read_to_string(path.with_file_name(format!("{name}.sig")))?;
    let signature = Signature::decode(&decode(&sig)?)?;
    key.verify(&fs::read(path)?, &signature, true)?;
    println!("Verified {name}");
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json"))?;
    let encoded = config["plugins"]["updater"]["pubkey"]
        .as_str()
        .ok_or("missing updater key")?;
    let key = PublicKey::decode(&decode(encoded)?)?;
    let files: Vec<_> = env::args_os().skip(1).collect();
    if files.is_empty() {
        return Err("expected a list of signed updater assets".into());
    }
    for file in files {
        verify(Path::new(&file), &key)?;
    }
    Ok(())
}
