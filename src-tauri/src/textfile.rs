use encoding_rs::{
    DecoderResult, Encoding, BIG5, EUC_KR, GB18030, SHIFT_JIS, UTF_16BE, UTF_16LE, WINDOWS_1252,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

pub const SNIFF_BYTES: usize = 8192;
pub const LARGE_FILE_SIZE: u64 = 16 * 1024 * 1024;
pub const MAX_EDITOR_SIZE: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TextEncoding {
    #[serde(rename = "utf8")]
    Utf8,
    #[serde(rename = "utf8bom")]
    Utf8Bom,
    #[serde(rename = "utf16le")]
    Utf16Le,
    #[serde(rename = "utf16be")]
    Utf16Be,
    #[serde(rename = "gb18030")]
    Gb18030,
    #[serde(rename = "big5")]
    Big5,
    #[serde(rename = "shift_jis")]
    ShiftJis,
    #[serde(rename = "euc-kr")]
    EucKr,
    #[serde(rename = "windows-1252")]
    Windows1252,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LineEnding {
    Lf,
    Crlf,
}

impl TextEncoding {
    pub fn from_label(s: &str) -> Option<Self> {
        match s {
            "utf8" => Some(Self::Utf8),
            "utf8bom" => Some(Self::Utf8Bom),
            "utf16le" => Some(Self::Utf16Le),
            "utf16be" => Some(Self::Utf16Be),
            "gb18030" => Some(Self::Gb18030),
            "big5" => Some(Self::Big5),
            "shift_jis" => Some(Self::ShiftJis),
            "euc-kr" => Some(Self::EucKr),
            "windows-1252" => Some(Self::Windows1252),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "utf8",
            Self::Utf8Bom => "utf8bom",
            Self::Utf16Le => "utf16le",
            Self::Utf16Be => "utf16be",
            Self::Gb18030 => "gb18030",
            Self::Big5 => "big5",
            Self::ShiftJis => "shift_jis",
            Self::EucKr => "euc-kr",
            Self::Windows1252 => "windows-1252",
        }
    }

    pub fn encoding(self) -> &'static Encoding {
        match self {
            Self::Utf8 | Self::Utf8Bom => encoding_rs::UTF_8,
            Self::Utf16Le => UTF_16LE,
            Self::Utf16Be => UTF_16BE,
            Self::Gb18030 => GB18030,
            Self::Big5 => BIG5,
            Self::ShiftJis => SHIFT_JIS,
            Self::EucKr => EUC_KR,
            Self::Windows1252 => WINDOWS_1252,
        }
    }

    pub fn bom(self) -> &'static [u8] {
        match self {
            Self::Utf8Bom => b"\xef\xbb\xbf",
            Self::Utf16Le => b"\xff\xfe",
            Self::Utf16Be => b"\xfe\xff",
            _ => b"",
        }
    }
}

pub fn bom_encoding(buf: &[u8]) -> Option<TextEncoding> {
    [
        TextEncoding::Utf8Bom,
        TextEncoding::Utf16Le,
        TextEncoding::Utf16Be,
    ]
    .into_iter()
    .find(|enc| buf.starts_with(enc.bom()))
}

pub fn utf16_pattern(buf: &[u8]) -> Option<TextEncoding> {
    let n = buf.len().min(1024) & !1;
    if n < 4 {
        return None;
    }
    let mut even = 0usize;
    let mut odd = 0usize;
    let mut i = 0;
    while i + 1 < n {
        if buf[i] == 0 {
            even += 1;
        }
        if buf[i + 1] == 0 {
            odd += 1;
        }
        i += 2;
    }
    let pairs = n / 2;
    if odd * 10 > pairs * 4 && even * 20 < pairs {
        return Some(TextEncoding::Utf16Le);
    }
    if even * 10 > pairs * 4 && odd * 20 < pairs {
        return Some(TextEncoding::Utf16Be);
    }
    None
}

pub fn looks_binary(buf: &[u8]) -> bool {
    if bom_encoding(buf).is_some() || utf16_pattern(buf).is_some() {
        return false;
    }
    let n = buf.len().min(SNIFF_BYTES);
    if n == 0 {
        return false;
    }
    let mut control = 0usize;
    for &b in &buf[..n] {
        if b == 0 {
            return true;
        }
        if b < 8 || (b > 13 && b < 32 && b != 27) || b == 127 {
            control += 1;
        }
    }
    control * 10 > n
}

// A non-final sample may stop in the middle of a multibyte character. Validate
// without allocating a copy of the text or confusing a real U+FFFD with an error.
fn valid_sample(mut buf: &[u8], enc: TextEncoding, complete: bool) -> bool {
    let mut decoder = enc.encoding().new_decoder_without_bom_handling();
    let mut scratch = [0; 8192];
    loop {
        let (result, read, _) =
            decoder.decode_to_utf8_without_replacement(buf, &mut scratch, complete);
        match result {
            DecoderResult::InputEmpty => return true,
            DecoderResult::Malformed(_, _) => return false,
            DecoderResult::OutputFull => buf = &buf[read..],
        }
    }
}

pub fn detect_encoding(buf: &[u8]) -> TextEncoding {
    detect_sample(buf, true)
}

pub fn detect_sample(buf: &[u8], complete: bool) -> TextEncoding {
    if let Some(b) = bom_encoding(buf) {
        return b;
    }
    if let Some(u) = utf16_pattern(buf) {
        return u;
    }
    match std::str::from_utf8(buf) {
        Ok(_) => return TextEncoding::Utf8,
        Err(err) if !complete && err.error_len().is_none() => return TextEncoding::Utf8,
        Err(_) => {}
    }
    for enc in [
        TextEncoding::Gb18030,
        TextEncoding::Big5,
        TextEncoding::ShiftJis,
        TextEncoding::EucKr,
    ] {
        if valid_sample(buf, enc, complete) {
            return enc;
        }
    }
    TextEncoding::Windows1252
}

pub fn normalize_eol(text: &str) -> (String, LineEnding) {
    if !text.contains('\r') {
        return (text.to_string(), LineEnding::Lf);
    }
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count().saturating_sub(crlf);
    let content = text.replace("\r\n", "\n").replace('\r', "\n");
    let eol = if crlf > lf {
        LineEnding::Crlf
    } else {
        LineEnding::Lf
    };
    (content, eol)
}

pub struct DecodedText {
    pub content: String,
    pub encoding: TextEncoding,
    pub eol: LineEnding,
}

pub fn decode_text(buf: &[u8], forced: Option<TextEncoding>) -> DecodedText {
    let enc = forced.unwrap_or_else(|| detect_encoding(buf));
    // Consume the file header once. A second U+FEFF belongs to the text.
    let body = bom_encoding(buf).map_or(buf, |header| &buf[header.bom().len()..]);
    let (text, _) = enc.encoding().decode_without_bom_handling(body);
    let (content, eol) = normalize_eol(&text);
    DecodedText {
        content,
        encoding: enc,
        eol,
    }
}

#[derive(Debug)]
pub struct EncodeError(pub TextEncoding);

pub fn encode_text(
    content: &str,
    encoding: TextEncoding,
    eol: LineEnding,
) -> Result<Vec<u8>, EncodeError> {
    let mut out = encoding.bom().to_vec();
    encode_chunk(&mut out, content, encoding, eol)?;
    Ok(out)
}

/// Append only the body. The caller writes the file header once per document.
pub fn encode_chunk(
    out: &mut Vec<u8>,
    content: &str,
    encoding: TextEncoding,
    eol: LineEnding,
) -> Result<(), EncodeError> {
    let text = if eol == LineEnding::Crlf {
        Cow::Owned(content.replace("\r\n", "\n").replace('\n', "\r\n"))
    } else {
        Cow::Borrowed(content)
    };
    match encoding {
        TextEncoding::Utf8 | TextEncoding::Utf8Bom => out.extend_from_slice(text.as_bytes()),
        TextEncoding::Utf16Le => {
            for c in text.encode_utf16() {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        TextEncoding::Utf16Be => {
            for c in text.encode_utf16() {
                out.extend_from_slice(&c.to_be_bytes());
            }
        }
        _ => {
            let codec = encoding.encoding();
            let (encoded, _, had_errors) = codec.encode(&text);
            // Shift_JIS accepts ¥ and ‾ but decodes them as backslash and tilde.
            // Compare the actual round trip, including the requested line endings.
            if had_errors
                || codec
                    .decode_without_bom_handling_and_without_replacement(&encoded)
                    .as_deref()
                    != Some(text.as_ref())
            {
                return Err(EncodeError(encoding));
            }
            out.extend_from_slice(&encoded);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoding_consumes_only_the_file_header() {
        let content = "\u{feff}正文\n第二行😀\n";
        for encoding in [
            TextEncoding::Utf8Bom,
            TextEncoding::Utf16Le,
            TextEncoding::Utf16Be,
        ] {
            let bytes = encode_text(content, encoding, LineEnding::Crlf).unwrap();
            for forced in [None, Some(encoding)] {
                let decoded = decode_text(&bytes, forced);
                assert_eq!(decoded.encoding, encoding);
                assert_eq!(decoded.content, content);
                assert_eq!(decoded.eol, LineEnding::Crlf);
            }
        }
    }

    #[test]
    fn lossless_legacy_saves_preserve_text_and_line_endings() {
        for (encoding, content) in [
            (TextEncoding::ShiftJis, "日本語\n\\~"),
            (TextEncoding::Gb18030, "中文\n😀"),
            (TextEncoding::Big5, "繁體\n中文"),
            (TextEncoding::EucKr, "한글\nABC"),
            (TextEncoding::Windows1252, "café\n€"),
        ] {
            for eol in [LineEnding::Lf, LineEnding::Crlf] {
                let bytes = encode_text(content, encoding, eol).unwrap();
                let decoded = decode_text(&bytes, Some(encoding));
                assert_eq!(decoded.content, content, "{encoding:?}");
                assert_eq!(decoded.eol, eol, "{encoding:?}");
            }
        }
    }
}
