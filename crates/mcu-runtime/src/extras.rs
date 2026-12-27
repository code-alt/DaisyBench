//! Finds out whether a project uses the parts of the Daisy libraries that are only there
//! on request.
//!
//! With Electrosmith's Makefile, one asks for them with a line in the project's own. Here
//! the code is enough, so that a reverb works like an oscillator. DaisySP's LGPL part is
//! not simply always there because it takes names such as `Mode` and `Line`, which many
//! programs have for something of their own.

use std::ops::ControlFlow;

use crate::project::Project;

/// The classes in DaisySP-LGPL.
const LGPL_CLASSES: [&str; 19] = [
    "ATone",
    "Allpass",
    "Balance",
    "Biquad",
    "Bitcrush",
    "BlOsc",
    "Comb",
    "Compressor",
    "Fold",
    "Jitter",
    "Line",
    "Mode",
    "MoogLadder",
    "NlFilt",
    "Pluck",
    "PolyPluck",
    "Port",
    "ReverbSc",
    "Tone",
];
const LGPL_HEADER: &str = "daisysp-lgpl.h";
const LGPL_OPTION: &str = "USE_DAISYSP_LGPL";

/// What only programs with an SD card use.
const FATFS_NAMES: [&str; 9] = [
    "FatFSInterface",
    "FileReader",
    "FileTable",
    "WavPlayer",
    "WavWriter",
    "WaveTableLoader",
    "f_mount",
    "f_open",
    "f_opendir",
];

/// The optional parts that a project needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Extras {
    /// The effects and filters of DaisySP that are under the LGPL, such as `ReverbSc`.
    pub lgpl: bool,
    /// FatFs, for files on an SD card.
    pub fatfs: bool,
}

impl Extras {
    /// Looks through the project's code. What its Makefile says about the LGPL part
    /// counts more.
    pub fn of(project: &Project) -> Self {
        let mut files = project.watched_files();
        files.retain(|path| path.extension().is_none_or(|e| e != "json"));
        let read = |path| std::fs::read(path).unwrap_or_default();
        let texts: Vec<_> = files.iter().map(read).collect();
        let texts: Vec<_> = texts.iter().map(|t| String::from_utf8_lossy(t)).collect();
        let code: Vec<_> = texts.iter().map(|text| tokens(text)).collect();

        let defines = &project.config().defines;
        let is_defined = defines
            .iter()
            .any(|d| d.split('=').next() == Some(LGPL_OPTION));
        let includes_all = texts.iter().flat_map(|t| t.lines()).any(|line| {
            let line = line.trim_start();
            line.starts_with('#') && line.contains("include") && line.contains(LGPL_HEADER)
        });
        let is_used = || LGPL_CLASSES.iter().any(|name| uses(&code, name));
        let chosen = project.makefile().and_then(|text| option_in(&text));
        Self {
            lgpl: chosen.unwrap_or_else(|| is_defined || includes_all || is_used()),
            fatfs: code.iter().flatten().any(|t| FATFS_NAMES.contains(t)),
        }
    }

    /// The define that switches the LGPL part on, unless the project has it already.
    pub(crate) fn define(self, project: &Project) -> Option<&'static str> {
        let defines = &project.config().defines;
        let is_defined = defines.iter().any(|d| d.starts_with(LGPL_OPTION));
        (self.lgpl && !is_defined).then_some(LGPL_OPTION)
    }
}

/// What a Makefile sets `USE_DAISYSP_LGPL` to.
fn option_in(makefile: &str) -> Option<bool> {
    let mut values = makefile.lines().filter_map(|line| {
        let rest = line.trim_start().strip_prefix(LGPL_OPTION)?.trim_start();
        let value = rest.trim_start_matches([':', '?']).strip_prefix('=')?;
        Some(value.split('#').next().unwrap_or_default().trim() == "1")
    });
    values.next_back()
}

/// Whether a class of DaisySP-LGPL is used by its name, which something in the project
/// could also have.
fn uses(code: &[Vec<&str>], name: &str) -> bool {
    let mut is_used = false;
    let look = |(at, tokens): (usize, &Vec<&str>)| {
        let before = |distance| at.checked_sub(distance).map_or("", |i| tokens[i]);
        let after = tokens.get(at + 1).copied().unwrap_or_default();
        match (before(2), before(1)) {
            ("daisysp", "::") => return ControlFlow::Break(true),
            // A member, or from another namespace.
            (_, "::" | ".") | ("-", ">") => return ControlFlow::Continue(()),
            _ => {}
        }
        if declares(before(1), after) {
            return ControlFlow::Break(false);
        }
        is_used |= is_word(after)
            || ["&", "*", ">", "::"].contains(&after)
            || (before(1), after) == ("<", ",");
        ControlFlow::Continue(())
    };
    let mut places = code.iter().flat_map(|tokens| {
        let places = tokens.iter().enumerate();
        let places = places.filter(|(_, token)| **token == name);
        places.map(move |(at, _)| (at, tokens))
    });
    match places.try_for_each(look) {
        ControlFlow::Break(result) => result,
        ControlFlow::Continue(()) => is_used,
    }
}

/// Whether a name between these two is one that the project gives to something:
/// `class Tone`, `float Tone(float x)`, `int* Line = 0`.
fn declares(before: &str, after: &str) -> bool {
    const INTRODUCE: [&str; 9] = [
        "class",
        "concept",
        "define",
        "enum",
        "namespace",
        "struct",
        "typename",
        "union",
        "using",
    ];
    const PRECEDE_TYPES: [&str; 21] = [
        "case",
        "const",
        "constexpr",
        "constinit",
        "do",
        "else",
        "extern",
        "friend",
        "inline",
        "mutable",
        "new",
        "operator",
        "register",
        "return",
        "sizeof",
        "static",
        "thread_local",
        "throw",
        "typedef",
        "virtual",
        "volatile",
    ];
    if INTRODUCE.contains(&before) {
        return true;
    }
    if is_word(before) {
        // Macros are in capitals, such as DSY_SDRAM_BSS.
        return before.contains(|c: char| c.is_ascii_lowercase())
            && !PRECEDE_TYPES.contains(&before);
    }
    ["*", "&", ">"].contains(&before) && ["(", ";", "=", "[", "{"].contains(&after)
}

fn is_word(token: &str) -> bool {
    token.starts_with(|c: char| c.is_alphabetic() || c == '_')
}

/// Splits C++ into names, numbers and signs, without comments and texts.
fn tokens(code: &str) -> Vec<&str> {
    let in_name = |c: char| c.is_alphanumeric() || c == '_';
    let mut found = Vec::new();
    let mut rest = code;
    while let Some(first) = rest.chars().next() {
        let length = if first.is_whitespace() {
            first.len_utf8()
        } else if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if let Some(comment) = rest.strip_prefix("/*") {
            comment.find("*/").map_or(rest.len(), |end| end + 4)
        } else if first == '"' || first == '\'' {
            quoted(rest, first)
        } else {
            let length = if first.is_ascii_digit() {
                // With the marks in 48'000.
                rest.find(|c| !in_name(c) && c != '\'' && c != '.')
            } else if in_name(first) {
                rest.find(|c| !in_name(c))
            } else if rest.starts_with("::") {
                Some(2)
            } else {
                Some(first.len_utf8())
            };
            let length = length.unwrap_or(rest.len());
            found.push(&rest[..length]);
            length
        };
        rest = &rest[length..];
    }
    found
}

/// The length of a text with its quotes. It ends with the line at the latest.
fn quoted(code: &str, quote: char) -> usize {
    let mut is_escaped = false;
    for (at, c) in code.char_indices().skip(1) {
        if c == quote && !is_escaped {
            return at + 1;
        }
        if c == '\n' && !is_escaped {
            return at;
        }
        is_escaped = c == '\\' && !is_escaped;
    }
    code.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extras(files: &[(&str, &str)]) -> Extras {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            std::fs::write(dir.path().join(name), text).unwrap();
        }
        Extras::of(&Project::open(dir.path()).unwrap())
    }

    fn uses_lgpl(code: &str) -> bool {
        extras(&[("main.cpp", code)]).lgpl
    }

    #[test]
    fn the_list_of_classes_is_complete() {
        let home = crate::home().unwrap();
        let folder = home.join("firmware/third_party/DaisySP/DaisySP-LGPL/Source");
        let mut classes = Vec::new();
        for folder in std::fs::read_dir(folder).unwrap().flatten() {
            let headers = std::fs::read_dir(folder.path()).into_iter().flatten();
            for header in headers.flatten() {
                if header.path().extension().is_some_and(|e| e == "h") {
                    let text = std::fs::read_to_string(header.path()).unwrap();
                    let tokens = tokens(&text);
                    let names = tokens.windows(3).filter(|w| w[0] == "class" && w[2] == "{");
                    classes.extend(names.map(|w| w[1].to_owned()));
                }
            }
        }
        classes.sort();
        assert_eq!(classes, LGPL_CLASSES);
    }

    #[test]
    fn effects_are_recognized() {
        for code in [
            "ReverbSc verb;",
            "static ReverbSc DSY_SDRAM_BSS verb;",
            "ReverbSc /* large */ verb[2];",
            "DSY_SDRAM_BSS ReverbSc verb;",
            "struct Voice { Tone tone; };",
            "std::array<Comb, 4> combs;",
            "std::vector<MoogLadder> filters;",
            "void Set(MoogLadder& filter, float x);",
            "auto* line = new Line;\nLine* other;",
            "daisysp::Mode mode;\nenum class Mode { A, B };",
            "using daisysp::Tone;",
            "  #  include \"daisysp-lgpl.h\"",
            "const char quote = '\"'; Fold fold; // \"",
            "constexpr int rate = 48'000; Port port;",
            "char* text = \"a\\\"\"; Balance balance;",
        ] {
            assert!(uses_lgpl(code), "{code}");
        }
    }

    #[test]
    fn names_of_the_project_are_its_own() {
        for code in [
            "",
            "daisysp::Oscillator osc;",
            "// ReverbSc verb;",
            "/* Tone tone;\n Fold fold; */",
            "Print(\"Line up\");",
            "enum class Mode { Slow, Fast };\nMode mode = Mode::Slow;",
            "enum Page { Tone, Line, Fold };\nif(page == Tone) return;",
            "class Compressor : public Effect {};\nCompressor compressor;",
            "template <typename Mode> void Set(Mode mode);",
            "float Tone(float x);\nfloat y = Tone(x);",
            "float* Line = nullptr;\nfloat x = Line * 2;",
            "std::vector<float> Line;",
            "using Port = int;\nPort port;",
            "#define Fold int\nFold x;",
            "other::Tone tone;",
            "panel.Mode = 1; panel->Mode(2);",
            "Tones tones; MyTone tone;",
        ] {
            assert!(!uses_lgpl(code), "{code}");
        }
        let elsewhere = [
            ("main.cpp", "#include \"tone.h\"\nTone tone;"),
            ("tone.h", "struct Tone { float level; };"),
        ];
        assert!(!extras(&elsewhere).lgpl);
    }

    #[test]
    fn settings_count_more_than_the_code() {
        let with = |makefile| extras(&[("main.cpp", "ReverbSc verb;"), ("Makefile", makefile)]);
        assert!(with("TARGET = x\n").lgpl);
        assert!(with("# USE_DAISYSP_LGPL = 0\n").lgpl);
        assert!(!with("USE_DAISYSP_LGPL = 0 # not wanted\n").lgpl);
        let with = |makefile| extras(&[("main.cpp", ""), ("Makefile", makefile)]);
        assert!(with("USE_DAISYSP_LGPL=1\n").lgpl);
        assert!(with("USE_DAISYSP_LGPL ?= 1\n").lgpl);
        let json = r#"{"defines": ["USE_DAISYSP_LGPL"]}"#;
        assert!(extras(&[("main.cpp", ""), ("daisybench.json", json)]).lgpl);
    }

    #[test]
    fn the_sd_card_is_recognized() {
        let fatfs = |code| extras(&[("main.cpp", code)]).fatfs;
        assert!(fatfs("f_mount(&fs, \"/\", 1);"));
        assert!(fatfs("daisy::WavPlayer<4096> player;"));
        assert!(!fatfs("// f_mount(&fs, \"/\", 1);\nmy_f_open();"));
    }
}
