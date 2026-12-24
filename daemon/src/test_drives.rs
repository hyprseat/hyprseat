//! For the tests: a USB tree of a test's own, with sticks and card readers in it, and tools that only
//! write down how they were called.

use std::fs;
use std::io;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;
use std::sync::Arc;

use crate::input::{Claim, Host};
use crate::seat;
use crate::storage::{Config, Mount, Storage};
use crate::volumes::Tools;

/// What udev says of an encrypted stick, and of one with files.
pub const LUKS: &str = "E:ID_FS_TYPE=crypto_LUKS\nE:ID_FS_USAGE=crypto\n";
pub const FOTO: &str =
    "E:ID_FS_TYPE=exfat\nE:ID_FS_USAGE=filesystem\nE:ID_FS_LABEL=FOTO\nE:ID_FS_UUID=1234-5678\n";

pub struct Drives {
    pub root: PathBuf,
    /// What the kernel says to who mounts something.
    pub mount: Mount,
}

impl Drop for Drives {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Drives {
    pub fn new(name: &str) -> Drives {
        let root =
            std::env::temp_dir().join(format!("hyprseat-drives-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in ["sys/bus/usb/devices", "sys/class/block", "dev", "rules"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        let f = Drives {
            root,
            // (as to anybody who is not root)
            mount: |_, _, _, _, _| Err(io::Error::from_raw_os_error(libc::EPERM)),
        };
        let root = f.root.display();
        for tool in ["cryptsetup", "wipefs", "sfdisk", "mkfs.exfat"] {
            // "(held)": the service has the disk open while the tool runs
            f.write(
                &format!("bin/{tool}"),
                &format!(
                    r#"#!/bin/sh
for d; do :; done
held=
ls -l "/proc/$PPID/fd" 2>/dev/null | grep -q -- "-> ${{d%1}}\$" && held=" (held)"
echo "{tool} $*$held" >> "{root}/ran"
[ ! -e "{root}/on/{tool}" ] || . "{root}/on/{tool}"
"#
                ),
            );
            let bin = f.root.join("bin").join(tool);
            fs::set_permissions(bin, fs::Permissions::from_mode(0o755)).unwrap();
        }
        // (what the kernel does of the table)
        f.on("sfdisk", ": > \"${d}1\"");
        f
    }

    /// What `tool` does besides writing down how it was called, as a shell script (`$d`: its last
    /// argument, the disk or partition).
    pub fn on(&self, tool: &str, does: &str) {
        self.write(&format!("on/{tool}"), does);
    }

    pub fn write(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    pub fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.root.join(rel)).unwrap()
    }

    /// The directory of the device at `port`, under the hubs it goes through.
    pub fn dir(port: &str) -> String {
        let bus = port.split('-').next().unwrap();
        let mut dir = format!("sys/devices/pci0000:00/0000:00:14.0/usb{bus}");
        for (i, _) in port.match_indices('.').chain([(port.len(), "")]) {
            dir += &format!("/{}", &port[..i]);
        }
        dir
    }

    pub fn usb(&self, id: &str, class: &str) {
        let c = Claim::parse(id).unwrap();
        let (vendor, product) = c.kind.unwrap();
        let dir = Drives::dir(&c.port);
        self.write(&format!("{dir}/idVendor"), &vendor);
        self.write(&format!("{dir}/idProduct"), &product);
        self.write(&format!("{dir}/product"), "Test");
        self.write(&format!("{dir}/removable"), "removable");
        self.write(&format!("{dir}/bDeviceClass"), class);
        symlink(
            self.root.join(dir),
            self.root.join("sys/bus/usb/devices").join(&c.port),
        )
        .unwrap();
    }

    /// Port `n` of the hub at `hub`: what is claimed there is not plugged in.
    pub fn hub_port(&self, hub: &str, n: u32) {
        let dir = format!("{}/{hub}:1.0/{hub}-port{n}", Drives::dir(hub));
        self.write(&format!("{dir}/connect_type"), "unknown");
    }

    /// Unplugs what is at `port`, and what is on it.
    pub fn unplug(&self, port: &str) {
        fs::remove_file(self.root.join("sys/bus/usb/devices").join(port)).unwrap();
        // (put aside: what is plugged in next has inodes of its own, as in /sys)
        let mut gone = (0..).map(|n| self.root.join(format!("unplugged{n}")));
        let gone = gone.find(|p| !p.exists()).unwrap();
        fs::rename(self.root.join(Drives::dir(port)), gone).unwrap();
    }

    /// Makes two ports one USB 3 connector: `ports` (`3-2`, or `3-2.1` on a hub) of two buses.
    pub fn connector(&self, ports: (&str, &str)) {
        let dir = |port: &str| {
            let (hub, n) = port.rsplit_once(['-', '.']).unwrap();
            let hub = if port.contains('.') {
                hub.to_string()
            } else {
                let usb = self.root.join(Drives::dir(port));
                let link = self.root.join(format!("sys/bus/usb/devices/usb{hub}"));
                fs::create_dir_all(usb.parent().unwrap()).unwrap();
                if !link.exists() {
                    symlink(usb.parent().unwrap(), link).unwrap();
                }
                format!("usb{hub}")
            };
            let on = match hub.strip_prefix("usb") {
                Some(bus) => format!("{bus}-0:1.0"),
                None => format!("{hub}:1.0"),
            };
            let d = self.root.join("sys/bus/usb/devices").join(&hub);
            let d = fs::canonicalize(d).unwrap();
            let d = d.join(on).join(format!("{hub}-port{n}"));
            fs::create_dir_all(&d).unwrap();
            d
        };
        let (a, b) = (dir(ports.0), dir(ports.1));
        symlink(&b, a.join("peer")).unwrap();
        symlink(&a, b.join("peer")).unwrap();
    }

    /// The SCSI host of the drive at `port`, and the directory of the disk in one of its slots.
    pub fn host_of(port: &str) -> String {
        format!("{}/{port}:1.0/host6", Drives::dir(port))
    }

    pub fn disk(port: &str, slot: u32, disk: &str) -> String {
        let host = Drives::host_of(port);
        format!("{host}/target6:0:0/6:0:0:{slot}/block/{disk}")
    }

    /// A stick with one partition: `sda`, `sda1`.
    pub fn stick(&self, id: &str, disk: &str, minor: u32, seq: Option<u64>, udev: &str) {
        self.usb(id, "00");
        let port = id.split(':').next().unwrap();
        let dir = Drives::dir(port);
        self.write(&format!("{dir}/{port}:1.0/bInterfaceClass"), "08\n");
        self.write(
            &format!("{}/scsi_host/host6/scan", Drives::host_of(port)),
            "",
        );
        self.slot(port, 0, (disk, minor), seq, udev);
    }

    /// A slot of a card reader (`stick` makes the reader with its first), with a card of one
    /// partition in it.
    pub fn slot(
        &self,
        port: &str,
        slot: u32,
        (disk, minor): (&str, u32),
        seq: Option<u64>,
        udev: &str,
    ) {
        let dir = Drives::disk(port, slot, disk);
        for (dir, name, minor, size) in [
            (dir.clone(), disk.to_string(), minor, 131072),
            (
                format!("{dir}/{disk}1"),
                format!("{disk}1"),
                minor + 1,
                129024,
            ),
        ] {
            self.write(&format!("{dir}/dev"), &format!("8:{minor}\n"));
            self.write(&format!("{dir}/uevent"), &format!("DEVNAME={name}\n"));
            self.write(&format!("{dir}/size"), &format!("{size}\n"));
            symlink(
                self.root.join("sys/class/block"),
                self.root.join(&dir).join("subsystem"),
            )
            .unwrap();
            let by_number = self.root.join(format!("sys/dev/block/8:{minor}"));
            fs::create_dir_all(by_number.parent().unwrap()).unwrap();
            let _ = fs::remove_file(&by_number);
            symlink(self.root.join(&dir), by_number).unwrap();
        }
        self.write(&format!("{dir}/{disk}1/partition"), "1\n");
        self.write(&format!("{dir}/{disk}1/start"), "2048\n");
        if let Some(n) = seq {
            self.write(&format!("{dir}/diskseq"), &format!("{n}\n"));
        }
        self.write(&format!("{dir}/removable"), "1\n");
        self.write(&format!("{dir}/../../delete"), "");
        symlink("../..", self.root.join(&dir).join("device")).unwrap();
        self.card(disk, 1 << 20, 0x12345678);
        self.write(&format!("udev/b8:{}", minor + 1), udev);
    }

    /// The card that is in a slot now: an exFAT filesystem of that serial number (`FOTO`'s: 0x12345678)
    /// at the byte `at`.
    pub fn card(&self, disk: &str, at: usize, serial: u32) {
        let mut card = vec![0; at + 4096];
        card[at + 100..][..4].copy_from_slice(&serial.to_le_bytes());
        fs::write(self.root.join("dev").join(disk), card).unwrap();
    }

    pub fn host(&self) -> Host {
        Host {
            sys: self.root.join("sys"),
            dev: self.root.join("dev"),
            proc_: self.root.join("proc"),
            udev_data: self.root.join("udev"),
            rules_dir: self.root.join("rules"),
            udevadm: None,
            allow_ports: Vec::new(),
            broker: None,
            halves: Default::default(),
        }
    }

    pub fn tools(&self) -> Tools {
        let bin = self.root.join("bin");
        Tools {
            cryptsetup: bin.join("cryptsetup"),
            wipefs: bin.join("wipefs"),
            sfdisk: bin.join("sfdisk"),
            sbin: bin,
            udevadm: None,
        }
    }

    pub fn storage(&self) -> Arc<Storage> {
        Storage::new(
            Config {
                media_dir: self.root.join("run/media"),
                user_media: self.root.join("run/user-media"),
                setfacl: "/nonexistent".into(),
                tools: self.tools(),
                mount: self.mount,
                modules: self.root.join("modules"),
            },
            self.host(),
        )
        .unwrap()
    }

    /// The service's, with nothing in it but these drives.
    pub fn config(&self) -> seat::Config {
        seat::Config {
            host: self.host(),
            hyprland: "/nonexistent".into(),
            run_dir: self.root.join("run"),
            session_helper: "/nonexistent".into(),
            pam_confdir: None,
            greeter: "/nonexistent".into(),
            sddm: Default::default(),
            polkit_rules: None,
            bus_policy: None,
            audio: None,
            storage: Some(self.storage()),
            setups: Some(self.root.join("setups.json")),
            memory: None,
            overlay: "/nonexistent".into(),
            panel: None,
            login_screen: None,
            bluetooth: None,
            bluetooth_adapters: None,
        }
    }

    /// How the tools were called since the last look.
    pub fn ran(&self) -> Vec<String> {
        let log = self.root.join("ran");
        let ran = fs::read_to_string(&log).unwrap_or_default();
        let _ = fs::remove_file(log);
        let dev = format!("{}/", self.root.join("dev").display());
        ran.lines().map(|l| l.replace(&dev, "")).collect()
    }
}
