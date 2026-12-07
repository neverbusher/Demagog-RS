use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::domain::{
    AppError, AppResult, DictionaryMeta, classify_dictionary, describe_dictionary,
};
use crate::engine::processor_registry::compile_processor;
use crate::io::encoding::decode_text_bytes;
use crate::ports::{TextProcessor, is_cancelled};

pub struct CompiledDictionary {
    pub meta: DictionaryMeta,
    pub processor: Arc<dyn TextProcessor>,
}

pub struct DictionaryLoadReport {
    pub compiled: Vec<CompiledDictionary>,
    pub errors: Vec<String>,
}

pub fn sorted_dictionary_paths(dir: &Path) -> AppResult<Vec<PathBuf>> {
    let entries = std::fs::read_dir(dir).map_err(|e| {
        AppError::io(format!(
            "Не удалось открыть папку словарей {}: {e}",
            dir.display()
        ))
    })?;

    let mut paths: Vec<PathBuf> = Vec::new();
    let mut entry_errors: Vec<String> = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => {
                let path = entry.path();
                if path.is_file()
                    && matches!(
                        path.extension()
                            .and_then(|s| s.to_str())
                            .map(|s| s.to_ascii_lowercase())
                            .as_deref(),
                        Some("rex" | "dic")
                    )
                {
                    paths.push(path);
                }
            }
            // A file removed while we iterate is simply gone.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => entry_errors.push(error.to_string()),
        }
    }
    if !entry_errors.is_empty() {
        return Err(AppError::io(format!(
            "Не удалось прочитать часть файлов словарей в {}: {}",
            dir.display(),
            entry_errors.join("; ")
        )));
    }

    paths.sort_by_cached_key(|path| {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        let profile = classify_dictionary(name);
        profile.sort_key(name)
    });
    Ok(paths)
}

pub fn load_dictionaries_parallel(dir: &Path) -> AppResult<DictionaryLoadReport> {
    load_dictionaries_parallel_with_cancel(dir, None)
}

const DICTIONARY_CANCELLED: &str = "Загрузка словарей отменена";

fn with_dictionary_name<T>(path: &Path, result: AppResult<T>) -> AppResult<T> {
    result.map_err(|error| {
        error.map_failure_message(|message| {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("<unknown>");
            format!("{name}: {message}")
        })
    })
}

pub fn load_dictionaries_parallel_with_cancel(
    dir: &Path,
    cancel: Option<&AtomicBool>,
) -> AppResult<DictionaryLoadReport> {
    if is_cancelled(cancel) {
        return Err(AppError::cancelled(DICTIONARY_CANCELLED));
    }
    let paths = sorted_dictionary_paths(dir)?;

    let results: Vec<Result<CompiledDictionary, AppError>> = paths
        .par_iter()
        .map(|path| {
            if is_cancelled(cancel) {
                return Err(AppError::cancelled(DICTIONARY_CANCELLED));
            }
            with_dictionary_name(path, compile_single_dictionary_with_cancel(path, cancel))
        })
        .collect();

    if is_cancelled(cancel) {
        return Err(AppError::cancelled(DICTIONARY_CANCELLED));
    }
    let mut compiled = Vec::with_capacity(results.len());
    let mut errors = Vec::new();
    for result in results {
        match result {
            Ok(dictionary) => compiled.push(dictionary),
            Err(err) if err.is_cancelled() => {}
            Err(err) => errors.push(err.to_string()),
        }
    }

    Ok(DictionaryLoadReport { compiled, errors })
}

pub fn compile_single_dictionary_with_cancel(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> AppResult<CompiledDictionary> {
    if is_cancelled(cancel) {
        return Err(AppError::cancelled(DICTIONARY_CANCELLED));
    }
    let bytes = std::fs::read(path).map_err(|e| AppError::io(e.to_string()))?;
    let (content, encoding) = decode_text_bytes(&bytes);
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_string();

    let (tag, description, outputs_plus_stress) = describe_dictionary(&name, &content);

    if is_cancelled(cancel) {
        return Err(AppError::cancelled(DICTIONARY_CANCELLED));
    }

    let profile = classify_dictionary(&name);
    let compiled = compile_processor(profile.processor, name.clone(), &content, encoding);
    let processor = compiled.processor;
    let warnings = compiled.warnings;

    let meta = DictionaryMeta {
        name,
        kind: processor.kind(),
        tag,
        description,
        outputs_plus_stress,
        enabled: true,
        rule_count: processor.rule_count(),
        encoding,
        warnings,
        last_ms: None,
        last_replacements: None,
    };

    Ok(CompiledDictionary { meta, processor })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::FailureKind;
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;

    #[test]
    fn with_dictionary_name_preserves_cancellation() {
        let result = with_dictionary_name(
            Path::new("literal.dic"),
            Err::<(), _>(AppError::cancelled("stop loading")),
        );

        assert!(matches!(result, Err(AppError::Cancelled("stop loading"))));
    }

    #[test]
    fn with_dictionary_name_prefixes_failures() {
        let result = with_dictionary_name(
            Path::new("literal.dic"),
            Err::<(), _>(AppError::failed("compile failed")),
        );

        let Err(AppError::Failed(failure)) = result else {
            panic!("dictionary failure must be preserved");
        };
        assert_eq!(failure.kind, FailureKind::Other);
        assert_eq!(failure.message, "literal.dic: compile failed");
    }

    #[test]
    fn with_dictionary_name_preserves_failure_kind() {
        let result = with_dictionary_name(
            Path::new("literal.dic"),
            Err::<(), _>(AppError::archive("compile failed")),
        );

        let Err(AppError::Failed(failure)) = result else {
            panic!("dictionary failure must be preserved");
        };
        assert_eq!(failure.kind, FailureKind::Archive);
        assert_eq!(failure.message, "literal.dic: compile failed");
    }

    #[test]
    fn with_dictionary_name_prefixes_real_compile_failures() {
        let name = format!("demagog-loader-missing-{}.dic", std::process::id());
        let path = std::env::temp_dir().join(&name);
        assert!(
            !path.exists(),
            "test path must not exist: {}",
            path.display()
        );

        let result =
            with_dictionary_name(&path, compile_single_dictionary_with_cancel(&path, None));

        let Err(AppError::Failed(failure)) = result else {
            panic!("missing dictionary must produce a failure");
        };
        assert_eq!(failure.kind, FailureKind::Io);
        assert!(
            failure.message.starts_with(&format!("{name}: ")),
            "{}",
            failure.message
        );
    }

    #[test]
    fn missing_dictionary_directory_is_io() {
        let path = std::env::temp_dir().join(format!(
            "demagog-loader-missing-dir-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system clock")
                .as_nanos()
        ));
        assert!(
            !path.exists(),
            "test path must not exist: {}",
            path.display()
        );

        let error = sorted_dictionary_paths(&path).expect_err("missing directory must fail");

        assert_eq!(error.failure_kind(), Some(FailureKind::Io));
        assert!(
            error.to_string().starts_with(&format!(
                "Не удалось открыть папку словарей {}: ",
                path.display()
            )),
            "{error}"
        );
    }

    #[test]
    fn dictionary_compilation_honors_a_cancel_flag() {
        let cancel = AtomicBool::new(true);

        let result = load_dictionaries_parallel_with_cancel(Path::new("dic"), Some(&cancel));
        let Err(error) = result else {
            panic!("cancelled dictionary compilation must report cancellation")
        };

        assert!(error.is_cancelled(), "{error}");
    }

    #[test]
    fn sorts_dictionary_paths_in_pipeline_order() {
        use std::time::{SystemTime, UNIX_EPOCH};

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "demagog-loader-order-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dic dir");
        for name in [
            "96_hard(hard-e).dic",
            "95_ortho.dic",
            "77_names.dic",
            "76_phrases.dic",
            "33_eyo.dic",
            "edge_Yo_.dic",
            "10_nums.rex",
            "unnumbered.dic",
            "notes.txt",
        ] {
            std::fs::write(dir.join(name), b"").expect("write temp dictionary");
        }

        let paths = sorted_dictionary_paths(&dir).expect("sort dictionary paths");
        let names: Vec<&str> = paths
            .iter()
            .map(|path| path.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "10_nums.rex",
                "edge_Yo_.dic",
                "33_eyo.dic",
                "76_phrases.dic",
                "77_names.dic",
                "95_ortho.dic",
                "96_hard(hard-e).dic",
                "unnumbered.dic",
            ]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn profile_flavor_selects_the_actual_processor_kind() {
        use crate::domain::DictionaryKind;
        use std::time::{SystemTime, UNIX_EPOCH};

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "demagog-loader-flavors-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dic dir");

        for (name, content, expected_kind) in [
            ("96_(hard-e).dic", "тест=тэст\n", DictionaryKind::HardE),
            ("10_nums.rex", "кот=к+от\n", DictionaryKind::RegexStandard),
            ("35_custom.dic", "кот=к+от\n", DictionaryKind::DicStandard),
        ] {
            let path = dir.join(name);
            std::fs::write(&path, content).expect("write temp dictionary");

            let compiled =
                compile_single_dictionary_with_cancel(&path, None).expect("compile dictionary");

            assert_eq!(compiled.meta.kind, expected_kind, "{name}");
            assert_eq!(compiled.processor.kind(), expected_kind, "{name}");
            assert_eq!(compiled.meta.rule_count, 1, "{name}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore]
    fn measure_dictionary_compile() {
        let dir = Path::new("dic");
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
            .expect("dic dir")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.is_file()
                    && matches!(
                        p.extension()
                            .and_then(|s| s.to_str())
                            .map(|s| s.to_ascii_lowercase())
                            .as_deref(),
                        Some("rex" | "dic")
                    )
            })
            .collect();
        paths.sort_by_cached_key(|path| {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            let profile = classify_dictionary(name);
            profile.sort_key(name)
        });

        let started = Instant::now();
        let mut timings: Vec<(String, u128, usize, u64)> = paths
            .par_iter()
            .map(|path| {
                let name = path.file_name().unwrap().to_string_lossy().to_string();
                let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                let started = Instant::now();
                let rules = compile_single_dictionary_with_cancel(path, None)
                    .map(|d| d.meta.rule_count)
                    .unwrap_or(0);
                (name, started.elapsed().as_millis(), rules, size)
            })
            .collect();
        let wall = started.elapsed();
        timings.sort_by_key(|entry| std::cmp::Reverse(entry.1));
        println!("parallel compile wall: {wall:?}");
        for (name, ms, rules, size) in timings {
            println!(
                "{ms:5} ms {rules:8} rules {:6.1} MB  {name}",
                size as f64 / 1_048_576.0
            );
        }

        let started = Instant::now();
        let report = load_dictionaries_parallel(dir).expect("load dictionaries");
        println!(
            "load_dictionaries_parallel: {:?}, {} dictionaries",
            started.elapsed(),
            report.compiled.len()
        );
    }
}
