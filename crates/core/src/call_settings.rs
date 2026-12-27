//! `call_settings.json`: the persisted [`AudioSettings`], versioned. No secrets
//! live here.

use crate::api::{AudioSettings, CoreError};
use crate::paths::DataPaths;
use crate::settings_file;
pub(crate) use crate::settings_file::Loaded;

/// Blocking. An unusable file is left untouched until the next save.
pub(crate) fn load(paths: &DataPaths) -> Loaded<AudioSettings> {
    let loaded = settings_file::load::<AudioSettings>(paths.read_call_settings(), "call settings");
    Loaded {
        settings: loaded.settings.validated(),
        problem: loaded.problem,
    }
}

/// Blocking.
pub(crate) fn save(paths: &DataPaths, settings: &AudioSettings) -> Result<(), CoreError> {
    paths
        .write_call_settings(&settings_file::to_bytes(settings))
        .map_err(|_| CoreError::Storage("call settings could not be saved".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{CallSounds, InputMode, UserId};

    fn paths() -> (tempfile::TempDir, DataPaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(dir.path());
        (dir, paths)
    }

    #[test]
    fn missing_file_gives_defaults_without_problem() {
        let (_dir, paths) = paths();
        let loaded = load(&paths);
        assert_eq!(loaded.settings, AudioSettings::default());
        assert!(loaded.problem.is_none());
    }

    #[test]
    fn save_then_load_round_trips() {
        let (_dir, paths) = paths();
        let mut settings = AudioSettings {
            input_mode: InputMode::PushToTalk {
                release_delay_ms: 250,
                toggle: true,
            },
            ..AudioSettings::default()
        };
        settings.user_volumes.insert(UserId::from("@bob:x"), 150);
        save(&paths, &settings).unwrap();
        let loaded = load(&paths);
        assert!(loaded.problem.is_none());
        assert_eq!(loaded.settings, settings);
    }

    #[test]
    fn corrupt_file_gives_defaults_and_a_problem_without_content() {
        let (_dir, paths) = paths();
        paths
            .write_call_settings(b"{ not json secret-looking-x")
            .unwrap();
        let loaded = load(&paths);
        assert_eq!(loaded.settings, AudioSettings::default());
        let problem = loaded.problem.expect("reported");
        assert!(!problem.to_string().contains("secret-looking-x"));
    }

    #[test]
    fn unknown_version_is_refused() {
        let (_dir, paths) = paths();
        paths
            .write_call_settings(br#"{"version": 2, "settings": {}}"#)
            .unwrap();
        assert!(load(&paths).problem.is_some());
    }

    #[test]
    fn a_file_from_before_the_ringtone_setting_rings() {
        let (_dir, paths) = paths();
        paths
            .write_call_settings(
                br#"{"version": 1, "settings": {"output_volume_percent": 80, "voice_bitrate_kbps": 32}}"#,
            )
            .unwrap();
        let loaded = load(&paths);
        assert!(loaded.problem.is_none());
        assert!(loaded.settings.ringtone, "missing reads as on");
        assert_eq!(loaded.settings.output_volume_percent, 80);
    }

    #[test]
    fn the_ringtone_setting_round_trips() {
        let (_dir, paths) = paths();
        let settings = AudioSettings {
            ringtone: false,
            ..AudioSettings::default()
        };
        save(&paths, &settings).unwrap();
        assert!(!load(&paths).settings.ringtone);
    }

    #[test]
    fn a_file_from_before_the_call_sounds_loads_the_defaults() {
        let (_dir, paths) = paths();
        paths
            .write_call_settings(br#"{"version": 1, "settings": {"output_volume_percent": 80}}"#)
            .unwrap();
        let loaded = load(&paths);
        assert!(loaded.problem.is_none());
        assert_eq!(loaded.settings.call_sounds, CallSounds::default());
    }

    #[test]
    fn changed_call_sounds_round_trip() {
        let (_dir, paths) = paths();
        let settings = AudioSettings {
            call_sounds: CallSounds {
                enabled: false,
                others_joining: false,
                leaving: false,
                volume_percent: 25,
            },
            ..AudioSettings::default()
        };
        save(&paths, &settings).unwrap();
        assert_eq!(load(&paths).settings.call_sounds, settings.call_sounds);
    }

    #[test]
    fn a_stored_call_sounds_volume_of_900_loads_as_100() {
        let (_dir, paths) = paths();
        paths
            .write_call_settings(
                br#"{"version": 1, "settings": {"call_sounds": {"volume_percent": 900}}}"#,
            )
            .unwrap();
        let loaded = load(&paths);
        assert!(loaded.problem.is_none());
        assert_eq!(loaded.settings.call_sounds.volume_percent, 100);
    }

    #[test]
    fn loaded_values_are_validated() {
        let (_dir, paths) = paths();
        paths
            .write_call_settings(br#"{"version": 1, "settings": {"voice_bitrate_kbps": 9999}}"#)
            .unwrap();
        let loaded = load(&paths);
        assert!(loaded.problem.is_none());
        assert_eq!(loaded.settings.voice_bitrate_kbps, 510);
    }
}
