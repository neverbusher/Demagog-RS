use serde::{Deserialize, Serialize};
use std::path::PathBuf;

mod error;
pub use error::{AppError, AppResult};
#[cfg(test)]
pub use error::{AppFailure, FailureKind};

mod dictionary;
pub use dictionary::ProcessorFlavor;
pub use dictionary::{
    DictionaryProfile, DictionaryPurpose, DictionaryStage, classify_dictionary, describe_dictionary,
};

pub const UI_FONT_SIZE_MIN: f32 = 12.0;
pub const UI_FONT_SIZE_MAX: f32 = 28.0;
pub const EDITOR_FONT_SIZE_MIN: f32 = 12.0;
pub const EDITOR_FONT_SIZE_MAX: f32 = 36.0;
pub const CHUNK_MAX_CHARS_MIN: usize = 150;
pub const CHUNK_MAX_CHARS_MAX: usize = 3000;
pub const SPLIT_MAX_CHARS_MIN: usize = 1_000;
pub const SPLIT_MAX_CHARS_MAX: usize = 500_000;
pub const SPLIT_MIN_CHARS_MIN: usize = 0;
pub const SPLIT_MIN_CHARS_MAX: usize = 10_000;
pub const SPLIT_START_NUMBER_MIN: usize = 1;
pub const SPLIT_START_NUMBER_MAX: usize = 999;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
    Warm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StressFormat {
    /// Знак '+' перед ударной гласной: з+амок, +Август (для TTS)
    PlusBeforeVowel,
    /// Комбинируемый знак ударения Юникода U+0301 после гласной: за́мок
    AcuteAccent,
    /// Чистый текст без '+' и внутренних заглавных, но с сохранением 'ё'
    CleanYoOnly,
}

impl StressFormat {
    // This text is part of the chunks JSON export contract.
    pub fn export_label(&self) -> &'static str {
        match self {
            Self::PlusBeforeVowel => "+ перед гласной (з+амок)",
            Self::AcuteAccent => "Ударение Юникода (за́мок) [U+0301]",
            Self::CleanYoOnly => "Без ударений — только Ё (замок)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ChunkConfig {
    pub max_chars: usize,
    pub preserve_paragraphs: bool,
}

impl Default for ChunkConfig {
    fn default() -> Self {
        Self {
            max_chars: 600,
            preserve_paragraphs: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookHeading {
    pub offset: usize,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SplitConfig {
    pub by_size: bool,
    pub max_chars: usize,
    pub by_keywords: bool,
    pub keywords: String,
    pub by_blank_lines: bool,
    pub by_all_caps: bool,
    pub by_toc: bool,
    pub min_chars: usize,
    pub remove_heading: bool,
    pub template: String,
    pub add_number: bool,
    pub start_number: usize,
    pub output_dir: Option<PathBuf>,
    pub subfolder: bool,
    pub overwrite: bool,
}

impl Default for SplitConfig {
    fn default() -> Self {
        Self {
            by_size: true,
            max_chars: 10_000,
            by_keywords: true,
            keywords: "Глава, Часть, Пролог, Эпилог".to_string(),
            by_blank_lines: false,
            by_all_caps: false,
            by_toc: false,
            min_chars: 0,
            remove_heading: false,
            template: "%Number% %FirstLine%".to_string(),
            add_number: true,
            start_number: 1,
            output_dir: None,
            subfolder: false,
            overwrite: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TextCleanupConfig {
    #[serde(default)]
    pub remove_empty_lines: bool,
    #[serde(default)]
    pub add_line_end_periods: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NormalizationStats {
    pub removed_empty_lines: usize,
    pub added_periods: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchQueueEntry {
    pub path: PathBuf,
    pub base_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchSettings {
    #[serde(default = "default_true")]
    pub export_txt: bool,
    #[serde(default = "default_true")]
    pub export_chunks: bool,
    #[serde(default = "default_true")]
    pub overwrite: bool,
    #[serde(default)]
    pub output_dir: Option<PathBuf>,
    #[serde(default)]
    pub queue: Vec<BatchQueueEntry>,
}

impl Default for BatchSettings {
    fn default() -> Self {
        Self {
            export_txt: true,
            export_chunks: true,
            overwrite: true,
            output_dir: None,
            queue: Vec::new(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ChunksExportPayload<'a> {
    pub title: &'a str,
    pub stress_format: &'a str,
    pub chunk_count: usize,
    pub chunks: &'a [String],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DictionaryKind {
    RegexStandard,
    RegexIndexed,
    DicStandard,
    DicStressConverter,
    HardE,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DictionaryTag {
    NumbersAndDates,
    YoFication,
    HomographsCap,
    CapToPlusConverter,
    PlusStressWords,
    PlusStressOrthoepy,
    HardPronunciation,
    CleanupAndTranslit,
}

impl DictionaryTag {
    /// Display order of tag groups in the sidebar.
    pub const ALL: [Self; 8] = [
        Self::NumbersAndDates,
        Self::YoFication,
        Self::HomographsCap,
        Self::CapToPlusConverter,
        Self::PlusStressWords,
        Self::PlusStressOrthoepy,
        Self::HardPronunciation,
        Self::CleanupAndTranslit,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::NumbersAndDates => "numbers-dates",
            Self::YoFication => "yo",
            Self::HomographsCap => "homographs",
            Self::CapToPlusConverter => "cap-to-plus",
            Self::PlusStressWords => "stress-words",
            Self::PlusStressOrthoepy => "orthoepy",
            Self::HardPronunciation => "hard-e",
            Self::CleanupAndTranslit => "cleanup",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "numbers-dates" => Some(Self::NumbersAndDates),
            "yo" => Some(Self::YoFication),
            "homographs" => Some(Self::HomographsCap),
            "cap-to-plus" => Some(Self::CapToPlusConverter),
            "stress-words" => Some(Self::PlusStressWords),
            "orthoepy" => Some(Self::PlusStressOrthoepy),
            "hard-e" => Some(Self::HardPronunciation),
            "cleanup" => Some(Self::CleanupAndTranslit),
            _ => None,
        }
    }

    pub fn from_legacy_label(label: &str) -> Option<Self> {
        match label {
            "ЧИСЛА И ДАТЫ" => Some(Self::NumbersAndDates),
            "Ё-ФИКАЦИЯ" => Some(Self::YoFication),
            "ОМОГРАФЫ (загл.)" => Some(Self::HomographsCap),
            "ЗАГЛАВНЫЕ -> '+'" => Some(Self::CapToPlusConverter),
            "УДАРЕНИЯ '+'" => Some(Self::PlusStressWords),
            "ОРФОЭПИЯ '+' (2.9М)" => Some(Self::PlusStressOrthoepy),
            "ТВЁРДОЕ «Э»" => Some(Self::HardPronunciation),
            "ЧИСТКА / ТРАНСЛИТ" => Some(Self::CleanupAndTranslit),
            _ => None,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Default, Deserialize)]
struct LegacyThemeSettings {
    #[serde(default)]
    theme: Option<ThemeMode>,
    #[serde(default)]
    dark_mode: Option<bool>,
    #[serde(default)]
    warm_mode: Option<bool>,
}

fn legacy_theme(dark_mode: Option<bool>, warm_mode: Option<bool>) -> Option<ThemeMode> {
    match (dark_mode, warm_mode) {
        (None, None) => None,
        (Some(true), _) => Some(ThemeMode::Dark),
        (_, Some(true)) => Some(ThemeMode::Warm),
        _ => Some(ThemeMode::Light),
    }
}

#[derive(Debug, Clone)]
pub struct DictionaryMeta {
    pub name: String,
    pub kind: DictionaryKind,
    pub tag: DictionaryTag,
    pub description: String,
    pub outputs_plus_stress: bool,
    pub enabled: bool,
    pub rule_count: usize,
    pub encoding: &'static str,
    pub warnings: Vec<String>,
    pub last_ms: Option<u128>,
    pub last_replacements: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct ReplacementEvent {
    pub dictionary_name: String,
    pub rule_summary: String,
    pub before_snippet: String,
    pub after_snippet: String,
}

#[derive(Debug, Clone)]
pub struct ProcessOutput {
    pub text: String,
    pub replacements_count: usize,
    pub events: Vec<ReplacementEvent>,
}

#[derive(Debug, Clone)]
pub struct StepReport {
    pub dictionary_name: String,
    pub kind: DictionaryKind,
    pub rule_count: usize,
    pub elapsed_ms: u128,
    pub replacements_count: usize,
}

#[derive(Debug, Clone, Default)]
pub struct PipelineReport {
    pub steps: Vec<StepReport>,
    pub total_ms: u128,
    pub total_replacements: usize,
    pub events: Vec<ReplacementEvent>,
    pub events_truncated: bool,
    pub cleanup: NormalizationStats,
}

#[derive(Debug, Clone, Default)]
pub struct BookDocument {
    pub title: String,
    pub source_path: Option<PathBuf>,
    pub raw_text: String,
    pub processed_text: String,
    pub chunks: Vec<String>,
    pub headings: Vec<BookHeading>,
}

#[derive(Debug, Clone)]
pub struct PipelineResult {
    pub raw_text: String,
    pub processed_text: String,
    pub chunks: Vec<String>,
    pub report: PipelineReport,
}

#[derive(Debug, Clone)]
pub enum PipelineProgress {
    StepStarted {
        index: usize,
        total: usize,
        name: String,
    },
    StepFinished(StepReport),
    Completed(PipelineResult),
    Cancelled,
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub ui_font_size: f32,
    pub editor_font_size: f32,
    pub theme: ThemeMode,
    pub stress_format: StressFormat,
    pub chunk_config: ChunkConfig,
    #[serde(default)]
    pub cleanup: TextCleanupConfig,
    #[serde(default)]
    pub batch: BatchSettings,
    #[serde(default)]
    pub split: SplitConfig,
    pub dic_folder: PathBuf,
    pub disabled_dictionaries: Vec<String>,
    #[serde(default = "default_true")]
    pub group_dictionaries_by_type: bool,
    #[serde(default)]
    pub collapsed_dictionary_groups: Vec<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            ui_font_size: 16.0,
            editor_font_size: 19.0,
            theme: ThemeMode::Dark,
            stress_format: StressFormat::PlusBeforeVowel,
            chunk_config: ChunkConfig::default(),
            cleanup: TextCleanupConfig::default(),
            batch: BatchSettings::default(),
            split: SplitConfig::default(),
            dic_folder: PathBuf::from("dic"),
            disabled_dictionaries: Vec::new(),
            group_dictionaries_by_type: true,
            collapsed_dictionary_groups: DictionaryTag::ALL
                .iter()
                .map(|tag| tag.key().to_string())
                .collect(),
        }
    }
}

impl AppSettings {
    pub fn theme(&self) -> ThemeMode {
        self.theme
    }

    pub fn set_theme(&mut self, theme: ThemeMode) {
        self.theme = theme;
    }

    pub(crate) fn from_json(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        let mut settings = serde_json::from_slice::<Self>(bytes)?;
        let legacy = serde_json::from_slice::<LegacyThemeSettings>(bytes).unwrap_or_default();
        if legacy.theme.is_none()
            && let Some(theme) = legacy_theme(legacy.dark_mode, legacy.warm_mode)
        {
            settings.theme = theme;
        }
        for group in &mut settings.collapsed_dictionary_groups {
            if DictionaryTag::from_key(group).is_none()
                && let Some(tag) = DictionaryTag::from_legacy_label(group)
            {
                *group = tag.key().to_string();
            }
        }
        settings.ui_font_size = settings
            .ui_font_size
            .clamp(UI_FONT_SIZE_MIN, UI_FONT_SIZE_MAX);
        settings.editor_font_size = settings
            .editor_font_size
            .clamp(EDITOR_FONT_SIZE_MIN, EDITOR_FONT_SIZE_MAX);
        settings.chunk_config.max_chars = settings
            .chunk_config
            .max_chars
            .clamp(CHUNK_MAX_CHARS_MIN, CHUNK_MAX_CHARS_MAX);
        settings.split.max_chars = settings
            .split
            .max_chars
            .clamp(SPLIT_MAX_CHARS_MIN, SPLIT_MAX_CHARS_MAX);
        settings.split.min_chars = settings
            .split
            .min_chars
            .clamp(SPLIT_MIN_CHARS_MIN, SPLIT_MIN_CHARS_MAX)
            .min(settings.split.max_chars);
        settings.split.start_number = settings
            .split
            .start_number
            .clamp(SPLIT_START_NUMBER_MIN, SPLIT_START_NUMBER_MAX);
        Ok(settings)
    }

    pub fn is_dic_enabled(&self, name: &str) -> bool {
        !self.disabled_dictionaries.iter().any(|d| d == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_groups_start_collapsed_with_stable_keys_on_a_fresh_install() {
        let settings = AppSettings::default();

        assert_eq!(
            settings.collapsed_dictionary_groups,
            vec![
                "numbers-dates",
                "yo",
                "homographs",
                "cap-to-plus",
                "stress-words",
                "orthoepy",
                "hard-e",
                "cleanup",
            ]
        );
    }

    #[test]
    fn dictionary_tag_keys_and_legacy_labels_are_stable() {
        let cases = [
            (
                DictionaryTag::NumbersAndDates,
                "numbers-dates",
                "ЧИСЛА И ДАТЫ",
            ),
            (DictionaryTag::YoFication, "yo", "Ё-ФИКАЦИЯ"),
            (
                DictionaryTag::HomographsCap,
                "homographs",
                "ОМОГРАФЫ (загл.)",
            ),
            (
                DictionaryTag::CapToPlusConverter,
                "cap-to-plus",
                "ЗАГЛАВНЫЕ -> '+'",
            ),
            (
                DictionaryTag::PlusStressWords,
                "stress-words",
                "УДАРЕНИЯ '+'",
            ),
            (
                DictionaryTag::PlusStressOrthoepy,
                "orthoepy",
                "ОРФОЭПИЯ '+' (2.9М)",
            ),
            (DictionaryTag::HardPronunciation, "hard-e", "ТВЁРДОЕ «Э»"),
            (
                DictionaryTag::CleanupAndTranslit,
                "cleanup",
                "ЧИСТКА / ТРАНСЛИТ",
            ),
        ];

        for (tag, expected_key, legacy_label) in cases {
            assert_eq!(tag.key(), expected_key, "{tag:?}");
            assert_eq!(DictionaryTag::from_key(expected_key), Some(tag), "{tag:?}");
            assert_eq!(
                DictionaryTag::from_legacy_label(legacy_label),
                Some(tag),
                "{tag:?}"
            );
            assert_eq!(DictionaryTag::from_legacy_label(expected_key), None);
        }
        assert_eq!(DictionaryTag::from_key("unknown"), None);
        assert_eq!(DictionaryTag::from_legacy_label("НЕИЗВЕСТНО"), None);
    }

    #[test]
    fn collapsed_dictionary_groups_migrate_legacy_labels() {
        let mut value =
            serde_json::to_value(AppSettings::default()).expect("serialize default settings");
        value["collapsed_dictionary_groups"] = serde_json::json!([
            "ЧИСЛА И ДАТЫ",
            "Ё-ФИКАЦИЯ",
            "ОМОГРАФЫ (загл.)",
            "ЗАГЛАВНЫЕ -> '+'",
            "УДАРЕНИЯ '+'",
            "ОРФОЭПИЯ '+' (2.9М)",
            "ТВЁРДОЕ «Э»",
            "ЧИСТКА / ТРАНСЛИТ",
        ]);

        let loaded = AppSettings::from_json(&serde_json::to_vec(&value).expect("legacy JSON"))
            .expect("load legacy dictionary groups");

        assert_eq!(
            loaded.collapsed_dictionary_groups,
            vec![
                "numbers-dates",
                "yo",
                "homographs",
                "cap-to-plus",
                "stress-words",
                "orthoepy",
                "hard-e",
                "cleanup",
            ]
        );
    }

    #[test]
    fn collapsed_dictionary_groups_preserve_known_keys_and_unknown_strings() {
        let mut value =
            serde_json::to_value(AppSettings::default()).expect("serialize default settings");
        value["collapsed_dictionary_groups"] = serde_json::json!([
            "numbers-dates",
            "plugin:group",
            "ЧИСЛА И ДАТЫ ",
            " ё-фикация",
            "",
        ]);

        let loaded = AppSettings::from_json(&serde_json::to_vec(&value).expect("custom JSON"))
            .expect("load custom dictionary groups");

        assert_eq!(
            loaded.collapsed_dictionary_groups,
            vec![
                "numbers-dates",
                "plugin:group",
                "ЧИСЛА И ДАТЫ ",
                " ё-фикация",
                "",
            ]
        );
    }

    #[test]
    fn stress_format_export_labels_match_the_chunks_json_contract() {
        let cases = [
            (StressFormat::PlusBeforeVowel, "+ перед гласной (з+амок)"),
            (
                StressFormat::AcuteAccent,
                "Ударение Юникода (за́мок) [U+0301]",
            ),
            (StressFormat::CleanYoOnly, "Без ударений — только Ё (замок)"),
        ];

        for (format, expected) in cases {
            assert_eq!(format.export_label(), expected, "{format:?}");
        }
    }

    #[test]
    fn theme_roundtrip() {
        let mut settings = AppSettings::default();
        assert_eq!(settings.theme(), ThemeMode::Dark);
        settings.set_theme(ThemeMode::Light);
        assert_eq!(settings.theme(), ThemeMode::Light);
        settings.set_theme(ThemeMode::Warm);
        assert_eq!(settings.theme(), ThemeMode::Warm);
    }

    #[test]
    fn legacy_theme_flags_are_migrated() {
        assert_eq!(legacy_theme(Some(true), Some(true)), Some(ThemeMode::Dark));
        assert_eq!(legacy_theme(Some(false), Some(true)), Some(ThemeMode::Warm));
        assert_eq!(
            legacy_theme(Some(false), Some(false)),
            Some(ThemeMode::Light)
        );
        assert_eq!(legacy_theme(None, None), None);
    }

    #[test]
    fn theme_is_serialized_as_a_single_field() {
        let mut settings = AppSettings::default();
        settings.set_theme(ThemeMode::Warm);

        let value = serde_json::to_value(&settings).expect("serialize settings");
        assert_eq!(value["theme"], "Warm");
        assert!(value.get("dark_mode").is_none());
        assert!(value.get("warm_mode").is_none());

        let parsed: AppSettings = serde_json::from_value(value).expect("deserialize settings");
        assert_eq!(parsed.theme(), ThemeMode::Warm);
    }

    #[test]
    fn loads_legacy_theme_flags_from_json() {
        let mut value =
            serde_json::to_value(AppSettings::default()).expect("serialize default settings");
        value["dark_mode"] = serde_json::json!(false);
        value["warm_mode"] = serde_json::json!(true);
        value
            .as_object_mut()
            .expect("settings object")
            .remove("theme");

        let loaded = AppSettings::from_json(&serde_json::to_vec(&value).expect("legacy JSON"))
            .expect("load legacy settings");

        assert_eq!(loaded.theme(), ThemeMode::Warm);
    }

    #[test]
    fn explicit_theme_wins_over_stale_legacy_flags() {
        let mut value =
            serde_json::to_value(AppSettings::default()).expect("serialize default settings");
        value["theme"] = serde_json::json!("Light");
        value["dark_mode"] = serde_json::json!(true);
        value["warm_mode"] = serde_json::json!(true);

        let loaded = AppSettings::from_json(&serde_json::to_vec(&value).expect("mixed JSON"))
            .expect("load mixed settings");

        assert_eq!(loaded.theme(), ThemeMode::Light);
    }

    #[test]
    fn cleanup_defaults_to_off_when_absent_from_json() {
        let mut value =
            serde_json::to_value(AppSettings::default()).expect("serialize default settings");
        value
            .as_object_mut()
            .expect("settings object")
            .remove("cleanup");

        let loaded = AppSettings::from_json(&serde_json::to_vec(&value).expect("legacy JSON"))
            .expect("load settings without cleanup");

        assert_eq!(loaded.cleanup, TextCleanupConfig::default());
        assert!(!loaded.cleanup.remove_empty_lines);
        assert!(!loaded.cleanup.add_line_end_periods);
    }

    #[test]
    fn cleanup_flags_roundtrip_through_json() {
        let settings = AppSettings {
            cleanup: TextCleanupConfig {
                remove_empty_lines: true,
                add_line_end_periods: true,
            },
            ..Default::default()
        };

        let value = serde_json::to_value(&settings).expect("serialize settings");
        let parsed: AppSettings = serde_json::from_value(value).expect("deserialize settings");

        assert_eq!(parsed.cleanup, settings.cleanup);
    }

    #[test]
    fn cleanup_partial_json_keeps_missing_flag_off() {
        let mut value =
            serde_json::to_value(AppSettings::default()).expect("serialize default settings");
        value["cleanup"] = serde_json::json!({ "remove_empty_lines": true });

        let loaded = AppSettings::from_json(&serde_json::to_vec(&value).expect("partial JSON"))
            .expect("load partial cleanup settings");

        assert!(loaded.cleanup.remove_empty_lines);
        assert!(!loaded.cleanup.add_line_end_periods);
    }

    #[test]
    fn batch_settings_default_when_absent_from_json() {
        let mut value =
            serde_json::to_value(AppSettings::default()).expect("serialize default settings");
        value
            .as_object_mut()
            .expect("settings object")
            .remove("batch");

        let loaded = AppSettings::from_json(&serde_json::to_vec(&value).expect("legacy JSON"))
            .expect("load settings without batch");

        assert_eq!(loaded.batch, BatchSettings::default());
        assert!(loaded.batch.export_txt);
        assert!(loaded.batch.export_chunks);
        assert!(loaded.batch.overwrite);
        assert!(loaded.batch.output_dir.is_none());
        assert!(loaded.batch.queue.is_empty());
    }

    #[test]
    fn batch_settings_roundtrip_with_queue() {
        let settings = AppSettings {
            batch: BatchSettings {
                export_txt: false,
                export_chunks: true,
                overwrite: false,
                output_dir: Some(PathBuf::from("results")),
                queue: vec![BatchQueueEntry {
                    path: PathBuf::from("books/sub/book.fb2"),
                    base_dir: PathBuf::from("books"),
                }],
            },
            ..Default::default()
        };

        let value = serde_json::to_value(&settings).expect("serialize settings");
        let parsed: AppSettings = serde_json::from_value(value).expect("deserialize settings");

        assert_eq!(parsed.batch, settings.batch);
    }

    #[test]
    fn batch_settings_partial_json_keeps_other_defaults() {
        let mut value =
            serde_json::to_value(AppSettings::default()).expect("serialize default settings");
        value["batch"] = serde_json::json!({ "export_txt": false });

        let loaded = AppSettings::from_json(&serde_json::to_vec(&value).expect("partial JSON"))
            .expect("load partial batch settings");

        assert!(!loaded.batch.export_txt);
        assert!(loaded.batch.export_chunks);
        assert!(loaded.batch.overwrite);
        assert!(loaded.batch.queue.is_empty());
    }

    #[test]
    fn split_config_roundtrips_and_defaults_when_missing() {
        let mut settings = AppSettings::default();
        settings.split.by_toc = true;
        settings.split.max_chars = 1234;
        let json = serde_json::to_string(&settings).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.split, settings.split);

        let mut value: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&AppSettings::default()).unwrap()).unwrap();
        value.as_object_mut().unwrap().remove("split");
        let restored: AppSettings = serde_json::from_value(value).unwrap();
        assert_eq!(restored.split, SplitConfig::default());
    }

    #[test]
    fn split_config_values_are_clamped_on_load() {
        let mut settings = AppSettings::default();
        settings.split.max_chars = 0;
        settings.split.start_number = 0;
        settings.split.min_chars = 200_000;
        let json = serde_json::to_string(&settings).unwrap();
        let restored = AppSettings::from_json(json.as_bytes()).unwrap();
        assert_eq!(restored.split.max_chars, SPLIT_MAX_CHARS_MIN);
        assert_eq!(restored.split.start_number, SPLIT_START_NUMBER_MIN);
        assert_eq!(restored.split.min_chars, SPLIT_MAX_CHARS_MIN);

        settings.split.max_chars = SPLIT_MAX_CHARS_MAX;
        settings.split.min_chars = 200_000;
        let json = serde_json::to_string(&settings).unwrap();
        let restored = AppSettings::from_json(json.as_bytes()).unwrap();
        assert_eq!(restored.split.min_chars, SPLIT_MIN_CHARS_MAX);
    }

    #[test]
    fn chunk_config_max_chars_is_clamped_on_load() {
        let mut settings = AppSettings::default();

        settings.chunk_config.max_chars = 0;
        let json = serde_json::to_string(&settings).unwrap();
        let restored = AppSettings::from_json(json.as_bytes()).unwrap();
        assert_eq!(restored.chunk_config.max_chars, CHUNK_MAX_CHARS_MIN);

        settings.chunk_config.max_chars = usize::MAX;
        let json = serde_json::to_string(&settings).unwrap();
        let restored = AppSettings::from_json(json.as_bytes()).unwrap();
        assert_eq!(restored.chunk_config.max_chars, CHUNK_MAX_CHARS_MAX);
    }

    #[test]
    fn split_config_start_number_is_clamped_to_ui_range_on_load() {
        let mut settings = AppSettings::default();
        settings.split.start_number = usize::MAX;
        let json = serde_json::to_string(&settings).unwrap();

        let restored = AppSettings::from_json(json.as_bytes()).unwrap();

        assert_eq!(restored.split.start_number, SPLIT_START_NUMBER_MAX);
    }

    #[test]
    fn describes_imported_dictionaries() {
        let (tag, description, plus) =
            describe_dictionary("33_eyo_safe_дополнения.dic", "осужденная=осуждённая");
        assert_eq!(tag, DictionaryTag::YoFication);
        assert!(!plus);
        assert!(description.contains("eyo"));

        let (tag, description, plus) = describe_dictionary("76_ruvoice_фразы.dic", "гм=гмм");
        assert_eq!(tag, DictionaryTag::PlusStressWords);
        assert!(plus);
        assert!(description.contains("Контекстные"));

        let (tag, description, plus) =
            describe_dictionary("77_ruvoice_имена.dic", "апплеты=аппл+еты");
        assert_eq!(tag, DictionaryTag::PlusStressWords);
        assert!(plus);
        assert!(description.contains("Имена"));

        let (tag, description, plus) = describe_dictionary("96_Твёрдое Э(hard-e).dic", "тест=тэст");
        assert_eq!(tag, DictionaryTag::HardPronunciation);
        assert!(!plus);
        assert!(description.contains("э"));
    }

    #[test]
    fn partial_settings_json_keeps_defaults_for_missing_fields() {
        let json = br#"{"chunk_config":{"max_chars":600}}"#;

        let settings = AppSettings::from_json(json).expect("partial settings must load");

        assert_eq!(settings.chunk_config.max_chars, 600);
        assert!(!settings.chunk_config.preserve_paragraphs);
        assert_eq!(settings.ui_font_size, AppSettings::default().ui_font_size);
        assert_eq!(settings.dic_folder, AppSettings::default().dic_folder);
    }
}
