//! Development tool (root): drives the input isolation of hyprseatd directly, for tests.
//!
//!   hyprseat-input list
//!   hyprseat-input hdmi        (the HDMI audio of discrete GPUs, and which PCM plays where)
//!   hyprseat-input isolate <seat> <claim>...
//!   hyprseat-input release <seat> <claim>...
//!   hyprseat-input check|check-released <seat> <claim>...
//!
//! A claim is `<port>:<vendor>:<product>` (a device, or a hub with its subtree) or `<port>`.
//!
//! `--allow-port <port>` (repeatable, before the command) allows a port the firmware does not
//! report removable, as root's policy will.

use hyprseatd::audio;
use hyprseatd::input::{self, Claim, Host, UsbDevice};
use std::process::ExitCode;

fn present(host: &Host, c: &Claim) -> Result<UsbDevice, String> {
    input::resolve_claim(host, c).map_err(|e| e.to_string())?;
    input::present(host, c).ok_or(format!("nothing on {c}"))
}

fn run(mut args: &[String]) -> Result<(), String> {
    let mut host = Host::real();
    while args.first().map(String::as_str) == Some("--allow-port") {
        host.allow_ports
            .push(args.get(1).ok_or("--allow-port needs a port")?.clone());
        args = &args[2..];
    }
    let ids = || -> Result<Vec<Claim>, String> {
        args.get(2..)
            .unwrap_or_default()
            .iter()
            .map(|a| Claim::parse(a).ok_or(format!("bad claim {a:?}")))
            .collect()
    };
    let seat = || args.get(1).cloned().ok_or("missing seat".to_string());
    match args.first().map(String::as_str) {
        Some("list") => {
            for d in input::list(&host).map_err(|e| e.to_string())? {
                let hub = if d.hub { "hub" } else { "-" };
                println!(
                    "{}\t{:?}\t{hub}\t{}",
                    Claim::device(&d.id),
                    d.removable,
                    d.name
                );
            }
            Ok(())
        }
        Some("hdmi") => {
            for c in audio::hdmi_cards(&host).map_err(|e| e.to_string())? {
                println!(
                    "card {} ({}): {} connectors",
                    c.card,
                    c.pci,
                    c.connectors.len()
                );
            }
            let outs =
                audio::hdmi_outputs(&host, |card, pcm| audio::read_eld(&host, card, pcm).ok())
                    .map_err(|e| e.to_string())?;
            for o in outs {
                println!(
                    "{}\tcard {} pcm {}\t{}",
                    o.connector,
                    o.card,
                    o.pcm,
                    o.node()
                );
            }
            Ok(())
        }
        Some("isolate") => {
            let claims = ids()?;
            input::isolate(&host, &seat()?, &claims, None).map_err(|e| e.to_string())?;
            for c in &claims {
                if let Some(d) = input::present(&host, c) {
                    for n in input::nodes(&host, &d).map_err(|e| e.to_string())? {
                        println!("{}\t{:?}\t{}", d.id.port, n.kind, n.path.display());
                    }
                }
            }
            Ok(())
        }
        Some("release") => input::release(&host, &seat()?, &ids()?).map_err(|e| e.to_string()),
        Some("check") => {
            let seat = seat()?;
            let mut v = Vec::new();
            for id in ids()? {
                let d = present(&host, &id)?;
                v.extend(
                    input::check_isolated(&host, &d, &seat, &[], None)
                        .map_err(|e| e.to_string())?,
                );
            }
            if v.is_empty() {
                Ok(())
            } else {
                Err(v.join("\n"))
            }
        }
        Some("check-released") => {
            let seat = seat()?;
            let mut v = Vec::new();
            for id in ids()? {
                let d = present(&host, &id)?;
                v.extend(input::check_released(&host, &d, &seat).map_err(|e| e.to_string())?);
            }
            if v.is_empty() {
                Ok(())
            } else {
                Err(v.join("\n"))
            }
        }
        _ => Err(
            "usage: hyprseat-input list | isolate|release|check|check-released <seat> <claim>..."
                .into(),
        ),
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
