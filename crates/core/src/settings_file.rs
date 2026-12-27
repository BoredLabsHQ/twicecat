//! A versioned JSON settings file, as used for the audio and the video settings.
//! No secrets live in one.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::api::CoreError;

const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct SettingsFile<T> {
    version: u32,
    settings: T,
}

/// `problem` is set when the file existed but could not be used.
pub(crate) struct Loaded<T> {
    pub settings: T,
    pub problem: Option<CoreError>,
}

/// Takes the outcome of reading the file, `None` if there is none; `what` names
/// it in errors. An unreadable or invalid file gives the defaults plus a problem
/// to report.
pub(crate) fn load<T: DeserializeOwned + Default>(
    read: std::io::Result<Option<Vec<u8>>>,
    what: &str,
) -> Loaded<T> {
    let parsed = match read {
        Ok(None) => Ok(T::default()),
        Ok(Some(bytes)) => from_bytes(&bytes, what),
        Err(_) => Err(CoreError::Storage(format!("{what} file could not be read"))),
    };
    match parsed {
        Ok(settings) => Loaded {
            settings,
            problem: None,
        },
        Err(problem) => Loaded {
            settings: T::default(),
            problem: Some(problem),
        },
    }
}

/// Lenient: unknown fields are ignored and missing ones take their defaults.
/// serde's error is not forwarded, since it can quote file content.
fn from_bytes<T: DeserializeOwned>(bytes: &[u8], what: &str) -> Result<T, CoreError> {
    let file: SettingsFile<T> = serde_json::from_slice(bytes)
        .map_err(|_| CoreError::Storage(format!("{what} file is not valid")))?;
    if file.version != VERSION {
        return Err(CoreError::Storage(format!(
            "{what} file has an unknown version"
        )));
    }
    Ok(file.settings)
}

/// Cannot fail for the settings kept this way: plain data with string map keys.
pub(crate) fn to_bytes<T: Serialize>(settings: &T) -> Vec<u8> {
    let file = SettingsFile {
        version: VERSION,
        settings,
    };
    serde_json::to_vec_pretty(&file).expect("settings serialise")
}
