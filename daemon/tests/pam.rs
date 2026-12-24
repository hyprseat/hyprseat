//! The PAM conversation, with the computer's own libpam and services of the test's.

use std::cell::RefCell;
use std::fs;
use std::rc::Rc;

use hyprseatd::pam::{Session, Tell};
use hyprseatd::secret::Secret;

/// What a login of the service `lines` ends in, and what it told the person. A file `said` is next to
/// the service (`DIR`).
fn login(name: &str, lines: &str, said: &str) -> (Result<(), String>, Vec<String>) {
    let d = std::env::temp_dir().join(format!("hyprseat-pam-{name}-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("seat"), lines.replace("DIR", d.to_str().unwrap())).unwrap();
    fs::write(d.join("said"), said).unwrap();
    let password = Secret::new(b"synthetic".to_vec());
    let told = Rc::new(RefCell::new(Vec::new()));
    let hears = Rc::clone(&told);
    let tell: Tell = Box::new(move |line| hears.borrow_mut().push(line.to_string()));
    let mut s = Session::begin("seat", "root", Some(&d), &[], Some((password, tell))).unwrap();
    let r = s.authenticate().and_then(|()| s.account());
    drop(s);
    fs::remove_dir_all(&d).unwrap();
    (r, told.take())
}

#[test]
fn who_is_refused_is_told_why() {
    let (r, told) = login(
        "locked",
        "auth required pam_echo.so The account is locked due to 3 failed logins.\n\
         auth required pam_echo.so (10 minutes left to unlock)\n\
         auth required pam_deny.so\n",
        "",
    );
    assert!(r.unwrap_err().starts_with("authentication: "));
    assert_eq!(
        told,
        [
            "The account is locked due to 3 failed logins.",
            "(10 minutes left to unlock)"
        ]
    );
    // no way to ask for a new password on a login screen: that much is said
    let (r, told) = login(
        "expired",
        "auth required pam_permit.so\naccount required pam_debug.so acct=new_authtok_reqd\n",
        "",
    );
    assert!(r.unwrap_err().starts_with("account: "));
    let last = told.last().unwrap();
    assert!(last.contains("has to be changed"), "{told:?}");
    let (r, told) = login(
        "fine",
        "auth required pam_permit.so\naccount required pam_permit.so\n",
        "",
    );
    assert_eq!((r, told), (Ok(()), Vec::new()));
}

#[test]
fn a_module_that_goes_on_talking_is_heard_for_a_while() {
    let says = "auth required pam_echo.so file=DIR/said\n".repeat(20);
    let lines = says + "auth required pam_permit.so\naccount required pam_permit.so\n";
    let said = format!("\x1b[2J\nlook\r\nat this: {}", "x".repeat(300));
    let (r, told) = login("talks", &lines, &said);
    assert_eq!(r, Ok(()));
    assert_eq!(told.len(), 16);
    // each a line, and one a login screen has room for
    let line = format!("[2J look  at this: {}", "x".repeat(300));
    assert!(told.iter().all(|t| *t == line[..200]), "{told:?}");
}
