//! scripts/build-compositor.sh with a kept HYPRSEAT_BUILD_DIR: what it builds is the release and the
//! patches it says, also after Hyprseat has brought others, and for the libraries the system has now.
//! Two small local repositories stand for Aquamarine's and Hyprland's: nothing is downloaded.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

struct Tree {
    dir: PathBuf,
}

impl Tree {
    /// A copy of the script, the two repositories, and one patch for each.
    fn new(name: &str) -> Tree {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        for d in ["bin", "tmp", "hyprseat/scripts"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/build-compositor.sh");
        fs::copy(script, dir.join("hyprseat/scripts/build-compositor.sh")).unwrap();
        // nothing is compiled, unless a test removes it
        let cmake = dir.join("bin/cmake");
        fs::write(
            &cmake,
            "#!/bin/sh\n[ \"$1\" = --install ] || exit 0\n\
             mkdir -p \"$DESTDIR/opt/hyprseat/lib/pkgconfig\" \"$DESTDIR/opt/hyprseat/bin\"\n\
             : >\"$DESTDIR/opt/hyprseat/lib/pkgconfig/aquamarine.pc\"\n\
             : >\"$DESTDIR/opt/hyprseat/bin/Hyprland\"\n",
        )
        .unwrap();
        fs::set_permissions(&cmake, fs::Permissions::from_mode(0o755)).unwrap();
        for (f, text) in PROJECTS {
            let f = dir.join("hyprwm").join(f);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, text).unwrap();
        }
        let t = Tree { dir };
        t.release("aquamarine", "v0.16.0");
        t.release("Hyprland", "v0.57.2");
        t.patch("aquamarine", "aquamarine", 1);
        t.patch("Hyprland", "hyprland", 1);
        t
    }

    /// Git as nobody in particular: no configuration of whoever runs the tests, their signing key's.
    fn git(&self, cwd: &str, args: &[&str]) -> String {
        let o = self
            .command("git")
            .args(args)
            .current_dir(self.dir.join(cwd))
            .output();
        let o = o.unwrap();
        assert!(o.status.success(), "git {args:?}: {o:?}");
        String::from_utf8(o.stdout).unwrap().trim().into()
    }

    fn command(&self, program: &str) -> Command {
        let mut c = Command::new(program);
        c.env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_AUTHOR_NAME", "test")
            .env("GIT_AUTHOR_EMAIL", "test@localhost")
            .env("GIT_COMMITTER_NAME", "test")
            .env("GIT_COMMITTER_EMAIL", "test@localhost");
        c
    }

    /// A release of one of the two: a commit and its tag.
    fn release(&self, name: &str, tag: &str) {
        let repo = format!("hyprwm/{name}.git");
        if !self.dir.join(&repo).join(".git").exists() {
            self.git(&repo, &["init", "-q", "-b", "main"]);
        }
        fs::write(self.dir.join(&repo).join("VERSION"), tag).unwrap();
        self.git(&repo, &["add", "."]);
        self.git(&repo, &["commit", "-q", "-m", &format!("release {tag}")]);
        self.git(&repo, &["tag", tag]);
    }

    /// The patch series of one of the two, `n` long.
    fn patch(&self, name: &str, series: &str, n: u32) {
        let repo = format!("hyprwm/{name}.git");
        let to = self.dir.join("hyprseat/patches").join(series);
        let _ = fs::remove_dir_all(&to);
        self.git(&repo, &["checkout", "-q", "-B", "ours", "main"]);
        for i in 1..=n {
            fs::write(self.dir.join(&repo).join(format!("ours-{i}")), "ours\n").unwrap();
            self.git(&repo, &["add", "."]);
            self.git(&repo, &["commit", "-q", "-m", &format!("patch {i}")]);
        }
        self.git(
            &repo,
            &["format-patch", "-q", "-o", to.to_str().unwrap(), "main"],
        );
        self.git(&repo, &["checkout", "-q", "main"]);
    }

    /// Runs the script; the build goes to `kept`, or where it likes without.
    fn build(&self, stage: &str, kept: Option<&str>, hyprland: &str) -> Output {
        let path = format!(
            "{}:{}",
            self.dir.join("bin").display(),
            std::env::var("PATH").unwrap()
        );
        let mut c = self.command("bash");
        c.arg(self.dir.join("hyprseat/scripts/build-compositor.sh"))
            .arg(self.dir.join(stage))
            .env("PATH", path)
            .env("TMPDIR", self.dir.join("tmp"))
            .env("AQUAMARINE_TAG", "v0.16.0")
            .env("HYPRLAND_TAG", hyprland)
            .env("GIT_CONFIG_COUNT", "1")
            .env(
                "GIT_CONFIG_KEY_0",
                format!("url.file://{}/.insteadOf", self.dir.display()),
            )
            .env("GIT_CONFIG_VALUE_0", "https://github.com/")
            .env("PKG_CONFIG_PATH", self.dir.join("system"))
            .env_remove("HYPRSEAT_BUILD_DIR");
        if let Some(k) = kept {
            c.env("HYPRSEAT_BUILD_DIR", self.dir.join(k));
        }
        c.output().unwrap()
    }

    /// What `hyprseat doctor` will say runs: name, release, patches (and commit).
    fn versions(&self, stage: &str) -> Vec<String> {
        fs::read_to_string(
            self.dir
                .join(stage)
                .join("opt/hyprseat/share/hyprseat/versions"),
        )
        .unwrap()
        .lines()
        .map(String::from)
        .collect()
    }

    /// The system's library both are compiled for, brought by a package made on some day of 1970: what
    /// an update installs has its package's date, not the day's.
    fn system(&self, version: u32) {
        let dir = self.dir.join("system");
        fs::create_dir_all(&dir).unwrap();
        let header = format!("#define UTILS \"utils {version}\"\n");
        let pc = format!(
            "Name: utils\nDescription: a library\nVersion: {version}\nCflags: -I{}\n",
            dir.display()
        );
        for (f, text) in [("utils.h", header), ("utils.pc", pc)] {
            fs::write(dir.join(f), text).unwrap();
            let f = fs::File::options().write(true).open(dir.join(f)).unwrap();
            let day = Duration::from_secs(24 * 60 * 60);
            f.set_modified(SystemTime::UNIX_EPOCH + day * version)
                .unwrap();
        }
    }

    /// Whether what is staged was compiled for these: each says so in itself (`PROJECTS`).
    fn made_for(&self, stage: &str, utils: &str, aquamarine: &str) {
        let both = format!("{utils}, {aquamarine}");
        for (file, what) in [
            ("lib/libaquamarine.so", utils),
            ("bin/Hyprland", both.as_str()),
            ("bin/hyprctl", utils),
        ] {
            let made = fs::read(self.dir.join(stage).join("opt/hyprseat").join(file)).unwrap();
            assert!(
                String::from_utf8_lossy(&made).contains(what),
                "{stage}: {file} is not compiled for {what}"
            );
        }
    }

    /// What a kept source tree is made of, the newest commit first.
    fn log(&self, src: &str) -> Vec<String> {
        self.git(src, &["log", "--format=%s"])
            .lines()
            .map(String::from)
            .collect()
    }
}

#[test]
fn a_kept_build_directory_follows_the_release_and_the_patches() {
    // SAFETY: no arguments, no pointers, never fails
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: the script builds as anyone but root");
        return;
    }
    let t = Tree::new("build-compositor");
    let ran = |o: Output| assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    ran(t.build("stage1", Some("kept"), "v0.57.2"));
    assert_eq!(t.log("kept/Hyprland"), ["patch 1", "release v0.57.2"]);
    let commit = t.git("kept/Hyprland", &["rev-parse", "--short", "HEAD"]);
    assert_eq!(
        t.versions("stage1")[1],
        format!("Hyprland 0.57.2 1 {commit}")
    );

    // a newer Hyprseat: one more patch, on a newer Hyprland. What has not changed is not downloaded
    fs::write(t.dir.join("kept/aquamarine/same"), "").unwrap();
    t.release("Hyprland", "v0.58.0");
    t.patch("Hyprland", "hyprland", 2);
    ran(t.build("stage2", Some("kept"), "v0.58.0"));
    assert_eq!(
        t.log("kept/Hyprland"),
        ["patch 2", "patch 1", "release v0.58.0"],
        "{:?}",
        t.versions("stage2")
    );
    let commit = t.git("kept/Hyprland", &["rev-parse", "--short", "HEAD"]);
    assert_eq!(
        t.versions("stage2")[1],
        format!("Hyprland 0.58.0 2 {commit}")
    );
    assert!(t.dir.join("kept/aquamarine/same").exists());

    // a patch that does not apply stops it, and the next run does not take what it left for good
    let second = t.dir.join("hyprseat/patches/hyprland/0002-patch-2.patch");
    let good = fs::read_to_string(&second).unwrap();
    fs::write(&second, good.replace("new file", "old file")).unwrap();
    assert!(!t.build("stage3", Some("kept"), "v0.58.0").status.success());
    assert!(!t.build("stage3", Some("kept"), "v0.58.0").status.success());
    fs::write(&second, good).unwrap();
    ran(t.build("stage3", Some("kept"), "v0.58.0"));
    assert_eq!(
        t.log("kept/Hyprland"),
        ["patch 2", "patch 1", "release v0.58.0"]
    );

    // somebody's own tree in its place is neither built as if it had the patches nor removed
    t.git(
        ".",
        &["clone", "-q", "hyprwm/Hyprland.git", "mine/Hyprland"],
    );
    let o = t.build("stage4", Some("mine"), "v0.58.0");
    let said = String::from_utf8_lossy(&o.stderr);
    assert!(
        !o.status.success() && said.contains("mine/Hyprland"),
        "{said}"
    );
    assert_eq!(t.log("mine/Hyprland")[0], "release v0.58.0");

    // without the variable, nothing of it stays in the temporary directory
    ran(t.build("stage5", None, "v0.58.0"));
    assert_eq!(fs::read_dir(t.dir.join("tmp")).unwrap().count(), 0);
    fs::remove_dir_all(&t.dir).unwrap();
}

/// What the two repositories have: each program and library says in itself for which `utils`, a library
/// of the system's, it was compiled, and Hyprland for which Aquamarine. hyprctl has a directory of its
/// own, as the real one.
const PROJECTS: [(&str, &str); 6] = [
    (
        "aquamarine.git/CMakeLists.txt",
        r##"cmake_minimum_required(VERSION 3.30)
project(aquamarine C)
find_package(PkgConfig REQUIRED)
pkg_check_modules(utils REQUIRED IMPORTED_TARGET utils)
add_library(aquamarine SHARED main.c)
target_link_libraries(aquamarine PkgConfig::utils)
install(TARGETS aquamarine)
file(GLOB patches ours-*)
list(LENGTH patches n)
file(WRITE ${CMAKE_BINARY_DIR}/aquamarine.h "#define AQUAMARINE \"patches: ${n}\"\n")
install(FILES ${CMAKE_BINARY_DIR}/aquamarine.h DESTINATION include)
file(WRITE ${CMAKE_BINARY_DIR}/aquamarine.pc
    "Name: aquamarine\nDescription: ours\nVersion: 1\nCflags: -I/opt/hyprseat/include\n")
install(FILES ${CMAKE_BINARY_DIR}/aquamarine.pc DESTINATION lib/pkgconfig)
"##,
    ),
    (
        "aquamarine.git/main.c",
        "#include <utils.h>\nconst char made_for[] = UTILS;\n",
    ),
    (
        "Hyprland.git/CMakeLists.txt",
        "cmake_minimum_required(VERSION 3.30)
project(Hyprland C)
find_package(PkgConfig REQUIRED)
pkg_check_modules(deps REQUIRED IMPORTED_TARGET aquamarine utils)
add_executable(Hyprland main.c)
target_link_libraries(Hyprland PkgConfig::deps)
install(TARGETS Hyprland)
add_subdirectory(hyprctl)
",
    ),
    (
        "Hyprland.git/main.c",
        "#include <aquamarine.h>
#include <utils.h>
const char made_for[] = UTILS \", \" AQUAMARINE;
int main(void) { return 0; }
",
    ),
    (
        "Hyprland.git/hyprctl/CMakeLists.txt",
        "pkg_check_modules(hyprctl_deps REQUIRED IMPORTED_TARGET utils)
add_executable(hyprctl main.c)
target_link_libraries(hyprctl PkgConfig::hyprctl_deps)
install(TARGETS hyprctl)
",
    ),
    (
        "Hyprland.git/hyprctl/main.c",
        "#include <utils.h>
const char made_for[] = UTILS;
int main(void) { return 0; }
",
    ),
];

/// With the real CMake, Ninja and compiler, which go on with what they find in a build directory.
#[test]
fn a_kept_build_directory_is_compiled_for_what_there_is_now() {
    // SAFETY: as above
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: the script builds as anyone but root");
        return;
    }
    for tool in ["cmake", "ninja", "cc", "pkg-config"] {
        if Command::new(tool).arg("--version").output().is_err() {
            eprintln!("skipped: no {tool} here");
            return;
        }
    }
    let t = Tree::new("build-compositor-again");
    fs::remove_file(t.dir.join("bin/cmake")).unwrap();
    let ran = |o: Output| assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    t.system(1);
    ran(t.build("stage1", Some("kept"), "v0.57.2"));
    t.made_for("stage1", "utils 1", "patches: 1");

    // an update of the system, and Hyprseat's still the same
    t.system(2);
    ran(t.build("stage2", Some("kept"), "v0.57.2"));
    t.made_for("stage2", "utils 2", "patches: 1");

    // one more patch for Aquamarine, and none for Hyprland; the stage before has been moved away
    fs::rename(t.dir.join("stage2"), t.dir.join("old")).unwrap();
    t.patch("aquamarine", "aquamarine", 2);
    ran(t.build("stage3", Some("kept"), "v0.57.2"));
    t.made_for("stage3", "utils 2", "patches: 2");
    fs::remove_dir_all(&t.dir).unwrap();
}
