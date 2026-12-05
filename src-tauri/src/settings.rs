use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Context;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::models::{
    APPS_LIMITATIONS_BANNER_ID, CURRENT_SETTINGS_VERSION, FieldAdjustment, Settings, SettingsPatch,
    UpdateSettingsResult,
};
use crate::sampler::{MAX_INTERVAL_MS, MIN_INTERVAL_MS, clamp_interval_ms};

const ZONEINFO_DIR: &str = "/usr/share/zoneinfo";
/// Maximum number of configured data caps kept in settings.
pub const MAX_DATA_CAPS: usize = 20;
/// Maximum number of configured rate alert rules kept in settings.
pub const MAX_ALERT_RULES: usize = 20;
static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Non-fatal warning generated while loading or migrating `settings.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsLoadWarning {
    /// Machine-readable warning code (for example, `"SETTINGS_CORRUPT"`).
    pub code: String,
    /// Human-readable description surfaced via `"fluxus://warning"`.
    pub message: String,
}

/// Persists versioned, validated user settings as JSON inside the Tauri app config directory.
#[derive(Debug)]
pub struct SettingsStore {
    path: PathBuf,
    current: RwLock<Settings>,
}

impl SettingsStore {
    /// Loads `settings.json` from `path`, falling back per-field or replacing corrupt files with defaults.
    pub fn load_or_default(path: PathBuf) -> (Self, Vec<SettingsLoadWarning>) {
        Self::load_or_migrate(path, None)
    }

    /// Loads `settings.json` from `config_path`, migrating `legacy_path` on first run if present.
    pub fn load_or_migrate(
        config_path: PathBuf,
        legacy_path: Option<&Path>,
    ) -> (Self, Vec<SettingsLoadWarning>) {
        let mut warnings = Vec::new();

        if !config_path.exists()
            && let Some(old_path) = legacy_path
            && old_path.exists()
        {
            match migrate_legacy_file(old_path, &config_path, &mut warnings) {
                Ok(migrated) => {
                    return (
                        Self {
                            path: config_path,
                            current: RwLock::new(migrated),
                        },
                        warnings,
                    );
                }
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        old_path = %old_path.display(),
                        new_path = %config_path.display(),
                        "failed to migrate legacy settings.json; continuing with defaults"
                    );
                    warnings.push(SettingsLoadWarning {
                        code: "SETTINGS_MIGRATION_FAILED".to_string(),
                        message: format!(
                            "Could not migrate previous settings ({err}); using defaults."
                        ),
                    });
                }
            }
        }

        let settings = match fs::read_to_string(&config_path) {
            Ok(raw) => parse_settings_str(&raw, &config_path, &mut warnings),
            Err(err) if err.kind() == ErrorKind::NotFound => Settings::default(),
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    path = %config_path.display(),
                    "failed to read settings.json; using defaults"
                );
                warnings.push(SettingsLoadWarning {
                    code: "SETTINGS_FALLBACK".to_string(),
                    message: format!("Could not read settings.json ({err}); using defaults."),
                });
                Settings::default()
            }
        };

        (
            Self {
                path: config_path,
                current: RwLock::new(settings),
            },
            warnings,
        )
    }

    /// Returns the filesystem path of `settings.json`.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns a copy of the active [`Settings`].
    pub fn get(&self) -> anyhow::Result<Settings> {
        let guard = self
            .current
            .read()
            .map_err(|_| anyhow::anyhow!("settings rwlock poisoned"))?;
        Ok(guard.clone())
    }

    /// Applies a partial [`SettingsPatch`], validates/clamps fields without silent rejection,
    /// persists atomically, and returns both the updated [`Settings`] and any adjusted fields.
    pub fn update_patch(&self, patch: SettingsPatch) -> anyhow::Result<UpdateSettingsResult> {
        let mut guard = self
            .current
            .write()
            .map_err(|_| anyhow::anyhow!("settings rwlock poisoned"))?;

        let mut next = guard.clone();
        next.version = CURRENT_SETTINGS_VERSION;

        if let Some(interval) = patch.sample_interval_ms {
            next.sample_interval_ms = interval;
        }
        if let Some(theme) = patch.theme {
            next.theme = theme;
        }
        if let Some(exclude_loopback) = patch.exclude_loopback {
            next.exclude_loopback = exclude_loopback;
        }
        if let Some(retention_days) = patch.retention_days {
            next.retention_days = retention_days;
        }
        if let Some(timezone) = patch.timezone {
            next.timezone = timezone;
        }
        if let Some(close_to_tray) = patch.close_to_tray {
            next.close_to_tray = close_to_tray;
        }
        if let Some(start_minimized) = patch.start_minimized {
            next.start_minimized = start_minimized;
        }
        if let Some(autostart) = patch.autostart {
            next.autostart = autostart;
        }
        if let Some(notifications_enabled) = patch.notifications_enabled {
            next.notifications_enabled = notifications_enabled;
        }
        if let Some(dismissed_banners) = patch.dismissed_banners {
            next.dismissed_banners = dismissed_banners;
        }
        if let Some(billing_cycle_day) = patch.billing_cycle_day {
            next.billing_cycle_day = billing_cycle_day;
        }
        if let Some(week_start) = patch.week_start {
            next.week_start = week_start;
        }
        if let Some(data_caps) = patch.data_caps {
            next.data_caps = data_caps;
        }
        if let Some(alert_rules) = patch.alert_rules {
            next.alert_rules = alert_rules;
        }
        if let Some(reverse_dns_enabled) = patch.reverse_dns_enabled {
            next.reverse_dns_enabled = reverse_dns_enabled;
        }

        let adjusted = validate_and_normalize(&mut next);
        write_settings_atomic(&self.path, &next)?;
        *guard = next.clone();

        Ok(UpdateSettingsResult {
            settings: next,
            adjusted,
        })
    }

    /// Resets all settings to [`Settings::default()`] and persists atomically.
    pub fn reset(&self) -> anyhow::Result<Settings> {
        let mut guard = self
            .current
            .write()
            .map_err(|_| anyhow::anyhow!("settings rwlock poisoned"))?;

        let defaults = Settings::default();
        write_settings_atomic(&self.path, &defaults)?;
        *guard = defaults.clone();
        Ok(defaults)
    }
}

fn migrate_legacy_file(
    old_path: &Path,
    config_path: &Path,
    warnings: &mut Vec<SettingsLoadWarning>,
) -> anyhow::Result<Settings> {
    let raw = fs::read_to_string(old_path)
        .with_context(|| format!("failed to read legacy settings at {}", old_path.display()))?;

    let value: Value = match serde_json::from_str::<Value>(&raw) {
        Ok(v) if v.is_object() => v,
        Ok(_) | Err(_) => {
            quarantine_corrupt_file(old_path);
            let defaults = Settings::default();
            write_settings_atomic(config_path, &defaults)?;
            warnings.push(SettingsLoadWarning {
                code: "SETTINGS_CORRUPT".to_string(),
                message: "Previous settings.json was corrupt and moved to settings.json.bad; using defaults.".to_string(),
            });
            return Ok(defaults);
        }
    };

    let map = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("legacy settings root was not a JSON object after check"))?;

    let mut migrated = Settings::default();
    let mut fallbacks = Vec::new();

    parse_field(
        map,
        "sampleIntervalMs",
        &mut migrated.sample_interval_ms,
        &mut fallbacks,
    );
    parse_field(map, "theme", &mut migrated.theme, &mut fallbacks);

    if let Some(val) = map.get("appsBannerDismissed") {
        match serde_json::from_value::<bool>(val.clone()) {
            Ok(true) => migrated
                .dismissed_banners
                .push(APPS_LIMITATIONS_BANNER_ID.to_string()),
            Ok(false) => {}
            Err(_) => fallbacks.push("appsBannerDismissed".to_string()),
        }
    }

    let adjustments = validate_and_normalize(&mut migrated);
    if !fallbacks.is_empty() || !adjustments.is_empty() {
        let mut names = fallbacks;
        names.extend(adjustments.into_iter().map(|a| a.field));
        warnings.push(SettingsLoadWarning {
            code: "SETTINGS_FIELD_FALLBACK".to_string(),
            message: format!(
                "Some migrated settings fields were invalid and reset to defaults: {}.",
                names.join(", ")
            ),
        });
    }

    write_settings_atomic(config_path, &migrated)?;

    let migrated_backup = old_path.with_file_name("settings.json.migrated");
    if let Err(err) = fs::rename(old_path, &migrated_backup) {
        tracing::warn!(
            error = %err,
            old_path = %old_path.display(),
            "migrated settings to config dir, but could not rename legacy file"
        );
    }

    Ok(migrated)
}

fn parse_settings_str(raw: &str, path: &Path, warnings: &mut Vec<SettingsLoadWarning>) -> Settings {
    let parsed: Value = match serde_json::from_str::<Value>(raw) {
        Ok(v) if v.is_object() => v,
        Ok(_) => {
            tracing::warn!(path = %path.display(), "settings.json root is not a JSON object; quarantining");
            quarantine_corrupt_file(path);
            let defaults = Settings::default();
            if let Err(err) = write_settings_atomic(path, &defaults) {
                tracing::warn!(error = %err, "failed to write replacement default settings.json");
            }
            warnings.push(SettingsLoadWarning {
                code: "SETTINGS_CORRUPT".to_string(),
                message: "settings.json was corrupt, moved to settings.json.bad, and replaced with defaults.".to_string(),
            });
            return defaults;
        }
        Err(err) => {
            tracing::warn!(error = %err, path = %path.display(), "invalid settings.json; quarantining");
            quarantine_corrupt_file(path);
            let defaults = Settings::default();
            if let Err(write_err) = write_settings_atomic(path, &defaults) {
                tracing::warn!(error = %write_err, "failed to write replacement default settings.json");
            }
            warnings.push(SettingsLoadWarning {
                code: "SETTINGS_CORRUPT".to_string(),
                message: format!(
                    "settings.json was corrupt ({err}), moved to settings.json.bad, and replaced with defaults."
                ),
            });
            return defaults;
        }
    };

    let Some(map) = parsed.as_object() else {
        return Settings::default();
    };

    let mut settings = Settings::default();
    let mut fallbacks = Vec::new();

    parse_field(map, "version", &mut settings.version, &mut fallbacks);
    parse_field(
        map,
        "sampleIntervalMs",
        &mut settings.sample_interval_ms,
        &mut fallbacks,
    );
    parse_field(map, "theme", &mut settings.theme, &mut fallbacks);
    parse_field(
        map,
        "excludeLoopback",
        &mut settings.exclude_loopback,
        &mut fallbacks,
    );
    parse_field(
        map,
        "retentionDays",
        &mut settings.retention_days,
        &mut fallbacks,
    );
    parse_field(map, "timezone", &mut settings.timezone, &mut fallbacks);
    parse_field(
        map,
        "closeToTray",
        &mut settings.close_to_tray,
        &mut fallbacks,
    );
    parse_field(
        map,
        "startMinimized",
        &mut settings.start_minimized,
        &mut fallbacks,
    );
    parse_field(map, "autostart", &mut settings.autostart, &mut fallbacks);
    parse_field(
        map,
        "notificationsEnabled",
        &mut settings.notifications_enabled,
        &mut fallbacks,
    );
    parse_field(
        map,
        "dismissedBanners",
        &mut settings.dismissed_banners,
        &mut fallbacks,
    );
    parse_field(
        map,
        "billingCycleDay",
        &mut settings.billing_cycle_day,
        &mut fallbacks,
    );
    parse_field(map, "weekStart", &mut settings.week_start, &mut fallbacks);
    parse_field(map, "dataCaps", &mut settings.data_caps, &mut fallbacks);
    parse_field(map, "alertRules", &mut settings.alert_rules, &mut fallbacks);
    parse_field(
        map,
        "reverseDnsEnabled",
        &mut settings.reverse_dns_enabled,
        &mut fallbacks,
    );

    let adjustments = validate_and_normalize(&mut settings);
    if !fallbacks.is_empty() || !adjustments.is_empty() {
        let mut names = fallbacks;
        names.extend(adjustments.into_iter().map(|a| a.field));
        warnings.push(SettingsLoadWarning {
            code: "SETTINGS_FIELD_FALLBACK".to_string(),
            message: format!(
                "Invalid or out-of-range settings field(s) fell back to defaults: {}.",
                names.join(", ")
            ),
        });
    }

    settings
}

fn parse_field<T: DeserializeOwned>(
    map: &Map<String, Value>,
    key: &str,
    target: &mut T,
    fallbacks: &mut Vec<String>,
) {
    let Some(value) = map.get(key) else {
        return;
    };
    match serde_json::from_value::<T>(value.clone()) {
        Ok(parsed) => *target = parsed,
        Err(err) => {
            tracing::warn!(field = key, error = %err, "invalid setting field; using default");
            fallbacks.push(key.to_string());
        }
    }
}

fn quarantine_corrupt_file(path: &Path) {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("settings.json");
    let bad_path = path.with_file_name(format!("{file_name}.bad"));
    if let Err(err) = fs::rename(path, &bad_path) {
        tracing::warn!(
            error = %err,
            src = %path.display(),
            dst = %bad_path.display(),
            "failed to move corrupt settings file to .bad"
        );
    }
}

/// Validates and clamps/normalizes [`Settings`] in place, returning every adjusted field.
pub fn validate_and_normalize(settings: &mut Settings) -> Vec<FieldAdjustment> {
    let mut adjusted = Vec::new();

    if settings.version == 0 || settings.version > CURRENT_SETTINGS_VERSION {
        settings.version = CURRENT_SETTINGS_VERSION;
        adjusted.push(FieldAdjustment {
            field: "version".to_string(),
            reason: format!("Normalized version to {CURRENT_SETTINGS_VERSION}"),
        });
    }

    let clamped_interval = clamp_interval_ms(settings.sample_interval_ms);
    if clamped_interval != settings.sample_interval_ms {
        settings.sample_interval_ms = clamped_interval;
        adjusted.push(FieldAdjustment {
            field: "sampleIntervalMs".to_string(),
            reason: format!(
                "Clamped sample interval to {MIN_INTERVAL_MS}..={MAX_INTERVAL_MS} ms ({clamped_interval} ms)"
            ),
        });
    }

    if settings.retention_days == Some(0) {
        settings.retention_days = None;
        adjusted.push(FieldAdjustment {
            field: "retentionDays".to_string(),
            reason: "Normalized 0 retention days to keep forever (null)".to_string(),
        });
    }

    let trimmed_tz = settings.timezone.trim();
    if trimmed_tz != settings.timezone || !is_valid_timezone(trimmed_tz) {
        if is_valid_timezone(trimmed_tz) {
            settings.timezone = trimmed_tz.to_string();
        } else {
            settings.timezone = "auto".to_string();
            adjusted.push(FieldAdjustment {
                field: "timezone".to_string(),
                reason: "Invalid timezone fell back to \"auto\"".to_string(),
            });
        }
    }

    let mut seen = HashSet::new();
    let mut normalized_banners = Vec::with_capacity(settings.dismissed_banners.len());
    for raw in &settings.dismissed_banners {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            normalized_banners.push(trimmed.to_string());
        }
    }
    if normalized_banners != settings.dismissed_banners {
        settings.dismissed_banners = normalized_banners;
        adjusted.push(FieldAdjustment {
            field: "dismissedBanners".to_string(),
            reason: "Removed empty or duplicate banner entries".to_string(),
        });
    }

    let clamped_cycle_day = settings.billing_cycle_day.clamp(1, 31);
    if clamped_cycle_day != settings.billing_cycle_day {
        settings.billing_cycle_day = clamped_cycle_day;
        adjusted.push(FieldAdjustment {
            field: "billingCycleDay".to_string(),
            reason: format!("Clamped billing cycle day to 1..=31 ({clamped_cycle_day})"),
        });
    }

    let mut caps_adjusted = false;
    if settings.data_caps.len() > MAX_DATA_CAPS {
        settings.data_caps.truncate(MAX_DATA_CAPS);
        caps_adjusted = true;
    }
    let mut seen_cap_ids = HashSet::new();
    for (idx, cap) in settings.data_caps.iter_mut().enumerate() {
        let trimmed_id = cap.id.trim().to_string();
        if trimmed_id.is_empty() || !seen_cap_ids.insert(trimmed_id.clone()) {
            let mut candidate = format!("cap-{}", idx + 1);
            let mut suffix = 1usize;
            while !seen_cap_ids.insert(candidate.clone()) {
                suffix += 1;
                candidate = format!("cap-{}-{suffix}", idx + 1);
            }
            cap.id = candidate;
            caps_adjusted = true;
        } else if trimmed_id != cap.id {
            cap.id = trimmed_id;
            caps_adjusted = true;
        }

        let trimmed_name = cap.name.trim().to_string();
        if trimmed_name.is_empty() {
            cap.name = format!("Data cap {}", idx + 1);
            caps_adjusted = true;
        } else if trimmed_name != cap.name {
            cap.name = trimmed_name;
            caps_adjusted = true;
        }

        if cap.limit_bytes == 0 {
            cap.limit_bytes = 1;
            caps_adjusted = true;
        }

        let mut thresholds: Vec<u8> = cap
            .thresholds_percent
            .iter()
            .copied()
            .filter(|&t| t > 0)
            .collect();
        thresholds.sort_unstable();
        thresholds.dedup();
        if thresholds.is_empty() {
            thresholds = vec![80, 100];
        }
        if thresholds != cap.thresholds_percent {
            cap.thresholds_percent = thresholds;
            caps_adjusted = true;
        }
    }
    if caps_adjusted {
        adjusted.push(FieldAdjustment {
            field: "dataCaps".to_string(),
            reason: format!(
                "Normalized cap IDs, names, limits, thresholds, and max count ({MAX_DATA_CAPS})"
            ),
        });
    }

    let mut rules_adjusted = false;
    if settings.alert_rules.len() > MAX_ALERT_RULES {
        settings.alert_rules.truncate(MAX_ALERT_RULES);
        rules_adjusted = true;
    }
    let mut seen_rule_ids = HashSet::new();
    for (idx, rule) in settings.alert_rules.iter_mut().enumerate() {
        let trimmed_id = rule.id.trim().to_string();
        if trimmed_id.is_empty() || !seen_rule_ids.insert(trimmed_id.clone()) {
            let mut candidate = format!("rule-{}", idx + 1);
            let mut suffix = 1usize;
            while !seen_rule_ids.insert(candidate.clone()) {
                suffix += 1;
                candidate = format!("rule-{}-{suffix}", idx + 1);
            }
            rule.id = candidate;
            rules_adjusted = true;
        } else if trimmed_id != rule.id {
            rule.id = trimmed_id;
            rules_adjusted = true;
        }

        let trimmed_name = rule.name.trim().to_string();
        if trimmed_name.is_empty() {
            rule.name = format!("Rate rule {}", idx + 1);
            rules_adjusted = true;
        } else if trimmed_name != rule.name {
            rule.name = trimmed_name;
            rules_adjusted = true;
        }

        if rule.threshold_bytes_per_sec == 0 {
            rule.threshold_bytes_per_sec = 1;
            rules_adjusted = true;
        }
        if rule.duration_secs == 0 {
            rule.duration_secs = 1;
            rules_adjusted = true;
        }
    }
    if rules_adjusted {
        adjusted.push(FieldAdjustment {
            field: "alertRules".to_string(),
            reason: format!(
                "Normalized rule IDs, names, thresholds, durations, and max count ({MAX_ALERT_RULES})"
            ),
        });
    }

    adjusted
}

/// Returns `true` if `tz` is `"auto"`, `"UTC"`, or a valid IANA timezone in `/usr/share/zoneinfo`.
pub fn is_valid_timezone(tz: &str) -> bool {
    if tz == "auto" || tz == "UTC" || tz == "Etc/UTC" {
        return true;
    }
    if tz.is_empty() || tz.starts_with('/') || tz.contains('\0') {
        return false;
    }

    let rel = Path::new(tz);
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s.is_empty()
                    || s.starts_with('.')
                    || s == "posixrules"
                    || s == "localtime"
                    || !s.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'+' | b'/')
                    })
                {
                    return false;
                }
            }
            _ => return false,
        }
    }

    let zoneinfo_root = Path::new(ZONEINFO_DIR);
    if zoneinfo_root.is_dir() {
        fs::metadata(zoneinfo_root.join(rel)).is_ok_and(|m| m.is_file())
    } else {
        // Fallback structural check for minimal environments lacking tzdata.
        tz.contains('/')
    }
}

fn write_settings_atomic(path: &Path, settings: &Settings) -> anyhow::Result<()> {
    let json = serde_json::to_string_pretty(settings).context("serialize settings")?;
    write_atomic_bytes(path, json.as_bytes(), |file, bytes| {
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })
}

fn write_atomic_bytes<F>(path: &Path, bytes: &[u8], write_fn: F) -> anyhow::Result<()>
where
    F: FnOnce(&mut File, &[u8]) -> std::io::Result<()>,
{
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .with_context(|| format!("failed to create settings directory {}", parent.display()))?;

    let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("settings.json");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{}", std::process::id(), seq));

    let write_res = (|| -> anyhow::Result<()> {
        let mut tmp_file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp_path)
            .with_context(|| {
                format!("failed to create temp settings file {}", tmp_path.display())
            })?;

        write_fn(&mut tmp_file, bytes).with_context(|| {
            format!(
                "failed to write/fsync temp settings file {}",
                tmp_path.display()
            )
        })?;
        drop(tmp_file);

        fs::rename(&tmp_path, path).with_context(|| {
            format!(
                "failed to rename {} to {}",
                tmp_path.display(),
                path.display()
            )
        })?;

        if let Ok(dir) = File::open(parent) {
            let _ = dir.sync_all();
        }
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }

    write_res
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ThemePreference;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("time")
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "fluxus_settings_{}_{}_{}",
                label,
                std::process::id(),
                nanos
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn loads_with_missing_extra_and_invalid_fields_per_field_fallback() {
        let dir = TempDir::new("per_field");
        let path = dir.path().join("settings.json");
        fs::write(
            &path,
            r#"{
                "sampleIntervalMs": 2000,
                "theme": "invalid-theme",
                "excludeLoopback": false,
                "retentionDays": "not-a-number",
                "timezone": "Mars/Olympus",
                "futureFeatureFlag": true
            }"#,
        )
        .expect("write partial settings");

        let (store, warnings) = SettingsStore::load_or_default(path);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].code, "SETTINGS_FIELD_FALLBACK");

        let loaded = store.get().expect("get settings");
        // Valid fields preserved
        assert_eq!(loaded.sample_interval_ms, 2_000);
        assert!(!loaded.exclude_loopback);
        // Invalid fields fell back to defaults
        assert_eq!(loaded.theme, ThemePreference::System);
        assert_eq!(loaded.retention_days, None);
        assert_eq!(loaded.timezone, "auto");
        // Missing fields got defaults
        assert_eq!(loaded.version, CURRENT_SETTINGS_VERSION);
        assert!(loaded.notifications_enabled);
        assert!(loaded.dismissed_banners.is_empty());
    }

    #[test]
    fn corrupt_settings_file_moves_to_bad_and_replaces_with_defaults() {
        let dir = TempDir::new("corrupt");
        let path = dir.path().join("settings.json");
        fs::write(&path, "{not valid json").expect("write corrupt settings");

        let (store, warnings) = SettingsStore::load_or_default(path.clone());
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].code, "SETTINGS_CORRUPT");
        assert_eq!(store.get().expect("defaults"), Settings::default());

        let bad_path = dir.path().join("settings.json.bad");
        assert!(bad_path.exists(), "corrupt file should be moved to .bad");
        assert_eq!(
            fs::read_to_string(&bad_path).expect("read .bad"),
            "{not valid json"
        );
        let replacement: Settings =
            serde_json::from_str(&fs::read_to_string(&path).expect("read replaced"))
                .expect("replaced file should be valid JSON");
        assert_eq!(replacement, Settings::default());
    }

    #[test]
    fn atomic_write_failure_leaves_no_partial_file_and_preserves_existing() {
        let dir = TempDir::new("atomic_fail");
        let path = dir.path().join("settings.json");
        let initial = Settings {
            sample_interval_ms: 2_000,
            theme: ThemePreference::Dark,
            ..Settings::default()
        };
        write_settings_atomic(&path, &initial).expect("write initial");

        let err = write_atomic_bytes(&path, b"{\"partial\":", |file, bytes| {
            file.write_all(bytes)?;
            Err(std::io::Error::other("simulated disk full"))
        });
        assert!(err.is_err());

        // Original file untouched
        let on_disk: Settings =
            serde_json::from_str(&fs::read_to_string(&path).expect("read original"))
                .expect("parse original");
        assert_eq!(on_disk, initial);

        // No temp files remain
        let entries: Vec<_> = fs::read_dir(dir.path())
            .expect("read dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["settings.json".to_string()]);
    }

    #[test]
    fn migrates_phase1_settings_from_data_dir_to_config_dir_once() {
        let dir = TempDir::new("migrate");
        let legacy_path = dir.path().join("data/settings.json");
        let config_path = dir.path().join("config/settings.json");

        fs::create_dir_all(legacy_path.parent().expect("parent")).expect("create data dir");
        fs::write(
            &legacy_path,
            r#"{
                "sampleIntervalMs": 500,
                "theme": "dark",
                "appsBannerDismissed": true
            }"#,
        )
        .expect("write legacy");

        let (store, warnings) =
            SettingsStore::load_or_migrate(config_path.clone(), Some(&legacy_path));
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");

        let loaded = store.get().expect("migrated");
        assert_eq!(loaded.sample_interval_ms, 500);
        assert_eq!(loaded.theme, ThemePreference::Dark);
        assert_eq!(
            loaded.dismissed_banners,
            vec![APPS_LIMITATIONS_BANNER_ID.to_string()]
        );
        assert!(config_path.exists());
        assert!(!legacy_path.exists());
        assert!(dir.path().join("data/settings.json.migrated").exists());

        // Modify legacy location manually; subsequent load must ignore it and read config_path
        fs::write(
            &legacy_path,
            r#"{"sampleIntervalMs": 5000, "theme": "light", "appsBannerDismissed": false}"#,
        )
        .expect("write ignored legacy");

        let (reloaded, _) = SettingsStore::load_or_migrate(config_path, Some(&legacy_path));
        assert_eq!(reloaded.get().expect("reloaded"), loaded);
    }

    #[test]
    fn clamps_and_reports_adjusted_fields_on_patch() {
        let dir = TempDir::new("patch");
        let path = dir.path().join("settings.json");
        let (store, _) = SettingsStore::load_or_default(path);

        let res = store
            .update_patch(SettingsPatch {
                sample_interval_ms: Some(10),
                retention_days: Some(Some(0)),
                timezone: Some("Invalid/Zone".to_string()),
                exclude_loopback: Some(false),
                ..SettingsPatch::default()
            })
            .expect("update patch");

        assert_eq!(res.settings.sample_interval_ms, 250);
        assert_eq!(res.settings.retention_days, None);
        assert_eq!(res.settings.timezone, "auto");
        assert!(!res.settings.exclude_loopback);

        let adjusted_fields: Vec<&str> = res.adjusted.iter().map(|a| a.field.as_str()).collect();
        assert_eq!(
            adjusted_fields,
            vec!["sampleIntervalMs", "retentionDays", "timezone"]
        );

        let reset = store.reset().expect("reset");
        assert_eq!(reset, Settings::default());
    }
}
