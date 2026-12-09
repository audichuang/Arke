//! fork-sign keygen <secret key out> <public key out>
//! fork-sign sign <public key> <file> <asset> <version>   (secret key in MINISIGN_SECRET_KEY)
//!
//! Signatures carry the trusted comment `file:<asset> version:<version>`, which Arke's
//! `update_sig.rs` checks. Each one is verified with the public key before it is kept.

use std::io::Cursor;
use std::process::ExitCode;

use base64::Engine as _;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["keygen", sk, pk] => keygen(sk, pk),
        ["sign", pk, file, asset, version] => sign(pk, file, asset, version),
        _ => Err("usage: fork-sign keygen <sk> <pk> | sign <pk> <file> <asset> <version>".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("fork-sign: {err}");
            ExitCode::FAILURE
        }
    }
}

fn keygen(sk_out: &str, pk_out: &str) -> Result<(), String> {
    let pair = minisign::KeyPair::generate_unencrypted_keypair().map_err(|e| e.to_string())?;
    let sk = pair.sk.to_box(None).map_err(|e| e.to_string())?.to_string();
    std::fs::write(sk_out, sk).map_err(|e| e.to_string())?;
    std::fs::write(pk_out, format!("{}\n", pair.pk.to_base64())).map_err(|e| e.to_string())
}

/// The key line of an unencrypted secret key file, read as bytes (as upstream's xtask does).
fn secret_key() -> Result<minisign::SecretKey, String> {
    let text = std::env::var("MINISIGN_SECRET_KEY").map_err(|_| "MINISIGN_SECRET_KEY is not set")?;
    let line = text
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty() && !l.starts_with("untrusted comment:"))
        .ok_or("MINISIGN_SECRET_KEY has no key line")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(line)
        .map_err(|e| e.to_string())?;
    minisign::SecretKey::from_bytes(&bytes).map_err(|e| e.to_string())
}

fn sign(pk: &str, file: &str, asset: &str, version: &str) -> Result<(), String> {
    let key = secret_key()?;
    let public = std::fs::read_to_string(pk).map_err(|e| e.to_string())?;
    let public = minisign::PublicKey::from_base64(public.trim()).map_err(|e| e.to_string())?;
    let data = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    let comment = format!("file:{asset} version:{version}");
    let signature = minisign::sign(None, &key, Cursor::new(&data), Some(&comment), None)
        .map_err(|e| e.to_string())?;
    minisign::verify(&public, &signature, Cursor::new(&data), true, false, false)
        .map_err(|e| format!("{file}: the signature doesn't verify with {pk}: {e}"))?;
    std::fs::write(format!("{file}.minisig"), signature.to_string()).map_err(|e| e.to_string())?;
    println!("signed {file} as {comment}");
    Ok(())
}
