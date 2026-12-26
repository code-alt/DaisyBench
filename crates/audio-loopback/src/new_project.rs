//! Starting a project from scratch.

use std::path::Path;

const FILES: [(&str, &str); 5] = [
    ("main.cpp", include_str!("../templates/main.cpp")),
    ("board.json", include_str!("../templates/board.json")),
    (
        "daisybench.json",
        include_str!("../templates/daisybench.json"),
    ),
    ("tests.json", include_str!("../templates/tests.json")),
    ("Makefile", include_str!("../templates/Makefile")),
];

/// Instructions for AI coding tools. Most read `AGENTS.md`; Claude Code can be
/// sent there. A folder may already have its own.
const GUIDES: [(&str, &str); 2] = [
    ("AGENTS.md", include_str!("../templates/AGENTS.md")),
    ("CLAUDE.md", "@AGENTS.md\n"),
];

/// Fills a folder with a small working project: a volume knob. Nothing that is
/// already there gets replaced. Returns the names of the new files.
pub fn new_project(folder: &Path) -> Result<Vec<&'static str>, String> {
    let name = folder.file_name().map_or_else(
        || "firmware".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    std::fs::create_dir_all(folder)
        .map_err(|e| format!("cannot create {}: {e}", folder.display()))?;
    if let Some((taken, _)) = FILES.iter().find(|(file, _)| folder.join(file).exists()) {
        return Err(format!("{} already contains {taken}", folder.display()));
    }
    // GNU make cannot cope with spaces in names.
    let target: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let title = serde_json::to_string(&name).expect("text can be written as JSON");
    let home = mcu_runtime::home().map(|h| h.display().to_string());
    let guides = GUIDES
        .iter()
        .filter(|(file, _)| home.is_some() && !folder.join(file).exists());
    let home = home.as_deref().unwrap_or_default();
    let mut created = Vec::new();
    for (file, contents) in FILES.iter().chain(guides) {
        let contents = contents
            .replace("\r\n", "\n")
            .replace("\"PROJECT_NAME\"", &title)
            .replace("PROJECT_TARGET", &target)
            .replace("DAISYBENCH_HOME", home);
        let path = folder.join(file);
        std::fs::write(&path, contents)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        created.push(*file);
    }
    Ok(created)
}

#[cfg(test)]
mod tests {
    use mcu_runtime::{Project, Toolchain};

    use super::*;
    use crate::{Suite, load_board};

    #[test]
    fn a_new_project_works_right_away() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("My \"first\" synth".replace('"', "'"));
        let files = new_project(&folder).unwrap();
        assert_eq!(files.len(), 7, "{files:?}");
        let project = Project::open(&folder).unwrap();
        let board = load_board(&project, None).unwrap();
        assert_eq!(board.board().board().name, "My 'first' synth");
        assert_eq!(board.report().violations, []);
        let makefile = std::fs::read_to_string(folder.join("Makefile")).unwrap();
        assert!(makefile.contains("TARGET = My__first__synth"), "{makefile}");

        let build = Toolchain::find().unwrap().build(&project).unwrap();
        assert_eq!(build.warnings, []);
        let suite = Suite::load(&project).unwrap();
        assert!(!suite.tests.is_empty());
        for test in suite.all_tests(&board) {
            let outcome = test.run(build.dll(), &board, project.directory()).unwrap();
            assert!(outcome.passed(), "{}: {:?}", outcome.name, outcome.failures);
        }

        // An AI tool that opens the project has to find the full guide.
        let guide = std::fs::read_to_string(folder.join("AGENTS.md")).unwrap();
        let home = mcu_runtime::home().unwrap();
        let path = home.join("AGENTS.md");
        assert!(guide.contains(&path.display().to_string()), "{guide}");
        assert!(path.is_file());
        assert!(!guide.contains("DAISYBENCH_HOME"), "{guide}");
    }

    #[test]
    fn instructions_that_are_there_already_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("AGENTS.md"), "mine").unwrap();
        let files = new_project(dir.path()).unwrap();
        assert!(!files.contains(&"AGENTS.md"), "{files:?}");
        let guide = std::fs::read_to_string(dir.path().join("AGENTS.md")).unwrap();
        assert_eq!(guide, "mine");
    }

    #[test]
    fn nothing_is_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("main.cpp"), "mine").unwrap();
        let error = new_project(dir.path()).unwrap_err();
        assert!(error.contains("already contains main.cpp"), "{error}");
        assert!(!dir.path().join("board.json").exists());
    }
}
