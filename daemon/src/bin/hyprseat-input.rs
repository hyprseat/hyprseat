//! Development tool (root): drives the input isolation of hyprseatd directly, for tests.
//!
//!   hyprseat-input list
//!   hyprseat-input isolate <seat> <port>:<vendor>:<product>...
//!   hyprseat-input release <seat> <port>:<vendor>:<product>...
//!   hyprseat-input check <seat> <port>:<vendor>:<product>...
//!
//! `--allow-port <port>` (repeatable, before the command) allows a port the firmware does not
//! report removable, as root's policy will.

use hyprseatd::input::{self, Host, UsbId};
use std::process::ExitCode;

fn parse(arg: &str) -> Option<UsbId> {
    let mut it = arg.splitn(3, ':');
    Some(UsbId {
        port: it.next()?.into(),
        vendor: it.next()?.into(),
        product: it.next()?.into(),
    })
}

fn run(mut args: &[String]) -> Result<(), String> {
    let mut host = Host::real();
    while args.first().map(String::as_str) == Some("--allow-port") {
        host.allow_ports
            .push(args.get(1).ok_or("--allow-port needs a port")?.clone());
        args = &args[2..];
    }
    let ids = || -> Result<Vec<UsbId>, String> {
        args.get(2..)
            .unwrap_or_default()
            .iter()
            .map(|a| parse(a).ok_or(format!("bad device {a:?}")))
            .collect()
    };
    let seat = || args.get(1).cloned().ok_or("missing seat".to_string());
    match args.first().map(String::as_str) {
        Some("list") => {
            for d in input::list(&host).map_err(|e| e.to_string())? {
                println!("{}:{}:{}\t{:?}\t{}", d.id.port, d.id.vendor, d.id.product, d.removable, d.name);
            }
            Ok(())
        }
        Some("isolate") => {
            let devs = input::isolate(&host, &seat()?, &ids()?).map_err(|e| e.to_string())?;
            for d in devs {
                for n in input::nodes(&host, &d).map_err(|e| e.to_string())? {
                    println!("{}\t{:?}\t{}", d.id.port, n.kind, n.path.display());
                }
            }
            Ok(())
        }
        Some("release") => input::release(&host, &seat()?, &ids()?).map_err(|e| e.to_string()),
        Some("check") => {
            let seat = seat()?;
            let mut v = Vec::new();
            for id in ids()? {
                let d = input::resolve(&host, &id).map_err(|e| e.to_string())?;
                v.extend(input::check_isolated(&host, &d, &seat, &[]).map_err(|e| e.to_string())?);
            }
            if v.is_empty() { Ok(()) } else { Err(v.join("\n")) }
        }
        Some("check-released") => {
            let seat = seat()?;
            let mut v = Vec::new();
            for id in ids()? {
                let d = input::resolve(&host, &id).map_err(|e| e.to_string())?;
                v.extend(input::check_released(&host, &d, &seat).map_err(|e| e.to_string())?);
            }
            if v.is_empty() {
                Ok(())
            } else {
                Err(v.join("\n"))
            }
        }
        _ => Err("usage: hyprseat-input list | isolate|release|check|check-released <seat> <port>:<vendor>:<product>...".into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hyprseat-input: {e}");
            ExitCode::FAILURE
        }
    }
}
