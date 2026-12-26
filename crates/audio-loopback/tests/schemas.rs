//! The committed schemas are what editors and AI tools use. AGENTS.md tells how
//! to write them again.

use std::path::Path;

use audio_loopback::Suite;
use board_core::Board;
use mcu_runtime::ProjectConfig;

fn repo_file(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    text.replace("\r\n", "\n")
}

#[test]
fn committed_schemas_are_current() {
    assert_eq!(
        repo_file("schemas/tests.schema.json"),
        Suite::json_schema(),
        "tests.schema.json"
    );
    assert_eq!(
        repo_file("schemas/daisybench.schema.json"),
        ProjectConfig::json_schema(),
        "daisybench.schema.json"
    );
}

#[test]
fn files_may_name_their_schema() {
    let suite: Suite = serde_json::from_str(r#"{"$schema": "a.json"}"#).unwrap();
    assert_eq!(suite.schema.as_deref(), Some("a.json"));
    assert!(suite.baseline);
    let config: ProjectConfig = serde_json::from_str(r#"{"$schema": "a.json"}"#).unwrap();
    assert_eq!(config.schema.as_deref(), Some("a.json"));
}

/// The guide for AI tools must not send them to files that are not there.
#[test]
fn everything_in_the_guide_exists() {
    let guide = repo_file("AGENTS.md");
    assert_eq!(repo_file("CLAUDE.md").trim(), "@AGENTS.md");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = 0;
    for word in guide.split('`').skip(1).step_by(2) {
        let is_path = !word.contains([' ', '<', '\n'])
            && ["crates\\", "firmware\\", "boards\\", "schemas\\"]
                .iter()
                .any(|folder| word.starts_with(folder));
        if is_path {
            assert!(root.join(word).exists(), "{word} does not exist");
            found += 1;
        }
    }
    assert!(found >= 8, "only {found} paths found");
}

/// The example in the README of board-core is the first thing to copy.
#[test]
fn the_documented_board_loads() {
    let readme = repo_file("crates/board-core/README.md");
    let example = readme.split("```json\n").nth(1).unwrap();
    Board::from_json(example.split("```").next().unwrap()).unwrap();
}
