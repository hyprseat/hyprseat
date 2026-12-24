//! Bytes that must not outlive their use, such as a password on its way to PAM: wiped on drop, never
//! printed.

use std::fmt;

#[derive(PartialEq, Eq)]
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(bytes: Vec<u8>) -> Self {
        Secret(bytes)
    }

    /// `len` zero bytes to read into (`as_mut_bytes`): what is read there is wiped with it.
    pub fn zeroed(len: usize) -> Self {
        Secret(vec![0; len])
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn as_mut_bytes(&mut self) -> &mut [u8] {
        &mut self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Appends without leaving a copy behind: grows in place if it can, otherwise moves into a
    /// larger buffer and wipes the old one.
    pub fn extend(&mut self, bytes: &[u8]) {
        if self.0.capacity() - self.0.len() < bytes.len() {
            let mut bigger = Vec::with_capacity((self.0.len() + bytes.len()).max(64) * 2);
            bigger.extend_from_slice(&self.0);
            wipe(&mut self.0);
            self.0 = bigger;
        }
        self.0.extend_from_slice(bytes);
    }
}

fn wipe(v: &mut Vec<u8>) {
    let cap = v.capacity();
    let p = v.as_mut_ptr();
    for i in 0..cap {
        // SAFETY: within the allocation; volatile so that the writes are not optimized away.
        unsafe { std::ptr::write_volatile(p.add(i), 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    v.clear();
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Keeps this process's memory, and the secrets it passes on, out of core dumps and away from the
/// other processes of its account (`PR_SET_DUMPABLE` 0): its /proc entries become root's, and only
/// root may trace it. It lasts until the process changes its credentials or runs another program:
/// what it starts for a user is dumpable again.
pub fn undumpable() -> std::io::Result<()> {
    // SAFETY: plain prctl with integer arguments.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Secret({} bytes)", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undumpable_lasts_for_the_process() {
        // in a child: the flag is the whole process's, and the tests share one
        // SAFETY: the child makes only raw syscalls before _exit (no allocation, no locks).
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork: {}", std::io::Error::last_os_error());
        if pid == 0 {
            let set = undumpable().is_ok();
            // SAFETY: plain query; then the child ends without running anything of the parent's.
            let now = unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) };
            unsafe { libc::_exit(if set && now == 0 { 0 } else { 1 }) };
        }
        let mut status = 0;
        // SAFETY: our own child.
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        assert!(
            libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
            "the child is still dumpable ({status:#x})"
        );
        // SAFETY: plain query.
        assert_ne!(
            unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) },
            0,
            "the tests' own process"
        );
    }

    #[test]
    fn a_secret_is_never_printed() {
        let s = Secret::new(b"synthetic".to_vec());
        assert_eq!(format!("{s:?}"), "Secret(9 bytes)");
    }
}
