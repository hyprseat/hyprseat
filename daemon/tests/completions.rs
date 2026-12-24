//! Every command of hyprseat(1), and each of its options, is in its completions (bash, zsh, fish) and
//! its man page; and the shells complete the names the service gives, whatever is in them.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The help table: `    ("name", "usage", "what"),`
fn help() -> Vec<(String, String)> {
    let src = fs::read_to_string(root().join("daemon/src/bin/hyprseat.rs")).unwrap();
    src.lines()
        .filter_map(|l| l.trim().strip_prefix("(\""))
        .filter_map(|l| l.split_once("\", \""))
        .filter_map(|(name, l)| Some((name.to_string(), l.split_once("\", \"")?.0.to_string())))
        .filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
        .collect()
}

/// The options in a usage.
fn options(usage: &str) -> BTreeSet<String> {
    usage
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|w| w.starts_with("--"))
        .map(String::from)
        .collect()
}

#[test]
fn every_command_is_completed_and_documented() {
    let help = help();
    assert!(help.len() > 25, "{help:?}");
    for f in [
        "packaging/completions/hyprseat.bash",
        "packaging/completions/_hyprseat",
        "packaging/completions/hyprseat.fish",
        "packaging/man/hyprseat.1",
    ] {
        // (roff writes a hyphen `\-`, and its fonts `\fB`)
        let mut text = fs::read_to_string(root().join(f)).unwrap();
        for (roff, plain) in [
            ("\\-", "-"),
            ("\\fB", " "),
            ("\\fI", " "),
            ("\\fR", " "),
            ("\\fP", " "),
        ] {
            text = text.replace(roff, plain);
        }
        let words: BTreeSet<&str> = text
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .collect();
        let missing: Vec<&String> = help
            .iter()
            .map(|(n, _)| n)
            .filter(|c| !words.contains(c.as_str()))
            .collect();
        assert!(missing.is_empty(), "{f} lacks {missing:?}");
        if f.ends_with(".1") {
            let options: BTreeSet<String> = help.iter().flat_map(|(_, u)| options(u)).collect();
            let missing: Vec<_> = (options.iter())
                .filter(|o| !words.contains(o.as_str()))
                .collect();
            assert!(missing.is_empty(), "{f} lacks {missing:?}");
        }
    }
}

/// `hyprseat`, for the completions to ask.
const SERVICE: &str = r#"#!/bin/sh
case $1 in
status) printf 'tv\trunning\tDP-1\tuser luca\t-\n' ;;
outputs) printf 'DP-1\tcard1\ton\n' ;;
devices)
    printf '3-7:1532:0098\tremovable\tselectable\tpointer\t\tMouse\t\n'
    printf 'bt:a4:c1:38:00:11:22\toff\tselectable\tkeyboard\t\tKeys\t\n'
    printf '1-1:046d:c31c\tfixed\t-\tkeyboard\t\tLast\t\n' ;;
setups) printf "* Movie night\tmanual\n  Anna's: work\tlogin\n" ;;
esac
"#;

/// Each reads commands from its standard input, their words apart by `|`, and writes a line with what
/// could take the place of the last one, apart by tabs. The first argument is the completion.
const BASH: &str = r#"
. /usr/share/bash-completion/bash_completion
. "$1"
compopt() { :; }
while IFS= read -r line; do
    COMP_WORDS=() COMP_LINE=${line//|/ }
    # as readline has them: a colon ends a word, and is one
    while IFS= read -r w; do
        while [[ $w == *:* ]]; do
            [[ -z ${w%%:*} ]] || COMP_WORDS+=("${w%%:*}")
            COMP_WORDS+=(:) w=${w#*:}
        done
        COMP_WORDS+=("$w")
    done <<<"${line//|/$'\n'}"
    COMP_CWORD=$((${#COMP_WORDS[@]} - 1)) COMP_POINT=${#COMP_LINE} COMPREPLY=()
    _hyprseat hyprseat
    (IFS=$'\t'; echo "${COMPREPLY[*]}")
done
"#;
const ZSH: &str = r#"
offer() { all+=("$@") }
compadd() { [[ $1 != -- ]] || shift; offer "$@" }
_values() { shift; offer "$@" }
_users() { offer USERS }
_files() { offer FILES }
_describe() { local it; for it in "${(@P)2}"; do it=${it//\\:/$'\1'}; offer "${${it%%:*}//$'\1'/:}"; done }
_alternative() { local it; for it in "$@"; do it=${it#*:*:}; if [[ $it == \(* ]]; then offer ${=it[2,-2]}; else $it; fi; done }
while IFS= read -r line; do
    words=("${(@s:|:)line}") all=(); CURRENT=$#words
    source "$1"
    print -r -- "${(pj:\t:)all}"
done
"#;
const FISH: &str = r#"
source $argv[1]
while read -l line
    echo (complete -C (string replace -a '|' ' ' -- $line) | string replace -r '\t.*' '' | string join \t)
end
"#;

/// What a shell completes each of the commands with; None where the shell is not installed.
fn completed(shell: &str, asked: &[String]) -> Option<BTreeMap<String, Vec<String>>> {
    let (driver, file, args): (_, _, &[&str]) = match shell {
        "bash" => (BASH, "hyprseat.bash", &["--norc", "--noprofile"]),
        "zsh" => (ZSH, "_hyprseat", &["-f"]),
        "fish" => (FISH, "hyprseat.fish", &["--no-config"]),
        _ => unreachable!(),
    };
    let here = |f: &str| Path::new("/usr/bin").join(f).exists();
    if !here(shell) || !here("awk") {
        eprintln!("skipped: no {shell} here");
        return None;
    }
    if shell == "bash" && !Path::new("/usr/share/bash-completion/bash_completion").exists() {
        eprintln!("skipped: no bash-completion here");
        return None;
    }
    let dir =
        std::env::temp_dir().join(format!("hyprseat-complete-{shell}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("bin")).unwrap();
    fs::create_dir_all(dir.join("home")).unwrap();
    let service = dir.join("bin/hyprseat");
    fs::write(&service, SERVICE).unwrap();
    fs::set_permissions(&service, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(dir.join("driver"), driver).unwrap();
    let mut p = Command::new(Path::new("/usr/bin").join(shell))
        .args(args)
        .arg(dir.join("driver"))
        .arg(fs::canonicalize(root().join("packaging/completions").join(file)).unwrap())
        .env("PATH", format!("{}:/usr/bin", dir.join("bin").display()))
        .env("HOME", dir.join("home"))
        .env("XDG_CONFIG_HOME", dir.join("home"))
        .env("XDG_DATA_HOME", dir.join("home"))
        .current_dir(dir.join("home"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut to = p.stdin.take().unwrap();
    let lines: String = asked.iter().map(|a| format!("{a}\n")).collect();
    let writer = std::thread::spawn(move || to.write_all(lines.as_bytes()).unwrap());
    let out = p.wait_with_output().unwrap();
    writer.join().unwrap();
    fs::remove_dir_all(&dir).unwrap();
    let said = String::from_utf8(out.stdout).unwrap();
    let said: Vec<&str> = said.lines().collect();
    assert_eq!(said.len(), asked.len(), "{shell}: {said:?}");
    let answers = (asked.iter().cloned()).zip(said.iter().map(|l| {
        let all = l.split('\t').filter(|w| !w.is_empty());
        all.map(String::from).collect()
    }));
    Some(answers.collect())
}

/// The ways to call a command: what comes before its first option, with something in each place, and
/// the options.
fn calls(help: &[(String, String)]) -> Vec<(Vec<String>, BTreeSet<String>)> {
    let mut calls = Vec::new();
    for (name, usage) in help {
        for usage in usage.split(&format!(" | {name} ")) {
            let mut before = vec!["hyprseat".to_string(), name.clone()];
            let usage = usage.strip_prefix(name.as_str()).unwrap_or(usage);
            for w in usage.split_whitespace() {
                let w = w.trim_matches(|c| "[]".contains(c));
                match w.split(['|', '[']).next().unwrap() {
                    o if o.starts_with("--") => break,
                    "<seat>" => before.push("tv".into()),
                    "<output>" => before.push("DP-1".into()),
                    "<claim>" => before.push("3-7:1532:0098".into()),
                    "" => {}
                    other => before.push(other.trim_matches(|c| "<>".contains(c)).into()),
                }
            }
            calls.push((before, options(usage)));
        }
    }
    calls
}

#[test]
fn every_shell_completes_the_options_and_the_names() {
    let calls = calls(&help());
    assert!(calls.len() > 30, "{calls:?}");
    // an option is offered after some of the words before it (not always all: `keyboard tv --forget`)
    let at = |before: &[String]| -> Vec<String> {
        (2..=before.len())
            .map(|n| format!("{}|--", before[..n].join("|")))
            .collect()
    };
    let names = [
        "hyprseat|assign|",
        "hyprseat|assign|3-7:15",
        "hyprseat|assign|bt:a4:",
        "hyprseat|setup|apply|",
        "hyprseat|setup|edit|Mov",
        "hyprseat|share|3-7:1532:0098|",
        "hyprseat|start|den|--device|3-7",
        "hyprseat|stop|",
    ];
    let mut asked: Vec<String> = calls.iter().flat_map(|(b, _)| at(b)).collect();
    asked.extend(names.map(String::from));
    asked.sort();
    asked.dedup();
    for shell in ["bash", "zsh", "fish"] {
        let Some(said) = completed(shell, &asked) else {
            continue;
        };
        for (before, options) in &calls {
            let offered: BTreeSet<String> = at(before)
                .iter()
                .flat_map(|a| said[a].clone())
                .filter(|o| o.starts_with("--"))
                .collect();
            let missing: Vec<_> = options.difference(&offered).collect();
            assert!(missing.is_empty(), "{shell}: {before:?} lacks {missing:?}");
        }
        // and none that a command does not have
        let mut has: BTreeMap<&String, BTreeSet<&String>> = BTreeMap::new();
        for (before, options) in &calls {
            has.entry(&before[1]).or_default().extend(options);
        }
        for (asked, offered) in &said {
            let command = asked.split('|').nth(1).unwrap().to_string();
            for o in offered.iter().filter(|o| o.starts_with("--")) {
                assert!(has[&command].contains(o), "{shell}: {asked} offers {o}");
            }
        }
        // (bash puts in what is missing after the last colon typed, zsh is given all to choose from)
        let whole = |asked: &str| -> Vec<String> {
            let typed = asked.rsplit('|').next().unwrap();
            let kept = match shell {
                "bash" => typed.rfind(':').map_or("", |i| &typed[..=i]),
                _ => "",
            };
            let mut all: Vec<String> = (said[asked].iter())
                .map(|w| format!("{kept}{w}"))
                .filter(|w| w.starts_with(typed) && !w.starts_with("--"))
                .collect();
            all.sort();
            all
        };
        let (usb, bt) = ("3-7:1532:0098", "bt:a4:c1:38:00:11:22");
        for (i, expected) in [
            vec!["3-7", usb, bt],
            vec![usb],
            vec![bt],
            vec!["Anna's: work", "Movie night"],
            vec!["Movie night"],
            vec!["seat0", "seat0:ro", "tv", "tv:ro"],
            vec!["3-7", usb],
            vec!["tv"],
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(whole(names[i]), *expected, "{shell}: {}", names[i]);
        }
    }
}
