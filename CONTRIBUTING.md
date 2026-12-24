# Contributing to Hyprseat

Thanks for looking. Hyprseat is in beta: issues that say what you tried, on which hardware, and what
happened are the most useful contribution right now.

## Reporting a problem

Open an issue with what you did, what happened and what you expected, and attach the report
`hyprseat report` writes (`hyprseat-report.txt`), made soon after the problem. It has the versions,
what `doctor` says, the graphics cards, the devices and the service's last log lines, with account
names, home folders, the computer's name and hardware addresses replaced; it still names your
devices and your screens, so read it first. Attach it instead of `hyprseat status` and the log,
which say who uses the computer.

A security problem goes through [`SECURITY.md`](SECURITY.md) instead, not an issue.

## Building

```sh
cargo build                       # the daemon, the CLI, the app, the overlay
make -C agent                     # the lease agent (C)
scripts/build-compositor.sh <stage>   # the patched Aquamarine and Hyprland
```

Before sending a change:

```sh
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test
```

The end-to-end tests drive the real kernel on a virtual GPU (VKMS) and emulated USB devices
(`dummy_hcd`). Run them as CI does on every push to `main`, in a throwaway Arch Linux VM:

```sh
tests/e2e/vm/run.sh               # as yourself, with QEMU and KVM
tests/e2e/vm/run.sh test_input    # some of them; --keep leaves the VM up, to look into it
tests/e2e/vm/run.sh ui            # the interface's alone (tests/ui/test.sh, below)
```

It downloads Arch's official cloud image, and builds the patched compositor in the VM (the longest
part by far) unless `--packages DIR` has it; both are kept for the next runs, in
`~/.cache/hyprseat/vm`, with each run's logs. It ends with how many tests passed, failed and were
skipped; one skipped fails the run too, since the VM has all they need.

On a computer set up for them, `sudo scripts/e2e.sh test_lease test_input test_daemon`. They need
throwaway test accounts (see `tests/e2e/test_daemon.py`), a Hyprseat compositor in `/opt/hyprseat`,
and no seat running: they stop the test accounts' compositors. Never run them on a computer someone
is using for a seat.

The interface can be looked at without any of that, against a stand-in service, in a nested
Hyprland on the VKMS test device: `echo 'ipc window seats' | tests/ui/shot.sh <out dir>` (screenshots; the commands it
reads are at its top). To use it by hand, its Hyprland in a window of your desktop (no VKMS
needed): `echo 'ipc window new-seat' | SHOT_WINDOW=1 tests/ui/shot.sh <out dir>`; it ends when the
window closes. `tests/ui/tray.sh` checks the tray icon on a bus of its own.

`tests/ui/test.sh` uses it as a person does, with a mouse and a keyboard, and checks what the service
is asked to do. It finds things by what a screen reader calls them, so whatever can be used needs a
name (`Accessible.name`) and every text a `Txt`. A change to what a person can do in the interface
comes with a test in one of its `test_*.py`.

The site's pictures of the interface come from the same stand-in, in both languages:
`scripts/doc-shots.sh` takes them all again (half a minute) after a change that shows. Look at each
before you commit it.

## Style

- Rust 2021, `cargo fmt`, no clippy warnings. Errors are `Result<_, String>` with a reason a
  person can act on; the daemon's reasons are English, lower case, and the app translates them.
- Comments say why, in plain words; docs in `docs/design/` say what each part does and decided.
- The daemon is the only privileged part: a new operation goes in the API's closed set
  (`daemon/src/api.rs`), checks the caller (`SO_PEERCRED`, the policy), and never trusts a path,
  a name or a number it was sent.
- Words the interface shows go through `T.tr`/`T.f`/`T.n` (QML) or `tr` (Rust); run
  `scripts/po-update.sh` and translate what is new in `gui/po/it.po` (or add a language).
- Patches to Hyprland and Aquamarine stay small and generic, in `patches/` as `git format-patch`
  series on the upstream release, and on the `hyprseat/*` branches of the forks.

## Releasing

Maintainers release from the development repository's `main`, with a clone of this repository
next to it (`../hyprseat-public`, its `user.email` a GitHub noreply address) and the AUR clones in
`../aur` (`--public`, `--aur-dir` name others). What changed goes under `## Unreleased` in
`CHANGELOG.md`; then:

```sh
scripts/release.sh 1.0.0-beta.1 --summary "<the release in a sentence or two>" --dry-run
scripts/release.sh 1.0.0-beta.1 --summary "<the same>" --aur
```

The dry run makes the checks (clean trees on `main`, the public repository's CI and end-to-end tests
green) and prints every step, the files' changes as a diff. The release writes the version where it is
written (Cargo, the man pages, the metainfo, the PKGBUILDs), makes `## Unreleased` the version's
section, commits signed, syncs the public repository (`scripts/release-sync.sh`), waits for its CI and
its end-to-end tests (up to half an hour, when they build the compositor), tags both repositories
signed, publishes the GitHub release with the section's notes (a pre-release for `-alpha`, `-beta`,
`-rc`), puts the tag tarball's checksum in the stable PKGBUILD and syncs again, then updates the two
AUR packages. If it stops (a test, the network, the signing agent), run the same command again: it
goes on from there, and prints with `=` what was done already. After it, build both packages in a clean
Arch container, install them together and remove them.

## License

By contributing you agree that your work is under the BSD-3-Clause license of the project
([`LICENSE`](LICENSE)); patches to Hyprland and Aquamarine are under theirs.
