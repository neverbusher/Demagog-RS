//! Пакетный режим вкладки «Книгорез»: очередь, статусы, запуск нарезки.

use std::collections::HashSet;

use super::splitter::BatchSplitStatus;
use super::*;
use crate::services::book_splitter::{
    self, BatchSplitProgress, run_split_batch_with_confirmation, validate_config,
};

impl DemagogApp {
    /// Пакетное меню — очередь книг, статусы, запуск пакетной нарезки.
    pub(super) fn show_splitter_batch_menu(&mut self, ui: &mut egui::Ui) {
        let changed = self.show_splitter_settings(ui);
        self.persist_split_change(ui, changed);
        self.show_batch_queue_section(ui);
    }

    fn show_batch_queue_section(&mut self, ui: &mut egui::Ui) {
        ui.label("Пакетная нарезка");
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !self.worker.is_busy,
                    egui::Button::new("➕ Добавить файлы…"),
                )
                .on_hover_text("Выбрать несколько книг (TXT, FB2, EPUB, DOCX, ZIP)")
                .clicked()
                && let Some(paths) = rfd::FileDialog::new()
                    .add_filter(
                        "Книги и текст",
                        &["txt", "fb2", "epub", "docx", "zip", "md", "log"],
                    )
                    .pick_files()
            {
                self.splitter.add_batch_files(paths);
            }
            if ui
                .add_enabled(
                    !self.worker.is_busy,
                    egui::Button::new("📁 Добавить папку…"),
                )
                .on_hover_text("Добавить все книги из папки и подпапок")
                .clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder()
            {
                let books = super::batch::collect_books_recursive(
                    &dir,
                    self.settings.split.output_dir.as_deref(),
                );
                self.splitter.add_folder_files(books, &dir);
            }
            if ui
                .add_enabled(
                    !self.splitter.batch_queue.running
                        && !self.splitter.batch_queue.files.is_empty(),
                    egui::Button::new("🗑 Очистить"),
                )
                .clicked()
            {
                self.splitter.batch_queue.clear();
            }
        });
        if self.splitter.batch_queue.files.is_empty() {
            let hint = if self.settings.split.subfolder {
                "Добавьте книги — каждая будет нарезана в папке «ИмяКниги»."
            } else {
                "Добавьте книги — части будут записаны в выбранную папку."
            };
            ui.label(hint);
        }
        let footer_height = batch_footer_height(ui);
        egui::Panel::bottom("splitter_batch_controls")
            .exact_size(footer_height)
            .show_inside(ui, |ui| {
                let total = self.splitter.batch_queue.statuses.len();
                let done = self.splitter.batch_queue.done_count()
                    + self.splitter.batch_queue.failed_count();
                ui.horizontal(|ui| {
                    if self.splitter.batch_queue.running {
                        let label = if self.splitter.batch_queue.cancel_requested {
                            "⏹ Отмена…"
                        } else {
                            "⏹ Отмена"
                        };
                        if ui
                            .add_enabled(
                                !self.splitter.batch_queue.cancel_requested,
                                egui::Button::new(label),
                            )
                            .clicked()
                        {
                            self.splitter.batch_queue.cancel_requested = true;
                            self.set_status(
                                StatusLevel::Warning,
                                "Отмена запрошена; ожидаем безопасной остановки…".to_string(),
                            );
                            if let Some(flag) = &self.worker.cancel_flag {
                                flag.store(true, Ordering::Relaxed);
                            }
                        }
                    } else if ui
                        .add_enabled(
                            self.splitter.batch_queue.can_start(
                                self.worker.is_busy,
                                self.settings.split.output_dir.is_some(),
                            ),
                            egui::Button::new("▶ Нарезать пакет"),
                        )
                        .on_disabled_hover_text("Добавьте файлы и выберите папку назначения")
                        .clicked()
                    {
                        self.start_batch_split(ui.ctx().clone());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::ProgressBar::new(if total == 0 {
                                0.0
                            } else {
                                done as f32 / total as f32
                            })
                            .desired_width(180.0)
                            .text(format!("{done}/{total}")),
                        );
                    });
                });
            });
        ui.scope(|ui| {
            ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            ScrollArea::vertical()
                .id_salt("splitter_batch_queue")
                .auto_shrink([false, false])
                .scroll_bar_visibility(
                    egui::containers::scroll_area::ScrollBarVisibility::AlwaysVisible,
                )
                .show_viewport(ui, |ui, viewport| {
                    let row_width = viewport.width().min(ui.clip_rect().width());
                    for (index, status) in self.splitter.batch_queue.statuses.iter().enumerate() {
                        let (icon, detail) = match status {
                            BatchSplitStatus::Queued => ("⏳", "в очереди".to_string()),
                            BatchSplitStatus::Running => ("⚙", "нарезка…".to_string()),
                            BatchSplitStatus::Done(parts) => ("✅", format!("{parts} частей")),
                            BatchSplitStatus::Partial { saved, .. } => {
                                ("⚠", format!("{saved} частей; ошибка"))
                            }
                        };
                        let name = self.splitter.batch_queue.display_name(index);
                        let full_path = self.splitter.batch_queue.files[index]
                            .path
                            .display()
                            .to_string();
                        let row_height = ui.spacing().interact_size.y;
                        let icon_width = 24.0;
                        let result_width = 160.0;
                        let spacing = ui.spacing().item_spacing.x;
                        let name_width =
                            (row_width - icon_width - result_width - spacing * 2.0).max(80.0);
                        ui.horizontal(|ui| {
                            ui.set_width(row_width);
                            ui.add_sized([icon_width, row_height], egui::Label::new(icon));
                            let name_response = ui
                                .allocate_ui_with_layout(
                                    egui::vec2(name_width, row_height),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(name)
                                                .truncate()
                                                .halign(egui::Align::Min),
                                        )
                                    },
                                )
                                .inner;
                            name_response.on_hover_text(full_path);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let result_response = ui
                                        .allocate_ui_with_layout(
                                            egui::vec2(result_width, row_height),
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(detail).small().weak(),
                                                    )
                                                    .halign(egui::Align::Max)
                                                    .truncate(),
                                                )
                                            },
                                        )
                                        .inner;
                                    if let BatchSplitStatus::Partial { error, .. } = status {
                                        result_response.on_hover_text(error);
                                    }
                                },
                            );
                        });
                    }
                });
        });
    }

    /// Папки «ИмяКниги» для всех в очереди пакетной нарезки, уже существующие на диске.
    fn batch_existing_dirs(&self) -> Vec<PathBuf> {
        let Some(base) = self.settings.split.output_dir.as_ref() else {
            return Vec::new();
        };
        if !self.settings.split.overwrite {
            return Vec::new();
        }
        let mut used_dirs = HashSet::new();
        let mut dirs: Vec<PathBuf> = self
            .splitter
            .batch_queue
            .files
            .iter()
            .map(|file| {
                book_splitter::book_output_dir(base, file, &self.settings.split, &mut used_dirs)
            })
            .filter(|dir| dir.exists())
            .collect();
        dirs.sort();
        dirs.dedup();
        dirs
    }

    fn batch_overwrite_warning(&self) -> Option<String> {
        let base = self.settings.split.output_dir.as_ref()?;
        let existing = self.batch_existing_dirs();
        if existing.is_empty() {
            return None;
        }
        Some(format_overwrite_warning(
            base,
            &existing,
            self.settings.split.subfolder,
        ))
    }

    fn start_batch_split(&mut self, ctx: egui::Context) {
        if !self.splitter.batch_queue.can_start(
            self.worker.is_busy,
            self.settings.split.output_dir.is_some(),
        ) {
            return;
        }
        if let Err(err) = validate_config(&self.settings.split) {
            self.set_status(StatusLevel::Error, err.to_string());
            return;
        }
        if let Some(warning) = self.batch_overwrite_warning()
            && !confirm_destructive(&warning)
        {
            return;
        }
        self.splitter
            .batch_queue
            .statuses
            .fill(BatchSplitStatus::Queued);
        self.splitter.batch_queue.summary = None;
        self.splitter.batch_queue.cancel_requested = false;
        self.splitter.batch_queue.running = true;
        self.worker.is_busy = true;
        self.worker.progress_ratio = 0.0;

        let files = self.splitter.batch_queue.files.clone();
        let config = self.settings.split.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.worker.cancel_flag = Some(Arc::clone(&cancel));
        let (tx, rx) = mpsc::channel();
        self.worker.rx = Some(rx);
        let (confirm_tx, confirm_rx) = mpsc::channel();
        self.worker.split_confirm_tx = Some(confirm_tx);

        std::thread::spawn(move || {
            let (btx, brx) = mpsc::channel();
            let tx_forward = tx.clone();
            let ctx_forward = ctx.clone();
            let forwarder = std::thread::spawn(move || {
                while let Ok(msg) = brx.recv() {
                    let _ = tx_forward.send(WorkerMessage::BookSplit(msg));
                    ctx_forward.request_repaint();
                }
            });
            let confirm_tx = btx.clone();
            let confirm = move |parts: usize| {
                if confirm_tx
                    .send(BatchSplitProgress::ConfirmLargeExport { parts })
                    .is_err()
                {
                    return false;
                }
                confirm_rx.recv().unwrap_or(false)
            };
            let reader = CompositeBookReader::new();
            run_split_batch_with_confirmation(
                &files,
                &reader,
                &config,
                Some(cancel.as_ref()),
                Some(&btx),
                Some(&confirm),
            );
            drop(confirm);
            drop(btx);
            let _ = forwarder.join();
        });
    }
}

fn batch_row_height(ui: &egui::Ui) -> f32 {
    let text_height = ui
        .text_style_height(&egui::TextStyle::Button)
        .max(ui.text_style_height(&egui::TextStyle::Body));
    ui.spacing()
        .interact_size
        .y
        .max(text_height + ui.spacing().button_padding.y * 2.0 + 4.0)
}

fn batch_footer_height(ui: &egui::Ui) -> f32 {
    let row_height = batch_row_height(ui);
    let footer_margin = egui::Frame::side_top_panel(ui.style()).inner_margin.sum().y;
    row_height + footer_margin * 2.0
}

fn format_overwrite_warning(base: &Path, existing: &[PathBuf], subfolder: bool) -> String {
    const MAX_VISIBLE_TARGETS: usize = 8;

    let mut lines = if subfolder {
        vec![
            format!("Существующих папок: {}.", existing.len()),
            "Папка назначения:".to_string(),
            base.display().to_string(),
        ]
    } else {
        vec![
            "Папка назначения уже существует:".to_string(),
            base.display().to_string(),
        ]
    };
    if subfolder {
        for target in existing.iter().take(MAX_VISIBLE_TARGETS) {
            let relative = target
                .strip_prefix(base)
                .ok()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or(target);
            lines.push(format!("• {}", relative.display()));
        }
        if existing.len() > MAX_VISIBLE_TARGETS {
            lines.push(format!("… ещё {}", existing.len() - MAX_VISIBLE_TARGETS));
        }
    }
    lines.push(String::new());
    lines.push("Одноимённые файлы внутри могут быть перезаписаны. Продолжить?".to_string());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "demagog-split-ui-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn overwrite_warning_shows_relative_targets_under_one_root() {
        let base = Path::new(r"C:\out");
        let targets = [
            base.join("book"),
            base.join("Автор").join("Цикл").join("book"),
        ];

        assert_eq!(
            format_overwrite_warning(base, &targets, true),
            concat!(
                "Существующих папок: 2.\n",
                "Папка назначения:\n",
                "C:\\out\n",
                "• book\n",
                "• Автор\\Цикл\\book\n\n",
                "Одноимённые файлы внутри могут быть перезаписаны. Продолжить?"
            )
        );
    }

    #[test]
    fn overwrite_warning_limits_long_target_lists() {
        let base = Path::new(r"C:\out");
        let targets = (1..=10)
            .map(|index| base.join(format!("book {index}")))
            .collect::<Vec<_>>();

        let warning = format_overwrite_warning(base, &targets, true);

        assert!(warning.contains("• book 8\n"));
        assert!(!warning.contains("• book 9"));
        assert!(warning.contains("… ещё 2"));
    }

    #[test]
    fn flat_overwrite_warning_names_only_the_output_root() {
        let base = Path::new(r"C:\out");

        assert_eq!(
            format_overwrite_warning(base, std::slice::from_ref(&base.to_path_buf()), false),
            concat!(
                "Папка назначения уже существует:\n",
                "C:\\out\n\n",
                "Одноимённые файлы внутри могут быть перезаписаны. Продолжить?"
            )
        );
    }

    #[test]
    fn batch_overwrite_warning_uses_relative_targets() {
        let root = temp_dir("relative-warning");
        std::fs::create_dir_all(root.join("book")).unwrap();
        let mut app = DemagogApp::from_parts(AppSettings::default(), BookDocument::default());
        app.settings.split.output_dir = Some(root.clone());
        app.settings.split.subfolder = true;
        app.settings.split.overwrite = true;
        app.splitter.add_batch_files([root.join("book.txt")]);

        let warning = app.batch_overwrite_warning().expect("existing book folder");
        let root_text = root.display().to_string();

        assert_eq!(warning.matches(&root_text).count(), 1);
        assert!(warning.contains("• book"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn confirmed_overwrite_warning_is_not_kept_in_runtime_ui() {
        let root = temp_dir("confirmed-warning");
        std::fs::create_dir_all(root.join("book")).unwrap();
        std::fs::write(root.join("book.txt"), "Глава 1\nТекст.").unwrap();
        let mut app = DemagogApp::from_parts(AppSettings::default(), BookDocument::default());
        app.settings.split.output_dir = Some(root.clone());
        app.settings.split.subfolder = true;
        app.settings.split.overwrite = true;
        app.splitter.add_batch_files([root.join("book.txt")]);

        app.start_batch_split(egui::Context::default());

        assert!(app.splitter.batch_queue.running);
        if let Some(cancel) = &app.worker.cancel_flag {
            cancel.store(true, Ordering::Relaxed);
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.worker.is_busy && std::time::Instant::now() < deadline {
            app.poll_worker();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!app.worker.is_busy);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn flat_batch_warning_checks_the_real_output_directory() {
        let root = temp_dir("flat-warning");
        let mut app = DemagogApp::from_parts(AppSettings::default(), BookDocument::default());
        app.settings.split.output_dir = Some(root.clone());
        app.settings.split.subfolder = false;
        app.settings.split.overwrite = true;
        app.splitter.add_batch_files([root.join("book.txt")]);

        assert_eq!(app.batch_existing_dirs(), vec![root.clone()]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn batch_warning_accounts_for_same_stem_suffix_folder() {
        let root = temp_dir("suffix-warning");
        std::fs::create_dir_all(root.join("book (2)")).unwrap();
        let mut app = DemagogApp::from_parts(AppSettings::default(), BookDocument::default());
        app.settings.split.output_dir = Some(root.clone());
        app.settings.split.subfolder = true;
        app.settings.split.overwrite = true;
        app.splitter.batch_queue.add_files([
            root.join("first").join("book.txt"),
            root.join("second").join("book.txt"),
        ]);

        assert_eq!(app.batch_existing_dirs(), vec![root.join("book (2)")]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn batch_warning_uses_mirrored_folder_path() {
        let root = temp_dir("mirror-warning");
        let input = root.join("input");
        let book = input.join("Автор").join("Цикл").join("book.txt");
        std::fs::create_dir_all(book.parent().unwrap()).unwrap();
        std::fs::write(&book, "Текст.").unwrap();
        let out = root.join("out");
        std::fs::create_dir_all(out.join("Автор").join("Цикл").join("book")).unwrap();
        let mut app = DemagogApp::from_parts(AppSettings::default(), BookDocument::default());
        app.settings.split.output_dir = Some(out.clone());
        app.settings.split.subfolder = true;
        app.settings.split.overwrite = true;
        app.splitter.add_folder_files([book], &input);

        assert_eq!(
            app.batch_existing_dirs(),
            vec![out.join("Автор").join("Цикл").join("book")]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn batch_warning_is_empty_when_overwrite_is_disabled() {
        let root = temp_dir("no-overwrite-warning");
        std::fs::create_dir_all(root.join("book")).unwrap();
        let mut app = DemagogApp::from_parts(AppSettings::default(), BookDocument::default());
        app.settings.split.output_dir = Some(root.clone());
        app.settings.split.subfolder = true;
        app.settings.split.overwrite = false;
        app.splitter.add_batch_files([root.join("book.txt")]);

        assert!(app.batch_existing_dirs().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
