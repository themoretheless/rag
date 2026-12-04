//! Extract binary document formats from exactly the bytes whose digest is recorded.
use super::*;
use std::io::{Read, Write};

pub(super) struct Snapshot {
    file: tempfile::NamedTempFile,
    pub hash: String,
    pub bytes: u64,
}
impl Snapshot {
    pub fn read(path: &Path) -> Result<Self, FileIngestError> {
        Self::read_with_limit(path, MAX_INGEST_FILE_BYTES)
    }

    pub(super) fn read_with_limit(path: &Path, limit: u64) -> Result<Self, FileIngestError> {
        let fail = |source| FileIngestError::Read {
            path: path.display().to_string(),
            source,
        };
        let mut input = std::fs::File::open(path).map_err(fail)?;
        let metadata = input.metadata().map_err(fail)?;
        if !metadata.is_file() {
            return Err(FileIngestError::Read {
                path: path.display().to_string(),
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "source path is not a regular file",
                ),
            });
        }
        let mut file = tempfile::Builder::new()
            .prefix("rag-source-capture-")
            .tempfile()
            .map_err(fail)?;
        let mut hash = blake3::Hasher::new();
        let mut bytes = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let n = input.read(&mut buffer).map_err(fail)?;
            if n == 0 {
                break;
            }
            bytes = bytes.saturating_add(n as u64);
            if bytes > limit {
                return Err(FileIngestError::TooLarge {
                    path: path.display().to_string(),
                    size: bytes,
                    limit,
                });
            }
            file.write_all(&buffer[..n]).map_err(fail)?;
            hash.update(&buffer[..n]);
        }
        file.flush().map_err(fail)?;
        Ok(Self {
            file,
            hash: hash.finalize().to_hex().to_string(),
            bytes,
        })
    }
    pub fn path(&self) -> &Path {
        self.file.path()
    }
}

/// Errors should identify the requested source, not the implementation's temporary file.
pub(super) fn source_error(error: FileIngestError, path: &Path) -> FileIngestError {
    let name = path.display().to_string();
    match error {
        FileIngestError::Read { source, .. } => FileIngestError::Read { path: name, source },
        FileIngestError::PdfToolMissing { .. } => FileIngestError::PdfToolMissing { path: name },
        FileIngestError::PdfExtract { message, .. } => FileIngestError::PdfExtract {
            path: name,
            message,
        },
        FileIngestError::Office {
            format, message, ..
        } => FileIngestError::Office {
            path: name,
            format,
            message,
        },
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_read_with_limit_rejects_growing_or_oversized_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("big.bin");
        std::fs::write(&file, b"0123456789").unwrap();
        let err = Snapshot::read_with_limit(&file, 8)
            .err()
            .expect("exceeds limit");
        assert!(matches!(err, FileIngestError::TooLarge { limit: 8, .. }));
        assert!(Snapshot::read_with_limit(&file, 10).is_ok());
    }
}
