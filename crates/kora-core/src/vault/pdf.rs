use crate::tokenizer::is_cjk_han;

pub(super) fn extract_pdf_text(bytes: &[u8]) -> String {
    let streams = pdf_streams(bytes);
    let mut parts = Vec::new();
    if streams.is_empty() {
        push_pdf_literals(bytes, &mut parts);
    } else {
        for stream in streams {
            push_pdf_literals(&stream, &mut parts);
        }
    }
    parts.join(" ")
}

fn pdf_streams(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut streams = Vec::new();
    let mut index = 0usize;
    while index + 6 < bytes.len() {
        let Some(rel) = find_bytes(&bytes[index..], b"stream") else {
            break;
        };
        let start = index + rel;
        if start >= 3 && &bytes[start - 3..start] == b"end" {
            index = start + 6;
            continue;
        }
        let mut data_start = start + b"stream".len();
        if bytes.get(data_start) == Some(&b'\r') {
            data_start += 1;
        }
        if bytes.get(data_start) == Some(&b'\n') {
            data_start += 1;
        }
        let Some(end_rel) = find_bytes(&bytes[data_start..], b"endstream") else {
            break;
        };
        let mut data_end = data_start + end_rel;
        if data_end > data_start && bytes[data_end - 1] == b'\n' {
            data_end -= 1;
        }
        if data_end > data_start && bytes[data_end - 1] == b'\r' {
            data_end -= 1;
        }
        let raw = &bytes[data_start..data_end];
        let lookback_from = start.saturating_sub(400);
        let flate = find_bytes(&bytes[lookback_from..start], b"FlateDecode").is_some();
        streams.push(if flate {
            inflate_pdf(raw).unwrap_or_else(|| raw.to_vec())
        } else {
            raw.to_vec()
        });
        index = data_start + end_rel + b"endstream".len();
    }
    streams
}

fn push_pdf_literals(data: &[u8], parts: &mut Vec<String>) {
    let mut index = 0usize;
    while index < data.len() {
        match data[index] {
            b'(' => {
                if let Some((text, next)) = parse_pdf_literal(data, index) {
                    if useful_pdf_text(&text) {
                        parts.push(text);
                    }
                    index = next;
                    continue;
                }
            }
            b'<' if data.get(index + 1) != Some(&b'<') => {
                if let Some((text, next)) = parse_pdf_hex(data, index) {
                    if useful_pdf_text(&text) {
                        parts.push(text);
                    }
                    index = next;
                    continue;
                }
            }
            _ => {}
        }
        index += 1;
    }
}

fn useful_pdf_text(text: &str) -> bool {
    text.chars()
        .any(|ch| ch.is_alphanumeric() || is_cjk_han(ch))
}

fn parse_pdf_literal(data: &[u8], start: usize) -> Option<(String, usize)> {
    let mut index = start + 1;
    let mut out = Vec::new();
    let mut depth = 1i32;
    while index < data.len() {
        match data[index] {
            b'\\' if index + 1 < data.len() => {
                index += 1;
                match data[index] {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(0x08),
                    b'f' => out.push(0x0c),
                    b'(' | b')' | b'\\' => out.push(data[index]),
                    b'\n' => {}
                    b'\r' => {
                        if data.get(index + 1) == Some(&b'\n') {
                            index += 1;
                        }
                    }
                    digit if digit.is_ascii_digit() => out.push(pdf_octal(data, &mut index, digit)),
                    other => out.push(other),
                }
                index += 1;
            }
            b'(' => {
                depth += 1;
                out.push(b'(');
                index += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((pdf_bytes_to_string(&out), index + 1));
                }
                out.push(b')');
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    None
}

fn pdf_octal(data: &[u8], index: &mut usize, first: u8) -> u8 {
    let mut value = u16::from(first - b'0');
    let mut count = 1;
    while count < 3 {
        let Some(next) = data.get(*index + 1).copied() else {
            break;
        };
        if !next.is_ascii_digit() {
            break;
        }
        *index += 1;
        value = (value << 3) | u16::from(next - b'0');
        count += 1;
    }
    value as u8
}

fn parse_pdf_hex(data: &[u8], start: usize) -> Option<(String, usize)> {
    let mut index = start + 1;
    let mut hex_chars = String::new();
    while index < data.len() && data[index] != b'>' {
        if data[index].is_ascii_hexdigit() {
            hex_chars.push(data[index] as char);
        }
        index += 1;
    }
    if index >= data.len() {
        return None;
    }
    if hex_chars.len() % 2 == 1 {
        hex_chars.push('0');
    }
    let raw = hex_chars.as_bytes();
    let mut bytes = Vec::with_capacity(raw.len() / 2);
    let mut cursor = 0;
    while cursor + 1 < raw.len() {
        let hi = hex_value(raw[cursor])?;
        let lo = hex_value(raw[cursor + 1])?;
        bytes.push((hi << 4) | lo);
        cursor += 2;
    }
    Some((pdf_bytes_to_string(&bytes), index + 1))
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn pdf_bytes_to_string(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn inflate_pdf(data: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut zlib = flate2::read::ZlibDecoder::new(data);
    let mut out = Vec::new();
    if zlib.read_to_end(&mut out).is_ok() && !out.is_empty() {
        return Some(out);
    }
    let mut raw = flate2::read::DeflateDecoder::new(data);
    let mut out = Vec::new();
    if raw.read_to_end(&mut out).is_ok() && !out.is_empty() {
        Some(out)
    } else {
        None
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_literal_extraction() {
        let content = "BT /F1 12 Tf 100 700 Td (Hello PDF world) Tj ET";
        let pdf = format!(
            "%PDF-1.4\n1 0 obj << /Length {len} >>\nstream\n{content}\nendstream\nendobj\n%%EOF\n",
            len = content.len()
        );
        let text = extract_pdf_text(pdf.as_bytes());
        assert!(text.contains("Hello PDF world"), "{text}");
    }
}
