use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const DEFAULT_PROC_ROOT: &str = "/proc";
const STAT_STARTTIME_INDEX_AFTER_COMM: usize = 19;

/// Unique process identity pairing OS PID with its kernel start time
/// (`starttime`, field 22 of `/proc/<pid>/stat`), so a reused PID is never
/// confused with a previously exited process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PidKey {
    /// OS process ID.
    pub pid: u32,
    /// Process start time in clock ticks since system boot.
    pub start_time: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProcInfo {
    start_time: u64,
}

/// Rate-limiting and safety-net rescan intervals for [`ProcMap`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefreshPolicy {
    /// Minimum time between `/proc` scans triggered by unknown socket inodes.
    pub min_scan_interval: Duration,
    /// Maximum time between full `/proc` safety-net rescans.
    pub full_rescan_interval: Duration,
}

impl Default for RefreshPolicy {
    fn default() -> Self {
        Self {
            min_scan_interval: Duration::from_secs(2),
            full_rescan_interval: Duration::from_secs(30),
        }
    }
}

/// Diagnostic counters recorded during the most recent `/proc` scan.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScanDiagnostics {
    /// `/proc/<pid>/fd` directories skipped due to `EACCES`/`EPERM`.
    pub unreadable_fd_dirs: u64,
    /// Individual `/proc/<pid>/fd/*` links unreadable due to `EACCES`/`ENOENT`.
    pub unreadable_fds: u64,
    /// Processes that vanished (`ENOENT`/`ESRCH`) mid-scan.
    pub vanished_procs: u64,
}

/// Synchronous, rate-limited cache mapping socket inodes to [`PidKey`]s.
#[derive(Debug)]
pub struct ProcMap {
    proc_root: PathBuf,
    inode_to_pid: HashMap<u32, PidKey>,
    pid_cache: HashMap<u32, ProcInfo>,
    last_scan: Option<Instant>,
    last_full_scan: Option<Instant>,
    scan_count: u64,
    policy: RefreshPolicy,
    last_diagnostics: ScanDiagnostics,
}

impl Default for ProcMap {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcMap {
    /// Creates a `ProcMap` backed by `/proc` with default [`RefreshPolicy`] (`2s` / `30s`).
    pub fn new() -> Self {
        Self::with_proc_root(PathBuf::from(DEFAULT_PROC_ROOT), RefreshPolicy::default())
    }

    /// Creates a `ProcMap` targeting a custom `proc_root` and [`RefreshPolicy`] (for tests).
    pub fn with_proc_root(proc_root: PathBuf, policy: RefreshPolicy) -> Self {
        Self {
            proc_root,
            inode_to_pid: HashMap::new(),
            pid_cache: HashMap::new(),
            last_scan: None,
            last_full_scan: None,
            scan_count: 0,
            policy,
            last_diagnostics: ScanDiagnostics::default(),
        }
    }

    /// Returns the total number of `/proc` scans executed by this instance.
    pub fn scan_count(&self) -> u64 {
        self.scan_count
    }

    /// Returns diagnostic counters from the most recent `/proc` scan.
    pub fn last_diagnostics(&self) -> ScanDiagnostics {
        self.last_diagnostics
    }

    /// Resolves socket `inodes` to owning [`PidKey`]s using the current wall clock (`Instant::now()`).
    pub fn resolve(&mut self, inodes: &HashSet<u32>) -> HashMap<u32, PidKey> {
        self.resolve_at(inodes, Instant::now())
    }

    /// Resolves socket `inodes` to owning [`PidKey`]s using an explicit `now` timestamp.
    pub fn resolve_at(&mut self, inodes: &HashSet<u32>, now: Instant) -> HashMap<u32, PidKey> {
        // Evict inodes that are no longer in the live socket set, and drop orphaned PIDs.
        self.inode_to_pid.retain(|ino, _| inodes.contains(ino));
        let live_pids: HashSet<u32> = self.inode_to_pid.values().map(|k| k.pid).collect();
        self.pid_cache.retain(|pid, _| live_pids.contains(pid));

        if inodes.is_empty() {
            return HashMap::new();
        }

        let has_unknown = inodes
            .iter()
            .any(|ino| !self.inode_to_pid.contains_key(ino));
        let full_rescan_due = self
            .last_full_scan
            .is_none_or(|t| now.saturating_duration_since(t) >= self.policy.full_rescan_interval);
        let scan_allowed = self
            .last_scan
            .is_none_or(|t| now.saturating_duration_since(t) >= self.policy.min_scan_interval);

        if full_rescan_due || (has_unknown && scan_allowed) {
            self.scan_proc(inodes);
            self.last_scan = Some(now);
            if full_rescan_due {
                self.last_full_scan = Some(now);
            }
        }

        let mut resolved = HashMap::with_capacity(inodes.len());
        for &ino in inodes {
            if let Some(&pid_key) = self.inode_to_pid.get(&ino) {
                resolved.insert(ino, pid_key);
            }
        }
        resolved
    }

    fn scan_proc(&mut self, requested_inodes: &HashSet<u32>) {
        let mut diag = ScanDiagnostics::default();
        let mut new_inode_map: HashMap<u32, PidKey> =
            HashMap::with_capacity(requested_inodes.len());
        let mut new_pid_cache: HashMap<u32, ProcInfo> = HashMap::new();

        let Ok(proc_entries) = fs::read_dir(&self.proc_root) else {
            tracing::warn!(
                proc_root = %self.proc_root.display(),
                "failed to read proc root directory"
            );
            self.last_diagnostics = diag;
            self.scan_count += 1;
            return;
        };

        let mut matched_inodes = Vec::new();
        for entry_res in proc_entries {
            let Ok(entry) = entry_res else {
                continue;
            };
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|s| s.parse::<u32>().ok())
            else {
                continue;
            };

            let proc_dir = entry.path();
            let fd_dir = proc_dir.join("fd");
            let fd_entries = match fs::read_dir(&fd_dir) {
                Ok(iter) => iter,
                Err(err) => {
                    if err.kind() == ErrorKind::PermissionDenied {
                        diag.unreadable_fd_dirs += 1;
                    } else if is_vanished(&err) {
                        diag.vanished_procs += 1;
                    }
                    continue;
                }
            };

            matched_inodes.clear();
            for fd_res in fd_entries {
                let Ok(fd_entry) = fd_res else {
                    diag.unreadable_fds += 1;
                    continue;
                };
                match fs::read_link(fd_entry.path()) {
                    Ok(target) => {
                        if let Some(inode) = parse_socket_inode(&target)
                            && requested_inodes.contains(&inode)
                        {
                            matched_inodes.push(inode);
                        }
                    }
                    Err(err) => {
                        if err.kind() == ErrorKind::PermissionDenied || is_vanished(&err) {
                            diag.unreadable_fds += 1;
                        }
                    }
                }
            }

            // Efficiency: only read /proc/<pid>/stat for processes owning at least one
            // socket in `requested_inodes`.
            if matched_inodes.is_empty() {
                continue;
            }

            let Some(start_time) = read_proc_start_time(&self.proc_root, pid) else {
                diag.vanished_procs += 1;
                continue;
            };

            new_pid_cache.insert(pid, ProcInfo { start_time });
            let candidate = PidKey { pid, start_time };

            for &inode in &matched_inodes {
                // When multiple processes share the same socket inode (e.g., inherited
                // descriptors across fork() or worker pools), deterministically attribute
                // the socket to the process with the earliest start_time (tie-breaking on
                // lowest PID).
                new_inode_map
                    .entry(inode)
                    .and_modify(|existing| {
                        if (candidate.start_time, candidate.pid)
                            < (existing.start_time, existing.pid)
                        {
                            *existing = candidate;
                        }
                    })
                    .or_insert(candidate);
            }
        }

        self.inode_to_pid = new_inode_map;
        self.pid_cache = new_pid_cache;
        self.last_diagnostics = diag;
        self.scan_count += 1;
    }
}

/// Reads field 22 (`starttime`) from `<proc_root>/<pid>/stat`.
pub(crate) fn read_proc_start_time(proc_root: &Path, pid: u32) -> Option<u64> {
    let stat_path = proc_root.join(pid.to_string()).join("stat");
    let content = fs::read_to_string(stat_path).ok()?;
    parse_stat_start_time(&content)
}

/// Parses field 22 (`starttime`) from `/proc/<pid>/stat` contents.
///
/// Locates the last `')'` before splitting fields so executable names containing
/// spaces or parentheses never shift field indices.
pub(crate) fn parse_stat_start_time(stat_content: &str) -> Option<u64> {
    let (_, after_comm) = stat_content.rsplit_once(')')?;
    after_comm
        .split_whitespace()
        .nth(STAT_STARTTIME_INDEX_AFTER_COMM)?
        .parse::<u64>()
        .ok()
}

fn parse_socket_inode(target: &Path) -> Option<u32> {
    target
        .to_str()?
        .strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse::<u32>()
        .ok()
}

fn is_vanished(err: &std::io::Error) -> bool {
    err.kind() == ErrorKind::NotFound || err.raw_os_error() == Some(libc::ESRCH)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::time::{SystemTime, UNIX_EPOCH};

    pub(crate) struct FakeProcGuard {
        root: PathBuf,
        chmod_restore: Vec<PathBuf>,
    }

    impl FakeProcGuard {
        pub(crate) fn new(label: &str) -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system time before epoch")
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "fluxus_fake_proc_{label}_{}_{}",
                std::process::id(),
                unique
            ));
            fs::create_dir_all(&root).expect("create fake proc root");
            Self {
                root,
                chmod_restore: Vec::new(),
            }
        }

        pub(crate) fn path(&self) -> &Path {
            &self.root
        }

        pub(crate) fn make_stat_line(pid: u32, comm: &str, start_time: u64) -> String {
            // Fields 1..=22: pid (comm) state ppid..itrealvalue starttime
            let mut fields = vec!["0"; 19];
            fields[0] = "S";
            format!("{pid} ({comm}) {} {start_time} 0", fields.join(" "))
        }

        pub(crate) fn add_process(
            &self,
            pid: u32,
            comm: &str,
            start_time: u64,
            sockets: &[(u32, u32)],
        ) {
            let proc_dir = self.root.join(pid.to_string());
            let fd_dir = proc_dir.join("fd");
            fs::create_dir_all(&fd_dir).expect("create fd dir");
            fs::write(
                proc_dir.join("stat"),
                Self::make_stat_line(pid, comm, start_time),
            )
            .expect("write stat");

            for &(fd, inode) in sockets {
                symlink(format!("socket:[{inode}]"), fd_dir.join(fd.to_string()))
                    .expect("create socket symlink");
            }
        }

        pub(crate) fn lock_fd_dir(&mut self, pid: u32) {
            let fd_dir = self.root.join(pid.to_string()).join("fd");
            fs::set_permissions(&fd_dir, fs::Permissions::from_mode(0o000))
                .expect("chmod 000 fd dir");
            self.chmod_restore.push(fd_dir);
        }
    }

    impl Drop for FakeProcGuard {
        fn drop(&mut self) {
            for dir in &self.chmod_restore {
                let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o755));
            }
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn parses_stat_with_spaces_and_parens_in_comm() {
        let line = FakeProcGuard::make_stat_line(42, "Web (Content) #1", 987_654);
        assert_eq!(parse_stat_start_time(&line), Some(987_654));
    }

    #[test]
    fn maps_inodes_to_pids_from_fake_proc_fixture() {
        let proc = FakeProcGuard::new("basic");
        proc.add_process(101, "curl", 1_000, &[(3, 5001), (4, 5002)]);
        proc.add_process(202, "firefox", 2_000, &[(10, 6001)]);
        // Non-socket fd should be ignored cleanly
        symlink("/dev/null", proc.path().join("101/fd/0")).expect("create dev null symlink");

        let mut map = ProcMap::with_proc_root(proc.path().to_path_buf(), RefreshPolicy::default());
        let requested: HashSet<u32> = [5001, 5002, 6001, 9999].into_iter().collect();
        let resolved = map.resolve(&requested);

        assert_eq!(
            resolved.get(&5001),
            Some(&PidKey {
                pid: 101,
                start_time: 1_000
            })
        );
        assert_eq!(
            resolved.get(&5002),
            Some(&PidKey {
                pid: 101,
                start_time: 1_000
            })
        );
        assert_eq!(
            resolved.get(&6001),
            Some(&PidKey {
                pid: 202,
                start_time: 2_000
            })
        );
        assert!(!resolved.contains_key(&9999));
    }

    #[test]
    fn unreadable_fd_dir_is_skipped_silently_and_counted() {
        // Skip permission test only if running as root where mode 000 is bypassed.
        // Safety: standard POSIX geteuid() call.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }

        let mut proc = FakeProcGuard::new("eacces");
        proc.add_process(101, "root_daemon", 500, &[(3, 7001)]);
        proc.lock_fd_dir(101);
        proc.add_process(202, "my_app", 800, &[(3, 7002)]);

        let mut map = ProcMap::with_proc_root(proc.path().to_path_buf(), RefreshPolicy::default());
        let resolved = map.resolve(&[7001, 7002].into_iter().collect());

        assert!(!resolved.contains_key(&7001));
        assert_eq!(
            resolved.get(&7002),
            Some(&PidKey {
                pid: 202,
                start_time: 800
            })
        );
        assert_eq!(map.last_diagnostics().unreadable_fd_dirs, 1);
    }

    #[test]
    fn pid_reuse_with_different_start_time_yields_new_pid_key() {
        let proc = FakeProcGuard::new("pid_reuse");
        proc.add_process(42, "old_proc", 1_000, &[(3, 8001)]);

        let mut map = ProcMap::with_proc_root(
            proc.path().to_path_buf(),
            RefreshPolicy {
                min_scan_interval: Duration::from_secs(2),
                full_rescan_interval: Duration::from_secs(30),
            },
        );
        let t0 = Instant::now();
        let first = map.resolve_at(&[8001].into_iter().collect(), t0);
        assert_eq!(
            first.get(&8001),
            Some(&PidKey {
                pid: 42,
                start_time: 1_000
            })
        );

        // Old process exits and PID 42 is reused with new start_time and new socket
        fs::remove_dir_all(proc.path().join("42")).expect("remove old pid");
        proc.add_process(42, "new_proc", 5_555, &[(3, 8002)]);

        let t1 = t0 + Duration::from_secs(3);
        let second = map.resolve_at(&[8002].into_iter().collect(), t1);
        assert_eq!(
            second.get(&8002),
            Some(&PidKey {
                pid: 42,
                start_time: 5_555
            })
        );
    }

    #[test]
    fn duplicate_inode_picks_earliest_started_process() {
        let proc = FakeProcGuard::new("dup_inode");
        proc.add_process(300, "worker_child", 4_000, &[(5, 9001)]);
        proc.add_process(200, "master_parent", 1_500, &[(5, 9001)]);
        proc.add_process(100, "newer_child", 6_000, &[(5, 9001)]);

        let mut map = ProcMap::with_proc_root(proc.path().to_path_buf(), RefreshPolicy::default());
        let resolved = map.resolve(&[9001].into_iter().collect());

        assert_eq!(
            resolved.get(&9001),
            Some(&PidKey {
                pid: 200,
                start_time: 1_500
            })
        );
    }

    #[test]
    fn rate_limits_unknown_inode_scans_to_min_interval() {
        let proc = FakeProcGuard::new("rate_limit");
        proc.add_process(101, "app", 1_000, &[(3, 10_001)]);

        let mut map = ProcMap::with_proc_root(
            proc.path().to_path_buf(),
            RefreshPolicy {
                min_scan_interval: Duration::from_secs(2),
                full_rescan_interval: Duration::from_secs(30),
            },
        );
        let t0 = Instant::now();

        // First call scans
        let r1 = map.resolve_at(&[10_001].into_iter().collect(), t0);
        assert_eq!(r1.len(), 1);
        assert_eq!(map.scan_count(), 1);

        // Known inode within 2s -> served from cache, no scan
        let r2 = map.resolve_at(&[10_001].into_iter().collect(), t0 + Duration::from_secs(1));
        assert_eq!(r2.len(), 1);
        assert_eq!(map.scan_count(), 1);

        // Unknown inode added within 2s -> rate-limited, still 1 scan
        proc.add_process(102, "app2", 1_200, &[(3, 10_002)]);
        let r3 = map.resolve_at(
            &[10_001, 10_002].into_iter().collect(),
            t0 + Duration::from_millis(1_500),
        );
        assert!(!r3.contains_key(&10_002));
        assert_eq!(map.scan_count(), 1);

        // After 2s -> scan runs and resolves 10_002
        let r4 = map.resolve_at(
            &[10_001, 10_002].into_iter().collect(),
            t0 + Duration::from_secs(2),
        );
        assert!(r4.contains_key(&10_002));
        assert_eq!(map.scan_count(), 2);

        // After 30s with only known inodes -> safety-net full rescan runs
        let _ = map.resolve_at(
            &[10_001, 10_002].into_iter().collect(),
            t0 + Duration::from_secs(32),
        );
        assert_eq!(map.scan_count(), 3);
    }

    #[test]
    #[ignore = "benchmarks live host sock_diag + /proc attribution breakdown"]
    fn bench_real_host_attribution() {
        use crate::app_identity::AppIdentityResolver;
        use crate::sockdiag::SockDiag;

        let mut diag = SockDiag::new().expect("create SockDiag");
        let sockets = diag.dump_tcp().expect("dump_tcp");
        let inodes: HashSet<u32> = sockets.iter().map(|s| s.inode).filter(|&i| i > 0).collect();

        let mut proc_map = ProcMap::new();
        let mut identity_resolver = AppIdentityResolver::new();

        let start = Instant::now();
        let inode_to_pid = proc_map.resolve(&inodes);
        let mut pid_resolved = 0usize;
        let mut uid_fallback = 0usize;

        for sock in &sockets {
            let attributed = inode_to_pid
                .get(&sock.inode)
                .and_then(|&pid_key| identity_resolver.resolve_pid(pid_key))
                .is_some();
            if attributed {
                pid_resolved += 1;
            } else {
                let _ = identity_resolver.resolve_uid(sock.uid);
                uid_fallback += 1;
            }
        }
        let elapsed = start.elapsed();
        let d = proc_map.last_diagnostics();

        println!(
            "host attribution: total_sockets={}, resolved_to_app={}, uid_fallback={}, scan_time={:?}, unreadable_fd_dirs={}, unreadable_fds={}",
            sockets.len(),
            pid_resolved,
            uid_fallback,
            elapsed,
            d.unreadable_fd_dirs,
            d.unreadable_fds
        );
    }
}
