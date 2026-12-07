//! Recovery of unsaved editor state across exits and crashes.
//!
//! The normal close path asks before losing text, but some backends terminate
//! the event loop before the app sees the close request (the software backend
//! does). On exit the app writes this snapshot next to `settings.json`; the
//! next start offers to restore or delete it.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::domain::{AppError, AppResult, StressFormat};

use super::settings_store;

pub const RECOVERY_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecoverySnapshot {
    #[serde(default)]
    pub version: u32,
    pub saved_at_unix: u64,
    pub title: String,
    #[serde(default)]
    pub source_path: Option<PathBuf>,
    pub source_text: String,
    pub source_dirty: bool,
    pub processed_text: String,
    #[serde(default)]
    pub chunks: Vec<String>,
    pub raw_pipeline_output: String,
    pub result_dirty: bool,
    pub result_stale: bool,
    pub result_edited: bool,
    pub result_chunks_stale: bool,
    pub stress_format: StressFormat,
    #[serde(default)]
    pub headings: Vec<(usize, String)>,
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

pub fn recovery_path() -> PathBuf {
    settings_store::settings_path().with_file_name("recovery.json")
}

pub fn load() -> (Option<RecoverySnapshot>, Option<AppError>) {
    load_from_path(&recovery_path())
}

pub fn load_from_path(path: &Path) -> (Option<RecoverySnapshot>, Option<AppError>) {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return (None, None),
        Err(error) => {
            return (
                None,
                Some(AppError::io(format!(
                    "Не удалось прочитать восстановление {}: {error}",
                    path.display()
                ))),
            );
        }
    };

    match serde_json::from_slice(&bytes) {
        Ok(snapshot) => (Some(snapshot), None),
        Err(error) => {
            let corrupt = path.with_extension("json.corrupt");
            let note = match std::fs::rename(path, &corrupt) {
                Ok(()) => format!("Файл сохранён как {}", corrupt.display()),
                Err(rename_error) => format!(
                    "Не удалось сохранить копию {}: {rename_error}",
                    corrupt.display()
                ),
            };
            (
                None,
                Some(AppError::invalid_data(format!(
                    "Не удалось прочитать восстановление {}: {error}. {note}",
                    path.display()
                ))),
            )
        }
    }
}

pub fn save_to_path(snapshot: &RecoverySnapshot, path: &Path) -> AppResult<()> {
    let json = serde_json::to_string_pretty(snapshot)
        .map_err(|error| AppError::serialization(error.to_string()))?;
    let tmp = path.with_extension("json.tmp");
    let mut file = std::fs::File::create(&tmp)
        .map_err(|error| AppError::io(format!("{}: {error}", tmp.display())))?;
    std::io::Write::write_all(&mut file, json.as_bytes())
        .map_err(|error| AppError::io(format!("{}: {error}", tmp.display())))?;
    file.sync_all()
        .map_err(|error| AppError::io(format!("{}: {error}", tmp.display())))?;
    drop(file);
    std::fs::rename(&tmp, path)
        .map_err(|error| AppError::io(format!("{}: {error}", path.display())))
}

pub fn clear_at(path: &Path) -> AppResult<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AppError::io(format!(
            "Не удалось удалить {}: {error}",
            path.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "demagog-recovery-{tag}-{}-{}",
            std::process::id(),
            now_unix()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn sample() -> RecoverySnapshot {
        RecoverySnapshot {
            version: RECOVERY_VERSION,
            saved_at_unix: 1_700_000_000,
            title: "Книга".to_string(),
            source_path: Some(PathBuf::from(r"C:\books\book.fb2")),
            source_text: "Глава 1\nТекст.".to_string(),
            source_dirty: true,
            processed_text: "Глава 1.\nТекст.".to_string(),
            chunks: vec!["Глава 1. Текст.".to_string()],
            raw_pipeline_output: "Глава 1. Текст.".to_string(),
            result_dirty: true,
            result_stale: false,
            result_edited: true,
            result_chunks_stale: false,
            stress_format: StressFormat::PlusBeforeVowel,
            headings: vec![(0, "Глава 1".to_string())],
        }
    }

    #[test]
    fn snapshot_roundtrips_without_leaving_a_temp_file() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("recovery.json");

        save_to_path(&sample(), &path).expect("save recovery");
        let (loaded, warning) = load_from_path(&path);

        assert!(warning.is_none());
        assert_eq!(loaded, Some(sample()));
        assert!(!path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_snapshot_is_not_an_error() {
        let dir = temp_dir("missing");
        let (loaded, warning) = load_from_path(&dir.join("absent.json"));

        assert!(loaded.is_none());
        assert!(warning.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_snapshot_is_reported_and_moved_aside() {
        let dir = temp_dir("corrupt");
        let path = dir.join("recovery.json");
        std::fs::write(&path, b"{not valid json").expect("write corrupt snapshot");

        let (loaded, warning) = load_from_path(&path);

        assert!(loaded.is_none());
        let warning = warning.expect("corrupt snapshot must be reported");
        assert_eq!(
            warning.failure_kind(),
            Some(crate::domain::FailureKind::InvalidData)
        );
        assert!(!path.exists());
        assert!(path.with_extension("json.corrupt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clearing_a_missing_snapshot_is_ok_and_an_existing_one_is_removed() {
        let dir = temp_dir("clear");
        let path = dir.join("recovery.json");

        clear_at(&path).expect("clearing a missing snapshot must be a no-op");
        save_to_path(&sample(), &path).expect("save recovery");
        clear_at(&path).expect("clear snapshot");

        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
