use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::procmap::{PidKey, read_proc_start_time};

const DEFAULT_PROC_ROOT: &str = "/proc";
const DEFAULT_PASSWD_PATH: &str = "/etc/passwd";
const DELETED_SUFFIX: &str = " (deleted)";
const SYSTEM_UID_LIMIT: u32 = 1_000;

/// Application identity resolved for a live process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppIdentity {
    /// Stable grouping identifier: canonical exe path, `"script:<path>"`, or `"comm:<name>"`.
    pub app_id: String,
    /// Human-readable display name (initial basename/comm; pretty names come in 2.5).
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

/// Synchronous resolver and cache for per-process [`AppIdentity`] and UID fallbacks.
#[derive(Debug)]
pub struct AppIdentityResolver {
    proc_root: PathBuf,
    passwd_path: PathBuf,
    pid_cache: HashMap<PidKey, AppIdentity>,
    passwd_cache: Option<HashMap<u32, String>>,
}

impl Default for AppIdentityResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl AppIdentityResolver {
    /// Creates an [`AppIdentityResolver`] reading from `/proc` and `/etc/passwd`.
    pub fn new() -> Self {
        Self::with_paths(
            PathBuf::from(DEFAULT_PROC_ROOT),
            PathBuf::from(DEFAULT_PASSWD_PATH),
        )
    }

    /// Creates an [`AppIdentityResolver`] using custom `proc_root` and `passwd_path` (for tests).
    pub fn with_paths(proc_root: PathBuf, passwd_path: PathBuf) -> Self {
        Self {
            proc_root,
            passwd_path,
            pid_cache: HashMap::new(),
            passwd_cache: None,
        }
    }

    /// Resolves and caches the [`AppIdentity`] for `key`, returning `None` if unreadable or exited.
    pub fn resolve_pid(&mut self, key: PidKey) -> Option<AppIdentity> {
        if let Some(cached) = self.pid_cache.get(&key) {
            return Some(cached.clone());
        }

        // Guard against PID reuse between ProcMap scan and identity reads.
        let actual_start = read_proc_start_time(&self.proc_root, key.pid)?;
        if actual_start != key.start_time {
            return None;
        }

        let proc_dir = self.proc_root.join(key.pid.to_string());
        let exe_path = read_exe_path(&proc_dir);
        let comm = read_comm(&proc_dir);

        let identity = build_identity(&proc_dir, exe_path, comm)?;
        self.pid_cache.insert(key, identity.clone());
        Some(identity)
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

fn build_identity(
    proc_dir: &Path,
    exe_path: Option<PathBuf>,
    comm: Option<String>,
) -> Option<AppIdentity> {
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
        let script_name = Path::new(&script_arg)
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&script_arg)
            .to_string();

        return Some(AppIdentity {
            app_id: format!("script:{script_arg}"),
            name: script_name,
            exe_path,
        });
    }

    if let Some(path) = exe_path {
        let app_id = path.to_string_lossy().into_owned();
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or(comm)
            .unwrap_or_else(|| app_id.clone());

        return Some(AppIdentity {
            app_id,
            name,
            exe_path: Some(path),
        });
    }

    comm.map(|comm_name| AppIdentity {
        app_id: format!("comm:{comm_name}"),
        name: comm_name,
        exe_path: None,
    })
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

    struct TempProcDir {
        root: PathBuf,
    }

    impl TempProcDir {
        fn new(label: &str) -> Self {
            let id = NEXT_TEST_DIR_ID.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "fluxus_app_identity_test_{}_{}_{}",
                std::process::id(),
                id,
                label
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).expect("create temp proc dir");
            Self { root }
        }

        fn path(&self) -> &Path {
            &self.root
        }
    }

    impl Drop for TempProcDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn write_proc_identity(
        proc: &TempProcDir,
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
        let proc = TempProcDir::new("deleted_exe");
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
                name: "firefox".to_string(),
                exe_path: Some(PathBuf::from("/usr/lib/firefox/firefox")),
            }
        );
    }

    #[test]
    fn distinguishes_interpreter_scripts_while_leaving_binaries_unchanged() {
        let proc = TempProcDir::new("interpreters");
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
        assert_eq!(id_curl.name, "curl");
    }

    #[test]
    fn falls_back_to_comm_and_evicts_exited_pids() {
        let proc = TempProcDir::new("comm_cache");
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
        let proc = TempProcDir::new("uid_passwd");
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
}
