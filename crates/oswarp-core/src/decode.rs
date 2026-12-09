use encoding_rs::{
    Encoding, BIG5, EUC_KR, GBK, SHIFT_JIS, UTF_16LE, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252,
    WINDOWS_1253, WINDOWS_1254, WINDOWS_1255, WINDOWS_1256, WINDOWS_1257, WINDOWS_1258,
    WINDOWS_874,
};

/// Decodes raw bytes from `bcdedit.exe` stdout/stderr.
/// Prefers UTF-16LE when detected, then compares strict UTF-8 vs the ANSI code page.
pub fn decode_output(data: &[u8]) -> String {
    decode_output_with_codepage(data, system_codepage())
}

pub fn decode_output_with_codepage(data: &[u8], codepage: u32) -> String {
    if data.is_empty() {
        return String::new();
    }
    if is_utf16le(data) {
        let (decoded, _, _) = UTF_16LE.decode(data);
        return decoded.trim_start_matches('\u{FEFF}').to_string();
    }
    let ansi_encoding = encoding_for_codepage(codepage);
    let (ansi_cow, _, _) = ansi_encoding.decode(data);
    let candidate = ansi_cow.into_owned();
    if let Ok(utf8) = std::str::from_utf8(data) {
        if replacement_count(utf8) <= replacement_count(&candidate) {
            return utf8.to_string();
        }
    }
    candidate
}

fn system_codepage() -> u32 {
    #[cfg(target_os = "windows")]
    unsafe {
        windows::Win32::Globalization::GetACP()
    }
    #[cfg(not(target_os = "windows"))]
    {
        1252
    }
}

fn encoding_for_codepage(codepage: u32) -> &'static Encoding {
    match codepage {
        874 => WINDOWS_874,
        932 => SHIFT_JIS,
        936 | 54936 => GBK,
        949 => EUC_KR,
        950 => BIG5,
        1250 => WINDOWS_1250,
        1251 => WINDOWS_1251,
        1252 => WINDOWS_1252,
        1253 => WINDOWS_1253,
        1254 => WINDOWS_1254,
        1255 => WINDOWS_1255,
        1256 => WINDOWS_1256,
        1257 => WINDOWS_1257,
        1258 => WINDOWS_1258,
        _ => WINDOWS_1252,
    }
}

fn replacement_count(text: &str) -> usize {
    text.chars().filter(|&c| c == '\u{FFFD}').count()
}

fn is_utf16le(data: &[u8]) -> bool {
    if data.len() >= 2 && data[0] == 0xFF && data[1] == 0xFE {
        return true;
    }
    if data.len() < 8 || !data.len().is_multiple_of(2) {
        return false;
    }
    let pairs = data.len() / 2;
    let mut ascii_null = 0usize;
    let mut i = 0;
    while i + 1 < data.len() {
        if data[i + 1] == 0 && data[i] >= 0x20 && data[i] < 0x7F {
            ascii_null += 1;
        }
        i += 2;
    }
    ascii_null >= 4 && ascii_null * 5 >= pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_synthetic_outputs() {
        assert_eq!(decode_output(&[]), "");

        let text = "The boot order was updated.";
        let mut with_bom = vec![0xFFu8, 0xFE];
        for unit in text.encode_utf16() {
            with_bom.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_output(&with_bom), text);

        let mut no_bom = Vec::new();
        for unit in "order1234".encode_utf16() {
            no_bom.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_output(&no_bom), "order1234");

        assert_eq!(decode_output(text.as_bytes()), text);

        // GBK (code page 936) for "测试".
        let gbk = [0xB2u8, 0xE2, 0xCA, 0xD4];
        assert_eq!(decode_output_with_codepage(&gbk, 936), "\u{6D4B}\u{8BD5}");
    }

    #[test]
    fn decode_captured_bcdedit_dumps() {
        let cp1252 = include_bytes!("../tests/test-data/bcdedit-cp1252.bin");
        let decoded_1252 = decode_output_with_codepage(cp1252, 1252);
        assert!(!decoded_1252.is_empty() && !decoded_1252.contains('\u{FFFD}'));

        let cp936 = include_bytes!("../tests/test-data/bcdedit-cp936.bin");
        let decoded_936 = decode_output_with_codepage(cp936, 936);
        assert!(!decoded_936.is_empty() && !decoded_936.contains('\u{FFFD}'));
    }
}
