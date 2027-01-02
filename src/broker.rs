//! Fixed, socket-activated host broker. The request carries no pathname,
//! executable, credentials, or arguments. The kernel identifies both peers.
use nix::{
    libc,
    unistd::{geteuid, User},
};
use std::{
    fs,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{
            ffi::OsStrExt,
            fs::{FileTypeExt, MetadataExt},
            net::UnixStream,
        },
    },
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

const HOST: &str = "/run/nut-guardian-broker/poweroff.sock";
const TRIAL: &str = "/run/nut-guardian-broker/trial.sock";
const USER_HOST: &str = "/run/nut-guardian-broker/user-poweroff.sock";
const USER_TRIAL: &str = "/run/nut-guardian-broker/user-trial.sock";
const INSTALLED_EXECUTABLE: &str = "/usr/local/libexec/nut-guardian/nut-guardian";
const USER_TRIAL_UNIT: &str = "nut-guardian-user-broker-trial-client.service";

#[derive(Clone, Copy)]
pub enum Operation {
    Probe,
    Request,
}

fn peer(fd: RawFd) -> io::Result<libc::ucred> {
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut size = std::mem::size_of_val(&credentials) as libc::socklen_t;
    // SO_PEERCRED writes a ucred into the initialized buffer. The size is bounded
    // by the object passed and checked before accepting the result.
    let status = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut size,
        )
    };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    if size as usize != std::mem::size_of_val(&credentials) || credentials.pid <= 0 {
        return Err(io::Error::other("invalid broker peer credentials"));
    }
    Ok(credentials)
}

fn named_uid(name: &str) -> Option<u32> {
    User::from_name(name)
        .ok()
        .flatten()
        .map(|user| user.uid.as_raw())
}

pub fn dedicated_uid() -> Option<u32> {
    named_uid("nut-guardian")
}

/// Client-side endpoint selection only. The root-owned broker unit names the
/// one account it accepts, and the broker enforces that independently.
pub fn user_service_identity() -> bool {
    let uid = geteuid().as_raw();
    uid != 0 && dedicated_uid() != Some(uid)
}

/// Resolve the operator account given by the root-owned broker unit.
fn operator_uid(name: &str) -> Option<u32> {
    let mut bytes = name.bytes();
    let valid = name.len() <= 32
        && bytes
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b == b'_')
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'));
    if !valid {
        return None;
    }
    named_uid(name).filter(|uid| *uid != 0 && dedicated_uid() != Some(*uid))
}

fn endpoint(trial: bool) -> Option<&'static Path> {
    let uid = geteuid().as_raw();
    let socket = if uid != 0 && dedicated_uid() == Some(uid) {
        if trial {
            TRIAL
        } else {
            HOST
        }
    } else if user_service_identity() {
        if trial {
            USER_TRIAL
        } else {
            USER_HOST
        }
    } else {
        return None;
    };
    Some(Path::new(socket))
}

pub fn protect_address_space() -> io::Result<()> {
    // Do not let a sibling adapter attach to the authorizing main process.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub fn authorization_present() -> Result<(), &'static str> {
    let path =
        endpoint(false).ok_or("host broker requires an explicitly supported service account")?;
    trusted_socket(path).map_err(|_| "root-controlled host broker socket is absent or unsafe")
}

pub(crate) fn root_stream(path: &Path) -> io::Result<UnixStream> {
    trusted_socket(path)?;
    let stream = connect_bounded(path)?;
    if peer(stream.as_raw_fd())?.uid == 0 {
        Ok(stream)
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "socket is not managed by root",
        ))
    }
}

pub const POWER_OFF: [&str; 6] = [
    "--system",
    "--no-block",
    "--no-ask-password",
    "--job-mode=replace-irreversibly",
    "start",
    "poweroff.target",
];

pub(crate) fn trusted_socket(path: &Path) -> io::Result<()> {
    for entry in path.ancestors() {
        let metadata = fs::symlink_metadata(entry)?;
        if metadata.uid() != 0
            || (entry == path
                && (!metadata.file_type().is_socket() || metadata.mode() & 0o007 != 0))
            || (entry != path && (!metadata.is_dir() || metadata.mode() & 0o022 != 0))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "unsafe broker path",
            ));
        }
    }
    Ok(())
}

pub(crate) fn connect_bounded(path: &Path) -> io::Result<UnixStream> {
    // Unix stream connect can block if the listen backlog is full. Treat a
    // nonblocking connect that cannot complete immediately as unavailable.
    let fd = unsafe {
        libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    // sockaddr_un contains only integer fields and its initialized NUL
    // terminator remains intact because path bytes are shorter than sun_path.
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() >= address.sun_path.len() || bytes.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid broker socket address",
        ));
    }
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (slot, byte) in address.sun_path.iter_mut().zip(bytes) {
        *slot = *byte as libc::c_char;
    }
    let rc = unsafe {
        libc::connect(
            fd.as_raw_fd(),
            (&address as *const libc::sockaddr_un).cast(),
            std::mem::size_of_val(&address) as libc::socklen_t,
        )
    };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    let stream = UnixStream::from(fd);
    stream.set_nonblocking(false)?;
    Ok(stream)
}

pub fn request(
    operation: Operation,
    timeout_ms: u64,
    trial: bool,
) -> Result<(), (&'static str, bool)> {
    let path = endpoint(trial).ok_or(("broker service account unavailable", false))?;
    let mut stream = root_stream(path).map_err(|_| ("root broker socket unavailable", false))?;
    let timeout = Some(Duration::from_millis(timeout_ms));
    stream
        .set_read_timeout(timeout)
        .and_then(|()| stream.set_write_timeout(timeout))
        .map_err(|_| ("cannot enforce broker I/O deadlines", false))?;
    let request = match operation {
        Operation::Probe => b"P",
        Operation::Request => b"S",
    };
    stream
        .write_all(request)
        .and_then(|()| stream.shutdown(std::net::Shutdown::Write))
        .map_err(|_| ("broker write uncertain", true))?;
    let mut reply = [0];
    stream
        .read_exact(&mut reply)
        .map_err(|_| ("broker response unavailable", true))?;
    match reply[0] {
        b'Y' => Ok(()),
        b'N' => Err(("broker rejected peer or operation", false)),
        _ => Err(("broker response invalid", true)),
    }
}

fn principal_matches(credentials: libc::ucred, uid: Option<u32>, pid: Option<i32>) -> bool {
    uid == Some(credentials.uid) && pid == Some(credentials.pid)
}

fn expected_user_cgroup(uid: u32, unit: &str) -> String {
    format!("0::/user.slice/user-{uid}.slice/user@{uid}.service/app.slice/{unit}")
}

fn named_main_pid(unit: &str, operator: Option<&str>) -> Option<i32> {
    let mut command = Command::new("/usr/bin/systemctl");
    if let Some(name) = operator {
        command.args(["--user", "--machine", &format!("{name}@.host")]);
    } else {
        command.arg("--system");
    }
    let output = command
        .args(["show", "--property=MainPID", "--value", unit])
        .env_clear()
        .stdin(Stdio::null())
        .output()
        .ok()?;
    output.status.success().then(|| {
        std::str::from_utf8(&output.stdout)
            .ok()?
            .trim()
            .parse()
            .ok()
    })?
}

fn process_still_running(pidfd: &OwnedFd) -> bool {
    let mut state = libc::pollfd {
        fd: pidfd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // A pidfd becomes readable on exit. Errors fail authorization.
    unsafe { libc::poll(&mut state, 1, 0) == 0 }
}

fn verify_user_process(
    credentials: libc::ucred,
    unit: &str,
    operator: &str,
) -> Result<OwnedFd, &'static str> {
    if credentials.uid == 0 || operator_uid(operator) != Some(credentials.uid) {
        return Err("caller is not the operator account");
    }
    // Pin the peer process while checking procfs and the user manager.
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, credentials.pid, 0u32) };
    if raw < 0 {
        return Err("caller already exited");
    }
    let pidfd = unsafe { OwnedFd::from_raw_fd(raw as RawFd) };
    let process = Path::new("/proc").join(credentials.pid.to_string());
    let cgroup =
        fs::read_to_string(process.join("cgroup")).map_err(|_| "caller cannot be inspected")?;
    if cgroup.trim_end() != expected_user_cgroup(credentials.uid, unit) {
        return Err("caller is outside the service unit");
    }
    let expected = fs::symlink_metadata(INSTALLED_EXECUTABLE)
        .map_err(|_| "installed executable is missing or unsafe")?;
    if !expected.is_file() || expected.uid() != 0 || expected.mode() & 0o022 != 0 {
        return Err("installed executable is missing or unsafe");
    }
    let executable = fs::metadata(process.join("exe")).map_err(|_| "caller cannot be inspected")?;
    if executable.dev() != expected.dev() || executable.ino() != expected.ino() {
        return Err("caller does not run the installed executable");
    }
    let main_pid =
        named_main_pid(unit, Some(operator)).ok_or("the user service manager did not answer")?;
    if main_pid != credentials.pid {
        return Err("caller is not the main process of the service");
    }
    if !process_still_running(&pidfd) {
        return Err("caller already exited");
    }
    Ok(pidfd)
}

// systemd Accept=yes passes the accepted stream as standard input. This
// process invokes only a constant PID 1 transaction and runs no external hooks.
// An operator selects the user-service role and comes from the root-owned unit.
pub fn serve(trial: bool, operator: Option<&str>) -> Result<(), String> {
    if !geteuid().is_root() {
        return Err("broker server must be socket-activated as root".into());
    }
    if operator.is_some_and(|name| operator_uid(name).is_none()) {
        return Err("broker unit must name an existing unprivileged operator account".into());
    }
    let unit = match (operator.is_some(), trial) {
        (true, true) => USER_TRIAL_UNIT,
        (false, true) => "nut-guardian-broker-trial-client.service",
        (_, false) => "nut-guardian.service",
    };
    let credentials = peer(0).map_err(|error| error.to_string())?;
    // Duplicate stdio so this owned UnixStream cannot close the original stdio FD.
    let fd = nix::unistd::dup(0).map_err(|error| error.to_string())?;
    let mut io = unsafe { UnixStream::from_raw_fd(fd) };
    io.set_read_timeout(Some(Duration::from_secs(1)))
        .map_err(|error| error.to_string())?;
    io.set_write_timeout(Some(Duration::from_secs(1)))
        .map_err(|error| error.to_string())?;
    let mut refusal = None;
    let user_process = operator.and_then(|name| {
        verify_user_process(credentials, unit, name)
            .map_err(|reason| refusal = Some(reason))
            .ok()
    });
    let authorized = if operator.is_some() {
        user_process.is_some()
    } else {
        let matches = principal_matches(credentials, dedicated_uid(), named_main_pid(unit, None));
        if !matches {
            refusal = Some("caller is not the main process of the dedicated service");
        }
        matches
    };
    let result = if authorized {
        let mut request = [0; 2];
        let exact =
            io.read_exact(&mut request[..1]).is_ok() && matches!(io.read(&mut request[1..]), Ok(0));
        let peer_alive = user_process.as_ref().is_none_or(process_still_running);
        match (exact && peer_alive, request[0]) {
            (true, b'P') => true,
            (true, b'S') if trial => true,
            (true, b'S') => Command::new("/usr/bin/systemctl")
                .args(POWER_OFF)
                .env_clear()
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .status()
                .is_ok_and(|status| status.success()),
            _ => false,
        }
    } else {
        false
    };
    // Answer first. Logging must never delay a shutdown or its receipt.
    let replied = io.write_all(if result { b"Y" } else { b"N" });
    // The units send standard error to the journal. The caller sees one byte.
    if let Some(reason) = refusal {
        let _ = writeln!(
            io::stderr(),
            "nut-guardian: refused PID {} UID {}: {reason}",
            credentials.pid,
            credentials.uid
        );
    } else if !result {
        let _ = writeln!(
            io::stderr(),
            "nut-guardian: request failed or was malformed"
        );
    }
    replied.map_err(|error| format!("caller left before the answer: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn operator_account_must_be_named_unprivileged_and_well_formed() {
        for name in [
            "",
            "root",
            "-x",
            "a b",
            "a@.host",
            "Upper",
            "no-such-guardian-user",
        ] {
            assert_eq!(operator_uid(name), None, "{name}");
        }
        let account = User::from_uid(geteuid()).unwrap().unwrap();
        if !geteuid().is_root() {
            assert_eq!(operator_uid(&account.name), Some(account.uid.as_raw()));
        }
    }
    #[test]
    fn only_named_accounts_main_process_is_authorized() {
        let credential = |uid, pid| libc::ucred { uid, pid, gid: 100 };
        assert!(principal_matches(credential(42, 83), Some(42), Some(83)));
        assert!(!principal_matches(credential(42, 84), Some(42), Some(83)));
        assert!(!principal_matches(credential(100, 83), Some(42), Some(83)));
        let (local, _) = UnixStream::pair().unwrap();
        assert_eq!(
            peer(local.as_raw_fd()).unwrap().pid,
            std::process::id() as i32
        );
    }
}
