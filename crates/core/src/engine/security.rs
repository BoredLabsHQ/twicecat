//! The engine's identity, recovery, verification and device commands. All run in
//! the background, in the session's `SecurityTasks`.

use super::Engine;
use crate::api::{ActionKind, Command, CoreError, RoomId};
use crate::verification::Target;

impl Engine {
    /// Without a session `action` fails; it belongs to no room, so `room_id` is
    /// empty.
    pub(super) async fn security_command(&mut self, action: ActionKind, command: Command) {
        let Some(active) = self.active.as_mut() else {
            self.fail(RoomId::from(""), action, CoreError::NotLoggedIn)
                .await;
            return;
        };
        let pause = active.sync_pause();
        let (client, security, events) = (&active.client, &mut active.security, &self.events);
        match command {
            Command::BootstrapCrossSigning { password } => {
                security.bootstrap(client, pause, password, events);
            }
            Command::ResetIdentity { password } => security.reset(client, pause, password, events),
            Command::CancelIdentityReset => security.cancel_reset(),
            Command::EnableRecovery => security.enable_recovery(client, events),
            Command::Recover { key } => security.recover(client, key, events),
            Command::ChangeRecoveryKey => security.change_recovery_key(client, events),
            Command::RequestSelfVerification => {
                security.verification.request(client, events, Target::Own);
            }
            Command::RequestDeviceVerification { device_id } => {
                let target = Target::Device(device_id);
                security.verification.request(client, events, target);
            }
            Command::RequestUserVerification { user_id } => {
                let target = Target::User(user_id);
                security.verification.request(client, events, target);
            }
            Command::AcceptVerification { id } => security.verification.accept(events, &id),
            Command::StartSas { id } => security.verification.start_sas(events, &id),
            Command::ConfirmQrScanned { id } => {
                security.verification.confirm_qr_scanned(events, &id);
            }
            Command::ConfirmSas { id } => security.verification.confirm_sas(events, &id),
            Command::SasMismatch { id } => security.verification.mismatch(events, &id),
            Command::CancelVerification { id } => security.verification.cancel(events, &id),
            Command::WatchUserTrust { user_id } => {
                security.watch_user_trust(client, &user_id, events);
            }
            Command::ListDevices => security.list_devices(client, events),
            Command::RenameDevice { device_id, name } => {
                security.rename_device(client, &device_id, &name, events);
            }
            Command::SignOutDevices {
                device_ids,
                password,
            } => security.sign_out_devices(client, &device_ids, password, events),
            _ => self.not_supported("this security command").await,
        }
    }
}
