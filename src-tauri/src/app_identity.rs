use std::collections::{HashMap, HashSet, VecDeque};
use std::env;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use crate::procmap::{PidKey, read_proc_start_time};

const DEFAULT_PROC_ROOT: &str = "/proc";
const DEFAULT_PASSWD_PATH: &str = "/etc/passwd";
const DELETED_SUFFIX: &str = " (deleted)";
const SYSTEM_UID_LIMIT: u32 = 1_000;
const DESKTOP_REFRESH_INTERVAL: Duration = Duration::from_secs(300);
const MAX_DESKTOP_SCAN_DEPTH: usize = 3;
const MAX_ICON_CACHE_ENTRIES: usize = 512;
const MAX_ICON_BYTES: usize = 512 * 1024;

const ICON_SUBDIR_ORDER: &[&str] = &[
    "64x64/apps",
    "48x48/apps",
    "32x32/apps",
    "24x24/apps",
    "22x22/apps",
    "16x16/apps",
    "64x64",
    "48x48",
    "32x32",
    "24x24",
    "22x22",
    "16x16",
    "scalable/apps",
    "scalable",
    "128x128/apps",
    "256x256/apps",
];

/// Application identity resolved for a live process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppIdentity {
    /// Stable grouping identifier: canonical exe path, `"script:<path>"`, or `"comm:<name>"`.
    pub app_id: String,
    /// Human-readable display name (`.desktop` `Name`, cleaned exe basename, script name, or `comm`).
    pub name: String,
    /// Executable path when `/proc/<pid>/exe` was readable.
    pub exe_path: Option<PathBuf>,
}

/// Fallback identity when a socket's owning process cannot be attributed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FallbackIdentity {
    /// `"uid:<n>"` identifier.
    pub app_id: String,
    /// `"root (system)"`, `"system services"`, username from `/etc/passwd`, or `"user <n>"`.
    pub name: String,
    /// Always `false` for unattributable fallback groups.
    pub attributed: bool,
}

/// Metadata extracted from a `[Desktop Entry]` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopEntryInfo {
    /// Friendly application name (`Name` or matching `Name[locale]`).
    pub name: String,
    /// Raw `Icon=` value (theme icon name or path).
    pub icon: Option<String>,
    /// Whether `NoDisplay=true` was set.
    pub no_display: bool,
}

/// Parsed index mapping executable basenames and `StartupWMClass` values to `.desktop` metadata.
#[derive(Debug, Default, Clone)]
pub struct DesktopEntryIndex {
    by_exe_basename: HashMap<String, DesktopEntryInfo>,
    by_wm_class: HashMap<String, DesktopEntryInfo>,
}

impl DesktopEntryIndex {
    /// Scans standard desktop-entry application directories and builds an index.
    pub fn scan_system() -> Self {
        let dirs = standard_desktop_dirs();
        let locales = active_locale_prefixes();
        Self::scan_dirs(&dirs, &locales)
    }

    /// Scans the provided `dirs` in priority order (earliest directory wins on visible entries).
    pub fn scan_dirs(dirs: &[PathBuf], locales: &[String]) -> Self {
        let mut index = Self::default();
        for dir in dirs {
            if !dir.is_dir() {
                continue;
            }
            let mut visited = HashSet::new();
            scan_desktop_dir(dir, 0, locales, &mut visited, &mut index);
        }
        index
    }

    /// Looks up a `.desktop` entry matching `exe_basename` (or `StartupWMClass`), optionally
    /// falling back to `comm` when an interpreter/wrapper differs from the window class.
    pub fn lookup(
        &self,
        exe_basename: Option<&str>,
        comm: Option<&str>,
    ) -> Option<&DesktopEntryInfo> {
        if let Some(base) = exe_basename {
            let key = base.to_ascii_lowercase();
            if let Some(entry) = self.by_exe_basename.get(&key) {
                return Some(entry);
            }
            if let Some(entry) = self.by_wm_class.get(&key) {
                return Some(entry);
            }
        }
        if let Some(comm_name) = comm {
            let key = comm_name.to_ascii_lowercase();
            if let Some(entry) = self.by_exe_basename.get(&key) {
                return Some(entry);
            }
            if let Some(entry) = self.by_wm_class.get(&key) {
                return Some(entry);
            }
        }
        None
    }

    fn insert(
        &mut self,
        exec_basename: Option<&str>,
        wm_class: Option<&str>,
        info: DesktopEntryInfo,
    ) {
        if let Some(base) = exec_basename.filter(|s| !s.is_empty()) {
            insert_desktop_entry(
                &mut self.by_exe_basename,
                base.to_ascii_lowercase(),
                info.clone(),
            );
        }
        if let Some(wm) = wm_class.filter(|s| !s.is_empty()) {
            insert_desktop_entry(&mut self.by_wm_class, wm.to_ascii_lowercase(), info);
        }
    }
}

fn insert_desktop_entry(
    map: &mut HashMap<String, DesktopEntryInfo>,
    key: String,
    info: DesktopEntryInfo,
) {
    match map.get(&key) {
        None => {
            map.insert(key, info);
        }
        Some(existing) if existing.no_display && !info.no_display => {
            map.insert(key, info);
        }
        Some(_) => {}
    }
}

#[derive(Debug)]
struct DesktopSnapshot {
    generation: u64,
    index: Arc<DesktopEntryIndex>,
    last_refreshed: Option<Instant>,
}

/// Thread-safe, non-blocking store for [`DesktopEntryIndex`] with background refresh.
#[derive(Debug)]
pub struct DesktopIndexStore {
    snapshot: RwLock<DesktopSnapshot>,
    refresh_interval: Duration,
    refresh_in_flight: AtomicBool,
    app_dirs: Option<Vec<PathBuf>>,
}

impl Default for DesktopIndexStore {
    fn default() -> Self {
        Self::new()
    }
}

impl DesktopIndexStore {
    /// Creates an empty [`DesktopIndexStore`] scanning standard `.desktop` directories on refresh.
    pub fn new() -> Self {
        Self {
            snapshot: RwLock::new(DesktopSnapshot {
                generation: 0,
                index: Arc::new(DesktopEntryIndex::default()),
                last_refreshed: None,
            }),
            refresh_interval: DESKTOP_REFRESH_INTERVAL,
            refresh_in_flight: AtomicBool::new(false),
            app_dirs: None,
        }
    }

    /// Creates a [`DesktopIndexStore`] populated synchronously from `index` (for unit tests).
    pub fn from_index(index: DesktopEntryIndex) -> Self {
        Self {
            snapshot: RwLock::new(DesktopSnapshot {
                generation: 1,
                index: Arc::new(index),
                last_refreshed: Some(Instant::now()),
            }),
            refresh_interval: DESKTOP_REFRESH_INTERVAL,
            refresh_in_flight: AtomicBool::new(false),
            app_dirs: Some(Vec::new()),
        }
    }

    /// Returns the current generation number and cached index without blocking on disk scans,
    /// spawning a background refresh if the cache is older than `refresh_interval`.
    pub fn snapshot_and_maybe_refresh(self: &Arc<Self>) -> (u64, Arc<DesktopEntryIndex>) {
        let (generation, index, needs_refresh) = match self.snapshot.read() {
            Ok(guard) => {
                let stale = guard
                    .last_refreshed
                    .is_none_or(|t| t.elapsed() >= self.refresh_interval);
                (guard.generation, Arc::clone(&guard.index), stale)
            }
            Err(_) => (0, Arc::new(DesktopEntryIndex::default()), false),
        };

        if needs_refresh && self.app_dirs.is_none() {
            self.trigger_background_refresh();
        }

        (generation, index)
    }

    /// Returns the current snapshot immediately without triggering a refresh.
    pub fn snapshot_now(&self) -> (u64, Arc<DesktopEntryIndex>) {
        match self.snapshot.read() {
            Ok(guard) => (guard.generation, Arc::clone(&guard.index)),
            Err(_) => (0, Arc::new(DesktopEntryIndex::default())),
        }
    }

    /// Spawns a background thread to scan `.desktop` directories if one is not already running.
    pub fn trigger_background_refresh(self: &Arc<Self>) {
        if self
            .refresh_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        let store = Arc::clone(self);
        if let Err(err) = std::thread::Builder::new()
            .name("fluxus-desktop-index".to_string())
            .spawn(move || {
                store.refresh_blocking();
                store.refresh_in_flight.store(false, Ordering::Release);
            })
        {
            tracing::warn!(error = %err, "failed to spawn desktop index refresh thread");
            self.refresh_in_flight.store(false, Ordering::Release);
        }
    }

    /// Performs a synchronous scan of `.desktop` directories and updates the cached snapshot.
    pub fn refresh_blocking(&self) {
        let new_index = match &self.app_dirs {
            Some(dirs) => {
                let locales = active_locale_prefixes();
                DesktopEntryIndex::scan_dirs(dirs, &locales)
            }
            None => DesktopEntryIndex::scan_system(),
        };

        if let Ok(mut guard) = self.snapshot.write() {
            guard.generation = guard.generation.saturating_add(1);
            guard.index = Arc::new(new_index);
            guard.last_refreshed = Some(Instant::now());
        }
    }
}

#[derive(Debug, Clone)]
enum RawIdentityKind {
    Script {
        script_arg: String,
        exe_path: Option<PathBuf>,
    },
    Executable {
        exe_path: PathBuf,
        comm: Option<String>,
    },
    CommOnly {
        comm: String,
    },
}

#[derive(Debug, Clone)]
struct CachedProcessIdentity {
    raw: RawIdentityKind,
    desktop_generation: u64,
    resolved: AppIdentity,
}

/// Synchronous resolver and cache for per-process [`AppIdentity`] and UID fallbacks.
#[derive(Debug)]
pub struct AppIdentityResolver {
    proc_root: PathBuf,
    passwd_path: PathBuf,
    desktop_index: Arc<DesktopIndexStore>,
    pid_cache: HashMap<PidKey, CachedProcessIdentity>,
    passwd_cache: Option<HashMap<u32, String>>,
}

impl Default for AppIdentityResolver {
    fn default() -> Self {
        let store = Arc::new(DesktopIndexStore::new());
        store.trigger_background_refresh();
        Self::with_desktop_index(store)
    }
}

impl AppIdentityResolver {
    /// Creates an [`AppIdentityResolver`] reading from `/proc`, `/etc/passwd`, and a background
    /// desktop-entry index.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an [`AppIdentityResolver`] sharing an existing [`DesktopIndexStore`].
    pub fn with_desktop_index(desktop_index: Arc<DesktopIndexStore>) -> Self {
        Self {
            proc_root: PathBuf::from(DEFAULT_PROC_ROOT),
            passwd_path: PathBuf::from(DEFAULT_PASSWD_PATH),
            desktop_index,
            pid_cache: HashMap::new(),
            passwd_cache: None,
        }
    }

    /// Creates an [`AppIdentityResolver`] using custom `proc_root` and `passwd_path` with an
    /// empty isolated desktop index (for deterministic unit tests).
    pub fn with_paths(proc_root: PathBuf, passwd_path: PathBuf) -> Self {
        Self::with_paths_and_desktop_index(
            proc_root,
            passwd_path,
            Arc::new(DesktopIndexStore::from_index(DesktopEntryIndex::default())),
        )
    }

    /// Creates an [`AppIdentityResolver`] with custom `proc_root`, `passwd_path`, and
    /// [`DesktopIndexStore`] (for tests).
    pub fn with_paths_and_desktop_index(
        proc_root: PathBuf,
        passwd_path: PathBuf,
        desktop_index: Arc<DesktopIndexStore>,
    ) -> Self {
        Self {
            proc_root,
            passwd_path,
            desktop_index,
            pid_cache: HashMap::new(),
            passwd_cache: None,
        }
    }

    /// Resolves and caches the [`AppIdentity`] for `key`, returning `None` if unreadable or exited.
    pub fn resolve_pid(&mut self, key: PidKey) -> Option<AppIdentity> {
        let (generation, index) = self.desktop_index.snapshot_and_maybe_refresh();

        if let Some(cached) = self.pid_cache.get_mut(&key) {
            if cached.desktop_generation != generation {
                cached.resolved = materialize_identity(&cached.raw, &index);
                cached.desktop_generation = generation;
            }
            return Some(cached.resolved.clone());
        }

        // Guard against PID reuse between ProcMap scan and identity reads.
        let actual_start = read_proc_start_time(&self.proc_root, key.pid)?;
        if actual_start != key.start_time {
            return None;
        }

        let proc_dir = self.proc_root.join(key.pid.to_string());
        let exe_path = read_exe_path(&proc_dir);
        let comm = read_comm(&proc_dir);
        let raw = build_raw_identity(&proc_dir, exe_path, comm)?;
        let resolved = materialize_identity(&raw, &index);

        self.pid_cache.insert(
            key,
            CachedProcessIdentity {
                raw,
                desktop_generation: generation,
                resolved: resolved.clone(),
            },
        );
        Some(resolved)
    }

    /// Drops cached entries for processes no longer present in `live_pids`.
    pub fn retain_pids(&mut self, live_pids: &HashSet<PidKey>) {
        self.pid_cache.retain(|k, _| live_pids.contains(k));
    }

    /// Returns the number of cached process identities.
    pub fn cached_pid_count(&self) -> usize {
        self.pid_cache.len()
    }

    /// Resolves an unattributable socket UID to a [`FallbackIdentity`].
    pub fn resolve_uid(&mut self, uid: u32) -> FallbackIdentity {
        let name = if uid == 0 {
            "root (system)".to_string()
        } else if uid < SYSTEM_UID_LIMIT {
            "system services".to_string()
        } else {
            self.lookup_passwd_username(uid)
                .unwrap_or_else(|| format!("user {uid}"))
        };

        FallbackIdentity {
            app_id: format!("uid:{uid}"),
            name,
            attributed: false,
        }
    }

    fn lookup_passwd_username(&mut self, uid: u32) -> Option<String> {
        if self.passwd_cache.is_none() {
            self.passwd_cache = Some(load_passwd_map(&self.passwd_path));
        }
        self.passwd_cache.as_ref()?.get(&uid).cloned()
    }
}

#[derive(Debug, Default)]
struct IconCacheState {
    generation: u64,
    entries: HashMap<String, Option<String>>,
    order: VecDeque<String>,
}

impl IconCacheState {
    fn get(&mut self, generation: u64, app_id: &str) -> Option<Option<String>> {
        if self.generation != generation {
            self.entries.clear();
            self.order.clear();
            self.generation = generation;
            return None;
        }
        self.entries.get(app_id).cloned()
    }

    fn insert(
        &mut self,
        generation: u64,
        app_id: String,
        value: Option<String>,
        max_entries: usize,
    ) {
        if self.generation != generation {
            self.entries.clear();
            self.order.clear();
            self.generation = generation;
        }
        if let Some(existing) = self.entries.get_mut(&app_id) {
            *existing = value;
            return;
        }
        while self.entries.len() >= max_entries {
            if let Some(evicted) = self.order.pop_front() {
                self.entries.remove(&evicted);
            } else {
                break;
            }
        }
        self.order.push_back(app_id.clone());
        self.entries.insert(app_id, value);
    }
}

/// Secure, cached resolver turning `app_id` into small PNG/SVG `data:` URIs.
#[derive(Debug)]
pub struct AppIconResolver {
    desktop_index: Arc<DesktopIndexStore>,
    icon_roots: Vec<PathBuf>,
    pixmap_roots: Vec<PathBuf>,
    themes: Vec<String>,
    cache: Mutex<IconCacheState>,
    max_cache_entries: usize,
}

impl AppIconResolver {
    /// Creates an [`AppIconResolver`] searching standard freedesktop icon and pixmap directories.
    pub fn new(desktop_index: Arc<DesktopIndexStore>) -> Self {
        let (icon_roots, pixmap_roots) = standard_icon_and_pixmap_roots();
        let themes = discover_icon_themes();
        Self::with_paths(desktop_index, icon_roots, pixmap_roots, themes)
    }

    /// Creates an [`AppIconResolver`] targeting custom icon/pixmap roots and theme list (for tests).
    pub fn with_paths(
        desktop_index: Arc<DesktopIndexStore>,
        icon_roots: Vec<PathBuf>,
        pixmap_roots: Vec<PathBuf>,
        themes: Vec<String>,
    ) -> Self {
        Self {
            desktop_index,
            icon_roots,
            pixmap_roots,
            themes,
            cache: Mutex::new(IconCacheState::default()),
            max_cache_entries: MAX_ICON_CACHE_ENTRIES,
        }
    }

    /// Resolves a `.desktop` icon for `app_id` into a PNG/SVG data URI, caching hits and misses.
    pub fn get_app_icon(&self, app_id: &str) -> Option<String> {
        let (generation, index) = self.desktop_index.snapshot_now();

        if let Ok(mut cache) = self.cache.lock()
            && let Some(cached) = cache.get(generation, app_id)
        {
            return cached;
        }

        let resolved = self.resolve_uncached(app_id, &index);

        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(
                generation,
                app_id.to_string(),
                resolved.clone(),
                self.max_cache_entries,
            );
        }

        resolved
    }

    fn resolve_uncached(&self, app_id: &str, index: &DesktopEntryIndex) -> Option<String> {
        let icon_spec = lookup_icon_spec(app_id, index)?;
        let trimmed = icon_spec.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return None;
        }
        // Reject explicit traversal segments regardless of root layout.
        if trimmed.split(['/', '\\']).any(|seg| seg == "..") {
            return None;
        }

        let canonical_roots = self.canonical_allowed_roots();
        if canonical_roots.is_empty() {
            return None;
        }

        // Explicit file path in Icon=... must canonicalize inside allowed icon/pixmap dirs.
        if trimmed.starts_with('/') {
            return read_verified_icon_data_uri(Path::new(trimmed), &canonical_roots);
        }
        // Reject relative paths containing directory separators.
        if trimmed.contains('/') || trimmed.contains('\\') {
            return None;
        }

        let stem = strip_icon_extension(trimmed);
        if stem.is_empty() {
            return None;
        }
        let exts = match Path::new(trimmed).extension().and_then(|s| s.to_str()) {
            Some(ext) if ext.eq_ignore_ascii_case("png") => ["png", "svg"].as_slice(),
            Some(ext) if ext.eq_ignore_ascii_case("svg") => ["svg", "png"].as_slice(),
            _ => ["png", "svg"].as_slice(),
        };

        for theme in &self.themes {
            for root in &self.icon_roots {
                let theme_dir = root.join(theme);
                if !theme_dir.is_dir() {
                    continue;
                }
                for subdir in ICON_SUBDIR_ORDER {
                    for ext in exts {
                        let candidate = theme_dir.join(subdir).join(format!("{stem}.{ext}"));
                        if let Some(uri) = read_verified_icon_data_uri(&candidate, &canonical_roots)
                        {
                            return Some(uri);
                        }
                    }
                }
            }
        }

        for pixmap_root in &self.pixmap_roots {
            if !pixmap_root.is_dir() {
                continue;
            }
            for ext in exts {
                let candidate = pixmap_root.join(format!("{stem}.{ext}"));
                if let Some(uri) = read_verified_icon_data_uri(&candidate, &canonical_roots) {
                    return Some(uri);
                }
            }
        }

        None
    }

    fn canonical_allowed_roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::with_capacity(self.icon_roots.len() + self.pixmap_roots.len());
        for root in self.icon_roots.iter().chain(self.pixmap_roots.iter()) {
            if let Ok(canon) = fs::canonicalize(root)
                && !roots.contains(&canon)
            {
                roots.push(canon);
            }
        }
        roots
    }
}

fn lookup_icon_spec(app_id: &str, index: &DesktopEntryIndex) -> Option<String> {
    if app_id.starts_with("uid:") || app_id.starts_with("script:") {
        return None;
    }
    if let Some(comm) = app_id.strip_prefix("comm:") {
        return index
            .lookup(None, Some(comm))
            .and_then(|entry| entry.icon.clone());
    }
    let basename = Path::new(app_id).file_name().and_then(|s| s.to_str())?;
    index
        .lookup(Some(basename), None)
        .and_then(|entry| entry.icon.clone())
}

fn read_verified_icon_data_uri(candidate: &Path, canonical_roots: &[PathBuf]) -> Option<String> {
    let canonical = fs::canonicalize(candidate).ok()?;
    if !canonical_roots
        .iter()
        .any(|root| canonical.starts_with(root))
    {
        return None;
    }

    let meta = fs::metadata(&canonical).ok()?;
    if !meta.is_file() || meta.len() > MAX_ICON_BYTES as u64 {
        return None;
    }

    let ext = canonical.extension().and_then(|s| s.to_str())?;
    let mime = if ext.eq_ignore_ascii_case("png") {
        "image/png"
    } else if ext.eq_ignore_ascii_case("svg") {
        "image/svg+xml"
    } else {
        return None;
    };

    let file = File::open(&canonical).ok()?;
    let mut bytes = Vec::new();
    file.take((MAX_ICON_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.is_empty() || bytes.len() > MAX_ICON_BYTES {
        return None;
    }

    Some(format!("data:{mime};base64,{}", encode_base64(&bytes)))
}

fn strip_icon_extension(name: &str) -> &str {
    for suffix in [".png", ".svg", ".PNG", ".SVG"] {
        if let Some(stripped) = name.strip_suffix(suffix) {
            return stripped;
        }
    }
    name
}

fn build_raw_identity(
    proc_dir: &Path,
    exe_path: Option<PathBuf>,
    comm: Option<String>,
) -> Option<RawIdentityKind> {
    let binary_basename = exe_path
        .as_deref()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map(str::to_owned)
        .or_else(|| comm.clone());

    if let Some(ref base) = binary_basename
        && is_known_interpreter(base)
        && let Some(script_arg) = read_interpreter_target(proc_dir)
    {
        return Some(RawIdentityKind::Script {
            script_arg,
            exe_path,
        });
    }

    if let Some(exe_path) = exe_path {
        return Some(RawIdentityKind::Executable { exe_path, comm });
    }

    comm.map(|comm| RawIdentityKind::CommOnly { comm })
}

fn materialize_identity(raw: &RawIdentityKind, index: &DesktopEntryIndex) -> AppIdentity {
    match raw {
        RawIdentityKind::Script {
            script_arg,
            exe_path,
        } => {
            let script_name = Path::new(script_arg)
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(script_arg)
                .to_string();

            AppIdentity {
                app_id: format!("script:{script_arg}"),
                name: script_name,
                exe_path: exe_path.clone(),
            }
        }
        RawIdentityKind::Executable { exe_path, comm } => {
            let app_id = exe_path.to_string_lossy().into_owned();
            let exe_base = exe_path
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty());

            let name = index
                .lookup(exe_base, comm.as_deref())
                .map(|entry| entry.name.clone())
                .or_else(|| exe_base.map(clean_exe_basename))
                .or_else(|| comm.clone())
                .unwrap_or_else(|| app_id.clone());

            AppIdentity {
                app_id,
                name,
                exe_path: Some(exe_path.clone()),
            }
        }
        RawIdentityKind::CommOnly { comm } => {
            let name = index
                .lookup(None, Some(comm))
                .map(|entry| entry.name.clone())
                .unwrap_or_else(|| comm.clone());

            AppIdentity {
                app_id: format!("comm:{comm}"),
                name,
                exe_path: None,
            }
        }
    }
}

/// Cleans a raw executable basename for display by stripping trailing version suffixes
/// and title-casing `-`/`_`-separated tokens.
pub fn clean_exe_basename(basename: &str) -> String {
    let stripped = strip_trailing_version_suffix(basename);
    let source = if stripped.is_empty() {
        basename
    } else {
        stripped
    };

    let words: Vec<String> = source
        .split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(title_case_token)
        .collect();

    if words.is_empty() {
        basename.to_string()
    } else {
        words.join(" ")
    }
}

fn strip_trailing_version_suffix(input: &str) -> &str {
    // Handle separated version suffix such as `clang-18`, `app-v1.2.3`, or `tool_2.0`.
    if let Some(sep_idx) = input.rfind(['-', '_']) {
        let suffix = &input[sep_idx + 1..];
        let rest = &input[..sep_idx];
        if !rest.is_empty() && is_version_token(suffix) {
            return strip_trailing_version_suffix(rest);
        }
    }

    // Handle attached dotted numeric version such as `python3.12`.
    if let Some(dot_idx) = input.rfind('.') {
        let after_dot = &input[dot_idx + 1..];
        if !after_dot.is_empty() && after_dot.bytes().all(|b| b.is_ascii_digit()) {
            let before_dot = &input[..dot_idx];
            let trimmed_digits = before_dot.trim_end_matches(|c: char| c.is_ascii_digit());
            if !trimmed_digits.is_empty() && trimmed_digits.len() < before_dot.len() {
                return strip_trailing_version_suffix(trimmed_digits);
            }
        }
    }

    input
}

fn is_version_token(token: &str) -> bool {
    let rest = token.strip_prefix('v').unwrap_or(token);
    if rest.is_empty() {
        return false;
    }
    let mut saw_digit = false;
    let mut prev_dot = false;
    for b in rest.bytes() {
        if b.is_ascii_digit() {
            saw_digit = true;
            prev_dot = false;
        } else if b == b'.' && saw_digit && !prev_dot {
            prev_dot = true;
        } else {
            return false;
        }
    }
    saw_digit && !prev_dot
}

fn title_case_token(token: &str) -> String {
    let mut chars = token.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let rest: String = chars.collect();
    if rest.chars().any(|c| c.is_ascii_uppercase()) {
        // Preserve intentional CamelCase such as `VSCode`.
        let mut out = String::with_capacity(token.len());
        for ch in first.to_uppercase() {
            out.push(ch);
        }
        out.push_str(&rest);
        out
    } else {
        let mut out = String::with_capacity(token.len());
        for ch in first.to_uppercase() {
            out.push(ch);
        }
        out.push_str(&rest.to_ascii_lowercase());
        out
    }
}

fn scan_desktop_dir(
    dir: &Path,
    depth: usize,
    locales: &[String],
    visited: &mut HashSet<PathBuf>,
    index: &mut DesktopEntryIndex,
) {
    if depth > MAX_DESKTOP_SCAN_DEPTH {
        return;
    }
    if let Ok(canon) = fs::canonicalize(dir)
        && !visited.insert(canon)
    {
        return;
    }

    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|de| de.path())).collect();
    paths.sort();

    for path in paths {
        if path.is_dir() {
            scan_desktop_dir(&path, depth + 1, locales, visited, index);
            continue;
        }
        let is_desktop = path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| ext == "desktop");
        if !is_desktop {
            continue;
        }
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        if let Some(parsed) = parse_desktop_entry(&content, locales) {
            index.insert(
                parsed.exec_basename.as_deref(),
                parsed.wm_class.as_deref(),
                parsed.info,
            );
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct ParsedDesktopFile {
    info: DesktopEntryInfo,
    exec_basename: Option<String>,
    wm_class: Option<String>,
}

fn parse_desktop_entry(content: &str, locales: &[String]) -> Option<ParsedDesktopFile> {
    let mut in_desktop_entry = false;
    let mut default_name: Option<String> = None;
    let mut localized_name: Option<(usize, String)> = None;
    let mut exec_basename: Option<String> = None;
    let mut icon: Option<String> = None;
    let mut wm_class: Option<String> = None;
    let mut no_display = false;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_desktop_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_desktop_entry {
            continue;
        }

        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        let val = raw_val.trim();

        if key == "Name" {
            if !val.is_empty() {
                default_name = Some(val.to_string());
            }
        } else if let Some(loc) = key.strip_prefix("Name[").and_then(|s| s.strip_suffix(']')) {
            if !val.is_empty()
                && let Some(rank) = locales.iter().position(|candidate| candidate == loc)
                && localized_name
                    .as_ref()
                    .is_none_or(|(best_rank, _)| rank < *best_rank)
            {
                localized_name = Some((rank, val.to_string()));
            }
        } else if key == "Exec" {
            exec_basename = extract_exec_basename(val);
        } else if key == "Icon" {
            if !val.is_empty() {
                icon = Some(val.to_string());
            }
        } else if key == "StartupWMClass" {
            if !val.is_empty() {
                wm_class = Some(val.to_string());
            }
        } else if key == "NoDisplay" {
            no_display = val.eq_ignore_ascii_case("true");
        }
    }

    let name = localized_name.map(|(_, s)| s).or(default_name)?;
    Some(ParsedDesktopFile {
        info: DesktopEntryInfo {
            name,
            icon,
            no_display,
        },
        exec_basename,
        wm_class,
    })
}

fn extract_exec_basename(exec_line: &str) -> Option<String> {
    let tokens = tokenize_exec(exec_line);
    let mut idx = 0;

    while let Some(token) = tokens.get(idx) {
        if token.starts_with('%') {
            return None;
        }
        let base = Path::new(token)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(token.as_str());
        if idx == 0 && base == "env" {
            idx += 1;
            continue;
        }
        if idx > 0 && (token.contains('=') || token.starts_with('-')) {
            idx += 1;
            continue;
        }
        return (!base.is_empty()).then(|| base.to_string());
    }

    None
}

fn tokenize_exec(exec_line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;

    for ch in exec_line.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && !in_single {
            escaped = true;
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
            continue;
        }
        if ch.is_whitespace() && !in_double && !in_single {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.push(ch);
    }

    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn standard_data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    if let Some(xdg_home) = env::var_os("XDG_DATA_HOME").filter(|s| !s.is_empty()) {
        dirs.push(PathBuf::from(xdg_home));
    } else if let Some(home) = env::var_os("HOME").filter(|s| !s.is_empty()) {
        dirs.push(PathBuf::from(home).join(".local/share"));
    }

    let data_dirs = env::var_os("XDG_DATA_DIRS")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    for entry in env::split_paths(&data_dirs) {
        if !entry.as_os_str().is_empty() && !dirs.contains(&entry) {
            dirs.push(entry);
        }
    }

    if let Some(home) = env::var_os("HOME").filter(|s| !s.is_empty()) {
        let user_flatpak = PathBuf::from(home).join(".local/share/flatpak/exports/share");
        if !dirs.contains(&user_flatpak) {
            dirs.push(user_flatpak);
        }
    }
    for extra in ["/var/lib/flatpak/exports/share", "/var/lib/snapd/desktop"] {
        let p = PathBuf::from(extra);
        if !dirs.contains(&p) {
            dirs.push(p);
        }
    }

    dirs
}

fn standard_desktop_dirs() -> Vec<PathBuf> {
    standard_data_dirs()
        .into_iter()
        .map(|d| d.join("applications"))
        .collect()
}

fn standard_icon_and_pixmap_roots() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut icon_roots = Vec::new();
    let mut pixmap_roots = Vec::new();

    if let Some(home) = env::var_os("HOME").filter(|s| !s.is_empty()) {
        let dot_icons = PathBuf::from(home).join(".icons");
        icon_roots.push(dot_icons);
    }

    for data_dir in standard_data_dirs() {
        let icons = data_dir.join("icons");
        if !icon_roots.contains(&icons) {
            icon_roots.push(icons);
        }
        let pixmaps = data_dir.join("pixmaps");
        if !pixmap_roots.contains(&pixmaps) {
            pixmap_roots.push(pixmaps);
        }
    }

    (icon_roots, pixmap_roots)
}

fn discover_icon_themes() -> Vec<String> {
    let mut themes = Vec::new();
    if let Some(home) = env::var_os("HOME").filter(|s| !s.is_empty()) {
        let home_dir = PathBuf::from(home);
        for rel in [
            ".config/gtk-3.0/settings.ini",
            ".config/gtk-4.0/settings.ini",
        ] {
            if let Ok(raw) = fs::read_to_string(home_dir.join(rel))
                && let Some(theme) = parse_ini_key(&raw, "gtk-icon-theme-name")
                && !themes.contains(&theme)
            {
                themes.push(theme);
            }
        }
        if let Ok(raw) = fs::read_to_string(home_dir.join(".config/kdeglobals"))
            && let Some(theme) = parse_ini_key(&raw, "Theme")
            && !themes.contains(&theme)
        {
            themes.push(theme);
        }
    }
    if !themes.iter().any(|t| t == "hicolor") {
        themes.push("hicolor".to_string());
    }
    themes
}

fn parse_ini_key(content: &str, target_key: &str) -> Option<String> {
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=')
            && k.trim() == target_key
        {
            let val = v.trim();
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

fn active_locale_prefixes() -> Vec<String> {
    let raw = env::var("LC_ALL")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| env::var("LC_MESSAGES").ok().filter(|s| !s.is_empty()))
        .or_else(|| env::var("LANG").ok().filter(|s| !s.is_empty()))
        .unwrap_or_default();

    let clean = raw.split(['.', '@']).next().unwrap_or("").trim();
    if clean.is_empty() || clean == "C" || clean == "POSIX" {
        return Vec::new();
    }

    let mut out = vec![clean.to_string()];
    if let Some((lang, _country)) = clean.split_once('_')
        && !lang.is_empty()
    {
        out.push(lang.to_string());
    }
    out
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);

    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        let triple = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }

    out
}

fn read_exe_path(proc_dir: &Path) -> Option<PathBuf> {
    let raw_target = fs::read_link(proc_dir.join("exe")).ok()?;
    let stripped = strip_deleted_suffix(&raw_target);
    if stripped.as_os_str().is_empty() {
        return None;
    }
    Some(stripped)
}

fn strip_deleted_suffix(path: &Path) -> PathBuf {
    match path.to_str() {
        Some(s) => PathBuf::from(s.strip_suffix(DELETED_SUFFIX).unwrap_or(s)),
        None => path.to_path_buf(),
    }
}

fn read_comm(proc_dir: &Path) -> Option<String> {
    let raw = fs::read_to_string(proc_dir.join("comm")).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn is_known_interpreter(basename: &str) -> bool {
    let lower = basename.to_ascii_lowercase();
    lower == "python"
        || lower.starts_with("python2")
        || lower.starts_with("python3")
        || matches!(
            lower.as_str(),
            "node" | "nodejs" | "java" | "ruby" | "perl" | "bash" | "sh"
        )
}

fn read_interpreter_target(proc_dir: &Path) -> Option<String> {
    let bytes = fs::read(proc_dir.join("cmdline")).ok()?;
    extract_interpreter_target(&bytes)
}

fn extract_interpreter_target(cmdline_bytes: &[u8]) -> Option<String> {
    let mut args = cmdline_bytes
        .split(|&b| b == 0)
        .filter(|slice| !slice.is_empty())
        .filter_map(|slice| std::str::from_utf8(slice).ok());

    // Skip argv[0] (interpreter executable)
    let _argv0 = args.next()?;

    let mut expect_value_as_target = false;
    let mut skip_next_flag_value = false;

    while let Some(arg) = args.next() {
        if skip_next_flag_value {
            skip_next_flag_value = false;
            continue;
        }
        if expect_value_as_target {
            return Some(arg.to_string());
        }
        if arg == "--" {
            return args.next().map(str::to_string);
        }
        if matches!(arg, "-m" | "-jar") {
            expect_value_as_target = true;
            continue;
        }
        if matches!(arg, "-cp" | "-classpath" | "--class-path") {
            skip_next_flag_value = true;
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        return Some(arg.to_string());
    }

    None
}

fn load_passwd_map(passwd_path: &Path) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let Ok(content) = fs::read_to_string(passwd_path) else {
        return map;
    };

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split(':');
        let Some(username) = parts.next().filter(|s| !s.is_empty()) else {
            continue;
        };
        let _password = parts.next();
        if let Some(uid) = parts.next().and_then(|s| s.parse::<u32>().ok()) {
            map.entry(uid).or_insert_with(|| username.to_string());
        }
    }

    map
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_DIR_ID: AtomicU64 = AtomicU64::new(1);

    struct TempDir {
        root: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let id = NEXT_TEST_DIR_ID.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "fluxus_app_identity_test_{}_{}_{}",
                std::process::id(),
                id,
                label
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).expect("create temp dir");
            Self { root }
        }

        fn path(&self) -> &Path {
            &self.root
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn write_proc_identity(
        proc: &TempDir,
        pid: u32,
        comm: &str,
        start_time: u64,
        exe_target: Option<&str>,
        cmdline: Option<&[&str]>,
    ) {
        let proc_dir = proc.path().join(pid.to_string());
        fs::create_dir_all(&proc_dir).expect("create pid dir");
        let padding = "0 ".repeat(18);
        let stat = format!("{pid} ({comm}) S {padding}{start_time} 0 0\n");
        fs::write(proc_dir.join("stat"), stat).expect("write stat");
        fs::write(proc_dir.join("comm"), format!("{comm}\n")).expect("write comm");

        if let Some(target) = exe_target {
            symlink(target, proc_dir.join("exe")).expect("symlink exe");
        }
        if let Some(args) = cmdline {
            let mut raw = Vec::new();
            for arg in args {
                raw.extend_from_slice(arg.as_bytes());
                raw.push(0);
            }
            fs::write(proc_dir.join("cmdline"), raw).expect("write cmdline");
        }
    }

    #[test]
    fn resolves_exe_and_strips_deleted_suffix() {
        let proc = TempDir::new("deleted_exe");
        write_proc_identity(
            &proc,
            101,
            "firefox-bin",
            1_000,
            Some("/usr/lib/firefox/firefox (deleted)"),
            None,
        );

        let passwd = proc.path().join("passwd");
        let mut resolver = AppIdentityResolver::with_paths(proc.path().to_path_buf(), passwd);
        let key = PidKey {
            pid: 101,
            start_time: 1_000,
        };
        let identity = resolver.resolve_pid(key).expect("resolve deleted exe");

        assert_eq!(
            identity,
            AppIdentity {
                app_id: "/usr/lib/firefox/firefox".to_string(),
                name: "Firefox".to_string(),
                exe_path: Some(PathBuf::from("/usr/lib/firefox/firefox")),
            }
        );
    }

    #[test]
    fn distinguishes_interpreter_scripts_while_leaving_binaries_unchanged() {
        let proc = TempDir::new("interpreters");
        write_proc_identity(
            &proc,
            101,
            "python3",
            1_000,
            Some("/usr/bin/python3.12"),
            Some(&["python3", "-u", "/opt/a/foo.py", "--port", "8080"]),
        );
        write_proc_identity(
            &proc,
            102,
            "python3",
            1_100,
            Some("/usr/bin/python3.12"),
            Some(&["python3", "/opt/b/bar.py"]),
        );
        write_proc_identity(
            &proc,
            103,
            "curl",
            1_200,
            Some("/usr/bin/curl"),
            Some(&["curl", "https://example.com"]),
        );

        let passwd = proc.path().join("passwd");
        let mut resolver = AppIdentityResolver::with_paths(proc.path().to_path_buf(), passwd);

        let id_a = resolver
            .resolve_pid(PidKey {
                pid: 101,
                start_time: 1_000,
            })
            .expect("resolve script a");
        let id_b = resolver
            .resolve_pid(PidKey {
                pid: 102,
                start_time: 1_100,
            })
            .expect("resolve script b");
        let id_curl = resolver
            .resolve_pid(PidKey {
                pid: 103,
                start_time: 1_200,
            })
            .expect("resolve curl");

        assert_ne!(id_a.app_id, id_b.app_id);
        assert_eq!(id_a.name, "foo.py");
        assert_eq!(id_b.name, "bar.py");
        assert_eq!(id_curl.app_id, "/usr/bin/curl");
        assert_eq!(id_curl.name, "Curl");
    }

    #[test]
    fn falls_back_to_comm_and_evicts_exited_pids() {
        let proc = TempDir::new("comm_cache");
        write_proc_identity(&proc, 200, "my-worker", 2_000, None, None);

        let passwd = proc.path().join("passwd");
        let mut resolver = AppIdentityResolver::with_paths(proc.path().to_path_buf(), passwd);
        let key = PidKey {
            pid: 200,
            start_time: 2_000,
        };

        let first = resolver.resolve_pid(key).expect("resolve via comm");
        assert_eq!(
            first,
            AppIdentity {
                app_id: "comm:my-worker".to_string(),
                name: "my-worker".to_string(),
                exe_path: None,
            }
        );

        // Cache hit survives even if proc dir disappears until retain_pids runs
        fs::remove_dir_all(proc.path().join("200")).expect("remove proc dir");
        assert_eq!(resolver.resolve_pid(key), Some(first));
        assert_eq!(resolver.cached_pid_count(), 1);

        resolver.retain_pids(&HashSet::new());
        assert_eq!(resolver.cached_pid_count(), 0);
        assert_eq!(resolver.resolve_pid(key), None);
    }

    #[test]
    fn resolves_uid_fallbacks_with_passwd_lookup() {
        let proc = TempDir::new("uid_passwd");
        let passwd = proc.path().join("passwd");
        fs::write(
            &passwd,
            "root:x:0:0:root:/root:/bin/bash\nalice:x:1000:1000::/home/alice:/bin/bash\n",
        )
        .expect("write passwd");

        let mut resolver = AppIdentityResolver::with_paths(proc.path().to_path_buf(), passwd);

        assert_eq!(
            resolver.resolve_uid(0),
            FallbackIdentity {
                app_id: "uid:0".to_string(),
                name: "root (system)".to_string(),
                attributed: false,
            }
        );
        assert_eq!(
            resolver.resolve_uid(104),
            FallbackIdentity {
                app_id: "uid:104".to_string(),
                name: "system services".to_string(),
                attributed: false,
            }
        );
        assert_eq!(
            resolver.resolve_uid(1000),
            FallbackIdentity {
                app_id: "uid:1000".to_string(),
                name: "alice".to_string(),
                attributed: false,
            }
        );
        assert_eq!(
            resolver.resolve_uid(2005),
            FallbackIdentity {
                app_id: "uid:2005".to_string(),
                name: "user 2005".to_string(),
                attributed: false,
            }
        );
    }

    #[test]
    fn parses_desktop_fixtures_with_locales_quotes_field_codes_and_actions() {
        let quoted_fixture = r#"
[Desktop Entry]
Type=Application
Name=My Code Editor
Name[de]=Mein Code-Editor
Exec="/opt/My Editor/bin/my-editor" --ozone-platform=wayland %U
Icon=my-editor
StartupWMClass=MyEditorWM

[Desktop Action new-window]
Name=New Empty Window
Exec="/opt/My Editor/bin/my-editor" --new-window %F
"#;
        let default_parsed = parse_desktop_entry(quoted_fixture, &[]).expect("parse default");
        assert_eq!(default_parsed.info.name, "My Code Editor");
        assert_eq!(default_parsed.exec_basename.as_deref(), Some("my-editor"));
        assert_eq!(default_parsed.info.icon.as_deref(), Some("my-editor"));
        assert_eq!(default_parsed.wm_class.as_deref(), Some("MyEditorWM"));
        assert!(!default_parsed.info.no_display);

        let de_parsed =
            parse_desktop_entry(quoted_fixture, &["de_DE".to_string(), "de".to_string()])
                .expect("parse german locale");
        assert_eq!(de_parsed.info.name, "Mein Code-Editor");

        let env_fixture = r#"
[Desktop Entry]
Name=Custom Browser
Name[fr]=Navigateur
Exec=env GTK_THEME=Adwaita /usr/local/bin/custom-browser %u
Icon=custom-browser
NoDisplay=true
"#;
        let env_parsed = parse_desktop_entry(env_fixture, &[]).expect("parse env exec");
        assert_eq!(env_parsed.info.name, "Custom Browser");
        assert_eq!(env_parsed.exec_basename.as_deref(), Some("custom-browser"));
        assert!(env_parsed.info.no_display);
    }

    #[test]
    fn name_resolution_follows_desktop_then_cleaned_exe_then_comm_without_changing_app_id() {
        let temp = TempDir::new("name_precedence");
        let apps_dir = temp.path().join("applications");
        fs::create_dir_all(&apps_dir).expect("create apps dir");

        // Primary visible entry
        fs::write(
            apps_dir.join("code.desktop"),
            "[Desktop Entry]\nName=Visual Studio Code\nExec=/usr/share/code/code %F\nIcon=vscode\nStartupWMClass=Code\n",
        )
        .expect("write code.desktop");
        // NoDisplay=true helper with the same Exec must not clobber visible entry
        fs::write(
            apps_dir.join("code-url-handler.desktop"),
            "[Desktop Entry]\nName=Code URL Handler\nExec=/usr/share/code/code --open-url %U\nNoDisplay=true\n",
        )
        .expect("write url handler");

        let index = DesktopEntryIndex::scan_dirs(&[apps_dir], &[]);
        let store = Arc::new(DesktopIndexStore::from_index(index));

        let proc_dir = temp.path().join("proc");
        fs::create_dir_all(&proc_dir).expect("create proc");
        let proc_guard = TempDir::new("name_prec_proc");
        // 1) Matched via .desktop Exec basename
        write_proc_identity(
            &proc_guard,
            10,
            "code",
            100,
            Some("/usr/share/code/code"),
            None,
        );
        // 2) Unmatched exe -> cleaned exe basename (title-cased, version stripped)
        write_proc_identity(
            &proc_guard,
            11,
            "gnome-tool",
            101,
            Some("/usr/bin/gnome-system-tool-2.4"),
            None,
        );
        // 3) Unreadable exe -> raw comm fallback
        write_proc_identity(&proc_guard, 12, "kworker-net", 102, None, None);

        let mut resolver = AppIdentityResolver::with_paths_and_desktop_index(
            proc_guard.path().to_path_buf(),
            temp.path().join("passwd"),
            Arc::clone(&store),
        );

        let code_id = resolver
            .resolve_pid(PidKey {
                pid: 10,
                start_time: 100,
            })
            .expect("resolve code");
        assert_eq!(code_id.app_id, "/usr/share/code/code");
        assert_eq!(code_id.name, "Visual Studio Code");

        let tool_id = resolver
            .resolve_pid(PidKey {
                pid: 11,
                start_time: 101,
            })
            .expect("resolve cleaned exe");
        assert_eq!(tool_id.app_id, "/usr/bin/gnome-system-tool-2.4");
        assert_eq!(tool_id.name, "Gnome System Tool");

        let comm_id = resolver
            .resolve_pid(PidKey {
                pid: 12,
                start_time: 102,
            })
            .expect("resolve comm");
        assert_eq!(comm_id.app_id, "comm:kworker-net");
        assert_eq!(comm_id.name, "kworker-net");
    }

    #[test]
    fn icon_lookup_rejects_traversal_and_oversize_and_returns_valid_data_uri() {
        let temp = TempDir::new("icons_security");
        let apps_dir = temp.path().join("applications");
        let icons_dir = temp.path().join("icons");
        let outside_dir = temp.path().join("outside");
        let size48 = icons_dir.join("hicolor/48x48/apps");
        fs::create_dir_all(&apps_dir).expect("create apps dir");
        fs::create_dir_all(&size48).expect("create icon size dir");
        fs::create_dir_all(&outside_dir).expect("create outside dir");

        // Secret file outside icon roots
        let secret_path = outside_dir.join("secret.png");
        fs::write(&secret_path, b"\x89PNG\r\n\x1a\nSECRET").expect("write outside secret");

        // Valid 48x48 SVG/PNG
        let valid_png = b"\x89PNG\r\n\x1a\nVALIDICON";
        fs::write(size48.join("validapp.png"), valid_png).expect("write valid png");

        // Oversize (> 512 KiB) icon
        let big_bytes = vec![b'A'; MAX_ICON_BYTES + 128];
        fs::write(size48.join("hugeapp.png"), &big_bytes).expect("write huge png");

        // Symlink inside icon theme pointing outside allowed roots
        symlink(&secret_path, size48.join("symlinkescape.png")).expect("create escape symlink");

        let traversal_spec = "../../outside/secret.png";
        let desktop_body = "[Desktop Entry]\nName=Valid\nExec=/usr/bin/validapp\nIcon=validapp\n";
        fs::write(apps_dir.join("valid.desktop"), desktop_body).expect("write valid desktop");
        fs::write(
            apps_dir.join("huge.desktop"),
            "[Desktop Entry]\nName=Huge\nExec=/usr/bin/hugeapp\nIcon=hugeapp\n",
        )
        .expect("write huge desktop");
        fs::write(
            apps_dir.join("traversal.desktop"),
            format!("[Desktop Entry]\nName=Trav\nExec=/usr/bin/travapp\nIcon={traversal_spec}\n"),
        )
        .expect("write trav desktop");
        fs::write(
            apps_dir.join("absoutside.desktop"),
            format!(
                "[Desktop Entry]\nName=AbsOut\nExec=/usr/bin/absout\nIcon={}\n",
                secret_path.display()
            ),
        )
        .expect("write abs outside desktop");
        fs::write(
            apps_dir.join("symescape.desktop"),
            "[Desktop Entry]\nName=SymEsc\nExec=/usr/bin/symescape\nIcon=symlinkescape\n",
        )
        .expect("write symlink escape desktop");

        let index = DesktopEntryIndex::scan_dirs(&[apps_dir], &[]);
        let store = Arc::new(DesktopIndexStore::from_index(index));
        let resolver = AppIconResolver::with_paths(
            store,
            vec![icons_dir],
            Vec::new(),
            vec!["hicolor".to_string()],
        );

        let valid_uri = resolver
            .get_app_icon("/usr/bin/validapp")
            .expect("valid icon should resolve");
        assert!(valid_uri.starts_with("data:image/png;base64,"));
        // Cached hit returns identical value
        assert_eq!(
            resolver.get_app_icon("/usr/bin/validapp").as_deref(),
            Some(valid_uri.as_str())
        );

        assert_eq!(resolver.get_app_icon("/usr/bin/hugeapp"), None);
        assert_eq!(resolver.get_app_icon("/usr/bin/travapp"), None);
        assert_eq!(resolver.get_app_icon("/usr/bin/absout"), None);
        assert_eq!(resolver.get_app_icon("/usr/bin/symescape"), None);
    }
}
