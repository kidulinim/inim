//! The agent socket (ADR-015 §2): `--agent-socket PATH`, a second socket for
//! agents under another user, in a container or in a sandbox. It takes agents'
//! tokens only; who may connect is decided by the file system. So the path is
//! checked before anything is made: whoever could put another directory or
//! socket in its place would collect the tokens.

use std::io::ErrorKind;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use tokio::net::UnixListener;

use crate::agents::SocketInfo;
use crate::router::SUN_PATH_MAX;

/// Exit status and text of a start that fails: 2 when the options are wrong
/// by themselves, 1 otherwise.
type Refusal = (u8, String);

/// What the options say, checked against the file system. Nothing is made.
pub fn check(
    path: Option<&Path>,
    group: Option<&str>,
    profile: &Path,
) -> Result<Option<SocketInfo>, Refusal> {
    let Some(path) = path else {
        return match group {
            None => Ok(None),
            Some(_) => Err((2, "--agent-socket-group needs --agent-socket".into())),
        };
    };
    if !path.is_absolute() {
        return Err((
            2,
            format!("--agent-socket {}: an absolute path", path.display()),
        ));
    }
    let no = |why: String| (1, format!("--agent-socket {}: {why}", path.display()));
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(no("not a file in a directory".into()));
    };
    if path.as_os_str().len() > SUN_PATH_MAX {
        return Err(no(format!("longer than {SUN_PATH_MAX} bytes")));
    }
    let real = std::fs::canonicalize(dir).map_err(|e| no(format!("its directory: {e}")))?;
    if real != dir {
        // A link on the way could be pointed elsewhere later.
        return Err(no(format!(
            "give the path without links and dots: {}",
            real.join(name).display()
        )));
    }
    check_directory(dir).map_err(no)?;
    let profile = real_path(profile).map_err(|e| no(format!("the profile directory: {e}")))?;
    if dir.starts_with(&profile) {
        return Err(no(
            "it lies in the profile directory, which agents must not see".into(),
        ));
    }
    if profile.starts_with(dir) {
        return Err(no(
            "its directory holds the profile directory: whoever gets the one gets the other".into(),
        ));
    }
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(no(e.to_string())),
        Ok(m) if !m.file_type().is_socket() => {
            return Err(no("something else is there; it is not touched".into()));
        }
        Ok(_) => match std::os::unix::net::UnixStream::connect(path) {
            // left behind by a daemon that was killed
            Err(e) if e.kind() == ErrorKind::ConnectionRefused => {}
            Ok(_) => return Err(no("somebody answers on it".into())),
            Err(e) => return Err(no(e.to_string())),
        },
    }
    let group = group.map(|g| group_id(g).map_err(no)).transpose()?;
    Ok(Some(SocketInfo {
        path: path.to_owned(),
        group,
    }))
}

/// The directory belongs to this user and nobody else writes there; what it
/// lies in, up to the root, belongs to this user or to root, and nobody else
/// writes there either, but for a sticky one such as `/tmp`.
fn check_directory(dir: &Path) -> Result<(), String> {
    let me = rustix::process::geteuid().as_raw();
    for (depth, d) in dir.ancestors().enumerate() {
        let m = std::fs::symlink_metadata(d).map_err(|e| format!("{}: {e}", d.display()))?;
        let mode = m.permissions().mode();
        if !m.is_dir() {
            return Err(format!("{} is no directory", d.display()));
        }
        let mine = m.uid() == me || (depth > 0 && m.uid() == 0);
        if !mine {
            return Err(format!("{} belongs to another user", d.display()));
        }
        let sticky = depth > 0 && mode & 0o1000 != 0;
        if mode & 0o022 != 0 && !sticky {
            return Err(format!(
                "others may write to {} (mode {:04o}); chmod go-w",
                d.display(),
                mode & 0o7777
            ));
        }
    }
    Ok(())
}

/// The path without links, also when its end does not exist yet.
fn real_path(p: &Path) -> std::io::Result<PathBuf> {
    let p = std::path::absolute(p)?;
    for a in p.ancestors() {
        match std::fs::canonicalize(a) {
            Ok(r) => return Ok(r.join(p.strip_prefix(a).unwrap_or(Path::new("")))),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(p)
}

/// A number, or a name in `/etc/group`.
fn group_id(g: &str) -> Result<u32, String> {
    if let Ok(n) = g.parse() {
        return Ok(n);
    }
    std::fs::read_to_string("/etc/group")
        .map_err(|e| format!("/etc/group: {e}"))?
        .lines()
        .find_map(|l| {
            let mut f = l.split(':');
            (f.next() == Some(g)).then(|| f.nth(1)?.parse().ok())?
        })
        .ok_or_else(|| format!("no group {g:?} in /etc/group"))
}

/// Makes the socket: 0600, or 0660 for the group.
pub fn bind(s: &SocketInfo) -> std::io::Result<UnixListener> {
    remove(s);
    let old = rustix::process::umask(rustix::fs::Mode::from_bits_truncate(0o177));
    let l = UnixListener::bind(&s.path);
    rustix::process::umask(old);
    let l = l?;
    let done = match s.group {
        None => std::fs::set_permissions(&s.path, std::fs::Permissions::from_mode(0o600)),
        // the group first: until then the socket is nobody else's
        Some(g) => std::os::unix::fs::chown(&s.path, None, Some(g)).and_then(|()| {
            std::fs::set_permissions(&s.path, std::fs::Permissions::from_mode(0o660))
        }),
    };
    if let Err(e) = done {
        remove(s);
        return Err(e);
    }
    Ok(l)
}

/// Removes the socket, and nothing else that may lie there.
pub fn remove(s: &SocketInfo) {
    if std::fs::symlink_metadata(&s.path).is_ok_and(|m| m.file_type().is_socket()) {
        let _ = std::fs::remove_file(&s.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_by_number_and_name() {
        assert_eq!(group_id("4242"), Ok(4242));
        assert_eq!(group_id("root"), Ok(0));
        assert!(group_id("no-such-group-here").is_err());
        assert!(group_id("").is_err());
    }

    #[test]
    fn a_path_whose_end_is_not_there_yet() {
        let t = tempfile::tempdir().expect("tmp");
        let real = std::fs::canonicalize(t.path()).expect("real");
        std::os::unix::fs::symlink(&real, real.join("link")).expect("link");
        assert_eq!(
            real_path(&real.join("link/a/b")).expect("path"),
            real.join("a/b")
        );
    }
}
