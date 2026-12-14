use crate::disk::{Expected, PendingWrite, Version};
use crate::textfile::{detect_sample, encode_chunk, LineEnding, TextEncoding};
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek};
use uuid::Uuid;

const CHUNK_SIZE: usize = 4 * 1024 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LargeReadStart {
    pub id: String,
    pub size: u64,
    pub encoding: String,
    pub version: Version,
}

struct ReadSession {
    file: File,
    remaining: u64,
}

struct WriteSession {
    pending: PendingWrite,
    encoding: TextEncoding,
    eol: LineEnding,
}

// Owned by WindowCtx. Session IDs are valid only in the invoking window.
#[derive(Default)]
pub struct Sessions {
    reads: Mutex<HashMap<String, ReadSession>>,
    writes: Mutex<HashMap<String, WriteSession>>,
}

impl Sessions {
    pub fn open_read(
        &self,
        path: &str,
        forced: Option<TextEncoding>,
    ) -> Result<LargeReadStart, String> {
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        let size = meta.len();
        let enc = if let Some(encoding) = forced {
            encoding
        } else {
            let mut sample = vec![0u8; size.min(1024 * 1024) as usize];
            file.read_exact(&mut sample).map_err(|e| e.to_string())?;
            file.rewind().map_err(|e| e.to_string())?;
            detect_sample(&sample, size == sample.len() as u64)
        };
        let id = Uuid::new_v4().to_string();
        self.reads.lock().insert(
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
            version: Version::new(&meta, None),
        })
    }

    // Send the original bytes once. The renderer keeps one streaming decoder per file.
    pub fn read_chunk(&self, id: &str) -> Result<Vec<u8>, String> {
        let mut map = self.reads.lock();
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

    pub fn close_read(&self, id: &str) {
        self.reads.lock().remove(id);
    }

    pub fn begin_write(
        &self,
        path: &str,
        encoding: TextEncoding,
        eol: LineEnding,
        expected: Expected,
    ) -> Result<String, String> {
        let mut pending = PendingWrite::new(path.as_ref(), expected)?;
        pending.append(encoding.bom())?;
        let id = Uuid::new_v4().to_string();
        self.writes.lock().insert(
            id.clone(),
            WriteSession {
                pending,
                encoding,
                eol,
            },
        );
        Ok(id)
    }

    pub fn write_chunk(&self, id: &str, text: &str) -> Result<(), String> {
        let mut writes = self.writes.lock();
        let s = writes.get_mut(id).ok_or("Unknown session")?;
        let mut bytes = Vec::new();
        let result = encode_chunk(&mut bytes, text, s.encoding, s.eol)
            .map_err(|e| format!("EENCODE:{}", e.0.label()))
            .and_then(|()| s.pending.append(&bytes));
        if result.is_err() {
            // Never let a later end call publish a partial document.
            writes.remove(id);
        }
        result
    }

    pub fn end_write(&self, id: &str) -> Result<fs::Metadata, String> {
        let session = self.writes.lock().remove(id).ok_or("Unknown session")?;
        session.pending.commit()
    }

    pub fn abort_write(&self, id: &str) {
        self.writes.lock().remove(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::WindowCtx;
    use crate::disk::{self, CHANGED};

    #[test]
    fn interleaved_saves_publish_only_complete_documents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared.md");
        let name = path.to_str().unwrap();
        fs::write(&path, "original").unwrap();
        let a = Sessions::default();
        let b = Sessions::default();
        let start = |s: &Sessions| {
            s.begin_write(name, TextEncoding::Utf8, LineEnding::Lf, Expected::Any)
                .unwrap()
        };
        let first = start(&a);
        a.write_chunk(&first, "first").unwrap();
        let second = start(&b);
        b.write_chunk(&second, "second").unwrap();
        a.write_chunk(&first, " continued").unwrap();
        b.write_chunk(&second, " finished").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"original");
        b.end_write(&second).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second finished");

        // A normal save also publishes a new file. An existing reader keeps
        // seeing its complete snapshot even when the new document is shorter.
        let reader = b.open_read(name, None).unwrap();
        disk::write(&path, b"regular", Expected::Any).unwrap();
        assert_eq!(b.read_chunk(&reader.id).unwrap(), b"second finished");
        assert_eq!(fs::read(&path).unwrap(), b"regular");
        a.write_chunk(&first, " finished").unwrap();
        a.end_write(&first).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first continued finished");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn failed_cancelled_and_closed_sessions_leave_other_windows_intact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared.md");
        let name = path.to_str().unwrap();
        fs::write(&path, "base").unwrap();
        let count = || fs::read_dir(dir.path()).unwrap().count();
        let a = WindowCtx::default();
        let b = WindowCtx::default();
        let start = |window: &WindowCtx| {
            window
                .file_sessions
                .begin_write(
                    name,
                    TextEncoding::Windows1252,
                    LineEnding::Lf,
                    Expected::Any,
                )
                .unwrap()
        };
        let id = start(&a);
        let read = a.file_sessions.open_read(name, None).unwrap();
        a.file_sessions.write_chunk(&id, "A").unwrap();
        assert!(b.file_sessions.read_chunk(&read.id).is_err());
        assert!(b.file_sessions.write_chunk(&id, "wrong window").is_err());
        assert!(b.file_sessions.end_write(&id).is_err());
        b.file_sessions.abort_write(&id);
        b.file_sessions.close_read(&read.id);

        let cancelled = start(&b);
        b.file_sessions.write_chunk(&cancelled, "cancel").unwrap();
        b.file_sessions.abort_write(&cancelled);
        assert_eq!(count(), 2);
        let failed = start(&b);
        b.file_sessions.write_chunk(&failed, "prefix").unwrap();
        assert_eq!(
            b.file_sessions.write_chunk(&failed, "中文").unwrap_err(),
            "EENCODE:windows-1252"
        );
        assert_eq!(count(), 2);
        assert!(b.file_sessions.end_write(&failed).is_err());
        b.file_sessions.abort_write(&failed);

        let abandoned = start(&b);
        b.file_sessions
            .write_chunk(&abandoned, "unfinished")
            .unwrap();
        assert_eq!(count(), 3);
        drop(b);
        assert_eq!(count(), 2);
        assert_eq!(a.file_sessions.read_chunk(&read.id).unwrap(), b"base");
        a.file_sessions.write_chunk(&id, " survives").unwrap();
        a.file_sessions.end_write(&id).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"A survives");
        assert_eq!(count(), 1);
    }

    #[test]
    fn external_replace_or_delete_during_streaming_aborts_commit() {
        let sessions = Sessions::default();
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let path = dir.join("doc.md");
        for deleted in [false, true] {
            fs::write(&path, "before").unwrap();
            let version = Version::new(&fs::metadata(&path).unwrap(), None);
            let id = sessions
                .begin_write(
                    path.to_str().unwrap(),
                    TextEncoding::Utf8,
                    LineEnding::Lf,
                    Expected::Existing(version),
                )
                .unwrap();
            sessions.write_chunk(&id, "mine").unwrap();
            if deleted {
                fs::remove_file(&path).unwrap();
                assert_eq!(sessions.end_write(&id).unwrap_err(), crate::disk::DELETED);
                assert!(!path.exists());
            } else {
                let other = dir.join("incoming");
                fs::write(&other, "theirs").unwrap();
                fs::rename(other, &path).unwrap();
                assert_eq!(sessions.end_write(&id).unwrap_err(), CHANGED);
                assert_eq!(fs::read_to_string(&path).unwrap(), "theirs");
                fs::remove_file(&path).unwrap();
            }
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        }
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn raw_chunks_preserve_sql_and_release_the_session() {
        let sessions = Sessions::default();
        let path = std::env::temp_dir().join(format!("{}.sql", Uuid::new_v4()));
        // Split a UTF-8 character at both the encoding sample and read boundaries.
        let mut data = vec![b'a'; 1024 * 1024 - 1];
        data.extend_from_slice("中\r\nINSERT INTO t VALUES (1);\n".as_bytes());
        data.resize(CHUNK_SIZE - 1, b'b');
        data.extend_from_slice("文\n\nINSERT INTO t VALUES (2);\n".as_bytes());
        fs::write(&path, &data).unwrap();
        let start = sessions.open_read(path.to_str().unwrap(), None).unwrap();
        assert_eq!(start.encoding, "utf8");
        assert_eq!(start.size, data.len() as u64);
        let first = sessions.read_chunk(&start.id).unwrap();
        let last = sessions.read_chunk(&start.id).unwrap();
        fs::remove_file(path).unwrap();
        assert!(first == data[..CHUNK_SIZE]);
        assert!(last == data[CHUNK_SIZE..]);
        assert!(sessions.read_chunk(&start.id).is_err());
    }

    const HEADERS: [(TextEncoding, &[u8]); 4] = [
        (TextEncoding::Utf8Bom, b"\xef\xbb\xbf"),
        (TextEncoding::Utf16Le, b"\xff\xfe"),
        (TextEncoding::Utf16Be, b"\xfe\xff"),
        (TextEncoding::Utf8, b""),
    ];

    #[test]
    fn streamed_saves_write_one_bom_and_preserve_line_endings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("multi.txt");
        let sessions = Sessions::default();
        let chunks = ["第一行😀", "", "\n\nsecond", "\u{feff}正文", "\n"];
        let content = chunks.concat();
        for (encoding, header) in HEADERS {
            for (eol, newline) in [(LineEnding::Lf, "\n"), (LineEnding::Crlf, "\r\n")] {
                let body = content.replace('\n', newline);
                let mut expected = header.to_vec();
                match encoding {
                    TextEncoding::Utf16Le => {
                        expected.extend(body.encode_utf16().flat_map(u16::to_le_bytes))
                    }
                    TextEncoding::Utf16Be => {
                        expected.extend(body.encode_utf16().flat_map(u16::to_be_bytes))
                    }
                    _ => expected.extend_from_slice(body.as_bytes()),
                }
                let id = sessions
                    .begin_write(path.to_str().unwrap(), encoding, eol, Expected::Any)
                    .unwrap();
                for chunk in chunks {
                    sessions.write_chunk(&id, chunk).unwrap();
                }
                sessions.end_write(&id).unwrap();
                assert_eq!(fs::read(&path).unwrap(), expected, "{encoding:?} {eol:?}");
                assert_eq!(
                    crate::textfile::encode_text(&content, encoding, eol).unwrap(),
                    expected
                );
            }
        }
    }

    #[test]
    fn an_empty_stream_still_writes_the_selected_header() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.txt");
        let sessions = Sessions::default();
        for (encoding, header) in HEADERS {
            let id = sessions
                .begin_write(
                    path.to_str().unwrap(),
                    encoding,
                    LineEnding::Lf,
                    Expected::Any,
                )
                .unwrap();
            sessions.end_write(&id).unwrap();
            assert_eq!(fs::read(&path).unwrap(), header, "{encoding:?}");
        }
    }

    #[test]
    fn a_gbk_character_split_at_the_sample_boundary_is_not_a_decode_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.txt");
        let mut bytes = b"\xd6\xd0\xce\xc4\n".to_vec(); // 中文 in GBK
        bytes.resize(1024 * 1024 - 1, b'a');
        bytes.extend_from_slice(b"\xd6\xd0\xce\xc4\n");
        fs::write(&path, &bytes).unwrap();
        let sessions = Sessions::default();
        let start = sessions.open_read(path.to_str().unwrap(), None).unwrap();
        assert_eq!(start.encoding, "gb18030");
        assert_eq!(sessions.read_chunk(&start.id).unwrap(), bytes);
    }

    #[test]
    fn lossy_shift_jis_chunk_discards_partial_write_and_allows_utf8_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original.txt");
        fs::write(&path, b"original\r\n").unwrap();
        let version = Version::new(&fs::metadata(&path).unwrap(), None);
        let sessions = Sessions::default();
        let start = |encoding| {
            sessions
                .begin_write(
                    path.to_str().unwrap(),
                    encoding,
                    LineEnding::Crlf,
                    Expected::Existing(version.clone()),
                )
                .unwrap()
        };
        for symbol in ["¥", "‾"] {
            let id = start(TextEncoding::ShiftJis);
            sessions.write_chunk(&id, "日本語\n").unwrap();
            let err = sessions.write_chunk(&id, symbol).unwrap_err();
            assert_eq!(err, "EENCODE:shift_jis");
            assert!(sessions.end_write(&id).is_err());
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
            assert_eq!(fs::read(&path).unwrap(), b"original\r\n");
        }
        let id = start(TextEncoding::Utf8);
        sessions.write_chunk(&id, "日本語\n").unwrap();
        sessions.write_chunk(&id, "¥‾").unwrap();
        sessions.end_write(&id).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "日本語\r\n¥‾");
    }
}
