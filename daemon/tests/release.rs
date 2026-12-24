//! scripts/release.sh stops at the first step that fails; the same command again goes on from there
//! and ends where an uninterrupted one does. Everything it touches is made here: local repositories
//! for the development, public and AUR ones, and stubs for gh, curl, cargo, makepkg, the date and
//! the signing program. Nothing is signed, pushed or published anywhere else.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const VERSION: &str = "999.0.0";

/// Every stub begins with this: it counts its calls, and fails the one that FAIL names.
const COUNTS: &str = r#"#!/bin/sh
fails() {
    n=$(($(cat "$STUBS/$1.count" 2>/dev/null || echo 0) + 1))
    echo $n >"$STUBS/$1.count"
    [ "$FAIL" = "$1:$n" ] && echo "$1: refused, as the test asks" >&2
}
"#;

/// What the release reads and writes of this tree, besides the changelog.
const FILES: [&str; 12] = [
    "scripts/release.sh",
    "scripts/release-sync.sh",
    "scripts/release-tree.sh",
    "Cargo.toml",
    "Cargo.lock",
    "packaging/man/hyprseat.1",
    "packaging/man/hyprseatd.8",
    "packaging/metainfo/io.github.hyprseat.Hyprseat.metainfo.xml",
    "packaging/arch/hyprseat/PKGBUILD",
    "packaging/arch/hyprseat/hyprseat.install",
    "packaging/arch/hyprseat-git/PKGBUILD",
    "packaging/arch/hyprseat-git/hyprseat.install",
];

struct World {
    dir: PathBuf,
}

impl World {
    /// A directory with the stubs and git's configuration, and nothing else. Always at the same
    /// place, so that the same steps give the same commits.
    fn empty(name: &str) -> World {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("stubs")).unwrap();
        // by its real path: as root, rsync follows no link of somebody else's, as `target` may be
        let dir = fs::canonicalize(dir).unwrap();
        let w = World { dir };
        for (name, body) in [
            (
                "date",
                "if [ \"$*\" = +%F ]; then echo \"$TODAY\"; else exec /usr/bin/date \"$@\"; fi",
            ),
            // the commits here are all of one second, and it would take two versions of a file for one.
            // One that fails has copied something: a file that was not there
            (
                "rsync",
                "if fails rsync; then for to; do :; done; echo half >\"$to/half\"; exit 1; fi
exec /usr/bin/rsync --ignore-times \"$@\"",
            ),
            ("cargo", "exit 0"),
            ("curl", "if fails curl; then exit 22; fi; echo tarball"),
            (
                "makepkg",
                "if fails makepkg; then exit 1; fi; sha256sum PKGBUILD",
            ),
            ("vercmp", "echo 1"),
            (
                "gpg",
                "cat >/dev/null; if fails gpg; then exit 1; fi; echo '[GNUPG:] SIG_CREATED ' >&2
printf -- '-----BEGIN PGP SIGNATURE-----\\n\\ntest\\n-----END PGP SIGNATURE-----\\n'",
            ),
            (
                "gh",
                // CI is run 7 and E2E run 8 of whatever commit; RED is the one that failed before
                "if fails \"gh-$1-$2\"; then exit 1; fi
case \"$1 $2 $*\" in
'run list '*' CI '*databaseId*) echo 7 ;;
'run list '*' E2E '*databaseId*) echo 8 ;;
'run list '*\" ${RED:-none} \"*) echo completed failure ;;
'run list '*) echo completed success ;;
'release view '*) [ -e \"$STUBS/released\" ] ;;
'release create '*) echo \"$3 $5 $7\" >>\"$STUBS/released\" ;;
esac",
            ),
        ] {
            w.program(&format!("stubs/{name}"), body);
        }
        fs::write(
            w.dir.join("gitconfig"),
            format!(
                "[user]\nname = test\nemail = 1+test@users.noreply.github.com\nsigningkey = test\n\
                 [gpg]\nprogram = {}/stubs/gpg\n[init]\ndefaultBranch = main\n",
                w.dir.display()
            ),
        )
        .unwrap();
        w
    }

    /// The repositories before the release: development and public at the same files, the two AUR
    /// clones at something older.
    fn new(files: &[(&str, String)]) -> World {
        let w = World::empty("release");
        let dev = w.dir.join("dev");
        for (f, text) in files {
            fs::create_dir_all(dev.join(f).parent().unwrap()).unwrap();
            fs::write(dev.join(f), text).unwrap();
        }
        fs::write(
            dev.join("CHANGELOG.md"),
            "# Changelog\n\n## Unreleased\n\n- Something new.\n\n## 0.1.0 — 2026-01-01\n\n- First.\n",
        )
        .unwrap();
        // one of those that scripts/release-tree.sh leaves out
        fs::create_dir_all(dev.join("docs")).unwrap();
        fs::write(dev.join("docs/ROADMAP.md"), "never public\n").unwrap();
        // the package's page is where the public clone comes from: here, the repository beside it
        let pkgbuild = dev.join("packaging/arch/hyprseat/PKGBUILD");
        let text = fs::read_to_string(&pkgbuild).unwrap();
        let text = text.replace("github.com/hyprseat/hyprseat", "github.com/../public");
        fs::write(&pkgbuild, text).unwrap();

        w.repository("dev");
        fs::create_dir_all(w.dir.join("public")).unwrap();
        for f in ["Cargo.toml", "CHANGELOG.md", "scripts", "packaging"] {
            w.ok(w
                .command("cp")
                .args(["-R", f, "../public/"])
                .current_dir(&dev));
        }
        w.repository("public");
        for p in ["hyprseat", "hyprseat-git"] {
            let clone = w.dir.join("aur").join(p);
            fs::create_dir_all(&clone).unwrap();
            for f in ["PKGBUILD", "hyprseat.install", ".SRCINFO"] {
                fs::write(clone.join(f), "older\n").unwrap();
            }
            w.repository(&format!("aur/{p}"));
        }
        w
    }

    fn program(&self, at: &str, body: &str) {
        let p = self.dir.join(at);
        fs::write(&p, format!("{COUNTS}{body}\n")).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// `<name>` as a repository with one commit, on an origin beside it that can refuse a push.
    fn repository(&self, name: &str) {
        let at = self.dir.join(name);
        let origin = format!("../{}.git", at.file_name().unwrap().to_str().unwrap());
        self.ok(self
            .command("git")
            .args(["init", "-q", "--bare", &origin])
            .current_dir(&at));
        for args in [
            &["init", "-q"][..],
            &["add", "-A"],
            &["commit", "-q", "-m", "before"],
            &["remote", "add", "origin", &origin],
            &["push", "-q", "-u", "origin", "main"],
        ] {
            self.ok(self.command("git").args(args).current_dir(&at));
        }
        self.program(
            &format!("{name}.git/hooks/pre-receive"),
            "if fails push; then exit 1; fi",
        );
    }

    fn command(&self, program: &str) -> Command {
        let mut c = Command::new(program);
        let path = std::env::var("PATH").unwrap();
        c.env(
            "PATH",
            format!("{}:{path}", self.dir.join("stubs").display()),
        )
        .env("STUBS", self.dir.join("stubs"))
        .env("HOME", &self.dir)
        .env("FAIL", "")
        .env("TODAY", "2021-05-01")
        .env("GIT_CONFIG_GLOBAL", self.dir.join("gitconfig"))
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_DATE", "2021-05-01T12:00:00Z")
        .env("GIT_COMMITTER_DATE", "2021-05-01T12:00:00Z")
        .env_remove("SSH_AUTH_SOCK")
        .env_remove("AUR_SSH_AUTH_SOCK")
        .env_remove("HYPRSEAT_PUBLIC")
        .env_remove("HYPRSEAT_AUR");
        c
    }

    fn ok(&self, c: &mut Command) -> String {
        let o = c.output().unwrap();
        assert!(o.status.success(), "{c:?}: {o:?}");
        String::from_utf8(o.stdout).unwrap()
    }

    fn command_to_release(&self, today: &str, more: &[&str]) -> Command {
        let mut c = self.command("bash");
        c.arg(self.dir.join("dev/scripts/release.sh"))
            .args([VERSION, "--summary", "A release.", "--aur"])
            .arg("--public")
            .arg(self.dir.join("public"))
            .arg("--aur-dir")
            .arg(self.dir.join("aur"))
            .args(more)
            .env("TODAY", today);
        c
    }

    /// The release, with one call of one stub failing (`<stub>:<n>`), and more arguments.
    fn release(&self, fail: &str, today: &str, more: &[&str]) -> Output {
        self.command_to_release(today, more)
            .env("FAIL", fail)
            .output()
            .unwrap()
    }

    /// Where every branch and tag of every origin is, and what was published on GitHub.
    fn published(&self) -> String {
        let mut all = fs::read_to_string(self.dir.join("stubs/released")).unwrap_or_default();
        for r in ["dev", "public", "aur/hyprseat", "aur/hyprseat-git"] {
            all += &format!("{r}\n");
            all += &self.ok(self
                .command("git")
                .args([
                    "for-each-ref",
                    "--format=%(refname) %(objectname) %(contents:subject)",
                ])
                .current_dir(self.dir.join(format!("{r}.git"))));
            all += &self.ok(self
                .command("git")
                .args(["log", "--format=  %h %s", "main"])
                .current_dir(self.dir.join(format!("{r}.git"))));
        }
        all
    }
}

/// The tree's files, read once: whoever edits them meanwhile does not change the outcome. Or why
/// not: the public tree has no script to sync itself with.
fn files() -> Result<Vec<(&'static str, String)>, String> {
    for p in ["git", "rsync"] {
        if Command::new(p).arg("--version").output().is_err() {
            return Err(format!("no {p}"));
        }
    }
    let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    FILES
        .iter()
        .map(|f| match fs::read_to_string(tree.join(f)) {
            Ok(text) => Ok((*f, text)),
            Err(e) => Err(format!("{f}: {e}")),
        })
        .collect()
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
}

/// scripts/release-tree.sh refuses a public tree with somebody's name or the lab's words in it, and
/// a release would stop at it once its version is committed and pushed. Here it looks at this tree
/// as it is, with what is not committed yet, and builds nothing.
#[test]
fn the_tree_can_be_published() {
    let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    if !tree.join("scripts/release-tree.sh").exists() {
        eprintln!("skipped: this is the public tree");
        return;
    }
    let listed = Command::new("git")
        // a CI's checkout may belong to another account
        .args(["-c", "safe.directory=*", "ls-files", "-z"])
        .args(["--cached", "--others", "--exclude-standard"])
        .current_dir(&tree)
        .output();
    let listed = match listed {
        Ok(o) if o.status.success() => String::from_utf8(o.stdout).unwrap(),
        why => {
            eprintln!("skipped: git does not say what is in the tree: {why:?}");
            return;
        }
    };
    let w = World::empty("tree");
    let dev = w.dir.join("dev");
    for f in listed.split('\0').filter(|f| !f.is_empty()) {
        // one that was deleted is listed until that is committed
        if tree.join(f).exists() {
            fs::create_dir_all(dev.join(f).parent().unwrap()).unwrap();
            fs::copy(tree.join(f), dev.join(f)).unwrap();
        }
    }
    for args in [
        &["init", "-q"][..],
        &["add", "-A", "-f"],
        &["commit", "-q", "-m", "as it is"],
    ] {
        w.ok(w.command("git").args(args).current_dir(&dev));
    }
    let o = w
        .command("bash")
        .arg(dev.join("scripts/release-tree.sh"))
        .arg(w.dir.join("public"))
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "scripts/release-tree.sh refuses it:\n{}",
        text(&o)
    );
    fs::remove_dir_all(&w.dir).unwrap();
}

#[test]
fn a_release_that_stopped_goes_on_from_there() {
    let files = match files() {
        Ok(files) => files,
        // the scripts that make that tree are not in it
        Err(why) if FILES[1..3].iter().any(|f| why.starts_with(f)) => {
            eprintln!("skipped: this is the public tree");
            return;
        }
        Err(why) if why.starts_with("no ") => {
            eprintln!("skipped: {why}");
            return;
        }
        Err(why) => panic!("{why}"),
    };
    let w = World::new(&files);
    let o = w.release("", "2021-05-01", &[]);
    assert!(o.status.success(), "{}", text(&o));
    // the end-to-end tests are waited for as the CI is
    for run in [
        "the CI of ",
        "actions/runs/7\n",
        "the E2E of ",
        "actions/runs/8\n",
    ] {
        assert!(text(&o).contains(run), "{run}: {}", text(&o));
    }
    let whole = w.published();
    // two commits on each main, the tag on both, one release, both packages
    for what in [
        "Hyprseat 999.0.0\n",
        "The stable package builds from v999.0.0's tarball\n",
        "refs/tags/v999.0.0",
        "v999.0.0 ",
    ] {
        assert!(whole.contains(what), "{what}: {whole}");
    }
    let public = w.ok(w
        .command("git")
        .args(["log", "--name-only", "--format=", "main"])
        .current_dir(w.dir.join("public.git")));
    assert!(public.contains("scripts/release.sh\n"), "{public}");
    assert!(!public.contains("ROADMAP"), "{public}");

    // (HYPRSEAT_TEST_RELEASE=all: every call of every stub, rather than one of each kind)
    let every = "gpg:1 push:1 rsync:1 gpg:2 push:2 gh-run-watch:1 gh-run-watch:2 gpg:3 push:3 \
                 gpg:4 push:4 gh-release-create:1 curl:1 gpg:5 push:5 rsync:2 gpg:6 push:6 makepkg:1 \
                 push:7 makepkg:2 push:8";
    let some = "gpg:1 rsync:1 gpg:2 gh-run-watch:2 gpg:4 curl:1 push:6 makepkg:2";
    let all = std::env::var("HYPRSEAT_TEST_RELEASE").is_ok_and(|v| v == "all");
    for fail in if all { every } else { some }.split_whitespace() {
        let w = World::new(&files);
        let first = w.release(fail, "2021-05-01", &[]);
        assert!(!first.status.success(), "{fail}: {}", text(&first));
        assert_ne!(w.published(), whole, "{fail}");
        // a dry run says what is left, and does none of it
        let before = w.published();
        let dry = w.release("", "2021-05-01", &["--dry-run"]);
        assert!(dry.status.success(), "{fail}: {}", text(&dry));
        assert!(
            !text(&dry).contains("would stop a release"),
            "{fail}: {}",
            text(&dry)
        );
        assert_eq!(w.published(), before, "{fail}");
        // the day after, but for what never got a date: it is still the release of its first day
        let day = if fail == "gpg:1" {
            "2021-05-01"
        } else {
            "2021-05-02"
        };
        let o = w.release("", day, &[]);
        assert!(o.status.success(), "{fail}: {}", text(&o));
        assert_eq!(w.published(), whole, "{fail}: {}", text(&o));
    }

    // and once more when all is done: nothing is
    let w = World::new(&files);
    for day in ["2021-05-01", "2021-05-03"] {
        let o = w.release("", day, &[]);
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(w.published(), whole);
    }

    // main went on in between: with what makes the CI pass, or with something else between the two
    // tags. The tag is of the commit that the public one was made from
    for (fail, tagged) in [
        ("gh-run-watch:1", "a later change"),
        ("gpg:4", "Hyprseat 999.0.0"),
    ] {
        let w = World::new(&files);
        assert!(!w.release(fail, "2021-05-01", &[]).status.success());
        let git = |args: &[&str]| w.ok(w.command("git").args(args).current_dir(w.dir.join("dev")));
        fs::write(w.dir.join("dev/later.txt"), "later\n").unwrap();
        git(&["add", "later.txt"]);
        git(&["commit", "-q", "-m", "a later change"]);
        let o = w.release("", "2021-05-01", &[]);
        assert!(o.status.success(), "{fail}: {}", text(&o));
        let subject = git(&["log", "-1", "--format=%s", "v999.0.0"]);
        assert_eq!(subject.trim(), tagged, "{fail}");
    }

    // neither the CI nor the end-to-end tests may have failed on what is public already
    for red in ["CI", "E2E"] {
        let w = World::new(&files);
        let before = w.published();
        let o = w
            .command_to_release("2021-05-01", &[])
            .env("RED", red)
            .output();
        let said = text(&o.unwrap());
        let why = format!("the public {red} of ");
        assert!(
            said.contains(&why) && said.contains("completed failure"),
            "{said}"
        );
        assert_eq!(w.published(), before);
    }

    // a tag of this name that is not this release's stops it before anything changes
    let w = World::new(&files);
    w.ok(w
        .command("git")
        .args(["tag", "v999.0.0"])
        .current_dir(w.dir.join("public")));
    let before = w.published();
    let o = w.release("", "2021-05-01", &[]);
    assert!(!o.status.success() && text(&o).contains("already has v999.0.0"));
    assert_eq!(w.published(), before);
    fs::remove_dir_all(&w.dir).unwrap();
}
