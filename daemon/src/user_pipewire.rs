//! A user's PipeWire, as root lets the sound broker into it.
//!
//! `/run/user/<uid>` is the user's: what a name in it leads to is theirs to choose, and to change at
//! any moment (a link to a file of root's, to somebody else's PipeWire). So the socket is opened
//! itself, once, and looked at; the ACL and the broker's connection go through that descriptor
//! (`/proc/self/fd`), which leads there and nowhere else. The broker needs no way into the directory.

use crate::unix;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Debug)]
pub struct UserPipeWire(File);

impl UserPipeWire {
    /// The PipeWire of `uid`, whose runtime directory is `runtime`.
    pub fn open(runtime: &Path, uid: u32) -> io::Result<UserPipeWire> {
        let path = runtime.join("pipewire-0");
        let f = File::options()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
            .open(&path)
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
        let m = f.metadata()?;
        if !m.file_type().is_socket() || m.uid() != uid {
            return Err(io::Error::other(format!(
                "{} is not a socket of theirs",
                path.display()
            )));
        }
        Ok(UserPipeWire(f))
    }

    /// Whether it runs: one that ended may have left its socket behind. (One that systemd starts when
    /// somebody comes starts now.)
    pub fn answers(&self) -> io::Result<()> {
        unix::knock(Path::new(&self.path()), Duration::from_secs(1))
            .map(drop)
            .map_err(|e| io::Error::new(e.kind(), format!("their PipeWire does not answer: {e}")))
    }

    /// Whether the account `broker` may connect to it.
    pub fn admit(&self, setfacl: &Path, broker: u32, yes: bool) -> io::Result<()> {
        let mut c = Command::new(setfacl);
        match yes {
            true => c.arg("-m").arg(format!("u:{broker}:rw")),
            false => c.arg("-x").arg(format!("u:{broker}")),
        };
        c.arg(self.path());
        self.give(&mut c);
        let st = c.stdin(Stdio::null()).stderr(Stdio::null()).status()?;
        match st.success() {
            true => Ok(()),
            false => Err(io::Error::other(format!("setfacl: {st}"))),
        }
    }

    /// What it is called in a process it was given to (`give`).
    pub fn path(&self) -> String {
        format!("/proc/self/fd/{}", self.0.as_raw_fd())
    }

    /// `c` will have it open: only while this is.
    pub fn give(&self, c: &mut Command) {
        let fd: RawFd = self.0.as_raw_fd();
        // SAFETY: fcntl is async-signal-safe, and changes a flag of the child's own copy.
        unsafe {
            c.pre_exec(move || match libc::fcntl(fd, libc::F_SETFD, 0) {
                -1 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};

    #[test]
    fn root_follows_no_link_a_user_leaves() {
        let dir = std::env::temp_dir().join(format!("hyprseat-pipewire-{}", std::process::id()));
        let (theirs, others) = (dir.join("theirs"), dir.join("others"));
        fs::create_dir_all(&theirs).unwrap();
        fs::create_dir_all(&others).unwrap();
        // SAFETY: plain query.
        let me = unsafe { libc::getuid() };
        let socket = theirs.join("pipewire-0");
        let refused = |uid| UserPipeWire::open(&theirs, uid).unwrap_err().to_string();
        assert!(refused(me).contains("pipewire-0"), "there is none");
        // somebody else's, or a file of root's
        let _hers = UnixListener::bind(others.join("pipewire-0")).unwrap();
        fs::File::create(others.join("policy"))
            .unwrap()
            .write_all(b"x")
            .unwrap();
        for target in ["pipewire-0", "policy"] {
            symlink(others.join(target), &socket).unwrap();
            assert!(refused(me).contains("not a socket of theirs"), "{target}");
            fs::remove_file(&socket).unwrap();
        }
        fs::hard_link(others.join("policy"), &socket).unwrap();
        assert!(refused(me).contains("not a socket of theirs"));
        fs::remove_file(&socket).unwrap();
        let listener = UnixListener::bind(&socket).unwrap();
        assert!(refused(me + 1).contains("not a socket of theirs"));

        // theirs: what comes to be called so later changes nothing
        let it = UserPipeWire::open(&theirs, me).unwrap();
        fs::rename(&socket, theirs.join("moved")).unwrap();
        symlink(others.join("policy"), &socket).unwrap();
        let _through = UnixStream::connect(it.path()).unwrap();
        listener.set_nonblocking(true).unwrap();
        listener.accept().expect("the socket that was looked at");
        if Path::new("/usr/bin/setfacl").exists() {
            it.admit(Path::new("/usr/bin/setfacl"), 65534, true)
                .unwrap();
            let has = |p: &Path| crate::broker::acl_has(p, 65534);
            assert!(has(&theirs.join("moved")) && !has(&others.join("policy")));
            it.admit(Path::new("/usr/bin/setfacl"), 65534, false)
                .unwrap();
            assert!(!has(&theirs.join("moved")));
        } else {
            eprintln!("skipped: setfacl is not installed");
        }
        let mode = fs::metadata(others.join("policy"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o022, 0, "{mode:o}");
        fs::remove_dir_all(&dir).unwrap();
    }
}
