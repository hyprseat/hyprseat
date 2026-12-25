//! What runs the tests that need more than a compiler: tests/e2e/vm/run.sh, in a virtual machine, and
//! tests/ui/test.sh, on two test cards. Here with stand-ins for the machine, SSH, the download and
//! the sessions: nothing is downloaded and no machine starts.

use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// SSH into the machine, whose home is $WORLD/home. It writes down what it is asked, and what is not
/// as it should be. EDITED: somebody changes a patch while the packages are installed. STUCK: that
/// never ends.
const SSH: &str = r#"
said() { echo "$*" >>"$WORLD/asked"; }
# as ssh reads one: up to a space unless in quotes, and % is the start of something
path() {
    local p=${1#*=}
    if [[ $p == \"*\" ]]; then p=${p//\"/}; else p=${p%% *}; fi
    [[ ${p//%%/} != *%* ]] || said "not a path: $p"
    echo "${p//%%/%}"
}
while [[ $1 == -* ]]; do
    case $1:$2 in
        -o:StrictHostKeyChecking=yes) strict=1 ;;
        -o:UserKnownHostsFile=*) known=$(path "$2") ;;
        -o:IdentityFile=*) key=$(path "$2") ;;
        -i:*) key=$2; [[ $2 != *%* ]] || said "not a path: $2" ;;
        -p:*) port=$2 ;;
    esac
    shift 2
done
shift
own=$(sed -n 's/^  ed25519_public: //p' "${known%/*}/seed/user-data")
[[ -n ${strict:-} && -n $own && $(<"$known") == "[127.0.0.1]:$port $own" ]] || said "whoever answers is the machine"
[[ -e $key ]] || said "no key: $key"
[[ ! /proc/self/fd/0 -ef $WORLD/typed ]] || said "it reads what is typed"
cd "$WORLD/home" || exit
said "$*"
case $* in
    true | *cloud-init* | 'test -d '*) ;;
    mkdir* | *sha256sum*) bash -c "$*" ;;
    *'provision.sh packages')
        [[ -z ${EDITED:-} ]] || echo another >"$WORLD/tree/patches/hyprland/1.patch"
        [[ -z ${STUCK:-} ]] || { echo $$ >"$WORLD/stuck"; exec sleep 600; }
        ;;
    *'compositor build'*) cat hyprseat/patches/*/*.patch >compositor.tar.zst ;;
    *provision.sh*) ;;
    *scripts/e2e.sh* | *tests/ui/test.sh*) echo "e2e: 1 passed, 0 failed, 0 skipped" ;;
    *journalctl* | *versions*) echo something ;;
    *) exit 1 ;;
esac
"#;

const SCP: &str = r#"
here() { case $1 in *@127.0.0.1:*) echo "$WORLD/home/${1#*:}" ;; *) echo "$1" ;; esac; }
echo "copied ${*: -2:1}" >>"$WORLD/asked"
exec cp "$(here "${@: -2:1}")" "$(here "${@: -1}")"
"#;

/// STUCK_DOWNLOAD: the image never comes.
const CURL: &str = r#"
case ${*: -1} in
    *.SHA256) echo "$(echo image | sha256sum | cut -d' ' -f1)  image" >"${@: -2:1}" ;;
    *.qcow2)
        [[ -z ${STUCK_DOWNLOAD:-} ]] || { echo $$ >"$WORLD/stuck"; exec sleep 600; }
        echo image >"${@: -2:1}"
        ;;
    *) echo something >"${@: -2:1}" ;;
esac
"#;

const GPG: &str = r#"
[[ "$*" != *--verify* ]] || printf '%s\n' "[GNUPG:] GOODSIG its key" \
    "[GNUPG:] VALIDSIG of its key 1B9A16984A4E8CB448712D2AE0B78BF4326C6F8F"
"#;

const SSH_KEYGEN: &str = r#"
echo "the private half" >"${@: -1}"
echo "ssh-ed25519 $(basename "${@: -1}") by run.sh" >"${@: -1}.pub"
"#;

struct World {
    dir: PathBuf,
}

impl World {
    fn new(name: &str) -> World {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("runners-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("bin")).unwrap();
        World {
            dir: fs::canonicalize(dir).unwrap(),
        }
    }

    /// A file at `path`, a script that may be run if it begins as one.
    fn write(&self, path: &str, text: &str) {
        let p = self.dir.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        if text.starts_with("#!") {
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.dir.join(path)).unwrap_or_default()
    }

    /// The script `path` of this tree, with `args`, in a process group of its own as a terminal's.
    fn script(&self, path: &str, args: &[&str]) -> Command {
        let mut c = Command::new("bash");
        c.arg(self.dir.join(path))
            .args(args)
            .env_clear()
            .env("PATH", format!("{}/bin:/usr/bin", self.dir.display()))
            .env("HOME", &self.dir)
            .env("WORLD", &self.dir)
            .stdin(fs::File::open(self.dir.join("typed")).unwrap())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        c
    }
}

const RUN: &str = "tree/tests/e2e/vm/run.sh";
/// Where the runs are: a name with all that a shell, a pattern or ssh may take for something else.
const VM_DIR: &str = "a [b] 50% c";

/// A tree with a run.sh, and what it finds around it; None as root, saying so.
fn machine(name: &str) -> Option<World> {
    // SAFETY: plain query.
    if unsafe { libc::getuid() } == 0 {
        println!("skipped: tests/e2e/vm/run.sh does not run as root");
        return None;
    }
    let w = World::new(name);
    let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let run = fs::read_to_string(tree.join("tests/e2e/vm/run.sh")).unwrap();
    // not every computer has one, and nothing opens it here
    let kvm = w.dir.join("kvm");
    w.write("kvm", "");
    w.write(RUN, &run.replace("/dev/kvm", kvm.to_str().unwrap()));
    w.write("tree/tests/e2e/test_daemon.py", "");
    w.write("tree/patches/aquamarine/1.patch", "one\n");
    w.write("tree/patches/hyprland/1.patch", "two\n");
    w.write("tree/scripts/build-compositor.sh", "how\n");
    for args in [&["init", "-q"][..], &["add", "-A"]] {
        let git = Command::new("git")
            .args(args)
            .current_dir(w.dir.join("tree"))
            .status();
        assert!(git.unwrap().success());
    }
    fs::create_dir_all(w.dir.join("home")).unwrap();
    w.write("typed", "a key\n");
    for (program, body) in [
        ("ssh", SSH),
        ("scp", SCP),
        ("curl", CURL),
        ("gpg", GPG),
        ("ssh-keygen", SSH_KEYGEN),
        ("python3", "echo 2222"),
        ("qemu-img", "echo disk >\"${@: -2:1}\""),
        (
            "qemu-system-x86_64",
            "echo $$ >\"$WORLD/machine\"; exec sleep 600",
        ),
    ] {
        w.write(&format!("bin/{program}"), &format!("#!/bin/bash\n{body}\n"));
    }
    Some(w)
}

impl World {
    fn run(&self, args: &[&str]) -> Command {
        let _ = fs::remove_dir_all(self.dir.join("home/hyprseat"));
        let mut c = self.script(RUN, args);
        c.env("HYPRSEAT_VM_DIR", self.dir.join(VM_DIR));
        c
    }

    /// What each run left, the oldest first: the names in its directory.
    fn left(&self) -> Vec<Vec<String>> {
        let names = |dir: &Path| -> Vec<String> {
            let mut all: Vec<String> = fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            all.sort();
            all
        };
        let runs = self.dir.join(VM_DIR).join("runs");
        let mut all = names(&runs);
        let made = |r: &String| fs::metadata(runs.join(r)).unwrap().modified().unwrap();
        // (by the second in its name, then at random)
        all.sort_by_key(|r| (r[..15].to_string(), made(r)));
        all.iter().map(|r| names(&runs.join(r))).collect()
    }

    /// Starts `c`, up to where it is stuck.
    fn stuck(&self, mut c: Command) -> Started {
        let _ = fs::remove_file(self.dir.join("stuck"));
        let child = c.stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        let child = Started(child.unwrap());
        wait_for("it to be stuck", || !self.read("stuck").is_empty());
        child
    }
}

/// What a test started, and all that is in its process group: gone with a test that fails.
struct Started(Child);

impl Started {
    fn group(&self) -> i32 {
        -(self.0.id() as i32)
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        if thread::panicking() {
            // SAFETY: to what these tests started.
            unsafe { libc::kill(self.group(), libc::SIGKILL) };
        }
    }
}

fn pid(text: String) -> i32 {
    text.trim().parse().unwrap()
}

fn signal(pid: i32, signal: i32) {
    // SAFETY: to what these tests started.
    assert_eq!(unsafe { libc::kill(pid, signal) }, 0);
}

/// Whether `pid` runs (one that ended may have nobody to wait for it).
fn runs(pid: i32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
}

fn wait_for(what: &str, mut yes: impl FnMut() -> bool) {
    let since = Instant::now();
    while !yes() {
        assert!(since.elapsed() < Duration::from_secs(20), "no {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
}

#[test]
fn a_run_is_of_the_tree_that_went_into_the_machine() {
    let Some(w) = machine("tree") else {
        return;
    };
    let test = "test_daemon.DaemonSeat.test_x";
    let o = w.run(&[test]).env("EDITED", "1").output().unwrap();
    assert!(o.status.success(), "{}{}", text(&o), w.read("asked"));
    assert!(text(&o).contains("**1 passed, 0 failed"), "{}", text(&o));
    let builds = || w.read("asked").matches("compositor build").count();
    assert_eq!(builds(), 1);
    // the patch that came meanwhile is another compositor's, and the first's is kept as its own
    assert!(w.run(&[test]).output().unwrap().status.success());
    assert_eq!(builds(), 2, "{}", w.read("asked"));
    w.write("tree/patches/hyprland/1.patch", "two\n");
    assert!(w.run(&[test]).output().unwrap().status.success());
    assert_eq!(builds(), 2, "{}", w.read("asked"));

    // the packages of a release instead
    let packages = "p-debug-p [1.0] 5%d";
    for p in ["", "-debug"] {
        let name = format!("{packages}/hyprseat-compositor{p}-1.0.0-1-x86_64.pkg.tar.zst");
        w.write(&name, "package\n");
    }
    let dir = w.dir.join(packages);
    let o = w
        .run(&["--packages", dir.to_str().unwrap(), test])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}{}", text(&o), w.read("asked"));
    let asked = w.read("asked");
    assert_eq!(asked.matches("x86_64.pkg.tar.zst").count(), 1, "{asked}");
    assert!(!asked.contains("compositor-debug"), "{asked}");

    // (what the stand-ins complain of)
    for wrong in [
        "whoever answers",
        "no key",
        "not a path",
        "reads what is typed",
    ] {
        assert!(!asked.contains(wrong), "{asked}");
    }
    assert_eq!(w.left(), [["logs"]; 4]);
}

#[test]
fn a_test_with_no_name_is_not_a_run() {
    let Some(w) = machine("names") else {
        return;
    };
    for args in [&[""][..], &["test_input", " "], &["ui/"]] {
        let o = w.run(args).output().unwrap();
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", text(&o));
    }
    assert_eq!(w.read("asked"), "");
    // all of the interface's, and one of them again
    let o = w.run(&["ui/test_seats", "ui"]).output().unwrap();
    assert!(o.status.success(), "{}", text(&o));
    let asked = w.read("asked");
    let ui: Vec<&str> = asked
        .lines()
        .filter(|l| l.contains("tests/ui/test.sh"))
        .collect();
    assert_eq!(ui.len(), 1, "{asked}");
    assert!(!ui[0].contains("test_seats"), "{ui:?}");
}

#[test]
fn a_run_that_was_killed_is_cleaned_up_after() {
    let Some(w) = machine("killed") else {
        return;
    };
    let stuck = || {
        let mut c = w.run(&["test_input"]);
        c.env("STUCK", "1");
        w.stuck(c)
    };
    let mut first = stuck();
    let (ssh, machine) = (pid(w.read("stuck")), pid(w.read("machine")));
    first.0.kill().unwrap();
    first.0.wait().unwrap();
    wait_for("end of the machine with its script", || !runs(machine));
    // (the real one ends with the machine)
    signal(ssh, libc::SIGKILL);
    wait_for("end of ssh", || !runs(ssh));
    assert!(w.left()[0].len() > 3, "{:?}", w.left());

    // the next one sees to it, and to nothing of a run that goes on
    let mut second = stuck();
    let left = w.left();
    assert_eq!(left[0], ["logs"]);
    assert!(left[1].len() > 3, "{left:?}");
    let o = w.run(&["test_input"]).output().unwrap();
    assert!(o.status.success(), "{}", text(&o));
    let now = w.left();
    assert_eq!(now[1], left[1]);
    assert_eq!(now[2], ["logs"]);

    // Ctrl-C, and again while it cleans up: which takes a moment
    w.write(
        "bin/rm",
        "#!/bin/bash\nsleep 0.5; exec /usr/bin/rm \"$@\"\n",
    );
    signal(second.group(), libc::SIGINT);
    thread::sleep(Duration::from_millis(250));
    signal(second.group(), libc::SIGINT);
    second.0.wait().unwrap();
    assert_eq!(w.left(), [["logs"]; 3]);
}

#[test]
fn a_run_that_ends_takes_its_download_with_it() {
    let Some(w) = machine("download") else {
        return;
    };
    let mut c = w.run(&["test_input"]);
    c.env("STUCK_DOWNLOAD", "1");
    let mut run = w.stuck(c);
    let curl = pid(w.read("stuck"));
    signal(run.0.id() as i32, libc::SIGTERM);
    run.0.wait().unwrap();
    wait_for("end of the download", || !runs(curl));
    assert_eq!(w.left(), [["logs"]]);
}

/// tests/ui/test.sh with `files` test files, and a session that says when it starts and ends.
fn interface(name: &str, files: usize, session: &str) -> World {
    let w = World::new(name);
    let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let test = fs::read_to_string(tree.join("tests/ui/test.sh")).unwrap();
    w.write("ui/test.sh", &test);
    w.write(
        "ui/shot.sh",
        &format!("#!/bin/bash\necho \"start ${{1##*/}}\" >>\"$WORLD/ran\"\n{session}\necho \"end ${{1##*/}}\" >>\"$WORLD/ran\"\n"),
    );
    for i in 0..files {
        w.write(&format!("ui/test_{i}.py"), "");
    }
    w.write("typed", "");
    w
}

#[test]
fn each_file_of_the_interfaces_tests_runs_once() {
    // of different lengths, for the two cards to be free at any time
    let w = interface("files", 9, "sleep 0.00$((RANDOM % 10))");
    for round in 0..60 {
        let _ = fs::remove_file(w.dir.join("ran"));
        let mut c = w.script("ui/test.sh", &[]);
        c.env("HYPRSEAT_UI_OUT", w.dir.join(format!("out{round}")));
        c.stdout(Stdio::null()).stderr(Stdio::null());
        let mut run = Started(c.spawn().unwrap());
        let mut ended = None;
        wait_for("end of the round", || {
            ended = run.0.try_wait().unwrap();
            ended.is_some()
        });
        let ran = w.read("ran");
        assert!(ended.unwrap().success(), "round {round}: {ran}");
        let mut ends: Vec<&str> = ran.lines().filter(|l| l.starts_with("end ")).collect();
        ends.sort();
        let all: Vec<String> = (0..9).map(|i| format!("end test_{i}")).collect();
        assert_eq!(ends, all, "round {round}");
    }
}

#[test]
fn interrupted_the_interfaces_tests_leave_nothing_running() {
    let w = interface("interrupted", 6, "sleep 1");
    let mut c = w.script("ui/test.sh", &[]);
    c.env("HYPRSEAT_UI_OUT", w.dir.join("out"));
    c.stdout(Stdio::null());
    let mut run = Started(c.spawn().unwrap());
    let started = || w.read("ran").matches("start").count();
    wait_for("two files at a time", || started() == 2);
    signal(run.group(), libc::SIGINT);
    // the prompt is back once the two cards are free: what ran has ended, and nothing else starts
    let code = run.0.wait().unwrap().code();
    let ran = w.read("ran");
    assert_eq!(ran.matches("end").count(), 2, "{ran}");
    let mut said = String::new();
    let mut err = run.0.stderr.take().unwrap();
    err.read_to_string(&mut said).unwrap();
    assert!(code == Some(130) && said.contains("interrupted"), "{said}");
    thread::sleep(Duration::from_millis(500));
    assert_eq!(started(), 2);
}
