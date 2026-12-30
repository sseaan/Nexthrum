//! Updater release helper using the maintained `minisign` crate for signing and
//! `minisign-verify` for verification (the same crates Tauri and the client use).
//!
//! Commands:
//!   self-test
//!   latest-json --installer FILE --version V --url U --out FILE [--notes-file FILE]
//!   sign --input FILE --version V [--out FILE]
//!   verify --public-key-file FILE --input FILE --signature-file FILE [--version V]
//!   verify-latest-json --manifest FILE --installer FILE --version V --url-prefix P --public-key-file FILE
//!
//! The private key is read from TAURI_SIGNING_PRIVATE_KEY (base64 minisign key
//! box, same format as Tauri CLI) or --private-key-file. The password comes from
//! TAURI_SIGNING_PRIVATE_KEY_PASSWORD (empty when unset). Secret material is
//! never printed.

use std::env;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use minisign::{sign, KeyAlgorithm, KeyPair, PublicKeyBox, SecretKeyBox};

const BASE64: base64::engine::general_purpose::GeneralPurpose =
    base64::engine::general_purpose::STANDARD;

fn fail(message: impl AsRef<str>) -> ExitCode {
    eprintln!("error: {}", message.as_ref());
    ExitCode::from(1)
}

struct Args {
    command: String,
    flags: Vec<(String, String)>,
}

impl Args {
    fn parse() -> Result<Self, String> {
        let mut iter = env::args().skip(1);
        let command = iter.next().ok_or("missing command")?;
        let mut flags = Vec::new();
        while let Some(arg) = iter.next() {
            if let Some(rest) = arg.strip_prefix("--") {
                if let Some((key, value)) = rest.split_once('=') {
                    flags.push((key.to_string(), value.to_string()));
                } else {
                    let value = iter
                        .next()
                        .ok_or_else(|| format!("missing value for --{rest}"))?;
                    flags.push((rest.to_string(), value));
                }
            } else {
                return Err(format!("unexpected argument: {arg}"));
            }
        }
        Ok(Self { command, flags })
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.flags
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn require(&self, name: &str) -> Result<&str, String> {
        self.get(name)
            .ok_or_else(|| format!("missing required --{name}"))
    }
}

/// Decode a Tauri-style base64 key or raw key box text. Also accepts a file
/// path when explicitly passed as `TAURI_SIGNING_PRIVATE_KEY`.
fn decode_key_box(raw: &str, what: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("empty {what}"));
    }
    if !trimmed.contains('\n') && trimmed.len() < 4096 && Path::new(trimmed).is_file() {
        return fs::read_to_string(trimmed).map_err(|e| format!("cannot read {what} file: {e}"));
    }
    let mut current = trimmed.to_string();
    for _ in 0..4 {
        if current.contains("untrusted comment:") && current.contains('\n') {
            return Ok(current);
        }
        let compact: String = current.chars().filter(|c| !c.is_whitespace()).collect();
        let decoded = BASE64
            .decode(compact.as_bytes())
            .map_err(|_| format!("{what} is not valid base64"))?;
        current = String::from_utf8(decoded).map_err(|_| format!("{what} is not UTF-8"))?;
    }
    if current.contains("untrusted comment:") {
        return Ok(current);
    }
    Err(format!("{what} does not contain a minisign key box"))
}

fn load_secret_key(key_file: Option<&str>) -> Result<minisign::SecretKey, String> {
    let raw = match key_file {
        Some(path) => fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?,
        None => env::var("TAURI_SIGNING_PRIVATE_KEY")
            .map_err(|_| "TAURI_SIGNING_PRIVATE_KEY is not set".to_string())?,
    };
    let text = decode_key_box(&raw, "private key")?;
    let password = env::var("TAURI_SIGNING_PRIVATE_KEY_PASSWORD").unwrap_or_default();
    let key_box =
        SecretKeyBox::from_string(&text).map_err(|e| format!("invalid private key: {e}"))?;
    key_box
        .into_secret_key(Some(password))
        .map_err(|e| format!("failed to decrypt private key: {e}"))
}

fn sign_file(
    key: &minisign::SecretKey,
    path: &Path,
    version: &str,
) -> Result<(String, Vec<u8>), String> {
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("invalid file name: {}", path.display()))?;
    if filename.contains(['\t', '\r', '\n']) {
        return Err("installer filename contains a tab or newline".to_string());
    }
    if version.contains(['\t', '\r', '\n']) {
        return Err("version contains a tab or newline".to_string());
    }
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| format!("system clock error: {e}"))?
        .as_secs();
    let trusted_comment = format!("timestamp:{timestamp}\tfile:{filename}\tversion:{version}");
    let data = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let signature_box = sign(
        None,
        key,
        Cursor::new(&data),
        Some(trusted_comment.as_str()),
        Some("signature from tauri secret key"),
    )
    .map_err(|e| format!("failed to sign {}: {e}", path.display()))?;
    let encoded_signature = BASE64.encode(signature_box.to_string());
    Ok((encoded_signature, data))
}

fn rfc3339_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3_600,
        (rem % 3_600) / 60,
        rem % 60
    )
}

fn cmd_latest_json(args: &Args) -> Result<(), String> {
    let installer = PathBuf::from(args.require("installer")?);
    let version = args.require("version")?;
    let url = args.require("url")?;
    let out = PathBuf::from(args.require("out")?);
    let key = load_secret_key(args.get("private-key-file"))?;
    let (encoded_signature, _) = sign_file(&key, &installer, version)?;
    let notes = match args.get("notes-file") {
        Some(path) => fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?,
        None => args.get("notes").unwrap_or("").to_string(),
    };
    let platform = serde_json::json!({
        "signature": encoded_signature,
        "url": url,
    });
    let manifest = serde_json::json!({
        "version": version,
        "notes": notes,
        "pub_date": rfc3339_now(),
        "platforms": {
            "windows-x86_64": platform,
            "windows-x86_64-nsis": platform,
        },
    });
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
    }
    fs::write(
        &out,
        format!("{}\n", serde_json::to_string_pretty(&manifest).unwrap()),
    )
    .map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    println!(
        "wrote update manifest: {} (version {version})",
        out.display()
    );
    Ok(())
}

fn cmd_sign(args: &Args) -> Result<(), String> {
    let input = Path::new(args.require("input")?);
    let version = args.require("version")?;
    let key = load_secret_key(args.get("private-key-file"))?;
    let (encoded, _) = sign_file(&key, input, version)?;
    match args.get("out") {
        Some(out) => {
            let out = Path::new(out);
            if let Some(parent) = out.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)
                        .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
                }
            }
            fs::write(out, &encoded).map_err(|e| format!("cannot write {}: {e}", out.display()))?;
            println!("wrote signature: {}", out.display());
        }
        None => println!("{encoded}"),
    }
    Ok(())
}

fn decode_signature_box(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.contains("untrusted comment:") {
        return Ok(trimmed.to_string());
    }
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    let decoded = BASE64
        .decode(compact.as_bytes())
        .map_err(|_| "signature is not valid base64".to_string())?;
    String::from_utf8(decoded).map_err(|_| "signature is not UTF-8".to_string())
}

fn load_public_key(path: &str) -> Result<minisign_verify::PublicKey, String> {
    let public_raw =
        fs::read_to_string(path).map_err(|e| format!("cannot read public key: {e}"))?;
    let public_text = decode_key_box(&public_raw, "public key")?;
    minisign_verify::PublicKey::decode(&public_text).map_err(|e| format!("invalid public key: {e}"))
}

fn verify_bytes(
    public_key: &minisign_verify::PublicKey,
    data: &[u8],
    signature_raw: &str,
    expected_version: Option<&str>,
) -> Result<String, String> {
    let signature_text = decode_signature_box(signature_raw)?;
    let signature = minisign_verify::Signature::decode(&signature_text)
        .map_err(|e| format!("invalid signature: {e}"))?;
    public_key
        .verify(data, &signature, true)
        .map_err(|e| format!("signature verification failed: {e}"))?;
    let trusted = signature.trusted_comment();
    if let Some(expected) = expected_version {
        let signed = trusted
            .split('\t')
            .find_map(|field| field.strip_prefix("version:"))
            .ok_or("signature trusted comment has no signed version")?;
        let normalize = |v: &str| v.trim_start_matches('v').to_string();
        if normalize(signed) != normalize(expected) {
            return Err(format!(
                "signed version {signed:?} does not match expected {expected:?}"
            ));
        }
    }
    Ok(trusted.to_string())
}

fn cmd_verify(args: &Args) -> Result<(), String> {
    let public_key = load_public_key(args.require("public-key-file")?)?;
    let input_path = args.require("input")?;
    let data = fs::read(input_path).map_err(|e| format!("cannot read {input_path}: {e}"))?;
    let signature_raw = fs::read_to_string(args.require("signature-file")?)
        .map_err(|e| format!("cannot read signature: {e}"))?;
    let trusted = verify_bytes(&public_key, &data, &signature_raw, args.get("version"))?;
    println!("signature ok: {trusted}");
    Ok(())
}

fn cmd_verify_latest_json(args: &Args) -> Result<(), String> {
    let manifest_path = args.require("manifest")?;
    let manifest: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(manifest_path)
            .map_err(|e| format!("cannot read {manifest_path}: {e}"))?,
    )
    .map_err(|e| format!("invalid latest.json: {e}"))?;
    let version = args.require("version")?;
    if manifest.get("version").and_then(|v| v.as_str()) != Some(version) {
        return Err(format!(
            "latest.json version {:?} does not match expected {version:?}",
            manifest.get("version")
        ));
    }
    let url_prefix = args.require("url-prefix")?;
    let installer = args.require("installer")?;
    let data = fs::read(installer).map_err(|e| format!("cannot read {installer}: {e}"))?;
    let installer_name = Path::new(installer)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("invalid installer filename")?;
    let public_key = load_public_key(args.require("public-key-file")?)?;
    let platforms = manifest
        .get("platforms")
        .and_then(|value| value.as_object())
        .ok_or("latest.json has no platforms object")?;
    for key in ["windows-x86_64", "windows-x86_64-nsis"] {
        let entry = platforms
            .get(key)
            .ok_or_else(|| format!("latest.json is missing platform {key}"))?;
        let url = entry
            .get("url")
            .and_then(|value| value.as_str())
            .ok_or_else(|| format!("latest.json {key} has no url"))?;
        if !url.starts_with(url_prefix) || !url.ends_with(installer_name) {
            return Err(format!(
                "latest.json {key} url {url:?} does not point at {installer_name} under {url_prefix:?}"
            ));
        }
        let signature = entry
            .get("signature")
            .and_then(|value| value.as_str())
            .ok_or_else(|| format!("latest.json {key} has no signature"))?;
        verify_bytes(&public_key, &data, signature, Some(version))
            .map_err(|e| format!("latest.json {key}: {e}"))?;
    }
    println!(
        "latest.json ok: version {version}, signed installer verified for both Windows targets"
    );
    Ok(())
}

fn cmd_self_test() -> Result<(), String> {
    // Known minisign-verify vector (same one used by Tauri's offline tests).
    let public = "untrusted comment: minisign public key E7620F1842B4E81F\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
    let signature = "untrusted comment: signature from minisign secret key\nRUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=\ntrusted comment: timestamp:1633700835\tfile:test\tprehashed\nwLMDjy9FLAuxZ3q4NlEvkgtyhrr0gtTu6KC4KBJdITbbOeAi1zBIYo0v4iTgt8jJpIidRJnp94ABQkJAgAooBQ==";
    let pk = minisign_verify::PublicKey::decode(public).map_err(|e| e.to_string())?;
    let sig = minisign_verify::Signature::decode(signature).map_err(|e| e.to_string())?;
    pk.verify(b"test", &sig, true).map_err(|e| e.to_string())?;
    if pk.verify(b"tampered", &sig, true).is_ok() {
        return Err("verification accepted tampered data".to_string());
    }

    // Sign/verify round-trip with an ephemeral throw-away keypair.
    let pair = KeyPair::generate_encrypted_keypair(KeyAlgorithm::Ed25519, Some("self-test".into()))
        .map_err(|e| e.to_string())?;
    let sk =
        SecretKeyBox::from_string(&pair.sk.to_box(None).map_err(|e| e.to_string())?.to_string())
            .map_err(|e| e.to_string())?
            .into_secret_key(Some("self-test".into()))
            .map_err(|e| e.to_string())?;
    let pk_box =
        PublicKeyBox::from_string(&pair.pk.to_box().map_err(|e| e.to_string())?.to_string())
            .map_err(|e| e.to_string())?
            .into_public_key()
            .map_err(|e| e.to_string())?;
    let boxed = sign(
        Some(&pk_box),
        &sk,
        Cursor::new(b"TAURI"),
        Some("timestamp:1700000000\tfile:payload\tversion:2.0.1"),
        Some("signature from tauri secret key"),
    )
    .map_err(|e| e.to_string())?;
    let sig = minisign_verify::Signature::decode(&boxed.to_string()).map_err(|e| e.to_string())?;
    let verify_key = minisign_verify::PublicKey::decode(
        &pair.pk.to_box().map_err(|e| e.to_string())?.to_string(),
    )
    .map_err(|e| e.to_string())?;
    verify_key
        .verify(b"TAURI", &sig, true)
        .map_err(|e| e.to_string())?;
    if !sig.trusted_comment().contains("version:2.0.1") {
        return Err("signed version missing from trusted comment".to_string());
    }
    println!("updater-sign self-test OK");
    Ok(())
}

fn main() -> ExitCode {
    let args = match Args::parse() {
        Ok(args) => args,
        Err(error) => return fail(error),
    };
    let result = match args.command.as_str() {
        "self-test" => cmd_self_test(),
        "latest-json" => cmd_latest_json(&args),
        "sign" => cmd_sign(&args),
        "verify" => cmd_verify(&args),
        "verify-latest-json" => cmd_verify_latest_json(&args),
        other => Err(format!("unknown command: {other}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(error),
    }
}
