//! Every command of hyprseat(1) is in its completions (bash, zsh, fish) and its man page.

use std::fs;
use std::path::Path;

fn commands() -> Vec<String> {
    let src = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/bin/hyprseat.rs"))
        .unwrap();
    // the help table: `    ("name", "usage", "what"),`
    src.lines()
        .filter_map(|l| l.trim().strip_prefix("(\""))
        .filter_map(|l| l.split_once('"').map(|(n, _)| n.to_string()))
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
        .collect()
}

#[test]
fn every_command_is_completed_and_documented() {
    let cmds = commands();
    assert!(cmds.len() > 25, "{cmds:?}");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for f in [
        "packaging/completions/hyprseat.bash",
        "packaging/completions/_hyprseat",
        "packaging/completions/hyprseat.fish",
        "packaging/man/hyprseat.1",
    ] {
        // (roff writes a hyphen `\-`)
        let text = fs::read_to_string(root.join(f))
            .unwrap()
            .replace("\\-", "-");
        let words: std::collections::BTreeSet<&str> = text
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .collect();
        let missing: Vec<&String> = cmds
            .iter()
            .filter(|c| !words.contains(c.as_str()))
            .collect();
        assert!(missing.is_empty(), "{f} lacks {missing:?}");
    }
}
