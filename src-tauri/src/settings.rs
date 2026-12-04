use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::Context;

use crate::models::AppSettings;
use crate::sampler::clamp_interval_ms;

/// Persists user settings as JSON inside the Tauri app data directory.
#[derive(Debug)]
pub struct SettingsStore {
    path: PathBuf,
    current: Mutex<AppSettings>,
}

impl SettingsStore {
    /// Loads `settings.json` from `path`, falling back to defaults plus an optional non-fatal warning.
    pub fn load_or_default(path: PathBuf) -> (Self, Option<String>) {
        match fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<AppSettings>(&raw) {
                Ok(mut parsed) => {
                    parsed.sample_interval_ms = clamp_interval_ms(parsed.sample_interval_ms);
                    (
                        Self {
                            path,
                            current: Mutex::new(parsed),
                        },
                        None,
                    )
                }
                Err(err) => {
                    tracing::warn!(error = %err, path = %path.display(), "invalid settings.json; using defaults");
                    (
                        Self {
                            path,
                            current: Mutex::new(AppSettings::default()),
                        },
                        Some(format!(
                            "Could not parse settings.json ({err}); using defaults."
                        )),
                    )
                }
            },
            Err(err) if err.kind() == ErrorKind::NotFound => (
                Self {
                    path,
                    current: Mutex::new(AppSettings::default()),
                },
                None,
            ),
            Err(err) => {
                tracing::warn!(error = %err, path = %path.display(), "failed to read settings.json; using defaults");
                (
                    Self {
                        path,
                        current: Mutex::new(AppSettings::default()),
                    },
                    Some(format!(
                        "Could not read settings.json ({err}); using defaults."
                    )),
                )
            }
        }
    }

    /// Returns a copy of the active `AppSettings`.
    pub fn get(&self) -> anyhow::Result<AppSettings> {
        let guard = self
            .current
            .lock()
            .map_err(|_| anyhow::anyhow!("settings mutex poisoned"))?;
        Ok(guard.clone())
    }

    /// Normalizes, persists, and stores updated `AppSettings`.
    pub fn update(&self, mut next: AppSettings) -> anyhow::Result<AppSettings> {
        next.sample_interval_ms = clamp_interval_ms(next.sample_interval_ms);

        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).with_context(|| {
                format!("failed to create settings directory {}", parent.display())
            })?;
        }

        let json = serde_json::to_string_pretty(&next).context("serialize settings")?;
        fs::write(&self.path, json)
            .with_context(|| format!("failed to write settings to {}", self.path.display()))?;

        let mut guard = self
            .current
            .lock()
            .map_err(|_| anyhow::anyhow!("settings mutex poisoned"))?;
        *guard = next.clone();
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ThemePreference;

    #[test]
    fn loads_defaults_persists_and_clamps_settings() {
        let dir = std::env::temp_dir().join(format!("fluxus_settings_{}", std::process::id()));
        let path = dir.join("settings.json");

        let (store, warn) = SettingsStore::load_or_default(path.clone());
        assert!(warn.is_none());
        assert_eq!(store.get().expect("get defaults"), AppSettings::default());

        let saved = store
            .update(AppSettings {
                sample_interval_ms: 50,
                theme: ThemePreference::Dark,
                apps_banner_dismissed: true,
            })
            .expect("update settings");
        assert_eq!(saved.sample_interval_ms, 250);
        assert_eq!(saved.theme, ThemePreference::Dark);

        let (reloaded, warn2) = SettingsStore::load_or_default(path);
        assert!(warn2.is_none());
        assert_eq!(reloaded.get().expect("reloaded"), saved);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_settings_file_falls_back_with_warning() {
        let dir = std::env::temp_dir().join(format!("fluxus_settings_bad_{}", std::process::id()));
        fs::create_dir_all(&dir).expect("create dir");
        let path = dir.join("settings.json");
        fs::write(&path, "{not valid json").expect("write corrupt settings");

        let (store, warn) = SettingsStore::load_or_default(path);
        assert!(warn.is_some());
        assert_eq!(store.get().expect("defaults"), AppSettings::default());

        let _ = fs::remove_dir_all(&dir);
    }
}
