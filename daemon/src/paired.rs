//! The Bluetooth devices paired with this computer, from what BlueZ keeps of each
//! (`/var/lib/bluetooth/<adapter>/<device>/info`, root's only): a keyboard or mouse that is off can
//! be given to a seat before it is turned on (`devices` lists it, not present, to root and admins
//! only), and a seat is told when what it holds is no longer paired.
//!
//! Of a device's file only `[General]`'s `Name`, `Class` and `Appearance` are taken, and whether a
//! group of pairing keys is there: BlueZ keeps a file of the devices it only knows, too. The keys
//! themselves (`[LinkKey]`, `[LongTermKey]`, `[IdentityResolvingKey]`, `[LocalSignatureKey]`...) are
//! never parsed, kept or logged: every line of the other groups is passed over, and what was read of
//! the file is wiped from memory once those values are out. A file is read again only when it has
//! changed. A link, what is not root's or others may write, a file too big or that makes no sense
//! is passed over, and nothing is logged of any of them.
//!
//! BlueZ keeps a directory for each adapter it ever had, and connects a device only through the
//! one it was paired with: those of adapters the computer no longer has are not looked in.

use crate::adapters::{Adapters, NO_ADDRESS};
use crate::input::{self, Claim};
use crate::secret::Secret;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Where BlueZ keeps what it knows of the devices of each adapter.
pub const DIR: &str = "/var/lib/bluetooth";

/// The most of a device's file that is read: BlueZ writes a few hundred bytes.
const MAX_INFO: usize = 64 * 1024;

/// The most devices looked at (and adapters), and the most keyboards and mice listed: more than a
/// computer has, and few enough for one answer (`api::MAX_MESSAGE`).
const MAX_DEVICES: usize = 1024;
const MAX_PAIRED: usize = 64;

/// The longest name, in bytes: where the kernel cuts a connected device's.
const MAX_NAME: usize = 127;

/// The groups of a device's file whose keys pair it, as BlueZ itself goes by when it starts (the
/// last is an older BlueZ's name for the one before). A device it only knows has none of them.
const PAIRING: [&[u8]; 4] = [
    b"[LinkKey]",
    b"[LongTermKey]",
    b"[PeripheralLongTermKey]",
    b"[SlaveLongTermKey]",
];

/// A device paired with this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paired {
    /// `bt:<address>`.
    pub claim: Claim,
    /// The name it gives itself; empty if it gave none.
    pub name: String,
    /// "keyboard", "pointer" (a mouse), or both; empty when it does not say it is one.
    pub kinds: Vec<String>,
}

/// Name and kinds of a paired device, as its file says them.
type Said = (String, Vec<String>);

/// What BlueZ keeps now, of the adapters the computer has.
#[derive(Clone, Debug, Default)]
pub struct Known {
    paired: BTreeMap<Claim, Said>,
    /// There is a file, and it is not one to read.
    refused: BTreeSet<Claim>,
    /// There is an adapter to connect them.
    adapter: bool,
    /// All of it was looked at: what is in neither is not paired.
    whole: bool,
}

impl Known {
    /// The paired keyboards and mice, by address.
    pub fn inputs(&self) -> Vec<Paired> {
        self.paired
            .iter()
            .filter(|(_, (_, kinds))| self.adapter && !kinds.is_empty())
            .take(MAX_PAIRED)
            .map(|(claim, (name, kinds))| Paired {
                claim: claim.clone(),
                name: name.clone(),
                kinds: kinds.clone(),
            })
            .collect()
    }

    /// What a paired device's file says of it, whatever it is.
    pub fn get(&self, claim: &Claim) -> Option<Paired> {
        let (name, kinds) = self.paired.get(claim)?.clone();
        Some(Paired {
            claim: claim.clone(),
            name,
            kinds,
        })
    }

    /// Whether a Bluetooth device is paired no more (or never was): only what is certain, not when
    /// there is no telling.
    pub fn unpaired(&self, claim: &Claim) -> bool {
        self.whole
            && claim.bluetooth().is_some()
            && !self.paired.contains_key(claim)
            && !self.refused.contains(claim)
    }
}

/// A file as it was when it was read: BlueZ puts another in its place when something changes.
type Stamp = (u64, u64, i64, i64);

fn stamp(m: &fs::Metadata) -> Stamp {
    (m.dev(), m.ino(), m.ctime(), m.ctime_nsec())
}

/// The pairings in BlueZ's directory (None: there are none).
pub struct Pairings {
    dir: Option<PathBuf>,
    adapters: Adapters,
    /// Whose it all must be: root's (tests are not root).
    owner: u32,
    /// What each file read said (None: not a paired device). It is looked at every second while
    /// someone watches, and the keys are not to pass through memory each time.
    read: Mutex<HashMap<PathBuf, (Stamp, Option<Said>)>>,
}

impl Pairings {
    pub fn new(dir: Option<PathBuf>, adapters: Adapters) -> Self {
        Pairings {
            dir,
            adapters,
            owner: 0,
            read: Mutex::default(),
        }
    }

    /// The pairings in a directory of whoever runs the tests, with adapters of these addresses.
    #[cfg(test)]
    pub fn of_tests(dir: PathBuf, adapters: &[&str]) -> Self {
        let adapters = adapters.iter().map(|a| a.to_ascii_lowercase());
        Pairings {
            // SAFETY: plain query.
            owner: unsafe { libc::geteuid() },
            ..Pairings::new(Some(dir), Adapters::fixed(adapters))
        }
    }

    /// What BlueZ keeps now.
    pub fn look(&self) -> Known {
        let mut out = Known::default();
        let Some(adapters) = (self.dir.as_deref()).and_then(|d| self.directories(d, adapter))
        else {
            return out;
        };
        // the kernel does not say: any may be there
        let there = self.adapters.now();
        out.adapter = there.as_ref().is_none_or(|t| !t.addresses.is_empty());
        // of one still being set up there is no telling which it is
        out.whole = there.as_ref().is_none_or(|t| !t.coming);
        let mut devices = Vec::new();
        for (address, dir) in adapters {
            // without any adapter (switched off by a key, not back yet after a suspend) nothing
            // connects, and what was paired still is
            if out.adapter && (there.as_ref()).is_some_and(|t| !t.addresses.contains(&address)) {
                continue;
            }
            match self.directories(&dir, device) {
                Some(d) => devices.extend(d),
                None => out.whole = false,
            }
            if devices.len() > MAX_DEVICES {
                out.whole = false;
                break;
            }
        }
        let mut read = self.read.lock().unwrap();
        let before = std::mem::take(&mut *read);
        for (claim, dir) in devices.into_iter().take(MAX_DEVICES) {
            let info = dir.join("info");
            let now = fs::symlink_metadata(&info).ok().map(|m| stamp(&m));
            let file = match before.get(&info) {
                _ if !self.safe_dir(&dir) => Err(io::ErrorKind::InvalidData.into()),
                Some(f) if Some(f.0) == now => Ok(f.clone()),
                _ => self.read(&info),
            };
            match file {
                Ok(file) => {
                    if let Some(said) = &file.1 {
                        // paired through two adapters: it is one device
                        out.paired.entry(claim).or_insert_with(|| said.clone());
                    }
                    read.insert(info, file);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(_) => {
                    out.refused.insert(claim);
                }
            }
        }
        out
    }

    /// It is the owner's, and nobody else may write it.
    fn safe(&self, m: &fs::Metadata) -> bool {
        m.uid() == self.owner && m.mode() & 0o022 == 0
    }

    fn safe_dir(&self, dir: &Path) -> bool {
        fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_dir() && self.safe(&m))
    }

    /// What is in `dir` with a name `parse` understands, sorted: directories, to be checked before
    /// they are read. None if `dir` itself is not to be read (a link is not followed).
    fn directories<T: Ord>(
        &self,
        dir: &Path,
        parse: impl Fn(&str) -> Option<T>,
    ) -> Option<Vec<(T, PathBuf)>> {
        let entries = fs::read_dir(dir).ok().filter(|_| self.safe_dir(dir))?;
        let mut out: Vec<(T, PathBuf)> = entries
            .flatten()
            // anything else is not a device's (settings, cache)
            .filter_map(|e| Some((parse(e.file_name().to_str()?)?, e.path())))
            // one more than are looked at, to know that there are more
            .take(MAX_DEVICES + 1)
            .collect();
        out.sort();
        Some(out)
    }

    /// What a device's file says, and which file that was. It is read into memory that is wiped as
    /// soon as it is parsed.
    fn read(&self, info: &Path) -> io::Result<(Stamp, Option<Said>)> {
        let mut f = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(info)?;
        // of what is open, not of what the path may name by now
        let m = f.metadata()?;
        if !m.file_type().is_file() || !self.safe(&m) || m.len() > MAX_INFO as u64 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut text = Secret::zeroed(m.len() as usize);
        f.read_exact(text.as_mut_bytes())?;
        Ok((stamp(&m), paired(text.as_bytes())))
    }
}

/// A device's directory: `00:11:22:33:44:55`.
fn device(name: &str) -> Option<Claim> {
    Claim::parse(&format!("bt:{name}"))
}

/// An adapter's: as the kernel gives its address. Of one with no address of its own BlueZ calls it
/// `static-<address>`, after one it made up.
fn adapter(name: &str) -> Option<String> {
    match name.strip_prefix("static-") {
        Some(made_up) => device(made_up).map(|_| NO_ADDRESS.to_string()),
        None => Some(device(name)?.bluetooth()?.to_string()),
    }
}

/// The name and kinds a device's file gives it, if it is paired. Of the groups other than
/// `[General]` only the names are looked at.
fn paired(text: &[u8]) -> Option<Said> {
    let (mut general, mut paired) = (false, false);
    let (mut called, mut keyboard, mut pointer) = (String::new(), false, false);
    for line in text.split(|&b| b == b'\n') {
        let line = line.trim_ascii();
        if line.first() == Some(&b'[') {
            general = line == b"[General]";
            paired |= PAIRING.contains(&line);
            continue;
        }
        if !general {
            continue;
        }
        let Some(eq) = line.iter().position(|&b| b == b'=') else {
            continue;
        };
        let value = std::str::from_utf8(line[eq + 1..].trim_ascii()).unwrap_or_default();
        match line[..eq].trim_ascii() {
            b"Name" => called = name(value),
            // a Class of Device (Bluetooth Classic): major class 5 is a peripheral, and of its
            // minor bits one says a keyboard, one a pointing device
            b"Class" => {
                let class = hex(value).filter(|c| (c >> 8) & 0x1f == 5).unwrap_or(0);
                keyboard |= class & 0x40 != 0;
                pointer |= class & 0x80 != 0;
            }
            // Low Energy: a HID keyboard, a HID mouse
            b"Appearance" => match hex(value) {
                Some(0x03c1) => keyboard = true,
                Some(0x03c2) => pointer = true,
                _ => {}
            },
            _ => {}
        }
    }
    let kinds: Vec<String> = [(keyboard, "keyboard"), (pointer, "pointer")]
        .into_iter()
        .filter(|(is, _)| *is)
        .map(|(_, kind)| kind.to_string())
        .collect();
    paired.then_some((called, kinds))
}

/// A name out of a key file (`\s` is a space, `\\` a backslash), as a device's is shown
/// (`input::shown`), cut at `MAX_NAME`.
fn name(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        let c = match c {
            '\\' => match chars.next() {
                Some('s') => ' ',
                Some('\\') => '\\',
                // \n, \t, \r: not in a name
                _ => continue,
            },
            c if !input::shown(c) => continue,
            c => c,
        };
        if out.len() + c.len_utf8() > MAX_NAME {
            break;
        }
        out.push(c);
    }
    out.trim().to_string()
}

/// A number as BlueZ writes it: `0x002540`.
fn hex(value: &str) -> Option<u32> {
    u32::from_str_radix(value.strip_prefix("0x")?, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, DirBuilderExt, PermissionsExt};

    // invented, as every name, address and key here
    const KEYBOARD: &str = "[General]\nName=Test Keyboard\nClass=0x002540\n\
        SupportedTechnologies=BR/EDR;\nTrusted=true\nBlocked=false\n\n\
        [LinkKey]\nKey=00112233445566778899AABBCCDDEEFF\nType=4\nPINLength=0\n\n\
        [DeviceID]\nSource=2\nVendor=4660\nProduct=22136\nVersion=1\n";
    const MOUSE: &str = "[ConnectionParameters]\nMinInterval=6\n\n\
        [IdentityResolvingKey]\nKey=FFEEDDCCBBAA99887766554433221100\n\n\
        [General]\nName=Test Mouse\nAppearance=0x03c2\nAddressType=static\n\n\
        [LongTermKey]\nKey=0F0E0D0C0B0A09080706050403020100\nEncSize=16\n";
    const GAMEPAD: &str =
        "[General]\nName=Test Gamepad\nClass=0x002508\n[LinkKey]\nKey=00\nType=4\n";

    fn said(name: &str, kinds: &[&str]) -> Option<Said> {
        Some((name.into(), kinds.iter().map(|k| k.to_string()).collect()))
    }

    #[test]
    fn a_paired_keyboard_or_mouse_has_a_name_and_kinds_and_nothing_else() {
        let is = |text: &str| paired(text.as_bytes());
        assert_eq!(is(KEYBOARD), said("Test Keyboard", &["keyboard"]));
        // [General] may come after the keys
        assert_eq!(is(MOUSE), said("Test Mouse", &["pointer"]));
        // what a group of keys says is not taken for [General]'s
        assert_eq!(
            is("[LinkKey]\nName=Not It\nClass=0x002540\n[General]\nClass=0x0005c0\n"),
            said("", &["keyboard", "pointer"])
        );
        assert_eq!(
            is("[LinkKey]\nName=Not It\nClass=0x002540\n"),
            said("", &[])
        );
    }

    #[test]
    fn one_that_is_something_else_has_no_kind_and_one_only_known_is_not_paired() {
        let general = |rest: &str| {
            paired(format!("[General]\nName=Test\n{rest}\n[LinkKey]\nKey=00\n").as_bytes())
        };
        assert_eq!(general("Class=0x000580"), said("Test", &["pointer"]));
        assert_eq!(general("Appearance=0x03c1"), said("Test", &["keyboard"]));
        // headphones, a phone, a gamepad, a joystick; one that does not say; nonsense
        for not in [
            "Class=0x240404",
            "Class=0x5a020c",
            "Class=0x002508",
            "Appearance=0x03c3",
            "",
            "Class=0x",
            "Class=keyboard",
            "Class=0x1234567890",
            "Appearance",
            "Class",
        ] {
            assert_eq!(general(not), said("Test", &[]), "{not}");
        }
        assert_eq!(paired(b"\xff\xfe\0\n=\n[\n[]"), None);
        // known, not paired: a key it signs or hides its address with does not pair it
        let known = |keys: &str| {
            let text = format!("[General]\nName=Test\nClass=0x002540\nTrusted=true\n{keys}");
            paired(text.as_bytes()).is_none()
        };
        assert!(known(""));
        assert!(known(
            "[IdentityResolvingKey]\nKey=00\n[LocalSignatureKey]\nKey=00\n"
        ));
        for group in PAIRING {
            let group = std::str::from_utf8(group).unwrap();
            assert!(!known(&format!("{group}\nKey=00\n")), "{group}");
        }
    }

    #[test]
    fn names_lose_escapes_and_control_characters_and_stay_short() {
        assert_eq!(name("\\sTest\\sKeyboard\\s\\s2"), "Test Keyboard  2");
        assert_eq!(name("a\\nb\\tc\\\\d\x07\u{9b}\\"), "abc\\d");
        // nor more lines, nor text that runs the other way
        assert_eq!(name("a\u{2028}b\u{2029}c\u{202e}d\u{2066}e"), "abcde");
        assert_eq!(name(""), "");
        // cut between characters
        assert_eq!(name(&"é".repeat(200)), "é".repeat(63));
        // not UTF-8: no name
        let text = b"[General]\nName=\xff\xfe\nClass=0x002540\n[LinkKey]\n";
        assert_eq!(paired(text), said("", &["keyboard"]));
    }

    /// A BlueZ directory of the test's own.
    struct Fixture {
        dir: PathBuf,
        pairings: Pairings,
    }

    impl Fixture {
        /// On a computer with `ADAPTER` and `ANOTHER`.
        fn new(name: &str) -> Fixture {
            let dir = std::env::temp_dir().join(format!("hyprseat-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            let f = Fixture {
                pairings: Pairings::of_tests(dir.clone(), &[ADAPTER, ANOTHER]),
                dir,
            };
            f.dir("");
            f
        }

        fn path(&self, p: &str) -> PathBuf {
            self.dir.join(p)
        }

        /// Nobody else's to write, whatever the umask: as BlueZ's are.
        fn dir(&self, p: &str) {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(self.path(p))
                .unwrap();
        }

        /// As BlueZ writes it: a new file, moved in place of the old one.
        fn write(&self, p: &str, text: &str) {
            self.dir(p.rsplit_once('/').unwrap().0);
            let (p, new) = (self.path(p), self.path("new"));
            fs::write(&new, text).unwrap();
            fs::set_permissions(&new, fs::Permissions::from_mode(0o600)).unwrap();
            fs::rename(new, p).unwrap();
        }

        /// The keyboards and mice listed: the last byte of each one's address, and its name.
        fn listed(&self) -> Vec<(String, String)> {
            listed(&self.pairings)
        }

        fn unpaired(&self, address: &str) -> bool {
            self.pairings.look().unpaired(&device(address).unwrap())
        }
    }

    fn listed(p: &Pairings) -> Vec<(String, String)> {
        (p.look().inputs().into_iter())
            .map(|p| {
                let id = p.claim.to_string();
                (
                    id.strip_prefix("bt:02:00:00:5e:00:").unwrap().into(),
                    p.name,
                )
            })
            .collect()
    }

    fn row(address: &str, name: &str) -> (String, String) {
        (address.into(), name.into())
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    const ADAPTER: &str = "00:11:22:33:44:55";
    const ANOTHER: &str = "00:11:22:33:44:66";

    #[test]
    fn the_paired_keyboards_and_mice_of_every_adapter_are_listed_once() {
        let f = Fixture::new("paired");
        assert!(f.listed().is_empty());
        f.write(&format!("{ADAPTER}/02:00:00:5E:00:04/info"), MOUSE);
        f.write(&format!("{ADAPTER}/02:00:00:5E:00:03/info"), KEYBOARD);
        // through the other adapter too
        f.write(&format!("{ANOTHER}/02:00:00:5E:00:03/info"), KEYBOARD);
        // paired, something else: it has a name
        f.write(&format!("{ADAPTER}/02:00:00:5E:00:05/info"), GAMEPAD);
        // what else there is: settings, devices seen, one without a file, something not BlueZ's
        f.write(
            &format!("{ADAPTER}/settings"),
            "[General]\nDiscoverable=false\n",
        );
        f.write(&format!("{ADAPTER}/cache/02:00:00:5E:00:06"), KEYBOARD);
        f.dir(&format!("{ADAPTER}/02:00:00:5E:00:07"));
        f.write("elsewhere/02:00:00:5E:00:08/info", KEYBOARD);
        let (keyboard, mouse) = (row("03", "Test Keyboard"), row("04", "Test Mouse"));
        assert_eq!(f.listed(), [keyboard.clone(), mouse]);
        let gamepad = device("02:00:00:5E:00:05").unwrap();
        let known = f.pairings.look().get(&gamepad).unwrap();
        assert_eq!(
            (known.name.as_str(), known.kinds.len()),
            ("Test Gamepad", 0)
        );
        for paired in ["02:00:00:5E:00:03", "02:00:00:5E:00:05"] {
            assert!(!f.unpaired(paired), "{paired}");
        }
        assert!(f.unpaired("02:00:00:5E:00:07"));
        // unpaired: BlueZ takes its directory away
        fs::remove_dir_all(f.path(&format!("{ADAPTER}/02:00:00:5E:00:04"))).unwrap();
        assert_eq!(f.listed(), [keyboard]);
        assert!(f.unpaired("02:00:00:5E:00:04"));
        assert_eq!(
            f.pairings.read.lock().unwrap().len(),
            3,
            "nothing kept of it"
        );
        // a USB claim is not to be paired
        assert!(!(f.pairings.look()).unpaired(&Claim::parse("3-1:046d:c31c").unwrap()));
    }

    /// BlueZ keeps the directories of adapters long gone.
    #[test]
    fn what_was_paired_through_an_adapter_that_is_gone_is_not_listed() {
        let f = Fixture::new("paired-adapters");
        let through = |adapter: &str, n: u8| {
            f.write(&format!("{adapter}/02:00:00:5E:00:{n:02}/info"), KEYBOARD);
        };
        through(ADAPTER, 1);
        through(ANOTHER, 2);
        // one with no address of its own: BlueZ made one up
        through("static-C2:00:00:5E:AA:02", 3);
        let with = |adapters: &[&str], coming: bool| {
            let mut p = Pairings::of_tests(f.dir.clone(), adapters);
            if let Adapters::Fixed(now) = &mut p.adapters {
                now.coming = coming;
            }
            let gone: Vec<bool> = (1..=3)
                .map(|n| (p.look()).unpaired(&device(&format!("02:00:00:5E:00:{n:02}")).unwrap()))
                .collect();
            let listed: Vec<String> = listed(&p).into_iter().map(|(id, _)| id).collect();
            (listed.join(" "), gone)
        };
        assert_eq!(
            with(&[ADAPTER], false),
            ("01".into(), vec![false, true, true])
        );
        assert_eq!(
            with(&[ADAPTER, ANOTHER], false),
            ("01 02".into(), vec![false, false, true])
        );
        assert_eq!(
            with(&[NO_ADDRESS], false),
            ("03".into(), vec![true, true, false])
        );
        // a new one, that nothing was paired with
        assert_eq!(
            with(&["00:11:22:33:44:77"], false),
            ("".into(), vec![true; 3])
        );
        // none, for now: nothing can connect, and all are still paired
        assert_eq!(with(&[], false), ("".into(), vec![false; 3]));
        // back from a suspend, and one of them or both still being set up
        assert_eq!(with(&[], true), ("".into(), vec![false; 3]));
        assert_eq!(with(&[ADAPTER], true), ("01".into(), vec![false; 3]));
    }

    #[test]
    fn a_file_is_read_again_only_when_it_has_changed() {
        let f = Fixture::new("paired-again");
        let file = format!("{ADAPTER}/02:00:00:5E:00:03/info");
        f.write(&file, KEYBOARD);
        assert_eq!(f.listed()[0].1, "Test Keyboard");
        if let Some((_, Some(said))) = f.pairings.read.lock().unwrap().get_mut(&f.path(&file)) {
            said.0 = "As it was".into();
        }
        assert_eq!(f.listed()[0].1, "As it was");
        f.write(&file, &KEYBOARD.replace("Test Keyboard", "Test Keyboard 2"));
        assert_eq!(f.listed()[0].1, "Test Keyboard 2");
        // no longer paired
        f.write(&file, &KEYBOARD.replace("[LinkKey]", "[Other]"));
        assert!(f.listed().is_empty());
        assert!(f.unpaired("02:00:00:5E:00:03"));
    }

    #[test]
    fn links_and_what_others_own_or_may_write_are_refused() {
        let f = Fixture::new("paired-refused");
        let device = |n: u8| format!("{ADAPTER}/02:00:00:5E:00:{n:02}");
        f.write(&format!("{}/info", device(3)), KEYBOARD);
        // a link to a file, to a device, to an adapter
        f.write("elsewhere/device/info", KEYBOARD);
        f.dir(&device(4));
        symlink(
            f.path("elsewhere/device/info"),
            f.path(&format!("{}/info", device(4))),
        )
        .unwrap();
        symlink(f.path("elsewhere/device"), f.path(&device(5))).unwrap();
        // too big; a directory in its place
        f.write(
            &format!("{}/info", device(6)),
            &format!("{KEYBOARD}#{}\n", "x".repeat(MAX_INFO)),
        );
        f.dir(&format!("{}/info", device(7)));
        let ours = [row("03", "Test Keyboard")];
        assert_eq!(f.listed(), ours);
        // of those there is no telling that they are not paired
        for n in 3..=7 {
            assert!(!f.unpaired(&format!("02:00:00:5E:00:{n:02}")), "{n}");
        }
        assert!(f.unpaired("02:00:00:5E:00:08"));
        symlink(f.path(ADAPTER), f.path(ANOTHER)).unwrap();
        assert_eq!(f.listed(), ours);
        assert!(!f.unpaired("02:00:00:5E:00:08"), "not all was looked at");
        fs::remove_file(f.path(ANOTHER)).unwrap();
        // a file, a device, an adapter or the whole directory that others may write
        for p in [
            format!("{}/info", device(3)),
            device(3),
            ADAPTER.into(),
            String::new(),
        ] {
            let p = f.path(&p);
            let mode = fs::metadata(&p).unwrap().permissions();
            for open in [0o020, 0o002] {
                fs::set_permissions(&p, fs::Permissions::from_mode(mode.mode() | open)).unwrap();
                assert!(f.listed().is_empty(), "{} {open:o}", p.display());
                assert!(!f.unpaired("02:00:00:5E:00:03"), "{} {open:o}", p.display());
            }
            fs::set_permissions(&p, mode).unwrap();
            assert_eq!(f.listed(), ours);
        }
        // the directory itself a link; none there (no BlueZ); none to look at
        symlink(&f.dir, f.path("link")).unwrap();
        let some = Claim::parse("bt:02:00:00:5e:00:08").unwrap();
        for p in [
            Pairings::of_tests(f.path("link"), &[ADAPTER]),
            Pairings::of_tests(f.path("nowhere"), &[ADAPTER]),
            Pairings::new(None, Adapters::fixed([])),
        ] {
            assert!(listed(&p).is_empty());
            assert!(!p.look().unpaired(&some));
        }
        // someone else's: the daemon takes only root's
        let there = || Adapters::fixed([ADAPTER.to_string()]);
        let daemons = Pairings::new(Some(f.dir.clone()), there());
        assert_eq!(daemons.owner, 0);
        if f.pairings.owner != 0 {
            assert!(listed(&daemons).is_empty());
        }
    }

    #[test]
    fn no_more_than_fit_in_an_answer_are_listed() {
        let f = Fixture::new("paired-many");
        for n in 0..=MAX_PAIRED {
            f.write(&format!("{ADAPTER}/02:00:00:5E:00:{n:02X}/info"), KEYBOARD);
        }
        assert_eq!(f.listed().len(), MAX_PAIRED);
    }
}
