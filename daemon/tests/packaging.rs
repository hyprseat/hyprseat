//! Hyprseat's two packages, and its two install scripts, put their programs in the same
//! /opt/hyprseat/bin: a name in both makes the packages conflict, or one install overwrite the
//! other's program. (In 0.3.2-alpha the desktop session's starter had the name of the seats'
//! session helper.)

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
