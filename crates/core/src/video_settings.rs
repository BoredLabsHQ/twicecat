//! `video_settings.json`: the persisted [`VideoSettings`], versioned. No
//! secrets live here.

use crate::api::{CoreError, VideoSettings};
use crate::paths::DataPaths;
use crate::settings_file;
pub(crate) use crate::settings_file::Loaded;

/// Blocking. An unusable file is left untouched until the next save. The
/// caller validates the settings, to report what was out of bounds.
pub(crate) fn load(paths: &DataPaths) -> Loaded<VideoSettings> {
    settings_file::load(paths.read_video_settings(), "video settings")
}

/// Blocking.
pub(crate) fn save(paths: &DataPaths, settings: &VideoSettings) -> Result<(), CoreError> {
    paths
        .write_video_settings(&settings_file::to_bytes(settings))
        .map_err(|_| CoreError::Storage("video settings could not be saved".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{EncoderBackend, EncoderChoice, VideoQuality};

    fn paths() -> (tempfile::TempDir, DataPaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(dir.path());
        (dir, paths)
    }

    #[test]
    fn missing_file_gives_defaults_without_problem() {
        let (_dir, paths) = paths();
        let loaded = load(&paths);
        assert_eq!(loaded.settings, VideoSettings::default());
        assert!(loaded.problem.is_none());
    }

    #[test]
    fn save_then_load_round_trips() {
        let (_dir, paths) = paths();
        let settings = VideoSettings {
            encoder: EncoderChoice::Prefer(EncoderBackend::Software),
            screen_quality: VideoQuality::Uhd2160p30,
            ..VideoSettings::default()
        };
        save(&paths, &settings).unwrap();
        let loaded = load(&paths);
        assert!(loaded.problem.is_none());
        assert_eq!(loaded.settings, settings);
    }

    #[test]
    fn corrupt_file_gives_defaults_and_a_problem_without_content() {
        let (_dir, paths) = paths();
        paths
            .write_video_settings(b"{ not json secret-looking-x")
            .unwrap();
        let loaded = load(&paths);
        assert_eq!(loaded.settings, VideoSettings::default());
        let problem = loaded.problem.expect("reported");
        assert!(!problem.to_string().contains("secret-looking-x"));
    }

    #[test]
    fn unknown_version_is_refused_and_missing_fields_default() {
        let (_dir, paths) = paths();
        paths
            .write_video_settings(br#"{"version": 2, "settings": {}}"#)
            .unwrap();
        assert!(load(&paths).problem.is_some());
        paths
            .write_video_settings(
                br#"{"version": 1, "settings": {"encoder": {"prefer": "software"}}}"#,
            )
            .unwrap();
        let loaded = load(&paths);
        assert!(loaded.problem.is_none(), "{:?}", loaded.problem);
        assert_eq!(
            loaded.settings.encoder,
            EncoderChoice::Prefer(EncoderBackend::Software)
        );
        assert_eq!(loaded.settings.camera_quality, VideoQuality::Auto);
    }
}
