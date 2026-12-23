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
    fs::create_dir_all(&dir).unwrap();
    let compositor = |name: &str, body: &str| {
        let p = dir.join(name);
        fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        p
    };
    let run = |hyprland: &Path| {
        let o = std::process::Command::new("sh")
            .arg(&check)
            .arg(hyprland)
            .output()
            .unwrap();
        assert!(o.status.success(), "a warning, never a failure");
        String::from_utf8(o.stdout).unwrap()
    };
    let gone = compositor(
        "gone",
        "echo 'Hyprland: error while loading shared libraries: libdisplay-info.so.3: cannot open shared object file' >&2; exit 127",
    );
    assert!(
        run(&gone).contains("libdisplay-info.so.3"),
        "{}",
        run(&gone)
    );
    assert_eq!(run(&compositor("starts", "echo 'Hyprland 0.57.2'")), "");
    assert_eq!(run(&dir.join("not-installed")), "");
    fs::remove_dir_all(&dir).unwrap();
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
