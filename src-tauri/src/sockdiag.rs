use std::io;
use std::mem::size_of;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use thiserror::Error;

const SOCK_DIAG_BY_FAMILY: u16 = 20;
const NLMSG_ERROR: u16 = 2;
const NLMSG_DONE: u16 = 3;
const NLMSG_OVERRUN: u16 = 4;

const NLM_F_REQUEST: u16 = 0x01;
const NLM_F_MULTI: u16 = 0x02;
const NLM_F_DUMP: u16 = 0x100 | 0x200;
const NLM_F_DUMP_INTR: u16 = 0x10;

const INET_DIAG_INFO: u16 = 2;
const INET_DIAG_EXT_INFO: u8 = 1 << (INET_DIAG_INFO - 1);
const NLA_TYPE_MASK: u16 = 0x3FFF;

const NLMSG_HDRLEN: usize = 16;
const NLMSGERR_HDRLEN: usize = 20;
const INET_DIAG_REQ_V2_LEN: usize = 56;
const INET_DIAG_MSG_LEN: usize = 72;
const NLA_HDRLEN: usize = 4;

const TCPI_BYTES_ACKED_OFFSET: usize = 120;
const TCPI_BYTES_RECEIVED_OFFSET: usize = 128;

const DEFAULT_RECV_BUF_SIZE: usize = 65_536;
const SOCKET_RCVBUF_BYTES: libc::c_int = 1_048_576;
const SOCKET_RCVTIMEO_SECS: libc::time_t = 2;

/// IP address family of a diagnosed TCP socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// IPv4 (`AF_INET`).
    V4,
    /// IPv6 (`AF_INET6`).
    V6,
}

/// Linux kernel TCP connection state (`TCP_ESTABLISHED`..`TCP_CLOSING`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TcpState {
    Established,
    SynSent,
    SynRecv,
    FinWait1,
    FinWait2,
    TimeWait,
    Close,
    CloseWait,
    LastAck,
    Listen,
    Closing,
    /// Unrecognized kernel state byte.
    Unknown(u8),
}

impl TcpState {
    /// Returns the standard Linux TCP state label (e.g. `"ESTABLISHED"`).
    pub fn as_label(self) -> &'static str {
        match self {
            Self::Established => "ESTABLISHED",
            Self::SynSent => "SYN_SENT",
            Self::SynRecv => "SYN_RECV",
            Self::FinWait1 => "FIN_WAIT1",
            Self::FinWait2 => "FIN_WAIT2",
            Self::TimeWait => "TIME_WAIT",
            Self::Close => "CLOSE",
            Self::CloseWait => "CLOSE_WAIT",
            Self::LastAck => "LAST_ACK",
            Self::Listen => "LISTEN",
            Self::Closing => "CLOSING",
            Self::Unknown(_) => "UNKNOWN",
        }
    }

    fn from_raw(raw: u8) -> Self {
        match raw {
            1 => Self::Established,
            2 => Self::SynSent,
            3 => Self::SynRecv,
            4 => Self::FinWait1,
            5 => Self::FinWait2,
            6 => Self::TimeWait,
            7 => Self::Close,
            8 => Self::CloseWait,
            9 => Self::LastAck,
            10 => Self::Listen,
            11 => Self::Closing,
            other => Self::Unknown(other),
        }
    }
}

/// Per-socket statistics returned by `NETLINK_SOCK_DIAG`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocketStat {
    /// Kernel-assigned 64-bit socket cookie (`INET_DIAG_NOCOOKIE` = `u64::MAX` if unset).
    pub cookie: u64,
    /// Socket inode number (0 if socket is in TIME_WAIT or orphaned).
    pub inode: u32,
    /// Owning user ID.
    pub uid: u32,
    /// Address family (`V4` or `V6`).
    pub family: Family,
    /// Current TCP state.
    pub state: TcpState,
    /// Local socket address and port.
    pub local: SocketAddr,
    /// Remote peer address and port.
    pub remote: SocketAddr,
    /// Cumulative payload bytes acknowledged by peer (`tcpi_bytes_acked`).
    pub bytes_sent_acked: u64,
    /// Cumulative payload bytes received (`tcpi_bytes_received`).
    pub bytes_received: u64,
}

/// Lightweight TCP `LISTEN` socket captured during `dump_tcp` without extra netlink calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListeningSocket {
    /// Socket inode number.
    pub inode: u32,
    /// Owning user ID.
    pub uid: u32,
    /// Address family (`V4` or `V6`).
    pub family: Family,
    /// Bound local address and port.
    pub local: SocketAddr,
}

/// Diagnostic counters recorded during the most recent `dump_tcp` call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DumpDiagnostics {
    /// Sockets skipped because they were in `LISTEN` state.
    pub skipped_listen: u64,
    /// Sockets skipped because `INET_DIAG_INFO` (`tcp_info`) was absent.
    pub skipped_missing_tcp_info: u64,
    /// Entries skipped because their payload was malformed.
    pub skipped_malformed: u64,
}

/// Errors returned by [`SockDiag`].
#[derive(Debug, Error)]
pub enum SockDiagError {
    /// Kernel lacks `NETLINK_SOCK_DIAG` or `inet_diag` support for the requested family.
    #[error("sock_diag unsupported by kernel: {0}")]
    UnsupportedKernel(String),
    /// Failed to create, configure, or access the Netlink socket due to permissions or OS error.
    #[error("sock_diag socket/permission error: {0}")]
    PermissionOrSocket(String),
    /// Transient kernel/buffer condition such as `ENOBUFS`, `EINTR`, or timeout.
    #[error("transient sock_diag error: {0}")]
    Transient(String),
    /// Received truncated or structurally invalid Netlink data.
    #[error("malformed sock_diag netlink payload: {0}")]
    MalformedData(String),
}

/// Synchronous `NETLINK_SOCK_DIAG` client that reuses its socket and receive buffer across polls.
pub struct SockDiag {
    fd: OwnedFd,
    recv_buf: Vec<u8>,
    next_seq: u32,
    last_diagnostics: DumpDiagnostics,
    last_listening: Vec<ListeningSocket>,
}

impl std::fmt::Debug for SockDiag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SockDiag")
            .field("fd", &self.fd.as_raw_fd())
            .field("recv_buf_len", &self.recv_buf.len())
            .field("next_seq", &self.next_seq)
            .field("last_diagnostics", &self.last_diagnostics)
            .finish()
    }
}

impl SockDiag {
    /// Opens and configures a reusable `NETLINK_SOCK_DIAG` socket.
    pub fn new() -> Result<Self, SockDiagError> {
        let fd = open_sock_diag_socket()?;
        Ok(Self {
            fd,
            recv_buf: vec![0u8; DEFAULT_RECV_BUF_SIZE],
            next_seq: 1,
            last_diagnostics: DumpDiagnostics::default(),
            last_listening: Vec::new(),
        })
    }

    /// Returns diagnostic counters from the most recent [`Self::dump_tcp`] call.
    pub fn last_diagnostics(&self) -> DumpDiagnostics {
        self.last_diagnostics
    }

    /// Takes the listening sockets captured during the most recent [`Self::dump_tcp`] call.
    pub fn take_listening(&mut self) -> Vec<ListeningSocket> {
        std::mem::take(&mut self.last_listening)
    }

    /// Dumps all non-`LISTEN` IPv4 and IPv6 TCP sockets that have `tcp_info` counters.
    pub fn dump_tcp(&mut self) -> Result<Vec<SocketStat>, SockDiagError> {
        let mut results = Vec::new();
        let mut listening = Vec::new();
        let mut diag = DumpDiagnostics::default();

        self.dump_family_with_retry(Family::V4, &mut results, &mut listening, &mut diag)?;

        match self.dump_family_with_retry(Family::V6, &mut results, &mut listening, &mut diag) {
            Ok(()) => {}
            Err(SockDiagError::UnsupportedKernel(reason)) => {
                tracing::debug!(reason, "IPv6 sock_diag unavailable; continuing with IPv4");
            }
            Err(err) => return Err(err),
        }

        self.last_diagnostics = diag;
        self.last_listening = listening;
        Ok(results)
    }

    fn dump_family_with_retry(
        &mut self,
        family: Family,
        out: &mut Vec<SocketStat>,
        listening: &mut Vec<ListeningSocket>,
        diag: &mut DumpDiagnostics,
    ) -> Result<(), SockDiagError> {
        let checkpoint_len = out.len();
        let checkpoint_listen_len = listening.len();
        let checkpoint_diag = *diag;

        match self.dump_family(family, out, listening, diag) {
            Ok(()) => Ok(()),
            Err(SockDiagError::Transient(reason)) if reason.contains("ENOBUFS") => {
                tracing::warn!(?family, reason, "sock_diag hit ENOBUFS; retrying dump once");
                out.truncate(checkpoint_len);
                listening.truncate(checkpoint_listen_len);
                *diag = checkpoint_diag;
                self.drain_pending_nonblocking();
                self.dump_family(family, out, listening, diag)
            }
            Err(err) => Err(err),
        }
    }

    fn dump_family(
        &mut self,
        family: Family,
        out: &mut Vec<SocketStat>,
        listening: &mut Vec<ListeningSocket>,
        diag: &mut DumpDiagnostics,
    ) -> Result<(), SockDiagError> {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1).max(1);

        let req = build_inet_diag_request(family, seq);
        send_netlink_request(self.fd.as_raw_fd(), &req)?;

        loop {
            let bytes_read = recv_netlink_packet(self.fd.as_raw_fd(), &mut self.recv_buf)?;
            let outcome = parse_netlink_messages_with_listening(
                &self.recv_buf[..bytes_read],
                seq,
                out,
                Some(listening),
                diag,
            )?;
            if outcome == ParseOutcome::Done {
                break;
            }
        }

        Ok(())
    }

    fn drain_pending_nonblocking(&mut self) {
        let raw_fd = self.fd.as_raw_fd();
        loop {
            // Safety: valid socket fd and mutable slice buffer with exact capacity.
            let n = unsafe {
                libc::recv(
                    raw_fd,
                    self.recv_buf.as_mut_ptr().cast(),
                    self.recv_buf.len(),
                    libc::MSG_DONTWAIT,
                )
            };
            if n <= 0 {
                break;
            }
        }
    }
}

/// Returns `true` if both `local` and `remote` endpoints are loopback addresses
/// (`127.0.0.0/8`, `::1`, or IPv4-mapped `::ffff:127.0.0.0/8`).
pub fn is_loopback(stat: &SocketStat) -> bool {
    is_loopback_ip(stat.local.ip()) && is_loopback_ip(stat.remote.ip())
}

fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParseOutcome {
    Continue,
    Done,
}

fn open_sock_diag_socket() -> Result<OwnedFd, SockDiagError> {
    // Safety: standard socket(2) call with AF_NETLINK/SOCK_DGRAM/NETLINK_SOCK_DIAG.
    let raw_fd = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_DGRAM | libc::SOCK_CLOEXEC,
            libc::NETLINK_SOCK_DIAG,
        )
    };
    if raw_fd < 0 {
        return Err(classify_os_error("socket(NETLINK_SOCK_DIAG)"));
    }

    // Safety: raw_fd is a newly created, valid, owned file descriptor.
    let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };

    // Safety: zeroed sockaddr_nl with AF_NETLINK and nl_pid = 0 (kernel assigns PID).
    let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    addr.nl_family = libc::AF_NETLINK as libc::sa_family_t;
    addr.nl_pid = 0;
    addr.nl_groups = 0;

    // Safety: addr points to initialized sockaddr_nl of exact size.
    let bind_rc = unsafe {
        libc::bind(
            fd.as_raw_fd(),
            (&raw const addr).cast::<libc::sockaddr>(),
            size_of::<libc::sockaddr_nl>() as libc::socklen_t,
        )
    };
    if bind_rc < 0 {
        return Err(classify_os_error("bind(AF_NETLINK)"));
    }

    let timeout = libc::timeval {
        tv_sec: SOCKET_RCVTIMEO_SECS,
        tv_usec: 0,
    };
    // Safety: valid fd and initialized timeval of exact size.
    let timeout_rc = unsafe {
        libc::setsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            (&raw const timeout).cast(),
            size_of::<libc::timeval>() as libc::socklen_t,
        )
    };
    if timeout_rc < 0 {
        tracing::warn!(
            error = %io::Error::last_os_error(),
            "failed to set SO_RCVTIMEO on sock_diag socket"
        );
    }

    let rcvbuf = SOCKET_RCVBUF_BYTES;
    // Safety: valid fd and initialized c_int of exact size.
    let rcvbuf_rc = unsafe {
        libc::setsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_RCVBUF,
            (&raw const rcvbuf).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if rcvbuf_rc < 0 {
        tracing::debug!(
            error = %io::Error::last_os_error(),
            "could not increase SO_RCVBUF on sock_diag socket"
        );
    }

    Ok(fd)
}

fn send_netlink_request(fd: libc::c_int, req: &[u8]) -> Result<(), SockDiagError> {
    // Safety: zeroed kernel destination sockaddr_nl (nl_pid = 0).
    let mut kernel_addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    kernel_addr.nl_family = libc::AF_NETLINK as libc::sa_family_t;

    // Safety: valid fd, valid req slice, and initialized sockaddr_nl.
    let sent = unsafe {
        libc::sendto(
            fd,
            req.as_ptr().cast(),
            req.len(),
            0,
            (&raw const kernel_addr).cast::<libc::sockaddr>(),
            size_of::<libc::sockaddr_nl>() as libc::socklen_t,
        )
    };
    if sent < 0 {
        return Err(classify_os_error("sendto(NETLINK_SOCK_DIAG)"));
    }
    if (sent as usize) != req.len() {
        return Err(SockDiagError::Transient(format!(
            "short netlink request write: sent {sent} of {} bytes",
            req.len()
        )));
    }
    Ok(())
}

fn recv_netlink_packet(fd: libc::c_int, buf: &mut [u8]) -> Result<usize, SockDiagError> {
    // Safety: valid fd and mutable slice buffer with exact capacity.
    let received = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0) };
    if received < 0 {
        return Err(classify_os_error("recv(NETLINK_SOCK_DIAG)"));
    }
    if received == 0 {
        return Err(SockDiagError::Transient(
            "unexpected EOF on netlink socket".to_string(),
        ));
    }
    Ok(received as usize)
}

fn build_inet_diag_request(family: Family, seq: u32) -> [u8; NLMSG_HDRLEN + INET_DIAG_REQ_V2_LEN] {
    let mut buf = [0u8; NLMSG_HDRLEN + INET_DIAG_REQ_V2_LEN];
    let total_len = buf.len() as u32;
    let flags = NLM_F_REQUEST | NLM_F_DUMP;

    // nlmsghdr (16 bytes)
    buf[0..4].copy_from_slice(&total_len.to_ne_bytes());
    buf[4..6].copy_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
    buf[6..8].copy_from_slice(&flags.to_ne_bytes());
    buf[8..12].copy_from_slice(&seq.to_ne_bytes());
    buf[12..16].copy_from_slice(&0u32.to_ne_bytes());

    // inet_diag_req_v2 (56 bytes)
    let req = &mut buf[NLMSG_HDRLEN..];
    req[0] = match family {
        Family::V4 => libc::AF_INET as u8,
        Family::V6 => libc::AF_INET6 as u8,
    };
    req[1] = libc::IPPROTO_TCP as u8;
    req[2] = INET_DIAG_EXT_INFO;
    req[3] = 0; // pad
    req[4..8].copy_from_slice(&u32::MAX.to_ne_bytes()); // idiag_states: all states
    // idiag_cookie[2] = [INET_DIAG_NOCOOKIE, INET_DIAG_NOCOOKIE]
    req[48..56].copy_from_slice(&[0xFFu8; 8]);

    buf
}

#[cfg(test)]
fn parse_netlink_messages(
    buf: &[u8],
    expected_seq: u32,
    out: &mut Vec<SocketStat>,
    diag: &mut DumpDiagnostics,
) -> Result<ParseOutcome, SockDiagError> {
    parse_netlink_messages_with_listening(buf, expected_seq, out, None, diag)
}

fn parse_netlink_messages_with_listening(
    mut buf: &[u8],
    expected_seq: u32,
    out: &mut Vec<SocketStat>,
    mut listening: Option<&mut Vec<ListeningSocket>>,
    diag: &mut DumpDiagnostics,
) -> Result<ParseOutcome, SockDiagError> {
    let mut is_multipart = false;

    while !buf.is_empty() {
        if buf.len() < NLMSG_HDRLEN {
            return Err(SockDiagError::MalformedData(format!(
                "truncated nlmsghdr: {} bytes remaining",
                buf.len()
            )));
        }

        let nlmsg_len = read_u32_ne(buf, 0)? as usize;
        let nlmsg_type = read_u16_ne(buf, 4)?;
        let nlmsg_flags = read_u16_ne(buf, 6)?;
        let nlmsg_seq = read_u32_ne(buf, 8)?;

        if nlmsg_len < NLMSG_HDRLEN || nlmsg_len > buf.len() {
            return Err(SockDiagError::MalformedData(format!(
                "invalid nlmsg_len {nlmsg_len} (buffer len {})",
                buf.len()
            )));
        }

        if nlmsg_flags & NLM_F_MULTI != 0 {
            is_multipart = true;
        }
        if nlmsg_flags & NLM_F_DUMP_INTR != 0 {
            tracing::debug!("kernel reported NLM_F_DUMP_INTR during sock_diag dump");
        }

        let payload = &buf[NLMSG_HDRLEN..nlmsg_len];
        let aligned_len = nlmsg_align(nlmsg_len).min(buf.len());
        buf = &buf[aligned_len..];

        if expected_seq != 0 && nlmsg_seq != 0 && nlmsg_seq != expected_seq {
            tracing::debug!(
                expected_seq,
                nlmsg_seq,
                "ignoring netlink message with mismatched sequence number"
            );
            continue;
        }

        match nlmsg_type {
            NLMSG_DONE => return Ok(ParseOutcome::Done),
            NLMSG_OVERRUN => {
                return Err(SockDiagError::Transient(
                    "netlink NLMSG_OVERRUN reported".to_string(),
                ));
            }
            NLMSG_ERROR => {
                handle_nlmsg_error(payload)?;
                if !is_multipart {
                    return Ok(ParseOutcome::Done);
                }
            }
            SOCK_DIAG_BY_FAMILY => {
                match parse_inet_diag_entry(payload, listening.as_deref_mut(), diag) {
                    Ok(Some(stat)) => out.push(stat),
                    Ok(None) => {}
                    Err(err) => {
                        diag.skipped_malformed += 1;
                        tracing::warn!(error = %err, "skipping malformed inet_diag message");
                    }
                }
            }
            other => {
                tracing::debug!(
                    nlmsg_type = other,
                    "ignoring unexpected netlink message type"
                );
            }
        }
    }

    Ok(if is_multipart {
        ParseOutcome::Continue
    } else {
        ParseOutcome::Done
    })
}

fn handle_nlmsg_error(payload: &[u8]) -> Result<(), SockDiagError> {
    if payload.len() < size_of::<i32>() {
        return Err(SockDiagError::MalformedData(
            "truncated NLMSG_ERROR payload".to_string(),
        ));
    }
    let err_code = read_i32_ne(payload, 0)?;
    if err_code == 0 {
        return Ok(());
    }
    if payload.len() < NLMSGERR_HDRLEN {
        tracing::debug!("short NLMSG_ERROR payload without full echoed header");
    }
    let errno = err_code.saturating_neg();
    Err(classify_errno(errno, "netlink NLMSG_ERROR"))
}

fn parse_inet_diag_entry(
    payload: &[u8],
    listening: Option<&mut Vec<ListeningSocket>>,
    diag: &mut DumpDiagnostics,
) -> Result<Option<SocketStat>, SockDiagError> {
    if payload.len() < INET_DIAG_MSG_LEN {
        return Err(SockDiagError::MalformedData(format!(
            "inet_diag_msg too short: {} bytes",
            payload.len()
        )));
    }

    let raw_family = payload[0];
    let family = match i32::from(raw_family) {
        libc::AF_INET => Family::V4,
        libc::AF_INET6 => Family::V6,
        other => {
            return Err(SockDiagError::MalformedData(format!(
                "unsupported inet_diag family {other}"
            )));
        }
    };

    let state = TcpState::from_raw(payload[1]);
    if state == TcpState::Listen {
        diag.skipped_listen += 1;
        if let Some(list) = listening {
            let sport = read_u16_be(payload, 4)?;
            let local_ip = parse_ip_addr(family, &payload[8..24])?;
            let idiag_if = read_u32_ne(payload, 40)?;
            let uid = read_u32_ne(payload, 64)?;
            let inode = read_u32_ne(payload, 68)?;
            let local = match local_ip {
                IpAddr::V4(_) => SocketAddr::new(local_ip, sport),
                IpAddr::V6(v6) => SocketAddr::V6(SocketAddrV6::new(v6, sport, 0, idiag_if)),
            };
            list.push(ListeningSocket {
                inode,
                uid,
                family,
                local,
            });
        }
        return Ok(None);
    }

    // inet_diag_sockid starts at offset 4 within inet_diag_msg:
    //  4..6   idiag_sport (be16)
    //  6..8   idiag_dport (be16)
    //  8..24  idiag_src[4]
    // 24..40  idiag_dst[4]
    // 40..44  idiag_if
    // 44..52  idiag_cookie[2]
    let sport = read_u16_be(payload, 4)?;
    let dport = read_u16_be(payload, 6)?;
    let local_ip = parse_ip_addr(family, &payload[8..24])?;
    let remote_ip = parse_ip_addr(family, &payload[24..40])?;
    let idiag_if = read_u32_ne(payload, 40)?;
    let cookie_lo = u64::from(read_u32_ne(payload, 44)?);
    let cookie_hi = u64::from(read_u32_ne(payload, 48)?);
    let cookie = (cookie_hi << 32) | cookie_lo;

    let uid = read_u32_ne(payload, 64)?;
    let inode = read_u32_ne(payload, 68)?;

    let attrs = &payload[INET_DIAG_MSG_LEN..];
    let Some((bytes_sent_acked, bytes_received)) = parse_tcp_info_attr(attrs)? else {
        diag.skipped_missing_tcp_info += 1;
        return Ok(None);
    };

    let local = match local_ip {
        IpAddr::V4(_) => SocketAddr::new(local_ip, sport),
        IpAddr::V6(v6) => SocketAddr::V6(SocketAddrV6::new(v6, sport, 0, idiag_if)),
    };

    Ok(Some(SocketStat {
        cookie,
        inode,
        uid,
        family,
        state,
        local,
        remote: SocketAddr::new(remote_ip, dport),
        bytes_sent_acked,
        bytes_received,
    }))
}

fn parse_ip_addr(family: Family, raw: &[u8]) -> Result<IpAddr, SockDiagError> {
    match family {
        Family::V4 => {
            let octets: [u8; 4] = raw
                .get(..4)
                .ok_or_else(|| SockDiagError::MalformedData("short IPv4 address".to_string()))?
                .try_into()
                .map_err(|_| SockDiagError::MalformedData("short IPv4 address".to_string()))?;
            Ok(IpAddr::V4(Ipv4Addr::from(octets)))
        }
        Family::V6 => {
            let octets: [u8; 16] = raw
                .get(..16)
                .ok_or_else(|| SockDiagError::MalformedData("short IPv6 address".to_string()))?
                .try_into()
                .map_err(|_| SockDiagError::MalformedData("short IPv6 address".to_string()))?;
            Ok(IpAddr::V6(Ipv6Addr::from(octets)))
        }
    }
}

fn parse_tcp_info_attr(mut attrs: &[u8]) -> Result<Option<(u64, u64)>, SockDiagError> {
    while !attrs.is_empty() {
        if attrs.len() < NLA_HDRLEN {
            return Err(SockDiagError::MalformedData(format!(
                "truncated nlattr header: {} bytes",
                attrs.len()
            )));
        }

        let nla_len = read_u16_ne(attrs, 0)? as usize;
        let nla_type = read_u16_ne(attrs, 2)? & NLA_TYPE_MASK;

        if nla_len < NLA_HDRLEN || nla_len > attrs.len() {
            return Err(SockDiagError::MalformedData(format!(
                "invalid nla_len {nla_len} (remaining {})",
                attrs.len()
            )));
        }

        let value = &attrs[NLA_HDRLEN..nla_len];
        if nla_type == INET_DIAG_INFO {
            let bytes_acked = if value.len() >= TCPI_BYTES_ACKED_OFFSET + size_of::<u64>() {
                read_u64_ne(value, TCPI_BYTES_ACKED_OFFSET)?
            } else {
                0
            };
            let bytes_received = if value.len() >= TCPI_BYTES_RECEIVED_OFFSET + size_of::<u64>() {
                read_u64_ne(value, TCPI_BYTES_RECEIVED_OFFSET)?
            } else {
                0
            };
            return Ok(Some((bytes_acked, bytes_received)));
        }

        let step = nlmsg_align(nla_len).min(attrs.len());
        attrs = &attrs[step..];
    }

    Ok(None)
}

fn nlmsg_align(len: usize) -> usize {
    (len + 3) & !3
}

fn read_u16_ne(buf: &[u8], offset: usize) -> Result<u16, SockDiagError> {
    let bytes: [u8; 2] = buf
        .get(offset..offset + 2)
        .ok_or_else(|| SockDiagError::MalformedData("out-of-bounds u16 read".to_string()))?
        .try_into()
        .map_err(|_| SockDiagError::MalformedData("out-of-bounds u16 read".to_string()))?;
    Ok(u16::from_ne_bytes(bytes))
}

fn read_u16_be(buf: &[u8], offset: usize) -> Result<u16, SockDiagError> {
    let bytes: [u8; 2] = buf
        .get(offset..offset + 2)
        .ok_or_else(|| SockDiagError::MalformedData("out-of-bounds be16 read".to_string()))?
        .try_into()
        .map_err(|_| SockDiagError::MalformedData("out-of-bounds be16 read".to_string()))?;
    Ok(u16::from_be_bytes(bytes))
}

fn read_u32_ne(buf: &[u8], offset: usize) -> Result<u32, SockDiagError> {
    let bytes: [u8; 4] = buf
        .get(offset..offset + 4)
        .ok_or_else(|| SockDiagError::MalformedData("out-of-bounds u32 read".to_string()))?
        .try_into()
        .map_err(|_| SockDiagError::MalformedData("out-of-bounds u32 read".to_string()))?;
    Ok(u32::from_ne_bytes(bytes))
}

fn read_i32_ne(buf: &[u8], offset: usize) -> Result<i32, SockDiagError> {
    let bytes: [u8; 4] = buf
        .get(offset..offset + 4)
        .ok_or_else(|| SockDiagError::MalformedData("out-of-bounds i32 read".to_string()))?
        .try_into()
        .map_err(|_| SockDiagError::MalformedData("out-of-bounds i32 read".to_string()))?;
    Ok(i32::from_ne_bytes(bytes))
}

fn read_u64_ne(buf: &[u8], offset: usize) -> Result<u64, SockDiagError> {
    let bytes: [u8; 8] = buf
        .get(offset..offset + 8)
        .ok_or_else(|| SockDiagError::MalformedData("out-of-bounds u64 read".to_string()))?
        .try_into()
        .map_err(|_| SockDiagError::MalformedData("out-of-bounds u64 read".to_string()))?;
    Ok(u64::from_ne_bytes(bytes))
}

fn classify_os_error(context: &str) -> SockDiagError {
    let err = io::Error::last_os_error();
    let errno = err.raw_os_error().unwrap_or(0);
    classify_errno(errno, &format!("{context}: {err}"))
}

fn classify_errno(errno: libc::c_int, context: &str) -> SockDiagError {
    match errno {
        libc::EAFNOSUPPORT | libc::EPROTONOSUPPORT | libc::ENOENT | libc::EOPNOTSUPP => {
            SockDiagError::UnsupportedKernel(format!("{context} (errno {errno})"))
        }
        libc::ENOBUFS => SockDiagError::Transient(format!("{context}: ENOBUFS")),
        libc::EINTR | libc::EAGAIN => {
            SockDiagError::Transient(format!("{context} (errno {errno})"))
        }
        libc::EACCES | libc::EPERM => {
            SockDiagError::PermissionOrSocket(format!("{context} (errno {errno})"))
        }
        _ => SockDiagError::PermissionOrSocket(format!("{context} (errno {errno})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{SocketAddrV4, SocketAddrV6, TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    struct DiagFixtureInput<'a> {
        seq: u32,
        flags: u16,
        family: Family,
        state: u8,
        local: SocketAddr,
        remote: SocketAddr,
        cookie: u64,
        uid: u32,
        inode: u32,
        tcp_info: Option<&'a [u8]>,
    }

    fn build_tcp_info_payload(len: usize, bytes_acked: u64, bytes_received: u64) -> Vec<u8> {
        let mut buf = vec![0u8; len];
        if len >= TCPI_BYTES_ACKED_OFFSET + 8 {
            buf[TCPI_BYTES_ACKED_OFFSET..TCPI_BYTES_ACKED_OFFSET + 8]
                .copy_from_slice(&bytes_acked.to_ne_bytes());
        }
        if len >= TCPI_BYTES_RECEIVED_OFFSET + 8 {
            buf[TCPI_BYTES_RECEIVED_OFFSET..TCPI_BYTES_RECEIVED_OFFSET + 8]
                .copy_from_slice(&bytes_received.to_ne_bytes());
        }
        buf
    }

    fn encode_diag_msg(input: DiagFixtureInput<'_>) -> Vec<u8> {
        let mut msg = vec![0u8; INET_DIAG_MSG_LEN];
        msg[0] = match input.family {
            Family::V4 => libc::AF_INET as u8,
            Family::V6 => libc::AF_INET6 as u8,
        };
        msg[1] = input.state;
        msg[4..6].copy_from_slice(&input.local.port().to_be_bytes());
        msg[6..8].copy_from_slice(&input.remote.port().to_be_bytes());
        match input.local.ip() {
            IpAddr::V4(v4) => msg[8..12].copy_from_slice(&v4.octets()),
            IpAddr::V6(v6) => msg[8..24].copy_from_slice(&v6.octets()),
        }
        match input.remote.ip() {
            IpAddr::V4(v4) => msg[24..28].copy_from_slice(&v4.octets()),
            IpAddr::V6(v6) => msg[24..40].copy_from_slice(&v6.octets()),
        }
        let c0 = (input.cookie & 0xFFFF_FFFF) as u32;
        let c1 = (input.cookie >> 32) as u32;
        msg[44..48].copy_from_slice(&c0.to_ne_bytes());
        msg[48..52].copy_from_slice(&c1.to_ne_bytes());
        msg[64..68].copy_from_slice(&input.uid.to_ne_bytes());
        msg[68..72].copy_from_slice(&input.inode.to_ne_bytes());

        if let Some(info) = input.tcp_info {
            let nla_len = (NLA_HDRLEN + info.len()) as u16;
            let mut attr = Vec::with_capacity(nlmsg_align(nla_len as usize));
            attr.extend_from_slice(&nla_len.to_ne_bytes());
            attr.extend_from_slice(&INET_DIAG_INFO.to_ne_bytes());
            attr.extend_from_slice(info);
            attr.resize(nlmsg_align(attr.len()), 0);
            msg.extend_from_slice(&attr);
        }

        let nlmsg_len = (NLMSG_HDRLEN + msg.len()) as u32;
        let mut packet = Vec::with_capacity(nlmsg_align(nlmsg_len as usize));
        packet.extend_from_slice(&nlmsg_len.to_ne_bytes());
        packet.extend_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
        packet.extend_from_slice(&input.flags.to_ne_bytes());
        packet.extend_from_slice(&input.seq.to_ne_bytes());
        packet.extend_from_slice(&0u32.to_ne_bytes());
        packet.extend_from_slice(&msg);
        packet.resize(nlmsg_align(packet.len()), 0);
        packet
    }

    fn encode_done_msg(seq: u32) -> Vec<u8> {
        let mut packet = vec![0u8; NLMSG_HDRLEN];
        packet[0..4].copy_from_slice(&(NLMSG_HDRLEN as u32).to_ne_bytes());
        packet[4..6].copy_from_slice(&NLMSG_DONE.to_ne_bytes());
        packet[6..8].copy_from_slice(&NLM_F_MULTI.to_ne_bytes());
        packet[8..12].copy_from_slice(&seq.to_ne_bytes());
        packet
    }

    #[test]
    fn parses_ipv4_socket_fixture() {
        let info = build_tcp_info_payload(248, 123_456, 654_321);
        let local = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 25), 54321));
        let remote = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(93, 184, 216, 34), 443));
        let fixture = encode_diag_msg(DiagFixtureInput {
            seq: 7,
            flags: 0,
            family: Family::V4,
            state: 1,
            local,
            remote,
            cookie: 0x0123_4567_89AB_CDEF,
            uid: 1000,
            inode: 98_765,
            tcp_info: Some(&info),
        });

        let mut out = Vec::new();
        let mut diag = DumpDiagnostics::default();
        let outcome =
            parse_netlink_messages(&fixture, 7, &mut out, &mut diag).expect("parse ipv4 fixture");

        assert_eq!(outcome, ParseOutcome::Done);
        assert_eq!(diag, DumpDiagnostics::default());
        assert_eq!(
            out,
            vec![SocketStat {
                cookie: 0x0123_4567_89AB_CDEF,
                inode: 98_765,
                uid: 1000,
                family: Family::V4,
                state: TcpState::Established,
                local,
                remote,
                bytes_sent_acked: 123_456,
                bytes_received: 654_321,
            }]
        );
    }

    #[test]
    fn parses_ipv6_socket_fixture() {
        let info = build_tcp_info_payload(248, 42_000, 84_000);
        let local = SocketAddr::V6(SocketAddrV6::new(
            Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1),
            40000,
            0,
            0,
        ));
        let remote = SocketAddr::V6(SocketAddrV6::new(
            Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111),
            443,
            0,
            0,
        ));
        let fixture = encode_diag_msg(DiagFixtureInput {
            seq: 9,
            flags: 0,
            family: Family::V6,
            state: 8, // CLOSE_WAIT
            local,
            remote,
            cookie: 999,
            uid: 1001,
            inode: 55_555,
            tcp_info: Some(&info),
        });

        let mut out = Vec::new();
        let mut diag = DumpDiagnostics::default();
        parse_netlink_messages(&fixture, 9, &mut out, &mut diag).expect("parse ipv6 fixture");

        assert_eq!(out.len(), 1);
        assert_eq!(out[0].family, Family::V6);
        assert_eq!(out[0].state, TcpState::CloseWait);
        assert_eq!(out[0].local, local);
        assert_eq!(out[0].remote, remote);
        assert_eq!(out[0].bytes_sent_acked, 42_000);
        assert_eq!(out[0].bytes_received, 84_000);
    }

    #[test]
    fn parses_short_tcp_info_layouts_safely() {
        let local = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 2), 1234));
        let remote = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 1), 80));

        // 136-byte older tcp_info layout (ends right after tcpi_bytes_received)
        let short_with_counters = build_tcp_info_payload(136, 7_777, 8_888);
        let msg_136 = encode_diag_msg(DiagFixtureInput {
            seq: 1,
            flags: 0,
            family: Family::V4,
            state: 1,
            local,
            remote,
            cookie: 11,
            uid: 1000,
            inode: 111,
            tcp_info: Some(&short_with_counters),
        });

        let mut out = Vec::new();
        let mut diag = DumpDiagnostics::default();
        parse_netlink_messages(&msg_136, 1, &mut out, &mut diag).expect("parse 136-byte tcp_info");
        assert_eq!(out[0].bytes_sent_acked, 7_777);
        assert_eq!(out[0].bytes_received, 8_888);

        // Very old 104-byte tcp_info layout before bytes_acked/bytes_received existed
        let legacy_104 = build_tcp_info_payload(104, 0, 0);
        let msg_104 = encode_diag_msg(DiagFixtureInput {
            seq: 2,
            flags: 0,
            family: Family::V4,
            state: 1,
            local,
            remote,
            cookie: 12,
            uid: 1000,
            inode: 112,
            tcp_info: Some(&legacy_104),
        });

        out.clear();
        parse_netlink_messages(&msg_104, 2, &mut out, &mut diag).expect("parse 104-byte tcp_info");
        assert_eq!(out[0].bytes_sent_acked, 0);
        assert_eq!(out[0].bytes_received, 0);
    }

    #[test]
    fn rejects_truncated_messages_without_panicking() {
        let mut out = Vec::new();
        let mut diag = DumpDiagnostics::default();

        // Short header
        let err = parse_netlink_messages(&[1, 2, 3], 1, &mut out, &mut diag).unwrap_err();
        assert!(matches!(err, SockDiagError::MalformedData(_)));

        // nlmsg_len claims 200 bytes in a 20-byte buffer
        let mut bad_len = vec![0u8; 20];
        bad_len[0..4].copy_from_slice(&200u32.to_ne_bytes());
        bad_len[4..6].copy_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
        let err = parse_netlink_messages(&bad_len, 0, &mut out, &mut diag).unwrap_err();
        assert!(matches!(err, SockDiagError::MalformedData(_)));

        // Valid nlmsghdr wrapping a truncated inet_diag_msg (< 72 bytes) skips entry cleanly
        let mut short_diag = vec![0u8; NLMSG_HDRLEN + 12];
        let short_len = short_diag.len() as u32;
        short_diag[0..4].copy_from_slice(&short_len.to_ne_bytes());
        short_diag[4..6].copy_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
        short_diag[8..12].copy_from_slice(&1u32.to_ne_bytes());
        let outcome =
            parse_netlink_messages(&short_diag, 1, &mut out, &mut diag).expect("skip short entry");
        assert_eq!(outcome, ParseOutcome::Done);
        assert_eq!(diag.skipped_malformed, 1);
        assert!(out.is_empty());
    }

    #[test]
    fn parses_multi_message_buffer_and_tracks_skipped_diagnostics() {
        let info = build_tcp_info_payload(248, 500, 900);
        let local = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 5), 50000));
        let remote = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(1, 1, 1, 1), 443));

        let mut buffer = Vec::new();
        // 1) LISTEN socket -> skipped_listen
        buffer.extend_from_slice(&encode_diag_msg(DiagFixtureInput {
            seq: 3,
            flags: NLM_F_MULTI,
            family: Family::V4,
            state: 10,
            local,
            remote: SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)),
            cookie: 1,
            uid: 1000,
            inode: 10,
            tcp_info: Some(&info),
        }));
        // 2) Established socket without tcp_info -> skipped_missing_tcp_info
        buffer.extend_from_slice(&encode_diag_msg(DiagFixtureInput {
            seq: 3,
            flags: NLM_F_MULTI,
            family: Family::V4,
            state: 1,
            local,
            remote,
            cookie: 2,
            uid: 1000,
            inode: 11,
            tcp_info: None,
        }));
        // 3) Valid established socket
        buffer.extend_from_slice(&encode_diag_msg(DiagFixtureInput {
            seq: 3,
            flags: NLM_F_MULTI,
            family: Family::V4,
            state: 1,
            local,
            remote,
            cookie: 3,
            uid: 1000,
            inode: 12,
            tcp_info: Some(&info),
        }));
        // 4) NLMSG_DONE
        buffer.extend_from_slice(&encode_done_msg(3));

        let mut out = Vec::new();
        let mut diag = DumpDiagnostics::default();
        let outcome =
            parse_netlink_messages(&buffer, 3, &mut out, &mut diag).expect("parse multi buffer");

        assert_eq!(outcome, ParseOutcome::Done);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].cookie, 3);
        assert_eq!(diag.skipped_listen, 1);
        assert_eq!(diag.skipped_missing_tcp_info, 1);
        assert_eq!(diag.skipped_malformed, 0);
    }

    #[test]
    fn detects_loopback_including_ipv4_mapped_v6() {
        let make_stat = |local: SocketAddr, remote: SocketAddr| SocketStat {
            cookie: 1,
            inode: 1,
            uid: 1000,
            family: Family::V6,
            state: TcpState::Established,
            local,
            remote,
            bytes_sent_acked: 0,
            bytes_received: 0,
        };

        let v4_lo1 = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 1), 1000));
        let v4_lo2 = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(127, 0, 1, 1), 2000));
        let v6_lo = SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::LOCALHOST, 3000, 0, 0));
        let v6_mapped_lo = SocketAddr::V6(SocketAddrV6::new(
            Ipv4Addr::new(127, 0, 0, 1).to_ipv6_mapped(),
            4000,
            0,
            0,
        ));
        let v4_lan = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 10), 443));
        let v6_mapped_lan = SocketAddr::V6(SocketAddrV6::new(
            Ipv4Addr::new(192, 168, 1, 10).to_ipv6_mapped(),
            443,
            0,
            0,
        ));

        assert!(is_loopback(&make_stat(v4_lo1, v4_lo2)));
        assert!(is_loopback(&make_stat(v6_lo, v6_lo)));
        assert!(is_loopback(&make_stat(v6_mapped_lo, v6_mapped_lo)));
        assert!(is_loopback(&make_stat(v4_lo1, v6_mapped_lo)));
        assert!(!is_loopback(&make_stat(v4_lo1, v4_lan)));
        assert!(!is_loopback(&make_stat(v6_mapped_lo, v6_mapped_lan)));
    }

    #[test]
    fn loopback_transfer_matches_sockdiag_counters() {
        const TRANSFER_BYTES: usize = 1_048_576; // 1 MiB
        const TOLERANCE_BYTES: u64 = 4_096;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
        let server_addr = listener.local_addr().expect("listener local_addr");

        let client = TcpStream::connect(server_addr).expect("connect client");
        let client_addr = client.local_addr().expect("client local_addr");
        let (mut server, _) = listener.accept().expect("accept client");

        let payload = vec![0xABu8; TRANSFER_BYTES];

        std::thread::scope(|scope| {
            let mut client_write = client.try_clone().expect("clone client for write");
            let mut client_read = client.try_clone().expect("clone client for read");
            let mut server_write = server.try_clone().expect("clone server for write");
            let payload_ref = &payload;

            scope.spawn(move || {
                client_write.write_all(payload_ref).expect("client write");
                client_write.flush().expect("client flush");
            });

            scope.spawn(move || {
                let mut recv = vec![0u8; TRANSFER_BYTES];
                server.read_exact(&mut recv).expect("server read_exact");
                server_write.write_all(payload_ref).expect("server write");
                server_write.flush().expect("server flush");
            });

            let mut client_recv = vec![0u8; TRANSFER_BYTES];
            client_read
                .read_exact(&mut client_recv)
                .expect("client read_exact");
        });

        let mut diag = match SockDiag::new() {
            Ok(d) => d,
            Err(
                err @ (SockDiagError::UnsupportedKernel(_) | SockDiagError::PermissionOrSocket(_)),
            ) => {
                eprintln!(
                    "skipping loopback sock_diag test in restricted kernel environment: {err}"
                );
                return;
            }
            Err(err) => panic!("unexpected SockDiag::new error: {err}"),
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut matched: Option<SocketStat> = None;

        while Instant::now() < deadline {
            let sockets = match diag.dump_tcp() {
                Ok(s) => s,
                Err(
                    err @ (SockDiagError::UnsupportedKernel(_)
                    | SockDiagError::PermissionOrSocket(_)),
                ) => {
                    eprintln!(
                        "skipping loopback sock_diag dump test in restricted kernel environment: {err}"
                    );
                    return;
                }
                Err(err) => panic!("unexpected dump_tcp error: {err}"),
            };
            if let Some(stat) = sockets
                .into_iter()
                .find(|s| s.local == client_addr && s.remote == server_addr)
            {
                let sent_ok = stat.bytes_sent_acked + TOLERANCE_BYTES >= TRANSFER_BYTES as u64;
                let recv_ok = stat.bytes_received + TOLERANCE_BYTES >= TRANSFER_BYTES as u64;
                matched = Some(stat);
                if sent_ok && recv_ok {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        let stat = matched.expect("client socket should appear in dump_tcp");
        assert!(is_loopback(&stat));
        let expected = TRANSFER_BYTES as u64;
        assert!(
            stat.bytes_sent_acked >= expected - TOLERANCE_BYTES
                && stat.bytes_sent_acked <= expected + TOLERANCE_BYTES,
            "bytes_sent_acked={} expected ~{expected}",
            stat.bytes_sent_acked
        );
        assert!(
            stat.bytes_received >= expected - TOLERANCE_BYTES
                && stat.bytes_received <= expected + TOLERANCE_BYTES,
            "bytes_received={} expected ~{expected}",
            stat.bytes_received
        );
    }

    #[test]
    #[ignore = "benchmarks real host sock_diag dump latency"]
    fn bench_real_host_dump_tcp() {
        let mut diag = SockDiag::new().expect("create SockDiag");
        let start = Instant::now();
        let sockets = diag.dump_tcp().expect("dump_tcp");
        let elapsed = start.elapsed();
        let d = diag.last_diagnostics();
        println!(
            "sock_diag dumped {} active TCP sockets in {:?} (skipped listen={}, no_tcp_info={}, malformed={})",
            sockets.len(),
            elapsed,
            d.skipped_listen,
            d.skipped_missing_tcp_info,
            d.skipped_malformed
        );
    }
}
