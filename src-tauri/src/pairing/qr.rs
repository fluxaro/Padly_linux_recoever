//! QR code generation and URL building per PROTOCOL.md.
//!
//! URL Format:
//! `padly://pair?v=1&id=<pc_id>&name=<urlencoded>&key=<base64url 32 bytes>&host=<ip>&port=<udp_port>&tcp=<tcp_port>&bt=<rfcomm_uuid>`
//!
//! Renders to SVG using the `qrcode` crate.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use qrcode::render::svg;
use qrcode::QrCode;
use std::collections::HashMap;

/// Parameters defining a QR code pairing payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrPayload {
    pub pc_id: String,
    pub pc_name: String,
    pub key: [u8; 32],
    pub host: String,
    pub udp_port: u16,
    pub tcp_port: u16,
    pub rfcomm_uuid: String,
}

impl QrPayload {
    /// Formats the raw URL string according to PROTOCOL.md.
    pub fn to_url(&self) -> String {
        let key_b64 = URL_SAFE_NO_PAD.encode(self.key);
        let encoded_name = urlencoding::encode(&self.pc_name);
        format!(
            "padly://pair?v=1&id={}&name={}&key={}&host={}&port={}&tcp={}&bt={}",
            self.pc_id,
            encoded_name,
            key_b64,
            self.host,
            self.udp_port,
            self.tcp_port,
            self.rfcomm_uuid
        )
    }
}

/// Generates an SVG XML string from a pairing payload.
pub fn generate_qr_svg(payload: &QrPayload) -> Result<String, qrcode::types::QrError> {
    let url = payload.to_url();
    render_qr_code(&url)
}

/// Renders any URL or string into an SVG string.
pub fn render_qr_code(text: &str) -> Result<String, qrcode::types::QrError> {
    let code = QrCode::new(text.as_bytes())?;
    let svg = code
        .render::<svg::Color>()
        .min_dimensions(200, 200)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .build();
    Ok(svg)
}

/// Parses a `padly://pair?...` URL back into `QrPayload`.
pub fn parse_pairing_url(url: &str) -> Result<QrPayload, String> {
    if !url.starts_with("padly://pair?") {
        return Err("URL does not start with 'padly://pair?'".into());
    }

    let query = &url["padly://pair?".len()..];
    let mut params = HashMap::new();
    for pair in query.split('&') {
        let mut parts = pair.splitn(2, '=');
        if let (Some(k), Some(v)) = (parts.next(), parts.next()) {
            params.insert(k, v);
        }
    }

    let version = params.get("v").ok_or("Missing parameter 'v'")?;
    if *version != "1" {
        return Err(format!("Unsupported version '{}'", version));
    }

    let pc_id = params.get("id").ok_or("Missing parameter 'id'")?.to_string();
    let name_raw = params.get("name").ok_or("Missing parameter 'name'")?;
    let pc_name = urlencoding::decode(name_raw)
        .map_err(|e| format!("Invalid URL encoding for name: {e}"))?
        .into_owned();

    let key_b64 = params.get("key").ok_or("Missing parameter 'key'")?;
    let key_vec = URL_SAFE_NO_PAD
        .decode(key_b64)
        .map_err(|e| format!("Invalid base64url key: {e}"))?;
    if key_vec.len() != 32 {
        return Err(format!("Expected 32-byte key, got {}", key_vec.len()));
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&key_vec);

    let host = params.get("host").ok_or("Missing parameter 'host'")?.to_string();
    let udp_port = params
        .get("port")
        .ok_or("Missing parameter 'port'")?
        .parse::<u16>()
        .map_err(|e| format!("Invalid UDP port: {e}"))?;
    let tcp_port = params
        .get("tcp")
        .ok_or("Missing parameter 'tcp'")?
        .parse::<u16>()
        .map_err(|e| format!("Invalid TCP port: {e}"))?;
    let rfcomm_uuid = params.get("bt").ok_or("Missing parameter 'bt'")?.to_string();

    Ok(QrPayload {
        pc_id,
        pc_name,
        key,
        host,
        udp_port,
        tcp_port,
        rfcomm_uuid,
    })
}

mod urlencoding {
    use std::borrow::Cow;

    pub fn encode(s: &str) -> String {
        let mut result = String::with_capacity(s.len() * 2);
        for b in s.bytes() {
            match b {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    result.push(b as char);
                }
                _ => {
                    result.push_str(&format!("%{:02X}", b));
                }
            }
        }
        result
    }

    pub fn decode(s: &str) -> Result<Cow<'_, str>, String> {
        let mut bytes = Vec::new();
        let mut chars = s.bytes();
        while let Some(b) = chars.next() {
            if b == b'%' {
                let h1 = chars.next().ok_or("Incomplete percent escape")?;
                let h2 = chars.next().ok_or("Incomplete percent escape")?;
                let hex_bytes = [h1, h2];
                let hex_str = std::str::from_utf8(&hex_bytes)
                    .map_err(|_| "Invalid hex characters in escape")?;
                let val = u8::from_str_radix(hex_str, 16)
                    .map_err(|_| "Invalid hex byte in escape")?;
                bytes.push(val);
            } else if b == b'+' {
                bytes.push(b' ');
            } else {
                bytes.push(b);
            }
        }
        String::from_utf8(bytes)
            .map(Cow::Owned)
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_qr_url_roundtrip() {
        let payload = QrPayload {
            pc_id: "a1b2c3d4e5f60718".into(),
            pc_name: "Fluxaro's PC (Gaming)".into(),
            key: [0x42; 32],
            host: "192.168.100.129".into(),
            udp_port: 47820,
            tcp_port: 47821,
            rfcomm_uuid: "00001101-0000-1000-8000-00805f9b34fb".into(),
        };

        let url = payload.to_url();
        assert!(url.starts_with("padly://pair?v=1&id=a1b2c3d4e5f60718"));
        assert!(url.contains("host=192.168.100.129"));
        assert!(url.contains("port=47820"));
        assert!(url.contains("tcp=47821"));

        let parsed = parse_pairing_url(&url).unwrap();
        assert_eq!(parsed, payload);
    }

    #[test]
    fn test_qr_svg_generation() {
        let payload = QrPayload {
            pc_id: "1234567890abcdef".into(),
            pc_name: "TestPC".into(),
            key: [0x11; 32],
            host: "127.0.0.1".into(),
            udp_port: 47820,
            tcp_port: 47821,
            rfcomm_uuid: "11111111-2222-3333-4444-555555555555".into(),
        };

        let svg = generate_qr_svg(&payload).unwrap();
        assert!(svg.contains("<svg"));
        assert!(svg.contains("</svg>"));
    }
}
