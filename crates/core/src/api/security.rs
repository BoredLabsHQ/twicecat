//! Recovery, cross-signing, verification, devices and trust.

use std::fmt;

use zeroize::Zeroizing;

use super::{DeviceId, UserId};

/// The text of the error when the account has a backup this device is not
/// connected to: the recovery key is needed.
pub const BACKUP_EXISTS: &str = "a key backup already exists; enter your recovery key";

/// A recovery key (or recovery passphrase) as typed or shown to the user.
///
/// `Debug` never prints it, each clone is zeroized separately on drop, and
/// two keys compare by value.
///
/// ```
/// use twicecat_core::api::RecoveryKey;
/// let k = RecoveryKey::from("EsTc secret");
/// assert_eq!(format!("{k:?}"), "RecoveryKey(<redacted>)");
/// assert_eq!(k.expose(), "EsTc secret");
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct RecoveryKey(Zeroizing<String>);

impl RecoveryKey {
    /// Call only where the key is actually needed.
    pub fn expose(&self) -> &str {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn zeroizing(&self) -> &Zeroizing<String> {
        &self.0
    }
}

impl From<String> for RecoveryKey {
    fn from(value: String) -> Self {
        Self(Zeroizing::new(value))
    }
}

impl From<&str> for RecoveryKey {
    fn from(value: &str) -> Self {
        Self(Zeroizing::new(value.to_owned()))
    }
}

impl fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoveryKey(<redacted>)")
    }
}

/// The account's recovery: key backup plus secret storage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecoveryStatus {
    #[default]
    Unknown,
    Enabled,
    Disabled,
    /// Set up, but this device lacks the secrets.
    Incomplete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryProgress {
    Starting,
    CreatingBackup,
    CreatingKey,
    BackingUp { done: u64, total: u64 },
    UploadFailed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeviceVerification {
    #[default]
    Unknown,
    /// Signed by the account's identity.
    Verified,
    Unverified,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CrossSigning {
    #[default]
    Unknown,
    NotSetUp,
    /// The identity exists and this device holds its private keys.
    Complete,
    /// The identity exists but this device lacks its private keys.
    MissingKeys,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SecurityStatus {
    pub recovery: RecoveryStatus,
    pub device: DeviceVerification,
    pub cross_signing: CrossSigning,
    /// Another device of this account could verify this one.
    pub has_devices_to_verify_against: bool,
    pub identity_exists: bool,
}

/// Not secret.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct VerificationId(String);

impl VerificationId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for VerificationId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for VerificationId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl fmt::Display for VerificationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerificationPeer {
    pub user_id: UserId,
    /// `None` when the request came from no particular device.
    pub device_id: Option<DeviceId>,
    /// User-chosen text.
    pub device_name: Option<String>,
    /// The peer is another device of the logged-in account.
    pub own_account: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SasEmoji {
    pub symbol: String,
    /// In English.
    pub description: String,
}

/// The module grid of a verification QR code, without the quiet zone.
///
/// It encodes the flow's one-time shared secret, so it must never be logged;
/// `Debug` prints the size only.
#[derive(Clone, PartialEq, Eq)]
pub struct QrImage {
    pub size: u16,
    /// Row-major, `size * size` modules, `true` for dark.
    pub dark: Vec<bool>,
}

impl fmt::Debug for QrImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QrImage")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerificationPhase {
    Requested {
        /// The other side asked.
        incoming: bool,
    },
    /// Both sides agreed to verify.
    Ready,
    /// For the other side.
    Waiting,
    /// For the other device to scan.
    ShowQr(QrImage),
    /// The other device scanned the code; the user must confirm.
    QrScanned,
    /// Boxed to keep `CoreEvent` small (clippy `large_enum_variant`).
    Emojis(Box<[SasEmoji; 7]>),
    /// Used when emoji are unsupported.
    Decimals([u16; 3]),
    /// By the user; waiting for the other side.
    Confirmed,
    Done,
    Cancelled {
        reason: CancelReason,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelReason {
    ByUs,
    ByThem,
    Mismatch,
    Timeout,
    /// Another device accepted the request.
    AcceptedElsewhere,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceTrust {
    Verified,
    Unverified,
    /// The device has no encryption keys.
    NoKeys,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceSummary {
    pub device_id: DeviceId,
    /// User-chosen text.
    pub display_name: Option<String>,
    /// Milliseconds since the Unix epoch.
    pub last_seen_ms: Option<u64>,
    pub current: bool,
    pub trust: DeviceTrust,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserTrust {
    Verified,
    Unverified,
    /// The user has no cross-signing identity.
    NoIdentity,
    /// A verified user's identity changed.
    IdentityChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShieldCode {
    AuthenticityNotGuaranteed,
    /// The device is unknown or deleted.
    UnknownDevice,
    /// Sent from a device its owner has not verified.
    UnsignedDevice,
    UnverifiedIdentity,
    /// The sender's verified identity was reset.
    VerificationViolation,
    /// The key's owner is not the event's sender.
    MismatchedSender,
    /// Sent unencrypted in an encrypted room.
    SentInClear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shield {
    Red(ShieldCode),
    Grey(ShieldCode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UtdReason {
    /// Also used for non-Megolm messages.
    Unknown,
    SentBeforeWeJoined,
    /// The sender's verified identity was reset.
    VerificationViolation,
    /// The sending device is not signed by its owner.
    UnsignedDevice,
    UnknownDevice,
    /// Sent before this device existed, and there is no key backup.
    HistoricalMessageAndBackupIsDisabled,
    /// The sender withheld the key because this device is unverified or
    /// insecure.
    WithheldForUnverifiedOrInsecureDevice,
    WithheldBySender,
    HistoricalMessageAndDeviceIsUnverified,
}

/// An action that needs the account password, or an OAuth approval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReauthAction {
    DeleteDevices,
    ResetIdentity,
    BootstrapCrossSigning,
}

#[cfg(test)]
mod tests {
    use zeroize::Zeroizing;

    use crate::api::{
        ActionKind, Command, CoreError, CoreEvent, DeviceId, MessageDetails, Password, QrImage,
        RecoveryKey, RoomId, RoomSummary, TimelineItemKind, UserId, VerificationId,
        VerificationPhase,
    };

    #[test]
    fn recovery_key_debug_is_redacted_and_compares_by_value() {
        let key = RecoveryKey::from("secret-key-x");
        assert_eq!(format!("{key:?}"), "RecoveryKey(<redacted>)");
        assert_eq!(key.expose(), "secret-key-x");
        assert_eq!(key, RecoveryKey::from(String::from("secret-key-x")));
        assert_ne!(key, RecoveryKey::from("other"));
    }

    #[test]
    fn recovery_key_clones_are_separately_zeroizing() {
        let key = RecoveryKey::from("secret-key-x");
        let copy = key.clone();
        let wrapper: &Zeroizing<String> = key.zeroizing();
        assert_eq!(wrapper.as_str(), "secret-key-x");
        let wrapper: &Zeroizing<String> = copy.zeroizing();
        assert_eq!(wrapper.as_str(), "secret-key-x");
        drop(key);
        drop(copy);
    }

    #[test]
    fn commands_and_events_hide_secrets() {
        let dbgs = [
            format!(
                "{:?}",
                Command::Recover {
                    key: RecoveryKey::from("secret-key-x")
                }
            ),
            format!(
                "{:?}",
                CoreEvent::RecoveryKeyReady(RecoveryKey::from("secret-key-x"))
            ),
            format!(
                "{:?}",
                Command::SignOutDevices {
                    device_ids: vec![DeviceId::from("DEV")],
                    password: Some(Password::from("secret-pw-x")),
                }
            ),
            format!(
                "{:?}",
                Command::ResetIdentity {
                    password: Some(Password::from("secret-pw-x"))
                }
            ),
            format!(
                "{:?}",
                Command::BootstrapCrossSigning {
                    password: Some(Password::from("secret-pw-x"))
                }
            ),
        ];
        for dbg in dbgs {
            assert!(!dbg.contains("secret-key-x"), "{dbg}");
            assert!(!dbg.contains("secret-pw-x"), "{dbg}");
        }
        let dbg = format!(
            "{:?}",
            Command::SignOutDevices {
                device_ids: vec![DeviceId::from("DEV")],
                password: None,
            }
        );
        assert!(dbg.contains("DEV"), "{dbg}");
    }

    #[test]
    fn qr_image_debug_prints_the_size_only() {
        let dark: Vec<bool> = (0..45 * 45).map(|i| i % 3 == 0).collect();
        let img = QrImage { size: 45, dark };
        assert_eq!(format!("{img:?}"), "QrImage { size: 45, .. }");
        let ev = CoreEvent::Verification {
            id: VerificationId::from("flow"),
            phase: VerificationPhase::ShowQr(img.clone()),
        };
        let dbg = format!("{ev:?}");
        assert!(!dbg.contains("true") && !dbg.contains("false"), "{dbg}");
        assert_eq!(img, img.clone());
    }

    #[test]
    fn existing_types_gain_defaults() {
        let r = RoomSummary::new(RoomId::from("!r:x"), "n".into());
        assert!(!r.is_encrypted);
        assert!(MessageDetails::default().shield.is_none());
        let p = TimelineItemKind::Placeholder {
            sender: UserId::from("@a:x"),
            sender_name: None,
            is_own: false,
            timestamp_ms: 1,
            what: crate::api::PlaceholderKind::UnableToDecrypt,
            utd: Some(crate::api::UtdReason::Unknown),
        };
        assert_eq!(p.clone(), p);
        assert_ne!(CoreError::ReauthFailed, CoreError::Busy);
        let _ = [
            ActionKind::Recovery,
            ActionKind::CrossSigning,
            ActionKind::Verification,
            ActionKind::Devices,
            ActionKind::SignOutDevices,
        ];
    }
}
