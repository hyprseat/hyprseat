//! The app's way to hyprseatd: requests on a worker thread, and the events of a watch connection.

use std::path::PathBuf;
use std::time::Duration;

use gtk::gio;
use hyprseatd::api::{self, Op, Request, Response};
use hyprseatd::unix;

fn socket() -> PathBuf {
    std::env::var_os("HYPRSEAT_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| api::SOCKET.into())
}

fn send(sock: &std::os::fd::OwnedFd, op: Op, wait: Duration) -> Result<Response, String> {
    let req = serde_json::to_vec(&Request {
        v: api::VERSION,
        op,
    })
    .map_err(|e| e.to_string())?;
    unix::send(sock, &req, &[]).map_err(|e| e.to_string())?;
    let d = unix::recv(sock, api::MAX_MESSAGE, Some(wait)).map_err(|e| e.to_string())?;
    if d.hangup() {
        return Err("Hyprseat's service hung up".into());
    }
    let r: Response = serde_json::from_slice(&d.data).map_err(|e| e.to_string())?;
    match r.error {
        Some(e) if !r.ok => Err(e.message),
        _ => Ok(r),
    }
}

fn connect() -> Result<std::os::fd::OwnedFd, String> {
    unix::connect(&socket()).map_err(|_| "Hyprseat's service is not running".to_string())
}

/// One request, blocking (starting a seat waits for its compositor: up to two minutes).
pub fn call(op: Op) -> Result<Response, String> {
    send(&connect()?, op, Duration::from_secs(120))
}

/// One request, off the main thread: the answer even when it is a refusal (to read `busy`), or why
/// there is none.
pub async fn ask_raw(op: Op) -> Result<Response, String> {
    gio::spawn_blocking(move || {
        let sock = connect()?;
        let req = serde_json::to_vec(&Request {
            v: api::VERSION,
            op,
        })
        .map_err(|e| e.to_string())?;
        unix::send(&sock, &req, &[]).map_err(|e| e.to_string())?;
        let d = unix::recv(&sock, api::MAX_MESSAGE, Some(Duration::from_secs(120)))
            .map_err(|e| e.to_string())?;
        if d.hangup() {
            return Err("Hyprseat's service hung up".to_string());
        }
        serde_json::from_slice::<Response>(&d.data).map_err(|e| e.to_string())
    })
    .await
    .unwrap_or_else(|_| Err("the request failed".into()))
}

/// One request, off the main thread.
pub async fn ask(op: Op) -> Result<Response, String> {
    gio::spawn_blocking(move || call(op))
        .await
        .unwrap_or_else(|_| Err("the request failed".into()))
}

/// Something changed (the kind, or "all" after the service came back): from a watch connection,
/// reconnected whenever the service goes and comes back.
pub fn watch() -> async_channel::Receiver<String> {
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || loop {
        if let Ok(sock) = connect() {
            if send(&sock, Op::Watch, Duration::from_secs(10)).is_ok() {
                if tx.send_blocking("all".into()).is_err() {
                    return;
                }
                loop {
                    let Ok(d) = unix::recv(&sock, api::MAX_MESSAGE, None) else {
                        break;
                    };
                    if d.hangup() {
                        break;
                    }
                    let Ok(e) = serde_json::from_slice::<api::Event>(&d.data) else {
                        continue;
                    };
                    if tx.send_blocking(e.event).is_err() {
                        return;
                    }
                }
                if tx.send_blocking("gone".into()).is_err() {
                    return;
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    });
    rx
}
