//! Нейтральные утилиты именования выходных файлов (без привязки к батчу).
//! Используются сервисами batch/book_splitter и UI.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub fn target_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

pub fn unique_target(
    dir: &Path,
    file_name: &str,
    overwrite: bool,
    used: &HashSet<String>,
) -> PathBuf {
    // `used` guards against two inputs of the same run mapping to one target:
    // overwrite may replace previous runs' files, never a sibling's result.
    // Keys are lowercased because Windows paths are case-insensitive.
    let is_free = |path: &Path| !used.contains(&target_key(path)) && (overwrite || !path.exists());
    let target = dir.join(file_name);
    if is_free(&target) {
        return target;
    }
    let (stem, ext) = match file_name.rfind('.') {
        Some(pos) => (&file_name[..pos], &file_name[pos..]),
        None => (file_name, ""),
    };
    let mut n = 2;
    loop {
        let candidate = dir.join(format!("{stem} ({n}){ext}"));
        if is_free(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Book name without a compound `.fb2.zip` extension, or `None` when the
/// path has no usable stem.
pub fn book_stem(path: &Path) -> Option<String> {
    let file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if file_name.to_ascii_lowercase().ends_with(".fb2.zip") {
        return Some(file_name[..file_name.len() - ".fb2.zip".len()].to_string());
    }
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_string)
}

pub fn output_stem(path: &Path) -> String {
    book_stem(path)
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "book".to_string())
}

/// Relative path of `path` under `base` for mirroring outputs. Never returns
/// `..`, root or prefix components; falls back to the file name when the path
/// does not belong to `base`. When the lexical prefix check fails (for example
/// a case-only difference on Windows) both paths are canonicalized first.
pub fn safe_relative(path: &Path, base: &Path) -> PathBuf {
    if let Ok(relative) = path.strip_prefix(base)
        && let Some(safe) = sanitize_relative(relative)
    {
        return safe;
    }
    if let (Ok(canon_path), Ok(canon_base)) =
        (std::fs::canonicalize(path), std::fs::canonicalize(base))
        && let Ok(relative) = canon_path.strip_prefix(&canon_base)
        && let Some(safe) = sanitize_relative(relative)
    {
        return safe;
    }
    PathBuf::from(path.file_name().unwrap_or_default())
}

fn sanitize_relative(relative: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut out = PathBuf::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_relative_keeps_normal_subfolders() {
        assert_eq!(
            safe_relative(
                Path::new(r"C:\in\Автор\Цикл\book.txt"),
                Path::new(r"C:\in")
            ),
            PathBuf::from(r"Автор\Цикл\book.txt")
        );
    }

    #[test]
    fn safe_relative_drops_parent_dir_components() {
        assert_eq!(
            safe_relative(Path::new(r"C:\in\..\evil\book.txt"), Path::new(r"C:\in")),
            PathBuf::from("book.txt")
        );
    }

    #[cfg(windows)]
    #[test]
    fn safe_relative_matches_case_insensitively_on_windows() {
        let root = std::env::temp_dir().join(format!(
            "demagog-relative-case-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mixed = root.join("MiXeD");
        std::fs::create_dir_all(mixed.join("sub")).unwrap();
        let book = mixed.join("sub").join("book.txt");
        std::fs::write(&book, "текст").unwrap();
        let lower_base = root.join("mixed");

        assert_eq!(safe_relative(&book, &lower_base), PathBuf::from(r"sub\book.txt"));

        let _ = std::fs::remove_dir_all(&root);
    }
}
