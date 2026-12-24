//! What is written about the service: every operation of the API is in the table the site sends
//! client writers to, every option in the man page and on the site, the man pages name no page that
//! is not there, and the security pages say how far along this version is.

use hyprseatd::api::Request;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(f: &str) -> String {
    fs::read_to_string(root().join(f)).unwrap()
}

/// The words between backticks.
fn quoted(text: &str) -> BTreeSet<&str> {
    text.split('`').skip(1).step_by(2).collect()
}

#[test]
fn every_op_of_the_api_is_in_its_table_with_who_may_call_it() {
    // serde names them all when it meets one it does not know
    let unknown = serde_json::from_str::<Request>(r#"{"v":1,"op":"no-such-op"}"#)
        .unwrap_err()
        .to_string();
    let ops = quoted(unknown.split_once("expected one of").expect(&unknown).1);
    assert!(ops.contains("hello") && ops.len() > 30, "{unknown}");

    let doc = read("docs/design/hyprseatd.md");
    let table = doc.split_once("\n| op | from | does |\n").unwrap().1;
    let mut listed = BTreeSet::new();
    for row in table
        .lines()
        .skip(1) // the line under the header
        .take_while(|l| l.starts_with('|'))
    {
        let cells: Vec<&str> = row
            .trim_matches('|')
            .split(" | ")
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .collect();
        assert_eq!(cells.len(), 3, "the op, who, and what it does: {row}");
        for op in quoted(cells[0]) {
            assert!(listed.insert(op), "{op}: twice");
        }
    }
    assert_eq!(
        listed, ops,
        "docs/design/hyprseatd.md, and daemon/src/api.rs"
    );
}

#[test]
fn every_option_of_the_service_is_documented() {
    // those its command line is matched against: `"--socket" => ...`
    let src = read("daemon/src/bin/hyprseatd.rs");
    let options: BTreeSet<&str> = src
        .split('"')
        .filter(|s| {
            s.strip_prefix("--").is_some_and(|o| {
                !o.is_empty() && o.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
            })
        })
        .collect();
    assert!(
        options.contains("--socket") && options.len() > 20,
        "{options:?}"
    );
    for f in [
        "packaging/man/hyprseatd.8",
        "site/src/content/docs/reference/service.md",
        "site/src/content/docs/it/reference/service.md",
    ] {
        // (roff writes a hyphen `\-`)
        let text = read(f).replace("\\-", "-");
        let words: BTreeSet<&str> = text
            .split(|c: char| !(c.is_ascii_lowercase() || c == '-'))
            .collect();
        let missing: Vec<_> = options.difference(&words).collect();
        assert!(missing.is_empty(), "{f} lacks {missing:?}");
    }
}

/// As scripts/release.sh asks of them, which stops there: a release is no time to find out.
#[test]
fn the_security_pages_say_how_far_along_this_version_is() {
    let version = env!("CARGO_PKG_VERSION");
    let stage = ["alpha", "beta"]
        .into_iter()
        .find(|s| version.contains(&format!("-{s}")));
    for page in [
        "SECURITY.md",
        "site/src/content/docs/help/security.md",
        "site/src/content/docs/it/help/security.md",
    ] {
        let said: BTreeSet<String> = read(page)
            .split(|c: char| !c.is_alphanumeric())
            .map(str::to_lowercase)
            .filter(|w| w == "alpha" || w == "beta")
            .collect();
        assert!(
            said.iter().map(String::as_str).eq(stage),
            "{page} says {said:?}, and this is {version}"
        );
    }
}

#[test]
fn the_man_pages_name_only_pages_there_are() {
    for f in ["hyprseat.1", "hyprseatd.8"] {
        let text = read(&format!("packaging/man/{f}")).replace("\\-", "-");
        let words: Vec<&str> = text.split_whitespace().collect();
        // `hyprseat (1)`: a page of ours
        for w in words.windows(2) {
            let section = w[1].strip_prefix('(').and_then(|s| s.chars().next());
            let (true, Some(n @ '1'..='8')) = (w[0].starts_with("hyprseat"), section) else {
                continue;
            };
            let page = format!("packaging/man/{}.{n}", w[0]);
            assert!(root().join(&page).exists(), "{f} names {page}");
        }
    }
}
