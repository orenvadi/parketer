//! Errors with a stable kind, a human message (RU/EN) and technical details.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use arrow::error::ArrowError;
use parquet::errors::ParquetError;

use crate::Lang;

/// What went wrong, in terms a user can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// The path does not exist.
    NotFound,
    /// No permission to read the file.
    PermissionDenied,
    /// The path is a directory, not a file.
    IsDirectory,
    /// The file is not Parquet (no `PAR1` magic).
    NotParquet,
    /// Looks like Parquet but is damaged or truncated.
    Corrupted,
    /// Parquet Modular Encryption (`PARE` magic or encrypted columns).
    Encrypted,
    /// A compression codec, type or feature this build cannot read.
    Unsupported,
    /// Any other input/output error.
    Io,
}

impl ErrorKind {
    /// Short human-readable message for the user.
    pub fn message(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (ErrorKind::NotFound, Lang::Ru) => "Файл не найден",
            (ErrorKind::NotFound, Lang::En) => "File not found",
            (ErrorKind::PermissionDenied, Lang::Ru) => "Нет доступа к файлу",
            (ErrorKind::PermissionDenied, Lang::En) => "Permission denied",
            (ErrorKind::IsDirectory, Lang::Ru) => "Это папка, а не файл",
            (ErrorKind::IsDirectory, Lang::En) => "This is a folder, not a file",
            (ErrorKind::NotParquet, Lang::Ru) => "Это не Parquet-файл",
            (ErrorKind::NotParquet, Lang::En) => "This is not a Parquet file",
            (ErrorKind::Corrupted, Lang::Ru) => "Файл повреждён или обрезан",
            (ErrorKind::Corrupted, Lang::En) => "The file is damaged or truncated",
            (ErrorKind::Encrypted, Lang::Ru) => "Файл зашифрован, открыть его нельзя",
            (ErrorKind::Encrypted, Lang::En) => "The file is encrypted and cannot be opened",
            (ErrorKind::Unsupported, Lang::Ru) => {
                "Файл использует неподдерживаемое сжатие или тип данных"
            }
            (ErrorKind::Unsupported, Lang::En) => {
                "The file uses an unsupported compression or data type"
            }
            (ErrorKind::Io, Lang::Ru) => "Ошибка чтения файла",
            (ErrorKind::Io, Lang::En) => "Error reading the file",
        }
    }
}

/// An error from opening or reading a Parquet file.
#[derive(Debug, Clone)]
pub struct ParketerError {
    pub kind: ErrorKind,
    /// File the error is about, if known.
    pub path: Option<PathBuf>,
    /// Technical details (library message), for a "details" section or logs.
    pub details: String,
}

impl ParketerError {
    pub fn new(kind: ErrorKind, details: impl Into<String>) -> Self {
        Self {
            kind,
            path: None,
            details: details.into(),
        }
    }

    pub fn with_path(mut self, path: &Path) -> Self {
        self.path = Some(path.to_owned());
        self
    }

    /// Short message for the user in the given language.
    pub fn message(&self, lang: Lang) -> &'static str {
        self.kind.message(lang)
    }

    pub(crate) fn from_io(err: &io::Error) -> Self {
        let kind = match err.kind() {
            io::ErrorKind::NotFound => ErrorKind::NotFound,
            io::ErrorKind::PermissionDenied => ErrorKind::PermissionDenied,
            io::ErrorKind::IsADirectory => ErrorKind::IsDirectory,
            io::ErrorKind::UnexpectedEof => ErrorKind::Corrupted,
            _ => ErrorKind::Io,
        };
        Self::new(kind, err.to_string())
    }

    pub(crate) fn from_parquet(err: ParquetError) -> Self {
        let details = err.to_string();
        let kind = match &err {
            ParquetError::NYI(_) => ErrorKind::Unsupported,
            ParquetError::EOF(_) | ParquetError::IndexOutOfBound(..) => ErrorKind::Corrupted,
            ParquetError::NeedMoreData(_) | ParquetError::NeedMoreDataRange(_) => {
                ErrorKind::Corrupted
            }
            ParquetError::ArrowError(msg) => classify_message(msg, ErrorKind::Corrupted),
            ParquetError::External(inner) => match inner.downcast_ref::<io::Error>() {
                Some(io) => Self::from_io(io).kind,
                None => classify_message(&details, ErrorKind::Corrupted),
            },
            _ => classify_message(&details, ErrorKind::Corrupted),
        };
        Self::new(kind, details)
    }

    pub(crate) fn from_arrow(err: ArrowError) -> Self {
        let details = err.to_string();
        let kind = match &err {
            ArrowError::NotYetImplemented(_) => ErrorKind::Unsupported,
            ArrowError::IoError(_, io) => Self::from_io(io).kind,
            ArrowError::ExternalError(inner) => match inner.downcast_ref::<ParquetError>() {
                Some(pq) => classify_message(&pq.to_string(), ErrorKind::Corrupted),
                None => classify_message(&details, ErrorKind::Corrupted),
            },
            _ => classify_message(&details, ErrorKind::Corrupted),
        };
        Self::new(kind, details)
    }
}

/// Recognises "unsupported" and "encrypted" in library messages, which do
/// not have dedicated error variants.
fn classify_message(message: &str, fallback: ErrorKind) -> ErrorKind {
    let lower = message.to_ascii_lowercase();
    if lower.contains("encrypt") || lower.contains("decrypt") {
        ErrorKind::Encrypted
    } else if lower.contains("disabled feature")
        || lower.contains("not supported")
        || lower.contains("unsupported")
        || lower.contains("not yet implemented")
        || lower.contains("unknown codec")
        || lower.contains("not implemented")
    {
        ErrorKind::Unsupported
    } else {
        fallback
    }
}

impl fmt::Display for ParketerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message(Lang::En))?;
        if let Some(path) = &self.path {
            write!(f, " ({})", path.display())?;
        }
        write!(f, ": {}", self.details)
    }
}

impl std::error::Error for ParketerError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_library_errors() {
        let e = ParketerError::from_parquet(ParquetError::NYI("BYTE_STREAM_SPLIT for x".into()));
        assert_eq!(e.kind, ErrorKind::Unsupported);
        let e = ParketerError::from_parquet(ParquetError::General(
            "Disabled feature at compile time: lz4".into(),
        ));
        assert_eq!(e.kind, ErrorKind::Unsupported);
        let e = ParketerError::from_parquet(ParquetError::General(
            "Parquet file has an encrypted footer but the encryption feature is disabled".into(),
        ));
        assert_eq!(e.kind, ErrorKind::Encrypted);
        let e = ParketerError::from_parquet(ParquetError::EOF("unexpected end".into()));
        assert_eq!(e.kind, ErrorKind::Corrupted);
        let e = ParketerError::from_parquet(ParquetError::General("Invalid thrift".into()));
        assert_eq!(e.kind, ErrorKind::Corrupted);
        let e = ParketerError::from_arrow(ArrowError::NotYetImplemented("x".into()));
        assert_eq!(e.kind, ErrorKind::Unsupported);
        let io = io::Error::new(io::ErrorKind::PermissionDenied, "nope");
        assert_eq!(
            ParketerError::from_io(&io).kind,
            ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn every_kind_has_both_languages() {
        use ErrorKind::*;
        for kind in [
            NotFound,
            PermissionDenied,
            IsDirectory,
            NotParquet,
            Corrupted,
            Encrypted,
            Unsupported,
            Io,
        ] {
            assert!(!kind.message(Lang::Ru).is_empty());
            assert!(!kind.message(Lang::En).is_empty());
            assert_ne!(kind.message(Lang::Ru), kind.message(Lang::En));
        }
    }

    #[test]
    fn display_includes_path_and_details() {
        let e =
            ParketerError::new(ErrorKind::NotParquet, "bad magic").with_path(Path::new("/x.pq"));
        assert_eq!(
            e.to_string(),
            "This is not a Parquet file (/x.pq): bad magic"
        );
        assert_eq!(e.message(Lang::Ru), "Это не Parquet-файл");
    }
}
