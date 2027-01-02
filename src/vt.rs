//! VirusTotal hash lookup (v0.14.0), inspired by the VirusTotal integration in Process Explorer
//! and Autoruns.
//!
//! Privacy by design:
//! * Opt-in. Nothing is sent until the user turns the feature on and saves an API key.
//! * Only the SHA-256 hash of a file is sent, never the file or its path.
//! * The API key lives in the Windows Credential Manager, like the model provider keys.
//! * Lookups happen only when the user presses "Check on VirusTotal" for one file.
//! * The MCP server has no VirusTotal tool, so an AI assistant cannot send hashes.

#![forbid(unsafe_code)]

use std::io::Read;
use std::path::Path;
use std::time::Duration;

pub const KEY_TARGET: &str = "Procwell/virustotal-api-key";
const MAX_HASH_BYTES: u64 = 4 * 1024 * 1024 * 1024;

pub fn optin_path() -> std::path::PathBuf {
    crate::cmd::app_config_dir().join("virustotal-optin.txt")
}

pub fn opted_in() -> bool {
    std::fs::read_to_string(optin_path()).is_ok_and(|s| s.trim() == "on") && key_saved()
}

pub fn set_optin(on: bool) -> Result<(), String> {
    let p = optin_path();
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(&p, if on { "on" } else { "off" }).map_err(|e| e.to_string())
}

pub fn key_saved() -> bool {
    #[cfg(not(windows))]
    if std::env::var_os("TOOLBOX_DEMO").is_some() {
        return true;
    }
    crate::secrets::exists(KEY_TARGET)
}

pub fn save_key(key: &str) -> Result<(), String> {
    let key = key.trim();
    crate::secrets::check_secret(key)?;
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("A VirusTotal API key is 64 letters and digits.".to_owned());
    }
    crate::secrets::store(KEY_TARGET, key)
}

pub fn delete_key() -> Result<(), String> {
    let _ = set_optin(false);
    crate::secrets::delete(KEY_TARGET)
}

// ---------------------------------------------------------------------------------------------
// SHA-256
// ---------------------------------------------------------------------------------------------

fn sha256(r: &mut impl Read) -> Result<[u8; 32], String> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = r.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finish())
}

/// SHA-256 of a file as lowercase hex.
pub fn file_sha256(path: &str) -> Result<String, String> {
    let p = Path::new(path);
    let meta = std::fs::metadata(p).map_err(|e| format!("cannot read the file: {e}"))?;
    if !meta.is_file() {
        return Err("not a file".to_owned());
    }
    if meta.len() > MAX_HASH_BYTES {
        return Err("the file is too large to hash".to_owned());
    }
    let mut f = std::fs::File::open(p).map_err(|e| format!("cannot open the file: {e}"))?;
    let h = sha256(&mut f)?;
    Ok(h.iter().map(|b| format!("{b:02x}")).collect())
}

/// Small SHA-256 (FIPS 180-4), so no new dependency is needed.
pub struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    len: usize,
    total: u64,
}

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be,
    0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa,
    0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85,
    0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3,
    0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f,
    0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            state: [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19],
            buf: [0; 64],
            len: 0,
            total: 0,
        }
    }

    fn block(state: &mut [u32; 8], b: &[u8]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b_, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b_) ^ (a & c) ^ (b_ & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b_;
            b_ = a;
            a = t1.wrapping_add(t2);
        }
        for (s, v) in state.iter_mut().zip([a, b_, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if self.len > 0 {
            let take = (64 - self.len).min(data.len());
            self.buf[self.len..self.len + take].copy_from_slice(&data[..take]);
            self.len += take;
            data = &data[take..];
            if self.len < 64 {
                // Still filling the partial block; nothing new to store.
                return;
            }
            let b = self.buf;
            Self::block(&mut self.state, &b);
            self.len = 0;
        }
        while data.len() >= 64 {
            Self::block(&mut self.state, &data[..64]);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.len = data.len();
        }
    }

    pub fn finish(mut self) -> [u8; 32] {
        let bits = self.total.wrapping_mul(8);
        self.update(&[0x80]);
        self.total -= 1;
        while self.len != 56 {
            self.update(&[0]);
            self.total -= 1;
        }
        let b = self.buf;
        let mut last = [0u8; 64];
        last[..56].copy_from_slice(&b[..56]);
        last[56..].copy_from_slice(&bits.to_be_bytes());
        Self::block(&mut self.state, &last);
        let mut out = [0u8; 32];
        for (i, s) in self.state.iter().enumerate() {
            out[4 * i..4 * i + 4].copy_from_slice(&s.to_be_bytes());
        }
        out
    }
}

// ---------------------------------------------------------------------------------------------
// Lookup
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub sha256: String,
    /// False when VirusTotal has never seen this hash.
    pub known: bool,
    pub malicious: u64,
    pub suspicious: u64,
    pub harmless: u64,
    pub undetected: u64,
    pub name: Option<String>,
    pub type_description: Option<String>,
}

impl Report {
    pub fn engines(&self) -> u64 {
        self.malicious + self.suspicious + self.harmless + self.undetected
    }

    pub fn summary(&self) -> String {
        if !self.known {
            return "VirusTotal has never seen this file (unknown hash).".to_owned();
        }
        let flagged = self.malicious + self.suspicious;
        if flagged == 0 {
            format!("No security vendor flagged this file (0 of {}).", self.engines())
        } else {
            format!("{flagged} of {} security vendors flagged this file.", self.engines())
        }
    }
}

pub fn valid_hash(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Parses the JSON of `GET /api/v3/files/{hash}`.
pub fn parse_report(sha256: &str, body: &str) -> Result<Report, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|_| "VirusTotal sent an answer that could not be read".to_owned())?;
    let attr = v.pointer("/data/attributes").ok_or("VirusTotal sent an answer without a report")?;
    let n = |k: &str| attr.pointer(&format!("/last_analysis_stats/{k}")).and_then(serde_json::Value::as_u64).unwrap_or(0);
    Ok(Report {
        sha256: sha256.to_owned(),
        known: true,
        malicious: n("malicious"),
        suspicious: n("suspicious"),
        harmless: n("harmless"),
        undetected: n("undetected"),
        name: attr.get("meaningful_name").and_then(|s| s.as_str()).map(str::to_owned),
        type_description: attr.get("type_description").and_then(|s| s.as_str()).map(str::to_owned),
    })
}

pub fn report_url(sha256: &str) -> String {
    format!("https://www.virustotal.com/gui/file/{sha256}")
}

/// Looks one hash up. Only call this after the user asked for this file.
pub fn lookup(sha256: &str) -> Result<Report, String> {
    if !valid_hash(sha256) {
        return Err("not a SHA-256 hash".to_owned());
    }
    if !opted_in() {
        return Err("VirusTotal lookups are turned off. Turn them on under Trust check.".to_owned());
    }
    #[cfg(not(windows))]
    if std::env::var_os("TOOLBOX_DEMO").is_some() {
        return Ok(Report {
            sha256: sha256.to_owned(),
            known: true,
            malicious: 0,
            suspicious: 0,
            harmless: 0,
            undetected: 71,
            name: Some("demo".into()),
            type_description: Some("Win32 EXE".into()),
        });
    }
    let key = crate::secrets::load(KEY_TARGET).ok_or("No VirusTotal API key is saved.")?;
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .timeout_connect(Some(Duration::from_secs(10)))
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent(format!("Procwell/{}", env!("CARGO_PKG_VERSION")))
        .tls_config(tls)
        .build()
        .into();
    let mut resp = agent
        .get(format!("https://www.virustotal.com/api/v3/files/{sha256}"))
        .header("x-apikey", key.expose())
        .header("accept", "application/json")
        .call()
        .map_err(|e| crate::secrets::scrub(&format!("could not reach VirusTotal: {e}"), Some(&key)))?;
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string().map_err(|e| format!("could not read the VirusTotal answer: {e}"))?;
    match status {
        200 => parse_report(sha256, &body),
        404 => Ok(Report {
            sha256: sha256.to_owned(),
            known: false,
            malicious: 0,
            suspicious: 0,
            harmless: 0,
            undetected: 0,
            name: None,
            type_description: None,
        }),
        401 | 403 => Err("VirusTotal did not accept the API key.".to_owned()),
        429 => Err("VirusTotal rate limit reached. Free keys allow 4 lookups a minute; try again later.".to_owned()),
        s => Err(format!("VirusTotal answered with HTTP {s}.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: [u8; 32]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn sha256_matches_known_vectors() {
        let mut h = Sha256::new();
        assert_eq!(hex(h.finish()), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        h = Sha256::new();
        h.update(b"abc");
        assert_eq!(hex(h.finish()), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        h = Sha256::new();
        let long = vec![b'a'; 1_000_000];
        for chunk in long.chunks(777) {
            h.update(chunk);
        }
        assert_eq!(hex(h.finish()), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
    }

    #[test]
    fn chunked_updates_match_one_shot_for_every_padding_boundary() {
        for n in 0..200usize {
            let data: Vec<u8> = (0..n).map(|i| (i * 7 % 251) as u8).collect();
            let mut one = Sha256::new();
            one.update(&data);
            let want = hex(one.finish());
            for step in [1usize, 3, 63, 64, 65] {
                let mut h = Sha256::new();
                for c in data.chunks(step) {
                    h.update(c);
                }
                h.update(&[]);
                assert_eq!(hex(h.finish()), want, "n={n} step={step}");
            }
        }
    }

    #[test]
    fn parses_report_and_rejects_bad_hash() {
        let body = r#"{"data":{"attributes":{"meaningful_name":"x.exe","type_description":"Win32 EXE","last_analysis_stats":{"malicious":3,"suspicious":1,"harmless":0,"undetected":60}}}}"#;
        let r = parse_report(&"a".repeat(64), body).unwrap();
        assert_eq!((r.malicious, r.suspicious, r.engines()), (3, 1, 64));
        assert!(r.summary().starts_with("4 of 64"));
        assert!(parse_report("x", "{}").is_err());
        assert!(valid_hash(&"0".repeat(64)));
        assert!(!valid_hash("../etc"));
    }
}
