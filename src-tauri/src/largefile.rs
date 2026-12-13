use crate::textfile::{detect_encoding, encode_text, LineEnding, TextEncoding};
use serde::Serialize;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, Write};
use std::sync::Mutex;
use uuid::Uuid;

const CHUNK_SIZE: usize = 4 * 1024 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LargeReadStart {
    pub id: String,
    pub size: u64,
    pub encoding: String,
}

struct ReadSession {
    file: File,
    remaining: u64,
}

struct WriteSession {
    path: String,
    temp: String,
    file: File,
    encoding: TextEncoding,
    eol: LineEnding,
}

fn reads() -> &'static Mutex<HashMap<String, ReadSession>> {
    static READS: std::sync::OnceLock<Mutex<HashMap<String, ReadSession>>> = std::sync::OnceLock::new();
    READS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn writes() -> &'static Mutex<HashMap<String, WriteSession>> {
    static WRITES: std::sync::OnceLock<Mutex<HashMap<String, WriteSession>>> = std::sync::OnceLock::new();
    WRITES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn open_large_read(path: &str, forced: Option<TextEncoding>) -> Result<LargeReadStart, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let enc = if let Some(encoding) = forced {
        encoding
    } else {
        let mut sample = vec![0u8; size.min(1024 * 1024) as usize];
        file.read_exact(&mut sample).map_err(|e| e.to_string())?;
        file.rewind().map_err(|e| e.to_string())?;
        // A partial UTF-8 character at the sample boundary is not a legacy encoding.
        if size > sample.len() as u64 {
            if let Err(err) = std::str::from_utf8(&sample) {
                if err.error_len().is_none() {
                    sample.truncate(err.valid_up_to());
                }
            }
        }
        detect_encoding(&sample)
    };
    let id = Uuid::new_v4().to_string();
    reads().lock().unwrap().insert(
        id.clone(),
        ReadSession {
            file,
            remaining: size,
        },
    );
    Ok(LargeReadStart {
        id,
        size,
        encoding: enc.label().to_string(),
    })
}

// Send the original bytes once. The renderer keeps one streaming decoder per file.
pub fn read_large_chunk(id: &str) -> Result<Vec<u8>, String> {
    let mut map = reads().lock().unwrap();
    let session = map.get_mut(id).ok_or("Unknown session")?;
    let len = session.remaining.min(CHUNK_SIZE as u64) as usize;
    let mut bytes = vec![0; len];
    if let Err(err) = session.file.read_exact(&mut bytes) {
        map.remove(id);
        return Err(err.to_string());
    }
    session.remaining -= len as u64;
    if session.remaining == 0 {
        map.remove(id);
    }
    Ok(bytes)
}

pub fn close_large_read(id: &str) {
    reads().lock().unwrap().remove(id);
}

pub fn begin_large_write(path: &str, encoding: TextEncoding, eol: LineEnding) -> Result<String, String> {
    let temp = format!("{}.mf-tmp", path);
    if let Some(parent) = std::path::Path::new(path).parent() {
        fs::create_dir_all(parent).ok();
    }
    let file = File::create(&temp).map_err(|e| e.to_string())?;
    let id = Uuid::new_v4().to_string();
    writes().lock().unwrap().insert(
        id.clone(),
        WriteSession {
            path: path.to_string(),
            temp,
            file,
            encoding,
            eol,
        },
    );
    Ok(id)
}

pub fn write_large_chunk(id: &str, text: &str) -> Result<(), String> {
    let mut map = writes().lock().unwrap();
    let s = map.get_mut(id).ok_or("Unknown session")?;
    let bytes = encode_text(text, s.encoding, s.eol).map_err(|e| format!("EENCODE:{}", e.0.label()))?;
    s.file.write_all(&bytes).map_err(|e| e.to_string())
}

pub fn end_large_write(id: &str) -> Result<f64, String> {
    let s = writes().lock().unwrap().remove(id).ok_or("Unknown session")?;
    drop(s.file);
    fs::rename(&s.temp, &s.path).map_err(|e| e.to_string())?;
    let m = fs::metadata(&s.path).map_err(|e| e.to_string())?;
    Ok(m.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as f64)
}

pub fn abort_large_write(id: &str) {
    if let Some(s) = writes().lock().unwrap().remove(id) {
        let _ = fs::remove_file(s.temp);
    }
}

pub fn dispose_window_sessions(_label: &str) {
    reads().lock().unwrap().clear();
    // writes kept until explicit end/abort
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_chunks_preserve_sql_and_release_the_session() {
        let path = std::env::temp_dir().join(format!("{}.sql", Uuid::new_v4()));
        // Split a UTF-8 character at both the encoding sample and read boundaries.
        let mut data = vec![b'a'; 1024 * 1024 - 1];
        data.extend_from_slice("中\r\nINSERT INTO t VALUES (1);\n".as_bytes());
        data.resize(CHUNK_SIZE - 1, b'b');
        data.extend_from_slice("文\n\nINSERT INTO t VALUES (2);\n".as_bytes());
        fs::write(&path, &data).unwrap();
        let start = open_large_read(path.to_str().unwrap(), None).unwrap();
        assert_eq!(start.encoding, "utf8");
        assert_eq!(start.size, data.len() as u64);
        let first = read_large_chunk(&start.id).unwrap();
        let last = read_large_chunk(&start.id).unwrap();
        fs::remove_file(path).unwrap();
        assert!(first == data[..CHUNK_SIZE]);
        assert!(last == data[CHUNK_SIZE..]);
        assert!(read_large_chunk(&start.id).is_err());
    }
}
