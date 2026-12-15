use crate::fonts::default_font_directories;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Watches system and custom font directories via inotify and emits a debounced
/// notification whenever font files are added, removed, or modified.
pub struct FontWatcher {
    watcher: Arc<Mutex<Option<RecommendedWatcher>>>,
    watched_dirs: Arc<Mutex<Vec<PathBuf>>>,
}

impl FontWatcher {
    pub fn start(custom_dirs: &[PathBuf]) -> (Self, Receiver<()>) {
        let (raw_tx, raw_rx) = mpsc::channel::<()>();
        let (debounced_tx, debounced_rx) = mpsc::channel::<()>();

        // Debouncer thread: coalesce bursts of file events (e.g. installing a font family)
        thread::spawn(move || {
            let debounce = Duration::from_millis(600);
            while raw_rx.recv().is_ok() {
                let mut deadline = Instant::now() + debounce;
                loop {
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    match raw_rx.recv_timeout(deadline - now) {
                        Ok(()) => deadline = Instant::now() + debounce,
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                }
                if debounced_tx.send(()).is_err() {
                    return;
                }
            }
        });

        let watcher = create_watcher(raw_tx);
        let fw = Self {
            watcher: Arc::new(Mutex::new(watcher)),
            watched_dirs: Arc::new(Mutex::new(Vec::new())),
        };
        fw.update_dirs(custom_dirs);
        (fw, debounced_rx)
    }

    pub fn update_dirs(&self, custom_dirs: &[PathBuf]) {
        let mut desired: Vec<PathBuf> = default_font_directories()
            .into_iter()
            .chain(custom_dirs.iter().cloned())
            .filter(|d| d.exists())
            .collect();
        desired.sort();
        desired.dedup();

        let Ok(mut w_guard) = self.watcher.lock() else {
            return;
        };
        let Some(watcher) = w_guard.as_mut() else {
            return;
        };
        let Ok(mut current) = self.watched_dirs.lock() else {
            return;
        };

        for old in current.iter() {
            if !desired.contains(old) {
                let _ = watcher.unwatch(old);
            }
        }
        for dir in &desired {
            if !current.contains(dir) {
                let _ = watcher.watch(dir, RecursiveMode::Recursive);
            }
        }
        *current = desired;
    }
}

fn create_watcher(tx: Sender<()>) -> Option<RecommendedWatcher> {
    notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
        let Ok(ev) = res else {
            return;
        };
        let relevant_kind = matches!(
            ev.kind,
            EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
        );
        if !relevant_kind {
            return;
        }
        let has_font = ev.paths.iter().any(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .map(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "ttf" | "otf" | "ttc" | "otc"
                    )
                })
                .unwrap_or(false)
                || p.is_dir()
        });
        if has_font {
            let _ = tx.send(());
        }
    })
    .ok()
}
