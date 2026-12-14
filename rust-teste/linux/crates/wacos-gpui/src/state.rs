//! Shared mutable settings synchronized across WacOS GPUI windows (Desktop, Settings, Finder).

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use wacos_core::settings::Settings;

#[derive(Clone)]
pub struct SharedSettings {
    inner: Arc<Mutex<Settings>>,
    revision: Arc<AtomicU64>,
    config_path: Arc<Option<PathBuf>>,
}

impl SharedSettings {
    pub fn new(settings: Settings, config_path: Option<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(settings)),
            revision: Arc::new(AtomicU64::new(1)),
            config_path: Arc::new(config_path),
        }
    }

    pub fn snapshot(&self) -> Settings {
        self.inner.lock().unwrap().clone()
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    /// Mutate settings in place, bump revision, and persist to disk when configured.
    pub fn update<R>(&self, f: impl FnOnce(&mut Settings) -> R) -> Result<R, String> {
        let mut guard = self.inner.lock().unwrap();
        let out = f(&mut guard);
        self.revision.fetch_add(1, Ordering::Relaxed);
        if let Some(path) = self.config_path.as_ref() {
            guard.save(path)?;
        }
        Ok(out)
    }
}
