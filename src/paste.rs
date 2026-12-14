use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::config::{AdvancedSettings, FormatOptions};
use crate::format::format_text;
use crate::state::{ClipboardSnapshot, FormatMode};
use crate::win32::{clipboard, input_sim};

#[derive(Debug, Clone)]
pub struct PastePayload {
    pub text: String,
    pub original: Option<ClipboardSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteSeparator {
    Tab,
    Enter,
}

#[derive(Debug, Clone)]
pub enum PasteJob {
    Selected {
        items: Vec<PastePayload>,
        format_mode: FormatMode,
        format_options: FormatOptions,
        advanced: AdvancedSettings,
    },
    WithSeparator {
        items: Vec<PastePayload>,
        separator: PasteSeparator,
        format_mode: FormatMode,
        format_options: FormatOptions,
        advanced: AdvancedSettings,
    },
    BeforeLatest {
        before_latest: String,
        latest: String,
        format_latest: bool,
        format_options: FormatOptions,
        advanced: AdvancedSettings,
    },
}

struct ProcessingGuard(Arc<AtomicBool>);

impl ProcessingGuard {
    fn acquire(flag: &Arc<AtomicBool>) -> Self {
        flag.store(true, Ordering::SeqCst);
        Self(Arc::clone(flag))
    }
}

impl Drop for ProcessingGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[derive(Clone)]
pub struct PasteWorker {
    tx: mpsc::Sender<PasteJob>,
}

impl PasteWorker {
    pub fn spawn(is_processing: Arc<AtomicBool>) -> Self {
        let (tx, rx) = mpsc::channel::<PasteJob>();
        thread::Builder::new()
            .name("paste-worker".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    execute_job(job, &is_processing);
                }
            })
            .expect("Failed to spawn paste worker thread");
        Self { tx }
    }

    pub fn submit(&self, job: PasteJob) {
        let _ = self.tx.send(job);
    }
}

fn execute_job(job: PasteJob, is_processing: &Arc<AtomicBool>) {
    // Allow focus to settle back into the target window if Clipboard Manager just closed.
    thread::sleep(Duration::from_millis(25));

    match job {
        PasteJob::Selected {
            items,
            format_mode,
            format_options,
            advanced,
        } => {
            if items.is_empty() {
                return;
            }
            if format_mode == FormatMode::Original {
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        send_separator(PasteSeparator::Enter, &advanced);
                    }
                    paste_single(
                        item,
                        FormatMode::Original,
                        &format_options,
                        &advanced,
                        is_processing,
                    );
                }
            } else {
                let merged = items
                    .iter()
                    .map(|i| i.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\r\n");
                let payload = PastePayload {
                    text: merged,
                    original: None,
                };
                paste_single(
                    &payload,
                    format_mode,
                    &format_options,
                    &advanced,
                    is_processing,
                );
            }
        }
        PasteJob::WithSeparator {
            items,
            separator,
            format_mode,
            format_options,
            advanced,
        } => {
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    send_separator(separator, &advanced);
                }
                paste_single(item, format_mode, &format_options, &advanced, is_processing);
            }
        }
        PasteJob::BeforeLatest {
            before_latest,
            latest,
            format_latest,
            format_options,
            advanced,
        } => {
            let rhs = if format_latest {
                format_text(&latest, &format_options)
            } else {
                latest
            };
            let payload = PastePayload {
                text: format!("{before_latest}_{rhs}"),
                original: None,
            };
            paste_single(
                &payload,
                FormatMode::Plain,
                &format_options,
                &advanced,
                is_processing,
            );
        }
    }
}

fn send_separator(separator: PasteSeparator, advanced: &AdvancedSettings) {
    match separator {
        PasteSeparator::Tab => {
            for _ in 0..advanced.tab_count {
                input_sim::send_tab();
                if advanced.tab_delay > 0 {
                    thread::sleep(Duration::from_millis(advanced.tab_delay));
                }
            }
        }
        PasteSeparator::Enter => {
            for _ in 0..advanced.enter_count {
                input_sim::send_enter();
                if advanced.enter_delay > 0 {
                    thread::sleep(Duration::from_millis(advanced.enter_delay));
                }
            }
        }
    }
}

fn paste_single(
    payload: &PastePayload,
    format_mode: FormatMode,
    format_options: &FormatOptions,
    advanced: &AdvancedSettings,
    is_processing: &Arc<AtomicBool>,
) {
    let _guard = ProcessingGuard::acquire(is_processing);
    let backup = clipboard::capture_snapshot();

    let set_result = match format_mode {
        FormatMode::Original => {
            if let Some(snapshot) = &payload.original {
                clipboard::restore_snapshot(snapshot)
            } else {
                clipboard::set_clipboard_text(&payload.text)
            }
        }
        FormatMode::Formatted => {
            let formatted = format_text(&payload.text, format_options);
            clipboard::set_clipboard_text(&formatted)
        }
        FormatMode::Plain => clipboard::set_clipboard_text(&payload.text),
    };

    if set_result.is_ok() {
        thread::sleep(Duration::from_millis(15));
        input_sim::send_ctrl_v();
        if advanced.paste_delay > 0 {
            thread::sleep(Duration::from_millis(advanced.paste_delay));
        }
    }

    if let Some(snapshot) = backup {
        let _ = clipboard::restore_snapshot(&snapshot);
    }
    clipboard::sync_last_sequence();
    if advanced.restore_delay > 0 {
        thread::sleep(Duration::from_millis(advanced.restore_delay));
    }
    clipboard::sync_last_sequence();
}
