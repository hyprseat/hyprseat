//! Hyprseat's packages. The two of them, and the two install scripts, put their programs in the
//! same /opt/hyprseat/bin: a name in both makes the packages conflict, or one install overwrite
//! the other's program. (In 0.3.2-alpha the desktop session's starter had the name of the seats'
//! session helper.) Pacman's hook warns when an upgrade leaves the compositor unable to start, and
//! the -git package's version sorts as the release it comes after.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

fn read(f: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(f)).unwrap()
}

/// The name right after `marker`, on each line that has it (variables left out).
fn names_after(text: &str, marker: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|l| l.split_once(marker).map(|(_, rest)| rest))
        .map(|rest| {
            rest.split(['"', '\'', ' '])
                .next()
                .unwrap_or("")
                .to_string()
        })
        .filter(|n| !n.is_empty() && !n.starts_with('$'))
        .collect()
}

/// The words between `start` and `end` on the lines that begin with `start`.
fn listed(text: &str, start: &str, end: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|l| l.trim().strip_prefix(start))
        .filter_map(|l| l.split_once(end).map(|(words, _)| words))
        .flat_map(|words| words.split_whitespace().map(String::from))
        .collect()
}

#[test]
fn one_program_out_of_memory_is_not_the_end_of_every_seat() {
    // systemd's default for a service stops all of it when the kernel kills one of its programs
    let unit = read("packaging/systemd/hyprseatd.service");
    assert!(
        unit.lines().any(|l| l == "OOMPolicy=continue"),
        "the sound server or a panel would take the seats with it"
    );
}

/// As in SDDM's own service: a keyring gets the password with the login (auth), then opens (session).
/// Not everybody has these modules, and without its dash a missing one is an error in the journal at
/// every login.
#[test]
fn the_keyrings_open_with_the_login() {
    let pam = read("dist/pam.d/hyprseat-login");
    let lines: Vec<Vec<&str>> = pam
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.split_whitespace().collect())
        .collect();
    let at = |wanted: &[&str]| {
        let found = lines.iter().position(|l| l == wanted);
        found.unwrap_or_else(|| panic!("no {wanted:?} in\n{pam}"))
    };
    for keyring in ["pam_gnome_keyring.so", "pam_kwallet5.so"] {
        // it is given what the password's own module has asked for
        let auth = at(&["-auth", "optional", keyring]);
        assert!(at(&["auth", "include", "system-login"]) < auth, "{pam}");
        let session = at(&["-session", "optional", keyring, "auto_start"]);
        assert!(
            at(&["session", "include", "system-login"]) < session,
            "{pam}"
        );
    }
}

#[test]
fn what_a_panel_does_with_its_last_moments_holds_up_no_seat() {
    // by systemd's default the next daemon waits for all that was in the cgroup of the one before
    let unit = read("packaging/systemd/hyprseatd.service");
    assert!(unit.lines().any(|l| l == "KillMode=mixed"), "{unit}");
}

#[test]
fn the_packages_never_install_the_same_program() {
    // the hyprseat package's programs: scripts/package-files.sh lays them out
    let files = read("scripts/package-files.sh");
    let mut hyprseat = listed(&files, "for b in ", "; do");
    hyprseat.extend(names_after(&files, "$dest$PREFIX/bin/"));
    assert!(
        hyprseat.contains("hyprseat-session") && hyprseat.contains("hyprseat-login-compositor"),
        "{hyprseat:?}"
    );
    for pkgbuild in [
        "packaging/arch/hyprseat/PKGBUILD",
        "packaging/arch/hyprseat-git/PKGBUILD",
    ] {
        // the compositor package's own, besides what Hyprland's build installs
        let compositor = names_after(&read(pkgbuild), "$pkgdir/opt/hyprseat/bin/");
        assert!(
            compositor.contains("hyprseat-start-hyprland"),
            "{pkgbuild}: {compositor:?}"
        );
        let both: Vec<_> = compositor.intersection(&hyprseat).collect();
        assert!(both.is_empty(), "{pkgbuild}: in both packages: {both:?}");
    }
    // from source: install.sh's programs, and what dev-install.sh adds to the compositor's
    let install = listed(&read("scripts/install.sh"), "BINS=(", ")");
    let dev: String = read("scripts/dev-install.sh")
        .lines()
        .filter(|l| l.trim_start().starts_with("install "))
        .collect::<Vec<_>>()
        .join("\n");
    let dev = names_after(&dev, "$PREFIX/bin/");
    assert!(
        install.contains("hyprseat-session") && dev.contains("hyprseat-start-hyprland"),
        "{install:?} {dev:?}"
    );
    let both: Vec<_> = dev.intersection(&install).collect();
    assert!(both.is_empty(), "installed by both scripts: {both:?}");
}

/// The words of the arrays `name=(...)` and `name+=(...)` in a PKGBUILD's function `of`.
fn array(pkgbuild: &str, of: &str, name: &str) -> Vec<String> {
    let body = pkgbuild
        .split_once(&format!("\n{of}() {{\n"))
        .and_then(|(_, rest)| rest.split_once("\n}\n"))
        .unwrap_or_else(|| panic!("no {of}()"))
        .0
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    body.split(&format!("\t{name}"))
        .skip(1)
        .filter_map(|l| l.strip_prefix("=(").or_else(|| l.strip_prefix("+=(")))
        .flat_map(|l| l.split(')').next().unwrap().split_whitespace())
        .map(String::from)
        .collect()
}

#[test]
fn the_packages_bring_what_they_cannot_run_without() {
    // the session is started by the first word of its Exec: SDDM lists it all the same without
    let session = read("packaging/arch/hyprland-hyprseat.desktop");
    let starter = session
        .lines()
        .find_map(|l| l.strip_prefix("Exec=")?.split(' ').next())
        .expect("the session's Exec");
    for suffix in ["", "-git"] {
        let pkgbuild = read(&format!("packaging/arch/hyprseat{suffix}/PKGBUILD"));
        let compositor = format!("package_hyprseat-compositor{suffix}");
        let depends = array(&pkgbuild, &compositor, "depends");
        assert!(
            depends.iter().any(|d| d == starter),
            "hyprseat-compositor{suffix} does not bring {starter}: {depends:?}"
        );
        // what the login screen lends through links these two, which Hyprland does not
        for lib in ["libhyprwire.so", "libreadline.so"] {
            assert!(
                depends.iter().any(|d| d == lib),
                "hyprseat-compositor{suffix}: pacman may take {lib} from under hyprctl: {depends:?}"
            );
        }
        // eight times the package, and yay installs what makepkg builds
        assert!(pkgbuild.contains("\noptions=(!lto !debug)\n"));
        // the sound broker's pulse server is a module of it, and so are the cards'
        let depends = array(&pkgbuild, &format!("package_hyprseat{suffix}"), "depends");
        assert!(
            depends.iter().any(|d| d == "pipewire-pulse"),
            "hyprseat{suffix} does not bring pipewire-pulse: {depends:?}"
        );
    }
}

#[test]
fn the_unit_keeps_what_a_restart_needs() {
    use hyprseatd::handover::{GUARD_FDS, MAX_FDS_PER_SEAT, SEATS};
    let unit = read("packaging/systemd/hyprseatd.service");
    let room = format!(
        "FileDescriptorStoreMax={}",
        SEATS * MAX_FDS_PER_SEAT + GUARD_FDS
    );
    assert!(unit.lines().any(|l| l == room), "{room}");
}

#[test]
fn systemd_gives_the_daemon_the_time_it_takes_to_stop() {
    // a format is waited for, and the seats need some time of their own
    let unit = read("packaging/systemd/hyprseatd.service");
    let given: u64 = (unit.lines().find_map(|l| l.strip_prefix("TimeoutStopSec=")))
        .and_then(|s| s.parse().ok())
        .expect("in seconds: a distribution's own may be too short");
    let needed = hyprseatd::storage::FORMAT_WAIT.as_secs() + 45;
    assert!(given >= needed, "{given} s, it may need {needed}");
}

#[test]
fn pacman_checks_the_compositor_after_a_library_changes() {
    // the hook, and the check it runs, in both hyprseat packages
    let files = read("scripts/package-files.sh");
    let hook = read("packaging/arch/hyprseat-compositor.hook");
    assert!(files.contains("\"$dest/usr/share/libalpm/hooks/hyprseat-compositor.hook\""));
    let exec = hook
        .lines()
        .find_map(|l| l.strip_prefix("Exec = "))
        .expect("the hook's Exec");
    assert!(files.contains(&format!("\"$dest{exec}\"")), "{exec}");
    assert!(hook.contains("Target = usr/lib/*.so*") && hook.contains("When = PostTransaction"));
    for pkgbuild in [
        "packaging/arch/hyprseat/PKGBUILD",
        "packaging/arch/hyprseat-git/PKGBUILD",
    ] {
        assert!(
            read(pkgbuild).contains("scripts/package-files.sh \"$pkgdir\""),
            "{pkgbuild}"
        );
    }
}

#[test]
fn the_compositor_check_names_the_missing_library() {
    let check =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging/arch/hyprseat-compositor-check");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("compositor-check");
    let _ = fs::remove_dir_all(&dir);
    // what the hook prints with these two programs in place of the package's
    let run = |hyprland: &str, hyprctl: &str| {
        fs::create_dir_all(&dir).unwrap();
        for (name, body) in [("Hyprland", hyprland), ("hyprctl", hyprctl)] {
            let p = dir.join(name);
            fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        let o = std::process::Command::new("sh")
            .arg(&check)
            .arg(&dir)
            .output()
            .unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(o.status.success(), "a warning, never a failure");
        String::from_utf8(o.stdout).unwrap()
    };
    let starts = "echo 'Hyprland 0.57.2'";
    // the real one's --help: its usage, and 1
    let helps = "echo 'usage: hyprctl [flags] <command> [args...|--help]'; exit 1";
    assert_eq!(run(starts, helps), "");
    let gone = |lib: &str| {
        format!("echo \"$0: error while loading shared libraries: {lib}: cannot open shared object file\" >&2; exit 127")
    };
    let out = run(&gone("libdisplay-info.so.3"), helps);
    assert!(
        out.contains("Hyprland does not start") && out.contains("libdisplay-info.so.3"),
        "{out}"
    );
    // both packages: hyprseat asks for the compositor of its own version, and a rebuild may bring a
    // newer one
    assert!(out.contains("hyprseat-compositor and hyprseat"), "{out}");
    // the compositor starts, but the login screen could not lend: it does through hyprctl
    let out = run(starts, &gone("libhyprwire.so.3"));
    assert!(
        out.contains("hyprctl does not start") && out.contains("libhyprwire.so.3"),
        "{out}"
    );
    // not installed: nothing to say
    let o = std::process::Command::new("sh")
        .arg(&check)
        .arg(&dir)
        .output()
        .unwrap();
    assert!(o.status.success() && o.stdout.is_empty(), "{o:?}");
}

#[test]
fn the_git_package_names_a_pre_release_as_pacman_sorts_it() {
    // its pkgver() turns `git describe` into a version; scripts/release.sh reads the same sed
    let pkgbuild = read("packaging/arch/hyprseat-git/PKGBUILD");
    let expr = pkgbuild
        .lines()
        .find_map(|l| l.split_once("git describe --long --tags --abbrev=7 | sed '"))
        .map(|(_, rest)| rest.trim_end().trim_end_matches('\''))
        .expect("pkgver()'s sed");
    for (describe, pkgver) in [
        ("v0.3.3-alpha-2-g1234567", "0.3.3alpha.r2.g1234567"),
        ("v1.0.0-beta.1-0-gabc1234", "1.0.0beta.1.r0.gabc1234"),
        ("v1.0.0-rc.2-5-gabc1234", "1.0.0rc.2.r5.gabc1234"),
        ("v1.0.0-3-gabc1234", "1.0.0.r3.gabc1234"),
    ] {
        let o = std::process::Command::new("sh")
            .args([
                "-c",
                "printf '%s\\n' \"$1\" | sed \"$2\"",
                "sh",
                describe,
                expr,
            ])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&o.stdout).trim(),
            pkgver,
            "{describe}"
        );
    }
}

#[test]
fn the_seats_keep_their_screens_when_the_provider_ends() {
    // what holds a seat's lease is in the display provider's cgroup: when that ends or is started
    // again, systemd would kill it too
    let unit = read("packaging/systemd/user/hyprseat-provide.service");
    assert!(unit.contains("\nKillMode=process\n"), "{unit}");
}
