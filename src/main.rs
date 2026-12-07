#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod domain;
mod engine;
mod io;
mod ports;
mod presentation;
mod services;
mod ui;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use crate::domain::{AppError, ChunkConfig, StressFormat, TextCleanupConfig};
use crate::engine::loader::{DictionaryLoadReport, load_dictionaries_parallel};
use crate::io::book_reader::CompositeBookReader;
use crate::ports::DocumentReader;
use crate::services::chunker::SentenceAwareChunker;
use crate::services::dictionary_check;
use crate::services::pipeline::{PipelineOptions, ProcessingPipeline};
use crate::services::stress::RussianStressFormatter;
#[cfg(not(any(feature = "eframe-backend", feature = "sw")))]
compile_error!("Enable either the `eframe-backend` or `sw` feature");

#[cfg(all(feature = "sw", feature = "eframe-backend"))]
compile_error!("Build either the default eframe backend or `--no-default-features --features sw`");

#[cfg(feature = "eframe-backend")]
use crate::ui::app::DemagogApp;
use crate::ui::app::locate_default_dic_folder;
#[cfg(feature = "eframe-backend")]
use crate::ui::window::initial_viewport;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--manifest-dictionaries") {
        std::process::exit(run_dictionary_manifest());
    }
    if args.iter().any(|a| a == "--check-dictionaries") {
        std::process::exit(run_dictionary_check());
    }
    if args.iter().any(|a| a == "--bench" || a == "--cli") {
        std::process::exit(run_cli_or_bench(&args));
    }

    let dic_folder = locate_default_dic_folder();

    // One GUI instance per session; a second launch focuses the first window.
    // CLI modes above are intentionally not affected.
    let _single_instance = match ui::single_instance::acquire() {
        Some(guard) => guard,
        None => return,
    };

    #[cfg(feature = "sw")]
    {
        if let Err(err) = ui::sw::run(dic_folder) {
            show_startup_error(format!(
                "Не удалось открыть окно Demagog-RS (программный рендер).\n\n{err}"
            ));
        }
    }

    #[cfg(all(feature = "eframe-backend", not(feature = "sw")))]
    {
        if let Err(err) = run_eframe(dic_folder) {
            show_startup_error(format!(
                "Не удалось открыть окно Demagog-RS.\n\n{err}\n\n\
                 Обновите драйвер видеокарты или запустите Demagog-RS-cpu.exe: \
                 он использует программный рендер и не требует OpenGL."
            ));
        }
    }

    #[cfg(not(any(feature = "sw", feature = "eframe-backend")))]
    compile_error!("Enable either the `eframe-backend` or `sw` feature");
}

fn show_startup_error(description: String) {
    let _ = rfd::MessageDialog::new()
        .set_title("Demagog-RS")
        .set_level(rfd::MessageLevel::Error)
        .set_buttons(rfd::MessageButtons::Ok)
        .set_description(description)
        .show();
}

#[cfg(feature = "eframe-backend")]
fn run_eframe(dic_folder: PathBuf) -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: initial_viewport(),
        ..Default::default()
    };

    eframe::run_native(
        "Demagog-RS",
        native_options,
        Box::new(move |cc| Ok(Box::new(DemagogApp::new(cc, dic_folder)))),
    )
}

fn run_dictionary_manifest() -> i32 {
    let dic_folder = locate_default_dic_folder();
    let manifest = dictionary_check::manifest_path();
    match dictionary_check::write_manifest(&dic_folder, &manifest) {
        Ok(count) => {
            println!("Манифест: {count} хэшей → {}", manifest.display());
            0
        }
        Err(error) => {
            eprintln!("Не удалось записать манифест: {error}");
            1
        }
    }
}

fn run_dictionary_check() -> i32 {
    let dic_folder = locate_default_dic_folder();
    println!("Проверка словарей из {}...", dic_folder.display());
    match dictionary_check::run_check(&dic_folder) {
        Ok(report) => {
            println!("Порядок обработки:");
            for (index, item) in report.order.ordered.iter().enumerate() {
                println!(
                    "{:2}. [{}] {}",
                    index + 1,
                    presentation::dictionary_stage_label(item.stage),
                    item.name
                );
            }
            for warning in &report.order.warnings {
                println!(
                    "ПРЕДУПРЕЖДЕНИЕ: {}",
                    presentation::check_diagnostic_text(warning)
                );
            }
            println!(
                "Загружено {} словарей ({} правил).",
                report.loaded, report.total_rules
            );
            println!(
                "Эталонных фраз: {}/{}.",
                report.passed,
                dictionary_check::GOLDEN_CASES.len()
            );
            if report.audit.total_candidates == 0 {
                println!(
                    "Фонетических кандидатов не найдено ({} правил в обычных словарях).",
                    report.audit.scanned_rules
                );
            } else {
                println!(
                    "Фонетических кандидатов: {} из {} правил в обычных словарях.",
                    report.audit.total_candidates, report.audit.scanned_rules
                );
                let mut top: Vec<_> = report
                    .audit
                    .dictionaries
                    .iter()
                    .filter(|dictionary| !dictionary.candidates.is_empty())
                    .collect();
                top.sort_by_key(|dictionary| std::cmp::Reverse(dictionary.candidates.len()));
                for dictionary in top.iter().take(5) {
                    println!(
                        "  {} [{}]: {}",
                        dictionary.name,
                        presentation::dictionary_purpose_label(dictionary.purpose),
                        dictionary.candidates.len()
                    );
                }
            }
            if !report.audit.skipped.is_empty() {
                println!(
                    "Не аудировались по назначению: {} словарей.",
                    report.audit.skipped.len()
                );
            }
            if report.success() {
                if report.order.warnings.is_empty() {
                    println!("OK: порядок и эталонные фразы совпадают.");
                } else {
                    println!("OK: ошибок нет, но есть предупреждения — проверьте строки выше.");
                }
                0
            } else {
                for failure in &report.order.failures {
                    eprintln!("ОШИБКА: {}", presentation::check_diagnostic_text(failure));
                }
                1
            }
        }
        Err(error) => {
            eprintln!("Не удалось проверить словари: {error}");
            1
        }
    }
}

fn run_cli_or_bench(args: &[String]) -> i32 {
    let dic_folder = locate_default_dic_folder();
    println!("Загрузка словарей из {}...", dic_folder.display());
    let t0 = Instant::now();
    let report = match load_dictionaries_parallel(&dic_folder) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("Ошибка загрузки словарей: {error}");
            return 1;
        }
    };
    let DictionaryLoadReport { compiled, errors } = report;
    for err in &errors {
        eprintln!("Пропущен словарь: {err}");
    }
    let total_rules: usize = compiled.iter().map(|c| c.meta.rule_count).sum();
    println!(
        "Скомпилировано {} словарей ({} правил) за {} мс",
        compiled.len(),
        total_rules,
        t0.elapsed().as_millis()
    );

    let input_path = match cli_input_path(args) {
        Ok(path) => path,
        Err(message) => {
            eprintln!("{message}");
            return 2;
        }
    };

    let reader = CompositeBookReader::new();
    let doc = match reader.read_document(&input_path) {
        Ok(doc) => doc,
        Err(error) => {
            eprintln!("Не удалось прочитать тестовую книгу: {error}");
            return 1;
        }
    };
    println!(
        "Книга: «{}» ({} байт / {} символов)",
        doc.title,
        doc.raw_text.len(),
        doc.raw_text.chars().count()
    );

    let processors: Vec<_> = compiled.into_iter().map(|c| c.processor).collect();
    let pipeline = ProcessingPipeline::new(
        Arc::new(RussianStressFormatter),
        Arc::new(SentenceAwareChunker),
    );

    let result = match pipeline.execute(
        &doc.raw_text,
        &processors,
        PipelineOptions {
            stress_format: StressFormat::PlusBeforeVowel,
            chunk_config: ChunkConfig::default(),
            capture_diff: args.iter().any(|a| a == "--diff"),
            cleanup: cleanup_config_from_args(args),
        },
        None,
        None,
    ) {
        Ok(result) => result,
        Err(AppError::Cancelled(_)) => {
            eprintln!("Обработка отменена");
            return 1;
        }
        Err(error) => {
            eprintln!("{error}");
            return 1;
        }
    };

    println!("------------------------------------------------------------");
    for s in &result.report.steps {
        println!(
            "{:42} | {:10} | {:8} правил | {:5} мс | {:6} замен",
            s.dictionary_name,
            presentation::dictionary_kind_badge(s.kind),
            s.rule_count,
            s.elapsed_ms,
            s.replacements_count
        );
    }
    println!("------------------------------------------------------------");
    println!(
        "ИТОГО: {} мс | Всего замен: {} | Чанков: {}",
        result.report.total_ms,
        result.report.total_replacements,
        result.chunks.len()
    );
    if result.report.cleanup.removed_empty_lines > 0 || result.report.cleanup.added_periods > 0 {
        println!(
            "Нормализация: удалено {} строк, добавлено {} точек",
            result.report.cleanup.removed_empty_lines, result.report.cleanup.added_periods
        );
    }

    if !result.report.events.is_empty() {
        println!("--- Журнал замен ---");
        for ev in &result.report.events {
            println!(
                "{} | {} | {} -> {}",
                ev.dictionary_name, ev.rule_summary, ev.before_snippet, ev.after_snippet
            );
        }
    }

    if let Some(out_path) = args
        .windows(2)
        .find(|w| w[0] == "--output" || w[0] == "-o")
        .map(|w| PathBuf::from(&w[1]))
    {
        if let Err(error) = std::fs::write(&out_path, &result.processed_text) {
            eprintln!(
                "Не удалось записать выходной файл {}: {error}",
                out_path.display()
            );
            return 1;
        }
        println!("Результат сохранён в {}", out_path.display());
    }
    0
}

fn cli_input_path(args: &[String]) -> Result<PathBuf, String> {
    args.windows(2)
        .find(|window| window[0] == "--input" || window[0] == "-i")
        .map(|window| PathBuf::from(&window[1]))
        .ok_or_else(|| "Укажите входной файл через --input <путь>".to_string())
}

fn cleanup_config_from_args(args: &[String]) -> TextCleanupConfig {
    TextCleanupConfig {
        remove_empty_lines: args.iter().any(|a| a == "--remove-empty-lines"),
        add_line_end_periods: args.iter().any(|a| a == "--line-periods"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn cli_cleanup_flags_map_to_config() {
        let config = cleanup_config_from_args(&args(&[
            "--cli",
            "--input",
            "book.txt",
            "--remove-empty-lines",
            "--line-periods",
        ]));
        assert!(config.remove_empty_lines);
        assert!(config.add_line_end_periods);
    }

    #[test]
    fn cli_without_cleanup_flags_keeps_defaults() {
        let config = cleanup_config_from_args(&args(&["--cli", "--input", "book.txt"]));
        assert_eq!(config, TextCleanupConfig::default());
    }

    #[test]
    fn cli_cleanup_flags_are_independent() {
        let config = cleanup_config_from_args(&args(&["--cli", "--line-periods"]));
        assert!(!config.remove_empty_lines);
        assert!(config.add_line_end_periods);
    }

    #[test]
    fn cli_input_path_requires_a_value() {
        assert!(cli_input_path(&args(&["--cli"])).is_err());
        assert!(cli_input_path(&args(&["--cli", "--input"])).is_err());
        assert_eq!(
            cli_input_path(&args(&["--input", "book.txt"])).unwrap(),
            PathBuf::from("book.txt")
        );
    }
}
