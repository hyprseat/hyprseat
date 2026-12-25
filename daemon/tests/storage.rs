//! What opens of the sticks at a seat, what does not and why, and how often it is tried: on a made-up
//! computer, where a function answers for mount(2).

use hyprseatd::input::{Claim, Host};
use hyprseatd::seat::User;
use hyprseatd::secret::Secret;
use hyprseatd::storage::{self, Door, Problem, Storage};
use hyprseatd::volumes;
use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

thread_local! {
    /// What mounting was asked, `sda1 rw errors=remount-ro` each, since the last look.
    static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// What it answers.
    static KERNEL: Cell<fn(&str) -> i32> = const { Cell::new(|_| 0) };
}

fn mount(dev: &Path, _: &Path, _: &str, flags: libc::c_ulong, options: &str) -> io::Result<()> {
    let how = match (flags & libc::MS_REMOUNT, flags & libc::MS_RDONLY) {
        (0, 0) => "rw",
        (0, _) => "ro",
        _ => "remount-ro",
    };
    assert!(flags & libc::MS_NOSUID != 0 && flags & libc::MS_NODEV != 0);
    let dev = dev.file_name().unwrap().to_string_lossy();
    let asked = format!("{dev} {how} {options}").trim().to_string();
    let answer = KERNEL.get()(&asked);
    ASKED.with_borrow_mut(|a| a.push(asked));
    match answer {
        0 => Ok(()),
        e => Err(io::Error::from_raw_os_error(e)),
    }
}

fn asked() -> Vec<String> {
    ASKED.take()
}

/// What udev says of a filesystem.
fn has(fstype: &str, label: &str) -> String {
    let usage = match fstype {
        "crypto_LUKS" => "crypto",
        "LVM2_member" => "raid",
        "swap" => "other",
        _ => "filesystem",
    };
    format!(
        "E:ID_FS_USAGE={usage}\nE:ID_FS_TYPE={fstype}\nE:ID_FS_LABEL={label}\nE:ID_FS_UUID={label}\n"
    )
}

struct Sticks {
    root: PathBuf,
}

impl Drop for Sticks {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Sticks {
    fn new(name: &str) -> Sticks {
        let root =
            std::env::temp_dir().join(format!("hyprseat-sticks-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in ["sys/bus/usb/devices", "sys/class/block", "sys/block", "dev"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        let f = Sticks { root };
        f.write("proc/sys/kernel/osrelease", "7.0.0\n");
        fs::create_dir_all(f.root.join("modules/7.0.0/kernel")).unwrap();
        // it opens the volume on what it is given, as `dm-0`, and closes it
        let dm = "devices/virtual/block/dm-0";
        f.write(
            "cryptsetup",
            &format!(
                r#"#!/bin/sh
                cd {}/sys || exit 1
                case $1 in
                    open)
                        mkdir -p {dm}/dm {dm}/slaves
                        part=$(find -H devices -name "${{6##*/}}" -type d)
                        echo 253:0 > {dm}/dev; echo DEVNAME=dm-0 > {dm}/uevent; echo 1000 > {dm}/size
                        ln -s ../../../../class/block {dm}/subsystem
                        echo "$7" > {dm}/dm/name
                        mkdir -p "$part/holders"
                        ln -s "$PWD/{dm}" "$part/holders/dm-0"; ln -s "$PWD/$part" {dm}/slaves/
                        ln -s ../{dm} block/dm-0 ;;
                    close)
                        find -H devices -path '*/holders/dm-0' -delete
                        rm -r block/dm-0 {dm} ;;
                esac
                "#,
                f.root.display()
            ),
        );
        let tool = fs::Permissions::from_mode(0o755);
        fs::set_permissions(f.root.join("cryptsetup"), tool).unwrap();
        f
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    /// Where the stick at port `n` is.
    fn dir(n: u32) -> String {
        format!("sys/devices/pci0000:00/0000:00:14.0/usb3/3-{n}")
    }

    /// A stick at port `n`: `sda` at the first, `sdb` at the second... `udev`: what it says of the
    /// whole disk, then of each partition (None: it has not looked yet).
    fn stick(&self, n: u32, udev: &[Option<&str>]) {
        let dir = Sticks::dir(n);
        for (file, text) in [
            ("idVendor", "0951"),
            ("idProduct", "1666"),
            ("product", "Test stick"),
            ("removable", "removable"),
            ("bDeviceClass", "00"),
        ] {
            self.write(&format!("{dir}/{file}"), text);
        }
        let link = self.root.join(format!("sys/bus/usb/devices/3-{n}"));
        symlink(self.root.join(&dir), link).unwrap();
        let disk = Sticks::disk(n);
        let block = format!("{dir}/3-{n}:1.0/host6/target6:0:0/6:0:0:0/block/{disk}");
        for (i, said) in udev.iter().enumerate() {
            let (dir, name) = match i {
                0 => (block.clone(), disk.clone()),
                _ => (format!("{block}/{disk}{i}"), format!("{disk}{i}")),
            };
            let minor = (n - 1) * 16 + i as u32;
            self.write(&format!("{dir}/dev"), &format!("8:{minor}\n"));
            self.write(&format!("{dir}/uevent"), &format!("DEVNAME={name}\n"));
            self.write(&format!("{dir}/size"), "131072\n");
            self.write(&format!("{dir}/ro"), "0\n");
            symlink(
                self.root.join("sys/class/block"),
                self.root.join(&dir).join("subsystem"),
            )
            .unwrap();
            if i > 0 {
                self.write(&format!("{dir}/partition"), &format!("{i}\n"));
            }
            self.write(&format!("dev/{name}"), "");
            if let Some(said) = said {
                self.write(&format!("udev/b8:{minor}"), said);
            }
        }
    }

    fn disk(n: u32) -> String {
        format!("sd{}", char::from(b'a' + n as u8 - 1))
    }

    fn unplug(&self, n: u32) {
        fs::remove_dir_all(self.root.join(Sticks::dir(n))).unwrap();
        fs::remove_file(self.root.join(format!("sys/bus/usb/devices/3-{n}"))).unwrap();
    }

    fn host(&self) -> Host {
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

    fn seat(&self) -> Seat<'_> {
        asked();
        KERNEL.set(|_| 0);
        let tools = volumes::Tools {
            cryptsetup: self.root.join("cryptsetup"),
            udevadm: None,
            ..volumes::Tools::system()
        };
        let cfg = storage::Config {
            media_dir: self.root.join("media"),
            user_media: self.root.join("user-media"),
            // (nobody gets a door here)
            setfacl: "/nonexistent".into(),
            tools,
            mount,
            modules: self.root.join("modules"),
        };
        Seat {
            f: self,
            st: Storage::new(cfg, self.host()).unwrap(),
        }
    }
}

/// A seat with whatever is at the first four ports.
struct Seat<'a> {
    f: &'a Sticks,
    st: Arc<Storage>,
}

impl Seat<'_> {
    fn claims() -> Vec<Claim> {
        (1..=4)
            .map(|n| Claim::parse(&format!("3-{n}")).unwrap())
            .collect()
    }

    /// Two seconds pass at the seat: what there is then, each with what keeps it from opening.
    fn round(&self) -> Vec<(String, Option<Problem>)> {
        // SAFETY: a plain query.
        let me = User::name_of(unsafe { libc::getuid() }).unwrap();
        let door = Door {
            user: User::by_name(&me).unwrap(),
            readonly: false,
        };
        let wanted = Seat::claims()
            .into_iter()
            .map(|c| (c, vec![door.clone()]))
            .collect();
        self.st.reconcile(&wanted);
        let mut out: Vec<_> = self.st.media();
        for c in Seat::claims() {
            out.extend(storage::claim_unknown(&self.f.host(), &c));
        }
        let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
        let mut out: Vec<_> = out.iter().map(|m| (name(&m.dev), m.problem)).collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    fn block(&self, name: &str) -> volumes::Block {
        Seat::claims()
            .iter()
            .flat_map(|c| storage::claim_blocks(&self.f.host(), c))
            .find(|b| b.dev.ends_with(name))
            .unwrap()
    }
}

fn opens(name: &str) -> (String, Option<Problem>) {
    (name.into(), None)
}

fn not(name: &str, problem: Problem) -> (String, Option<Problem>) {
    (name.into(), Some(problem))
}

/// The kernel opens a whole disk or its partitions, never both: the others answer that they are busy.
#[test]
fn an_image_on_a_stick_is_not_a_broken_drive_more() {
    let iso = has("iso9660", "LIVE");
    let boots = |kind: &str| has("vfat", "EFI") + &format!("E:ID_PART_ENTRY_TYPE={kind}\n");
    let (mbr, gpt) = (boots("0xef"), boots("c12a7328-f81f-11d2-ba4b-00a0c93ec93b"));
    let (photos, mac) = (has("exfat", "PHOTOS"), has("apfs", "MAC"));
    let (locked, raid) = (
        has("crypto_LUKS", "SECRET"),
        has("linux_raid_member", "OLD"),
    );
    // a live system, whose image is on a partition too; one that has only what starts it there
    for (what, opened) in [
        (vec![&iso, &iso, &mbr], vec![opens("sda1"), opens("sda2")]),
        (vec![&iso, &mbr], vec![opens("sda")]),
        (vec![&iso, &gpt], vec![opens("sda")]),
        // a stick that had one once, partitioned again: what is there now
        (vec![&iso, &photos], vec![opens("sda1")]),
        (
            vec![&iso, &gpt, &photos],
            vec![opens("sda1"), opens("sda2")],
        ),
        (vec![&iso, &mac], vec![not("sda1", Problem::Unknown)]),
        (vec![&iso, &locked], vec![]),
        // the mark of an old RAID, on a disk that is one no more
        (vec![&raid, &photos], vec![opens("sda1")]),
        (vec![&raid, &mbr], vec![opens("sda1")]),
        (vec![&raid], vec![not("sda", Problem::Unknown)]),
    ] {
        let f = Sticks::new("image");
        let what: Vec<Option<&str>> = what.into_iter().map(|w| Some(w.as_str())).collect();
        f.stick(1, &what);
        let s = f.seat();
        assert_eq!(s.round(), opened, "{what:?}");
        assert_eq!(s.round(), opened, "{what:?}");
        let last = s.block(if what.len() == 2 { "sda1" } else { "sda" });
        assert_eq!(last.locked(), what.last() == Some(&Some(&locked)));
    }
}

#[test]
fn one_that_does_not_open_is_tried_three_times_until_another_comes() {
    let f = Sticks::new("tries");
    f.stick(1, &[Some(""), Some(&has("ext4", "BROKEN"))]);
    let s = f.seat();
    KERNEL.set(|_| libc::EUCLEAN);
    let once = [
        "sda1 rw errors=remount-ro",
        // (its files may be read all the same)
        "sda1 ro errors=remount-ro",
    ];
    for round in 0..10 {
        assert_eq!(s.round(), [not("sda1", Problem::Failed)]);
        assert_eq!(asked(), &once[..if round < 3 { 2 } else { 0 }], "{round}");
    }
    // (another may be the disk it needed)
    f.stick(2, &[Some(&has("exfat", "PHOTOS"))]);
    KERNEL.set(|what| {
        if what.starts_with("sda1") {
            libc::EUCLEAN
        } else {
            0
        }
    });
    for round in 0..10 {
        assert_eq!(s.round(), [not("sda1", Problem::Failed), opens("sdb")]);
        let tried = asked().iter().filter(|a| a.starts_with("sda1")).count();
        assert_eq!(tried, if round < 3 { 2 } else { 0 }, "{round}");
    }
    // plugged in again it is another
    f.unplug(1);
    assert_eq!(s.round(), [opens("sdb")]);
    KERNEL.set(|_| 0);
    f.stick(1, &[Some(""), Some(&has("ext4", "BROKEN"))]);
    assert_eq!(s.round(), [opens("sda1"), opens("sdb")]);
}

/// It is not tried again for them, and they hear why it does not open: whoever would have it now, and
/// no longer who had it before.
#[test]
fn whoever_signs_in_next_hears_why_one_does_not_open() {
    let f = Sticks::new("next");
    f.stick(1, &[Some(&has("ext4", "BROKEN"))]);
    let s = f.seat();
    KERNEL.set(|_| libc::EUCLEAN);
    for user in ["root", "nobody"] {
        let user = User::by_name(user).unwrap();
        let door = Door {
            user: user.clone(),
            readonly: false,
        };
        let wanted = vec![(Claim::parse("3-1").unwrap(), vec![door])];
        for _ in 0..5 {
            s.st.reconcile(&wanted);
        }
        let told = s.st.media().into_iter().map(|m| (m.problem, m.waiting));
        let told: Vec<_> = told.collect();
        assert_eq!(told, [(Some(Problem::Failed), vec![user.uid])]);
    }
    assert_eq!(asked().len(), 3 * 2);
}

/// The kernel forgets a disk of such a filesystem when it does not open alone: whichever comes last, it
/// opens by the names of all of them.
#[test]
fn a_btrfs_on_two_disks_opens_when_the_second_comes() {
    let pair = has("btrfs", "PAIR");
    for (first, second) in [(1, 2), (2, 1)] {
        let f = Sticks::new("pair");
        f.stick(first, &[Some(&pair)]);
        f.stick(3, &[Some(&has("btrfs", "OTHER"))]);
        let s = f.seat();
        KERNEL.set(|what| {
            let all = what.starts_with("sdc rw") || (what.contains("sda") && what.contains("sdb"));
            if all {
                0
            } else {
                libc::ENOENT
            }
        });
        let alone = Sticks::disk(first);
        for round in 0..10 {
            assert_eq!(s.round(), [not(&alone, Problem::Missing), opens("sdc")]);
            let tried = asked().iter().filter(|a| !a.starts_with("sdc")).count();
            assert_eq!(tried, usize::from(round < 3), "{round}");
        }
        f.stick(second, &[Some(&pair)]);
        assert_eq!(s.round(), [opens("sda"), opens("sdb"), opens("sdc")]);
        // one alone is as any other filesystem
        assert!(!asked().iter().any(|a| a.contains("sdc")));
    }
    // with a disk of somebody else's it is not opened: that is theirs
    let f = Sticks::new("pair");
    f.stick(1, &[Some(&pair)]);
    f.stick(2, &[Some(&pair)]);
    let s = f.seat();
    KERNEL.set(|_| libc::ENOENT);
    let of = |port: &str, user: &str| {
        let user = User::by_name(user).unwrap();
        let readonly = false;
        (Claim::parse(port).unwrap(), vec![Door { user, readonly }])
    };
    s.st.reconcile(&vec![of("3-1", "root"), of("3-2", "nobody")]);
    let asked = asked();
    assert!(asked.len() == 2 && !asked.iter().any(|a| a.contains("device=")));
}

#[test]
fn what_passes_by_itself_is_tried_until_it_does() {
    let f = Sticks::new("passes");
    f.stick(1, &[Some(&has("exfat", "PHOTOS"))]);
    let s = f.seat();
    // something else has it
    KERNEL.set(|_| libc::EBUSY);
    for _ in 0..10 {
        assert_eq!(s.round(), [not("sda", Problem::Held)]);
        assert_eq!(asked().len(), 2);
    }
    // the kernel's modules went away with its upgrade: in vain until it is another
    KERNEL.set(|_| libc::ENODEV);
    fs::remove_dir_all(f.root.join("modules/7.0.0")).unwrap();
    for round in 0..10 {
        assert_eq!(s.round(), [not("sda", Problem::Restart)]);
        assert_eq!(asked().len(), usize::from(round == 0));
    }
    fs::create_dir_all(f.root.join("modules/7.0.0/kernel")).unwrap();
    KERNEL.set(|_| 0);
    assert_eq!(s.round(), [opens("sda")]);
    // a kernel that never had them
    let f = Sticks::new("never");
    f.stick(1, &[Some(&has("exfat", "PHOTOS"))]);
    let s = f.seat();
    KERNEL.set(|_| libc::ENODEV);
    for _ in 0..10 {
        assert_eq!(s.round(), [not("sda", Problem::Unknown)]);
    }
    assert_eq!(asked().len(), 3);
}

#[test]
fn what_cannot_be_written_is_opened_to_be_read() {
    let f = Sticks::new("read");
    f.stick(1, &[Some(&has("exfat", "PHOTOS"))]);
    f.stick(2, &[Some(&has("ext4", "CARD"))]);
    let ro = |n: u32| {
        let disk = Sticks::disk(n);
        let dir = Sticks::dir(n);
        format!("{dir}/3-{n}:1.0/host6/target6:0:0/6:0:0:0/block/{disk}/ro")
    };
    f.write(&ro(2), "1\n");
    // a lock switch; and a journal that nobody can write any more
    let s = f.seat();
    KERNEL.set(|what| match what {
        "sda ro uid=0,gid=0,fmask=0022,dmask=0022" => 0,
        "sdb ro errors=remount-ro,noload" => 0,
        _ => libc::EROFS,
    });
    assert_eq!(s.round(), [opens("sda"), not("sdb", Problem::Unclean)]);
    assert_eq!(asked().len(), 2 + 3);
    s.round();
    assert_eq!(asked(), [""; 0]);
    // nothing helps: not that it needs a repair
    let s = f.seat();
    KERNEL.set(|_| libc::EROFS);
    let there = [
        not("sda", Problem::Protected),
        not("sdb", Problem::Protected),
    ];
    assert_eq!(s.round(), there);
    // a program has something open from when it was mounted only to be read: so it is again, for the
    // reason it was then
    let s = f.seat();
    KERNEL.set(|what| {
        if what.contains(" ro ") {
            0
        } else {
            libc::EBUSY
        }
    });
    assert_eq!(s.round(), [not("sda", Problem::Unclean), opens("sdb")]);
    // btrfs has another word for such a journal
    f.write("udev/b8:16", &has("btrfs", "CARD"));
    let s = f.seat();
    KERNEL.set(|what| match what {
        "sdb rw" => libc::EROFS,
        "sdb ro" => libc::EIO,
        _ => 0,
    });
    assert_eq!(s.round(), [opens("sda"), not("sdb", Problem::Unclean)]);
    assert_eq!(asked().last().unwrap(), "sdb ro rescue=nologreplay");
}

#[test]
fn errors_found_in_it_are_told_whenever_that_was() {
    let f = Sticks::new("errors");
    f.stick(1, &[Some(""), Some(&has("ext4", "CARD"))]);
    let s = f.seat();
    let mounted = |options: &str| {
        let line = |at: &str, options: &str| {
            let at = f.root.join(at);
            let at = at.display();
            format!("40 28 8:1 / {at} rw,nosuid,nodev shared:3 - ext4 /dev/sda1 {options}\n")
        };
        let other = line("media/OTHER", "rw,emergency_ro");
        f.write(
            "proc/self/mountinfo",
            &(other + &line("media/CARD", options)),
        );
    };
    mounted("rw,errors=remount-ro");
    assert_eq!(s.round(), [opens("sda1")]);
    // statvfs says nothing of it
    mounted("rw,errors=remount-ro,emergency_ro");
    assert_eq!(s.round(), [not("sda1", Problem::Unclean)]);
    // the next time the kernel would write on it all the same
    f.write("sys/fs/ext4/sda1/errors_count", "0\n");
    mounted("rw,errors=remount-ro");
    let s = f.seat();
    assert_eq!(s.round(), [opens("sda1")]);
    assert_eq!(asked(), ["sda1 rw errors=remount-ro"]);
    f.write("sys/fs/ext4/sda1/errors_count", "1\n");
    let s = f.seat();
    assert_eq!(s.round(), [not("sda1", Problem::Unclean)]);
    assert_eq!(
        asked(),
        [
            "sda1 rw errors=remount-ro",
            "sda1 remount-ro errors=remount-ro"
        ]
    );
}

#[test]
fn a_stick_where_nothing_is_recognised_is_listed_once_udev_looked() {
    let f = Sticks::new("nothing");
    f.stick(1, &[None]);
    let s = f.seat();
    assert_eq!(s.round(), []);
    f.write("udev/b8:0", "E:ID_BUS=usb\n");
    assert_eq!(s.round(), [not("sda", Problem::Unrecognised)]);
    // partitions with nothing on them, or swap space, make no difference; something else does
    f.stick(2, &[Some("E:ID_PART_TABLE_TYPE=dos\n"), Some(""), None]);
    assert_eq!(s.round(), [not("sda", Problem::Unrecognised)]);
    f.write("udev/b8:18", &has("swap", "SWAP"));
    assert_eq!(
        s.round(),
        [
            not("sda", Problem::Unrecognised),
            not("sdb", Problem::Unrecognised)
        ]
    );
    f.write("udev/b8:17", &has("hfsplus", "MAC"));
    assert_eq!(
        s.round(),
        [
            not("sda", Problem::Unrecognised),
            not("sdb1", Problem::Unknown)
        ]
    );
    // a reader with no card in it
    f.stick(3, &[Some("")]);
    let size = "3-3:1.0/host6/target6:0:0/6:0:0:0/block/sdc/size";
    f.write(&format!("{}/{size}", Sticks::dir(3)), "0\n");
    assert_eq!(s.round().len(), 2);
}

/// The reason stays with the volume once it is locked again, or its passphrase would be typed over
/// and over.
#[test]
fn an_unlocked_volume_that_does_not_open_says_why() {
    let secret = Secret::new(b"synthetic".to_vec());
    let locked = has("crypto_LUKS", "SECRET");
    for (inside, problem, kind) in [
        (has("ext4", "BROKEN"), Problem::Failed, "ext4"),
        (has("apfs", "MAC"), Problem::Unknown, "apfs"),
        (has("LVM2_member", ""), Problem::Unknown, "LVM2_member"),
        ("E:DM_NAME=x\n".into(), Problem::Unrecognised, ""),
    ] {
        let f = Sticks::new("inside");
        f.stick(1, &[Some(""), Some(&locked)]);
        f.write("udev/b253:0", &inside);
        let mut s = f.seat();
        let b = s.block("sda1");
        for others in [false, true] {
            assert_eq!(s.round(), []);
            assert!(b.locked() && s.st.inside(&b).is_none());
            s.st.unlock(&b, &secret).unwrap();
            KERNEL.set(|_| libc::EUCLEAN);
            assert_eq!(s.round(), [not("dm-0", problem)]);
            assert!(!b.locked() && s.st.inside(&b).is_none(), "{kind}");
            // it is open for a moment, which a service that starts now does not wait for
            s = f.seat();
            KERNEL.set(|_| libc::EUCLEAN);
            s.round();
            let why = Some((problem, kind.to_string()));
            for _ in 0..2 {
                assert_eq!(s.round(), []);
                assert!(b.locked());
                assert_eq!(s.st.inside(&b), why);
            }
            // until somebody else gets it, or it is plugged in again
            if others {
                drop(s.st.hold(&[Claim::parse("3-1").unwrap()]));
            } else {
                f.unplug(1);
                s.round();
                f.stick(1, &[Some(""), Some(&locked)]);
            }
        }
        assert_eq!(s.st.inside(&b), None);
    }
    // and nothing is said of one that opened
    let f = Sticks::new("inside");
    f.stick(1, &[Some(""), Some(&locked)]);
    f.write("udev/b253:0", &has("ext4", "GOOD"));
    let s = f.seat();
    let b = s.block("sda1");
    s.st.unlock(&b, &secret).unwrap();
    assert_eq!(s.round(), [opens("dm-0")]);
    s.st.stop();
    let s = f.seat();
    s.st.reconcile(&Vec::new());
    assert!(b.locked() && s.st.inside(&b).is_none());
}
