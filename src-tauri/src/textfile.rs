use encoding_rs::{Encoding, GB18030, SHIFT_JIS, BIG5, UTF_16BE, UTF_16LE, WINDOWS_1252, EUC_KR};
use serde::{Deserialize, Serialize};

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
}

pub fn bom_encoding(buf: &[u8]) -> Option<TextEncoding> {
    if buf.len() >= 3 && buf[0] == 0xef && buf[1] == 0xbb && buf[2] == 0xbf {
        return Some(TextEncoding::Utf8Bom);
    }
    if buf.len() >= 2 && buf[0] == 0xff && buf[1] == 0xfe {
        return Some(TextEncoding::Utf16Le);
    }
    if buf.len() >= 2 && buf[0] == 0xfe && buf[1] == 0xff {
        return Some(TextEncoding::Utf16Be);
    }
    None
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

fn utf8_valid(buf: &[u8]) -> bool {
    std::str::from_utf8(buf).is_ok()
}

fn decode_legacy(buf: &[u8], enc: TextEncoding) -> String {
    let (cow, _, _) = enc.encoding().decode(buf);
    let s = cow.into_owned();
    if s.contains('\u{FFFD}') {
        return String::new();
    }
    s
}

pub fn detect_encoding(buf: &[u8]) -> TextEncoding {
    if let Some(b) = bom_encoding(buf) {
        return b;
    }
    if let Some(u) = utf16_pattern(buf) {
        return u;
    }
    if utf8_valid(buf) {
        return TextEncoding::Utf8;
    }
    for enc in [
        TextEncoding::Gb18030,
        TextEncoding::Big5,
        TextEncoding::ShiftJis,
        TextEncoding::EucKr,
    ] {
        let s = decode_legacy(buf, enc);
        if !s.is_empty() {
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
    let mut slice = buf;
    if let Some(bom) = bom_encoding(buf) {
        slice = match bom {
            TextEncoding::Utf8Bom => &buf[3..],
            TextEncoding::Utf16Le | TextEncoding::Utf16Be => &buf[2..],
            _ => buf,
        };
    }
    let text = if enc == TextEncoding::Utf8 && forced.is_none() && utf8_valid(buf) {
        String::from_utf8_lossy(buf).into_owned()
    } else {
        let (cow, _, _) = enc.encoding().decode(slice);
        cow.into_owned()
    };
    let (content, eol) = normalize_eol(&text);
    DecodedText {
        content,
        encoding: enc,
        eol,
    }
}

#[derive(Debug)]
pub struct EncodeError(pub TextEncoding);

pub fn encode_text(content: &str, encoding: TextEncoding, eol: LineEnding) -> Result<Vec<u8>, EncodeError> {
    let text = if eol == LineEnding::Crlf {
        content.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        content.to_string()
    };
    let mut out = Vec::new();
    match encoding {
        TextEncoding::Utf8 => out = text.into_bytes(),
        TextEncoding::Utf8Bom => {
            out.extend_from_slice(&[0xef, 0xbb, 0xbf]);
            out.extend_from_slice(text.as_bytes());
        }
        TextEncoding::Utf16Le => {
            out.extend_from_slice(&[0xff, 0xfe]);
            for c in text.encode_utf16() {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        TextEncoding::Utf16Be => {
            out.extend_from_slice(&[0xfe, 0xff]);
            for c in text.encode_utf16() {
                out.extend_from_slice(&c.to_be_bytes());
            }
        }
        _ => {
            let (encoded, _, had_errors) = encoding.encoding().encode(&text);
            if had_errors {
                return Err(EncodeError(encoding));
            }
            out = encoded.into_owned();
        }
    }
    Ok(out)
}