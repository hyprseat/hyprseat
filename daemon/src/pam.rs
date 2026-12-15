//! The little of libpam a seat needs: authentication with a password the login screen collected (the
//! only thing the conversation ever answers), account checks, session open and close. Sessions the
//! daemon's policy authorizes by itself (`start --user`, the login screen's own) authenticate
//! nobody.

use crate::secret::Secret;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::ptr;

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

#[repr(C)]
struct PamConv {
    conv: extern "C" fn(c_int, *mut *const PamMessage, *mut *mut PamResponse, *mut c_void) -> c_int,
    appdata_ptr: *mut c_void,
}

#[repr(C)]
struct PamHandle {
    _private: [u8; 0],
}

const PAM_SUCCESS: c_int = 0;
const PAM_BUF_ERR: c_int = 5;
const PAM_CONV_ERR: c_int = 19;
const PAM_DISALLOW_NULL_AUTHTOK: c_int = 0x0001;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;
const PAM_ESTABLISH_CRED: c_int = 0x0002;
const PAM_DELETE_CRED: c_int = 0x0004;

#[link(name = "pam")]
extern "C" {
    fn pam_start_confdir(
        service: *const c_char,
        user: *const c_char,
        conv: *const PamConv,
        confdir: *const c_char,
        pamh: *mut *mut PamHandle,
    ) -> c_int;
    fn pam_end(pamh: *mut PamHandle, status: c_int) -> c_int;
    fn pam_authenticate(pamh: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_acct_mgmt(pamh: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_setcred(pamh: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_open_session(pamh: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_close_session(pamh: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_putenv(pamh: *mut PamHandle, name_value: *const c_char) -> c_int;
    fn pam_getenvlist(pamh: *mut PamHandle) -> *mut *mut c_char;
    fn pam_strerror(pamh: *mut PamHandle, errnum: c_int) -> *const c_char;
}

/// What the conversation may answer: the password while authenticating, nothing otherwise.
struct Answers {
    password: Option<Secret>,
}

/// Answers a password prompt with the password, if there is one; takes informational messages
/// without showing them; refuses any other question, which fails what asked it.
extern "C" fn conversation(
    n: c_int,
    msgs: *mut *const PamMessage,
    resp: *mut *mut PamResponse,
    data: *mut c_void,
) -> c_int {
    if n <= 0 || msgs.is_null() || resp.is_null() || data.is_null() {
        return PAM_CONV_ERR;
    }
    // SAFETY: data is the Answers the session owns, alive as long as its handle.
    let answers = unsafe { &*(data as *const Answers) };
    // SAFETY: calloc'd array of n responses, which PAM frees.
    let out =
        unsafe { libc::calloc(n as usize, std::mem::size_of::<PamResponse>()) } as *mut PamResponse;
    if out.is_null() {
        return PAM_BUF_ERR;
    }
    for i in 0..n as usize {
        // Linux-PAM passes an array of pointers to messages
        // SAFETY: n valid message pointers.
        let style = unsafe { (**msgs.add(i)).msg_style };
        match (style, &answers.password) {
            (PAM_PROMPT_ECHO_OFF, Some(pw)) => {
                // SAFETY: a NUL-terminated copy PAM frees (and pam_unix wipes).
                let copy = unsafe { libc::calloc(pw.len() + 1, 1) } as *mut u8;
                if copy.is_null() {
                    free_responses(out, i);
                    return PAM_BUF_ERR;
                }
                // SAFETY: copy has room for the password and its NUL.
                unsafe { ptr::copy_nonoverlapping(pw.as_bytes().as_ptr(), copy, pw.len()) };
                // SAFETY: within the array.
                unsafe { (*out.add(i)).resp = copy.cast() };
            }
            (PAM_ERROR_MSG | PAM_TEXT_INFO, _) => {}
            _ => {
                free_responses(out, i);
                return PAM_CONV_ERR;
            }
        }
    }
    // SAFETY: resp is PAM's out pointer.
    unsafe { *resp = out };
    PAM_SUCCESS
}

/// Frees the first `n` answers and the array, wiping the answers first.
fn free_responses(out: *mut PamResponse, n: usize) {
    for i in 0..n {
        // SAFETY: entries before i were filled by us (or left null).
        unsafe {
            let r = (*out.add(i)).resp;
            if !r.is_null() {
                let len = libc::strlen(r);
                for j in 0..len {
                    ptr::write_volatile(r.add(j), 0);
                }
                libc::free(r.cast());
            }
        }
    }
    // SAFETY: calloc'd by us.
    unsafe { libc::free(out.cast()) };
}

pub struct Session {
    pamh: *mut PamHandle,
    open: bool,
    cred: bool,
    last: c_int,
    /// The conversation's data: boxed, its address is in the handle.
    answers: Box<Answers>,
}

impl Session {
    fn check(&mut self, what: &str, rc: c_int) -> Result<(), String> {
        self.last = rc;
        if rc == PAM_SUCCESS {
            return Ok(());
        }
        // SAFETY: live handle; pam_strerror returns a static string.
        let msg = unsafe { CStr::from_ptr(pam_strerror(self.pamh, rc)) };
        Err(format!("{what}: {}", msg.to_string_lossy()))
    }

    /// Opens a session of `service` for `user` without authenticating anyone: `begin`, `account`,
    /// `open_session`.
    pub fn open(
        service: &str,
        user: &str,
        confdir: Option<&Path>,
        env: &[String],
    ) -> Result<Session, String> {
        let mut s = Session::begin(service, user, confdir, env, None)?;
        s.account()?;
        s.open_session()?;
        Ok(s)
    }

    /// Starts a transaction of `service` for `user`, with `env` (`NAME=value`) set for the modules
    /// (pam_systemd reads `XDG_SESSION_TYPE` and friends) and the password `authenticate` gives
    /// when asked. `confdir`: where the service file is, instead of /etc/pam.d (tests).
    pub fn begin(
        service: &str,
        user: &str,
        confdir: Option<&Path>,
        env: &[String],
        password: Option<Secret>,
    ) -> Result<Session, String> {
        let service = CString::new(service).map_err(|_| "bad service name")?;
        let user = CString::new(user).map_err(|_| "bad user name")?;
        let confdir = match confdir {
            Some(d) => {
                Some(CString::new(d.as_os_str().as_encoded_bytes()).map_err(|_| "bad confdir")?)
            }
            None => None,
        };
        let mut answers = Box::new(Answers { password });
        let conv = PamConv {
            conv: conversation,
            appdata_ptr: (&mut *answers as *mut Answers).cast(),
        };
        let mut pamh = ptr::null_mut();
        // SAFETY: valid strings, a conversation (PAM copies the struct; its data is boxed and lives
        // as long as the handle), an out pointer.
        let rc = unsafe {
            pam_start_confdir(
                service.as_ptr(),
                user.as_ptr(),
                &conv,
                confdir.as_ref().map_or(ptr::null(), |c| c.as_ptr()),
                &mut pamh,
            )
        };
        if rc != PAM_SUCCESS || pamh.is_null() {
            return Err(format!("pam_start failed ({rc})"));
        }
        let mut s = Session {
            pamh,
            open: false,
            cred: false,
            last: PAM_SUCCESS,
            answers,
        };
        for kv in env {
            let kv = CString::new(kv.as_str()).map_err(|_| "bad environment entry")?;
            // SAFETY: live handle, valid string (PAM copies it).
            let rc = unsafe { pam_putenv(s.pamh, kv.as_ptr()) };
            s.check("pam_putenv", rc)?;
        }
        Ok(s)
    }

    /// Checks the password; it is wiped afterwards, whatever the outcome.
    pub fn authenticate(&mut self) -> Result<(), String> {
        // SAFETY: live handle.
        let rc = unsafe { pam_authenticate(self.pamh, PAM_DISALLOW_NULL_AUTHTOK) };
        self.answers.password = None;
        self.check("authentication", rc)
    }

    /// The account may log in now (not expired, not locked...).
    pub fn account(&mut self) -> Result<(), String> {
        // SAFETY: live handle.
        let rc = unsafe { pam_acct_mgmt(self.pamh, 0) };
        self.check("account", rc)
    }

    pub fn open_session(&mut self) -> Result<(), String> {
        // SAFETY: live handle.
        // optional: it runs the auth stack's credential hooks, and a stack with nothing to
        // authenticate (the daemon's policy authorized the seat) may have none
        let rc = unsafe { pam_setcred(self.pamh, PAM_ESTABLISH_CRED) };
        self.cred = rc == PAM_SUCCESS;
        // SAFETY: live handle.
        let rc = unsafe { pam_open_session(self.pamh, 0) };
        self.check("session", rc)?;
        self.open = true;
        Ok(())
    }

    /// The environment the modules set up (`XDG_RUNTIME_DIR`, `XDG_SESSION_ID`, ...).
    pub fn env(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        // SAFETY: live handle; the list and its strings are ours to free.
        unsafe {
            let list = pam_getenvlist(self.pamh);
            if list.is_null() {
                return out;
            }
            let mut p = list;
            while !(*p).is_null() {
                let kv = CStr::from_ptr(*p).to_string_lossy().into_owned();
                if let Some((k, v)) = kv.split_once('=') {
                    out.push((k.to_string(), v.to_string()));
                }
                libc::free((*p).cast());
                p = p.add(1);
            }
            libc::free(list.cast());
        }
        out
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: live handle, ended exactly once, here.
        unsafe {
            if self.open {
                pam_close_session(self.pamh, 0);
            }
            if self.cred {
                pam_setcred(self.pamh, PAM_DELETE_CRED);
            }
            pam_end(self.pamh, self.last);
        }
    }
}
