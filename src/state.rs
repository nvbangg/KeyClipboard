use std::path::{Path, PathBuf};

use crate::config::AppConfig;

/// Raw snapshot of all HGLOBAL clipboard formats captured from Windows clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardSnapshot {
    pub formats: Vec<(u32, Vec<u8>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryItem {
    pub text: String,
    pub original: Option<ClipboardSnapshot>,
    pub pinned: bool,
}

impl HistoryItem {
    pub fn plain(text: String) -> Self {
        Self {
            text,
            original: None,
            pinned: false,
        }
    }

    pub fn captured(text: String, original: Option<ClipboardSnapshot>) -> Self {
        Self {
            text,
            original,
            pinned: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabKind {
    History,
    Saved,
}

impl TabKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::History => "History",
            Self::Saved => "Saved",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatMode {
    Plain,
    Formatted,
    Original,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinState {
    None,
    Pinned,
    Unpinned,
    Mixed,
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub data_dir: PathBuf,
    pub config: AppConfig,
    pub history: Vec<HistoryItem>,
    pub saved: Vec<String>,
}

impl AppState {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            config: AppConfig::default(),
            history: Vec::new(),
            saved: Vec::new(),
        }
    }

    pub fn settings_path(&self) -> PathBuf {
        self.data_dir.join("settings.ini")
    }

    pub fn saved_path(&self) -> PathBuf {
        self.data_dir.join("saved.ini")
    }

    pub fn tab_len(&self, tab: TabKind) -> usize {
        match tab {
            TabKind::History => self.history.len(),
            TabKind::Saved => self.saved.len(),
        }
    }

    pub fn item_text(&self, tab: TabKind, index: usize) -> Option<&str> {
        match tab {
            TabKind::History => self.history.get(index).map(|i| i.text.as_str()),
            TabKind::Saved => self.saved.get(index).map(String::as_str),
        }
    }

    pub fn resolve_data_dir() -> PathBuf {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."))
            .join("data")
    }
}
