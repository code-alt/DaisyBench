//! What the program remembers.

use std::path::{Path, PathBuf};

use audio_loopback::NewProject;
use audio_loopback::live::{MidiSettings, Output};
use mcu_runtime::MidiPort;
use serde::{Deserialize, Serialize};

/// The live input is left out on purpose: a microphone that is on without
/// anyone expecting it can howl.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub project: Option<PathBuf>,
    pub output: OutputChoice,
    pub buffer_frames: Option<u32>,
    pub volume_db: f32,
    pub midi_input: Option<String>,
    pub midi_output: Option<String>,
    /// The firmware receives on its serial port instead of USB.
    pub midi_serial: bool,
    /// Where the last new project was put, and what it was given.
    pub projects_folder: Option<PathBuf>,
    pub new_project: NewProject,
    /// Files open in the program that Windows uses for them, not in DaisyBench.
    pub own_editor: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputChoice {
    #[default]
    Default,
    Off,
    Device(String),
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            project: None,
            output: OutputChoice::Default,
            buffer_frames: None,
            volume_db: -12.0,
            midi_input: None,
            midi_output: None,
            midi_serial: false,
            projects_folder: None,
            new_project: NewProject::default(),
            own_editor: false,
        }
    }
}

impl Settings {
    /// Where settings are kept for the current user.
    pub fn default_path() -> Option<PathBuf> {
        let folder = std::env::var_os("APPDATA")?;
        Some(Path::new(&folder).join("DaisyBench").join("settings.json"))
    }

    /// Falls back to the defaults if there is nothing usable.
    pub fn load(path: &Path) -> Self {
        let json = std::fs::read_to_string(path).unwrap_or_default();
        serde_json::from_str(&json).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)
    }

    pub fn output(&self) -> Output {
        match &self.output {
            OutputChoice::Default => Output::Default,
            OutputChoice::Off => Output::Off,
            OutputChoice::Device(id) => Output::Device(id.clone()),
        }
    }

    pub fn midi(&self, loopback: bool) -> MidiSettings {
        MidiSettings {
            input: self.midi_input.clone(),
            output: self.midi_output.clone(),
            port: if self.midi_serial {
                MidiPort::Uart
            } else {
                MidiPort::Usb
            },
            loopback,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new").join("settings.json");
        assert_eq!(Settings::load(&path), Settings::default());
        let settings = Settings {
            project: Some("C:/synth".into()),
            output: OutputChoice::Device("wasapi:1".into()),
            volume_db: -20.0,
            ..Default::default()
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        std::fs::write(&path, r#"{"volume_db": -3, "unknown": 1}"#).unwrap();
        assert_eq!(Settings::load(&path).volume_db, -3.0);
        std::fs::write(&path, "nonsense").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
    }
}
