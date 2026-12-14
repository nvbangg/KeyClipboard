use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

/// Encodes text as uppercase 4-hex-digit UTF-16 code units, compatible with AHK v1.11 `saved.ini`
/// while safely preserving non-BMP characters (e.g., emoji) via UTF-16 surrogate pairs.
pub fn encode_line(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut encoded = String::with_capacity(text.len() * 4);
    for unit in text.encode_utf16() {
        let _ = write!(&mut encoded, "{unit:04X}");
    }
    encoded
}

/// Decodes a 4-hex-digit UTF-16 code unit line from `saved.ini`.
pub fn decode_line(encoded: &str) -> String {
    let trimmed = encoded.trim();
    let bytes = trimmed.as_bytes();
    let count = bytes.len() / 4;
    if count == 0 {
        return String::new();
    }
    let mut units = Vec::with_capacity(count);
    for chunk in bytes.as_chunks::<4>().0 {
        if let Ok(hex_str) = std::str::from_utf8(chunk)
            && let Ok(unit) = u16::from_str_radix(hex_str, 16)
        {
            units.push(unit);
        }
    }
    String::from_utf16_lossy(&units)
}

pub fn load_saved(path: &Path) -> io::Result<Vec<String>> {
    if !path.exists() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, "")?;
        return Ok(Vec::new());
    }

    let content = fs::read_to_string(path)?;
    let items = content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(decode_line)
        .filter(|decoded| !decoded.is_empty())
        .collect();
    Ok(items)
}

pub fn save_saved(path: &Path, items: &[String]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut content = String::new();
    for item in items {
        if item.is_empty() {
            continue;
        }
        let encoded = encode_line(item);
        if !encoded.is_empty() {
            content.push_str(&encoded);
            content.push('\n');
        }
    }
    fs::write(path, content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compatible_with_ahk_utf16_hex() {
        assert_eq!(encode_line("123456"), "003100320033003400350036");
        assert_eq!(decode_line("003100320033003400350036"), "123456");
    }

    #[test]
    fn roundtrip_vietnamese_multiline_and_emoji() {
        let samples = [
            "Xin chào Việt Nam! Đặng Ăn Ở",
            "line 1\r\nline 2\nline 3",
            "Pinned item 📌 🚀",
        ];
        for sample in samples {
            let encoded = encode_line(sample);
            assert_eq!(encoded.len() % 4, 0);
            assert_eq!(decode_line(&encoded), sample);
        }
    }

    #[test]
    fn empty_string_roundtrip() {
        assert_eq!(encode_line(""), "");
        assert_eq!(decode_line(""), "");
    }
}
