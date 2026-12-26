//! Starting a project from scratch.

use std::path::Path;

const FILES: [(&str, &str); 4] = [
    ("main.cpp", include_str!("../templates/main.cpp")),
    ("board.json", include_str!("../templates/board.json")),
    (
        "daisybench.json",
        include_str!("../templates/daisybench.json"),
    ),
    ("Makefile", include_str!("../templates/Makefile")),
];

/// Fills a folder with a small working project: a volume knob. Nothing that is
/// already there gets replaced.
pub fn create(folder: &Path) -> Result<(), String> {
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
    for (file, contents) in FILES {
        let contents = contents
            .replace("\r\n", "\n")
            .replace("\"PROJECT_NAME\"", &title)
            .replace("PROJECT_TARGET", &target);
        let path = folder.join(file);
        std::fs::write(&path, contents)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use audio_loopback::{Suite, load_board};
    use mcu_runtime::{Project, Toolchain};

    use super::*;

    #[test]
    fn a_new_project_works_right_away() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("My \"first\" synth".replace('"', "'"));
        create(&folder).unwrap();
        let project = Project::open(&folder).unwrap();
        let board = load_board(&project, None).unwrap();
        assert_eq!(board.board().board().name, "My 'first' synth");
        assert_eq!(board.report().violations, []);
        let makefile = std::fs::read_to_string(folder.join("Makefile")).unwrap();
        assert!(makefile.contains("TARGET = My__first__synth"), "{makefile}");

        let build = Toolchain::find().unwrap().build(&project).unwrap();
        assert_eq!(build.warnings, []);
        for test in Suite::default().all_tests(&board) {
            let outcome = test.run(build.dll(), &board, project.directory()).unwrap();
            assert!(outcome.passed(), "{}: {:?}", outcome.name, outcome.failures);
        }
    }

    #[test]
    fn nothing_is_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("main.cpp"), "mine").unwrap();
        let error = create(dir.path()).unwrap_err();
        assert!(error.contains("already contains main.cpp"), "{error}");
        assert!(!dir.path().join("board.json").exists());
    }
}
