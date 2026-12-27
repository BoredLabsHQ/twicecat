use std::fmt;
use std::time::Duration;

use iced::widget::operation;
use iced::{Task, clipboard};
use twicecat_core::api::{
    ActionKind, AuthUrl, Command, CoreError, CoreEvent, DeviceVerification, Password, ReauthAction,
    RecoveryKey, RecoveryProgress, RecoveryStatus, SecurityStatus,
};

use crate::browser_url;
use crate::state::{App, Message};
use crate::text_safety;

pub const RESTORE_INPUT_ID: &str = "security-restore-input";
pub const REAUTH_INPUT_ID: &str = "security-reauth-input";

/// Shown after a reset that failed or was cancelled: any attempt deletes the key backup.
pub const BACKUP_GONE: &str =
    "Your key backup was deleted by the reset attempt. Set up recovery again once you are in.";

/// Part of the core's error text for `EnableRecovery` on an account that has a backup.
const BACKUP_EXISTS_PART: &str = "key backup already exists";

pub const CLIPBOARD_CLEAR_AFTER: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Banner {
    /// Never dismissible.
    DeviceUnverified,
    RecoveryDisabled,
    /// Recovery is set up, but this device lacks the secrets.
    RecoveryIncomplete,
}

impl Banner {
    pub fn dismissible(self) -> bool {
        !matches!(self, Self::DeviceUnverified)
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::DeviceUnverified => {
                "This device isn't verified. Verify it to read your encrypted history and so \
                 others can trust it."
            }
            Self::RecoveryDisabled => {
                "Recovery isn't set up. Without it you can lose your encrypted messages if you \
                 sign out everywhere."
            }
            Self::RecoveryIncomplete => {
                "This device can't use your key backup yet. Enter your recovery key to read \
                 older encrypted messages."
            }
        }
    }
}

/// The device banner wins over a dismissal; the recovery banners yield to both.
pub fn banner(status: &SecurityStatus, dismissed_recovery: bool) -> Option<Banner> {
    if status.device == DeviceVerification::Unverified {
        return Some(Banner::DeviceUnverified);
    }
    if dismissed_recovery {
        return None;
    }
    match status.recovery {
        RecoveryStatus::Disabled => Some(Banner::RecoveryDisabled),
        RecoveryStatus::Incomplete => Some(Banner::RecoveryIncomplete),
        RecoveryStatus::Unknown | RecoveryStatus::Enabled => None,
    }
}

/// Only after a fresh login (never a restored session) to an account that already has an identity.
pub fn needs_identity_screen(status: &SecurityStatus, fresh_login: bool, skipped: bool) -> bool {
    fresh_login
        && !skipped
        && status.identity_exists
        && status.device == DeviceVerification::Unverified
}

pub struct RecoverySetup {
    /// Zeroized on drop.
    pub key: RecoveryKey,
    pub saved_ticked: bool,
    pub replaces_old: bool,
    /// Starts hidden, so a shared or glanced-at screen does not leak the key.
    pub revealed: bool,
    /// The key as drawn, kept so no frame makes another copy of it.
    lines: Vec<RecoveryKey>,
}

impl RecoverySetup {
    pub fn new(key: RecoveryKey, replaces_old: bool) -> Self {
        let lines = key_lines(key.expose());
        Self {
            key,
            saved_ticked: false,
            replaces_old,
            revealed: false,
            lines,
        }
    }

    pub fn lines(&self) -> &[RecoveryKey] {
        &self.lines
    }
}

impl fmt::Debug for RecoverySetup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoverySetup")
            .field("saved_ticked", &self.saved_ticked)
            .field("replaces_old", &self.replaces_old)
            .field("revealed", &self.revealed)
            .finish_non_exhaustive()
    }
}

pub fn key_title(setup: &RecoverySetup) -> &'static str {
    if setup.replaces_old {
        "Your new recovery key"
    } else {
        "Your recovery key"
    }
}

pub const KEY_GROUP: usize = 4;
pub const KEY_GROUPS_PER_LINE: usize = 4;

/// The key without blanks, in lines of groups of four. Each line is built in one presized,
/// zeroizing buffer, so no reallocation leaves a copy behind. iced's own copy of the glyphs
/// is out of reach.
pub fn key_lines(key: &str) -> Vec<RecoveryKey> {
    // Two blanks between groups, and up to four bytes a character.
    const LINE_BYTES: usize = (KEY_GROUP * KEY_GROUPS_PER_LINE + 2 * (KEY_GROUPS_PER_LINE - 1)) * 4;
    let mut lines = Vec::new();
    let mut line = String::with_capacity(LINE_BYTES);
    let mut in_line = 0;
    for c in key.chars().filter(|c| !c.is_whitespace()) {
        if in_line == KEY_GROUP * KEY_GROUPS_PER_LINE {
            lines.push(RecoveryKey::from(std::mem::replace(
                &mut line,
                String::with_capacity(LINE_BYTES),
            )));
            in_line = 0;
        }
        if in_line > 0 && in_line % KEY_GROUP == 0 {
            line.push_str("  ");
        }
        line.push(c);
        in_line += 1;
    }
    if in_line > 0 {
        lines.push(RecoveryKey::from(line));
    }
    lines
}

pub fn can_finish_setup(setup: &RecoverySetup) -> bool {
    setup.saved_ticked
}

pub fn should_clear_clipboard(clipboard: Option<&str>, key: &RecoveryKey) -> bool {
    clipboard.is_some_and(|held| !key.expose().is_empty() && held == key.expose())
}

pub struct ReauthPrompt {
    pub action: ReauthAction,
    pub password: Password,
    pub failed: bool,
    pub waiting: bool,
}

impl ReauthPrompt {
    pub fn new(action: ReauthAction) -> Self {
        Self {
            action,
            password: Password::from(String::new()),
            failed: false,
            waiting: false,
        }
    }

    /// Takes the typed password to send it, and waits for the answer. `None` while an answer is
    /// awaited or nothing is typed.
    pub(crate) fn take_password(&mut self) -> Option<Password> {
        if self.waiting || self.password.expose().is_empty() {
            return None;
        }
        self.waiting = true;
        self.failed = false;
        Some(std::mem::replace(
            &mut self.password,
            Password::from(String::new()),
        ))
    }

    /// The password was refused: the prompt asks again.
    pub(crate) fn reject(&mut self) {
        self.waiting = false;
        self.failed = true;
        self.password = Password::from(String::new());
    }
}

impl fmt::Debug for ReauthPrompt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReauthPrompt")
            .field("action", &self.action)
            .field("failed", &self.failed)
            .field("waiting", &self.waiting)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlay {
    ConfirmIdentity,
    Restore,
    ResetConfirm,
    ChangeKeyConfirm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    SettingUp,
    Restoring,
    /// The core pauses sync meanwhile (up to about two minutes with OAuth), so no event arrives.
    Resetting,
    ChangingKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visible {
    Nothing,
    Key,
    Reauth,
    Overlay(Overlay),
}

pub struct SecurityModel {
    pub status: SecurityStatus,
    pub progress: Option<RecoveryProgress>,
    pub setup: Option<RecoverySetup>,
    /// Kept after a failed restore so it can be corrected.
    pub restore_input: RecoveryKey,
    pub identity_screen_skipped: bool,
    /// For this session only.
    pub dismissed_recovery_banner: bool,
    pub reauth: Option<ReauthPrompt>,
    pub overlay: Option<Overlay>,
    pub busy: Option<Busy>,
    /// Not a restored session.
    pub fresh_login: bool,
    /// Never holds a secret.
    pub notice: Option<String>,
    /// The attempt has deleted the backup, even if it fails later.
    pub reset_started: bool,
    pub waiting_approval: bool,
    /// Until the clipboard timer has checked it.
    pub copied: Option<RecoveryKey>,
    /// Counts copies, so only the last clipboard timer acts.
    pub copy_seq: u64,
    pub asked_other_device: bool,
}

impl Default for SecurityModel {
    fn default() -> Self {
        Self {
            status: SecurityStatus::default(),
            progress: None,
            setup: None,
            restore_input: RecoveryKey::from(String::new()),
            identity_screen_skipped: false,
            dismissed_recovery_banner: false,
            reauth: None,
            overlay: None,
            busy: None,
            fresh_login: false,
            notice: None,
            reset_started: false,
            waiting_approval: false,
            copied: None,
            copy_seq: 0,
            asked_other_device: false,
        }
    }
}

impl SecurityModel {
    pub fn banner(&self) -> Option<Banner> {
        banner(&self.status, self.dismissed_recovery_banner)
    }

    pub fn visible(&self) -> Visible {
        if self.setup.is_some() {
            Visible::Key
        } else if self.reauth.is_some() {
            Visible::Reauth
        } else if let Some(overlay) = self.overlay {
            Visible::Overlay(overlay)
        } else {
            Visible::Nothing
        }
    }

    pub fn back_target(&self) -> Option<Overlay> {
        (self.status.device == DeviceVerification::Unverified).then_some(Overlay::ConfirmIdentity)
    }

    pub fn clear_secrets(&mut self) {
        self.setup = None;
        self.reauth = None;
        self.copied = None;
        self.restore_input = RecoveryKey::from(String::new());
    }
}

// The key, the inputs and the password stay out of `Debug`.
impl fmt::Debug for SecurityModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecurityModel")
            .field("status", &self.status)
            .field("setup", &self.setup)
            .field("reauth", &self.reauth)
            .field("overlay", &self.overlay)
            .field("busy", &self.busy)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub enum SecurityMessage {
    SetupRecovery,
    CopyKey,
    ClipboardDue(u64),
    ClipboardRead(Option<RecoveryKey>),
    /// The clipboard's contents, read because the key (second) is being dropped.
    ClipboardFlushed(Option<RecoveryKey>, RecoveryKey),
    RevealToggled(bool),
    SavedToggled(bool),
    Done,
    RestoreInput(RecoveryKey),
    RestoreSubmitted,
    OpenRestore,
    OpenConfirmIdentity,
    UseOtherDevice,
    SkipIdentity,
    Back,
    ResetRequested,
    ResetConfirmed,
    ReauthInput(Password),
    ReauthSubmitted,
    ReauthCancelled,
    CancelApproval,
    BrowserOpened(bool),
    DismissRecoveryBanner,
    DismissNotice,
    ChangeKeyRequested,
    ChangeKeyConfirmed,
    ChangeKeyCancelled,
}

pub fn is_backup_exists(error: &CoreError) -> bool {
    matches!(error, CoreError::Internal(text) if text.contains(BACKUP_EXISTS_PART))
}

pub(crate) fn failure_line(error: &CoreError) -> String {
    let text = match error {
        CoreError::Internal(text) => text.clone(),
        other => other.to_string(),
    };
    text_safety::one_line_capped(&text, 512)
}

impl App {
    pub(crate) fn on_security(&mut self, message: SecurityMessage) -> Task<Message> {
        use SecurityMessage as M;
        match message {
            M::SetupRecovery => self.set_up_recovery(),
            M::CopyKey => self.copy_recovery_key(),
            M::ClipboardDue(seq) => {
                if seq != self.security.copy_seq || self.security.copied.is_none() {
                    return Task::none();
                }
                clipboard::read()
                    .map(|held| Message::Security(M::ClipboardRead(held.map(RecoveryKey::from))))
            }
            M::ClipboardRead(held) => {
                let Some(key) = self.security.copied.take() else {
                    return Task::none();
                };
                if should_clear_clipboard(held.as_ref().map(RecoveryKey::expose), &key) {
                    clipboard::write(String::new())
                } else {
                    Task::none()
                }
            }
            M::ClipboardFlushed(held, key) => self.finish_flush(held, key),
            M::RevealToggled(shown) => {
                if let Some(setup) = &mut self.security.setup {
                    setup.revealed = shown;
                }
                Task::none()
            }
            M::SavedToggled(ticked) => {
                // The view disables the box until the key was shown; this is a second guard.
                if let Some(setup) = &mut self.security.setup
                    && (setup.revealed || !ticked)
                {
                    setup.saved_ticked = ticked;
                }
                Task::none()
            }
            M::Done => {
                if self.security.setup.as_ref().is_some_and(can_finish_setup) {
                    self.security.setup = None;
                }
                Task::none()
            }
            M::RestoreInput(input) => {
                self.security.restore_input = input;
                Task::none()
            }
            M::RestoreSubmitted => self.submit_restore(),
            M::OpenRestore => {
                self.security.overlay = Some(Overlay::Restore);
                self.security.notice = None;
                operation::focus(RESTORE_INPUT_ID)
            }
            M::OpenConfirmIdentity => {
                self.security.overlay = Some(Overlay::ConfirmIdentity);
                self.security.notice = None;
                self.security.asked_other_device = false;
                Task::none()
            }
            M::UseOtherDevice => {
                if self.security.asked_other_device {
                    return Task::none();
                }
                self.security.asked_other_device = true;
                self.send(Command::RequestSelfVerification)
            }
            M::SkipIdentity => {
                self.security.identity_screen_skipped = true;
                self.security.overlay = None;
                Task::none()
            }
            M::Back => {
                if self.security.busy.is_none() {
                    self.security.overlay = self.security.back_target();
                    self.security.notice = None;
                    self.security.restore_input = RecoveryKey::from(String::new());
                }
                Task::none()
            }
            M::ResetRequested => {
                if self.refuse_reset_during_sign_out() {
                    return Task::none();
                }
                self.security.overlay = Some(Overlay::ResetConfirm);
                self.security.notice = None;
                Task::none()
            }
            M::ResetConfirmed => self.confirm_reset(),
            M::ReauthInput(password) => {
                if let Some(prompt) = self.security.reauth.as_mut().filter(|p| !p.waiting) {
                    prompt.password = password;
                }
                Task::none()
            }
            M::ReauthSubmitted => self.submit_reauth(),
            M::ReauthCancelled => {
                let model = &mut self.security;
                model.reauth = None;
                model.busy = None;
                if std::mem::take(&mut model.reset_started) {
                    model.notice = Some(format!("Reset cancelled. {BACKUP_GONE}"));
                }
                Task::none()
            }
            M::CancelApproval => self.cancel_approval(),
            M::BrowserOpened(ok) => {
                if !ok && self.security.waiting_approval {
                    self.security.notice =
                        Some("Your browser could not be started. Cancel and try again.".into());
                }
                Task::none()
            }
            M::DismissRecoveryBanner => {
                if self.security.banner().is_some_and(Banner::dismissible) {
                    self.security.dismissed_recovery_banner = true;
                }
                Task::none()
            }
            M::DismissNotice => {
                self.security.notice = None;
                Task::none()
            }
            M::ChangeKeyRequested => self.request_key_change(),
            M::ChangeKeyConfirmed => self.confirm_key_change(),
            M::ChangeKeyCancelled => {
                let model = &mut self.security;
                if model.busy.is_none() && model.overlay == Some(Overlay::ChangeKeyConfirm) {
                    model.overlay = None;
                }
                Task::none()
            }
        }
    }

    fn set_up_recovery(&mut self) -> Task<Message> {
        let model = &mut self.security;
        if model.busy.is_some() || model.setup.is_some() {
            return Task::none();
        }
        model.notice = None;
        model.progress = None;
        model.busy = Some(Busy::SettingUp);
        self.send(Command::EnableRecovery)
    }

    fn copy_recovery_key(&mut self) -> Task<Message> {
        let Some(setup) = &self.security.setup else {
            return Task::none();
        };
        let key = setup.key.clone();
        let text = key.expose().to_owned();
        self.security.copied = Some(key);
        self.security.copy_seq = self.security.copy_seq.wrapping_add(1);
        let due = Message::Security(SecurityMessage::ClipboardDue(self.security.copy_seq));
        Task::batch([
            clipboard::write(text),
            self.timer(CLIPBOARD_CLEAR_AFTER, due),
        ])
    }

    fn finish_flush(&mut self, held: Option<RecoveryKey>, key: RecoveryKey) -> Task<Message> {
        self.flushes_pending = self.flushes_pending.saturating_sub(1);
        let clear = if should_clear_clipboard(held.as_ref().map(RecoveryKey::expose), &key) {
            clipboard::write(String::new())
        } else {
            Task::none()
        };
        self.exit_if_flushed(clear)
    }

    fn submit_restore(&mut self) -> Task<Message> {
        let typed = self.security.restore_input.expose().trim();
        if self.security.busy.is_some() || typed.is_empty() {
            return Task::none();
        }
        let key = RecoveryKey::from(typed);
        self.security.notice = None;
        self.security.busy = Some(Busy::Restoring);
        self.send(Command::Recover { key })
    }

    fn confirm_reset(&mut self) -> Task<Message> {
        if self.refuse_reset_during_sign_out() {
            self.security.overlay = None;
            return Task::none();
        }
        let model = &mut self.security;
        if model.busy.is_some() || model.overlay != Some(Overlay::ResetConfirm) {
            return Task::none();
        }
        model.notice = None;
        model.reset_started = true;
        model.busy = Some(Busy::Resetting);
        self.send(Command::ResetIdentity { password: None })
    }

    fn cancel_approval(&mut self) -> Task<Message> {
        let model = &mut self.security;
        if !std::mem::take(&mut model.waiting_approval) {
            return Task::none();
        }
        model.busy = None;
        model.reset_started = false;
        model.notice = Some(format!("Reset cancelled. {BACKUP_GONE}"));
        self.send(Command::CancelIdentityReset)
    }

    fn request_key_change(&mut self) -> Task<Message> {
        let model = &mut self.security;
        if model.busy.is_some()
            || model.setup.is_some()
            || model.status.recovery != RecoveryStatus::Enabled
        {
            return Task::none();
        }
        model.notice = None;
        model.overlay = Some(Overlay::ChangeKeyConfirm);
        Task::none()
    }

    fn confirm_key_change(&mut self) -> Task<Message> {
        let model = &mut self.security;
        if model.busy.is_some()
            || model.overlay != Some(Overlay::ChangeKeyConfirm)
            || model.status.recovery != RecoveryStatus::Enabled
        {
            return Task::none();
        }
        model.notice = None;
        model.busy = Some(Busy::ChangingKey);
        self.sessions.notice = None;
        self.send(Command::ChangeRecoveryKey)
    }

    /// Esc over a security screen: it only cancels or backs out, never confirms, and is
    /// swallowed while work runs. `None` when no security screen is drawn.
    pub(crate) fn security_escape(&mut self) -> Option<Task<Message>> {
        use SecurityMessage as M;
        let model = &self.security;
        let message = match model.visible() {
            Visible::Nothing => {
                return (model.busy == Some(Busy::SettingUp)).then(Task::none);
            }
            // Leaving would lose the only copy of the key.
            Visible::Key => return Some(Task::none()),
            Visible::Reauth => {
                if model.reauth.as_ref().is_some_and(|prompt| prompt.waiting) {
                    return Some(Task::none());
                }
                M::ReauthCancelled
            }
            Visible::Overlay(Overlay::ConfirmIdentity) => {
                if model.busy.is_some() {
                    return Some(Task::none());
                }
                M::SkipIdentity
            }
            Visible::Overlay(Overlay::Restore | Overlay::ChangeKeyConfirm)
                if model.busy.is_some() =>
            {
                return Some(Task::none());
            }
            Visible::Overlay(Overlay::Restore) => M::Back,
            Visible::Overlay(Overlay::ChangeKeyConfirm) => M::ChangeKeyCancelled,
            Visible::Overlay(Overlay::ResetConfirm) => match (model.busy, model.waiting_approval) {
                (Some(Busy::Resetting), true) => M::CancelApproval,
                (Some(_), _) => return Some(Task::none()),
                (None, _) => M::Back,
            },
        };
        Some(self.update(Message::Security(message)))
    }

    /// Drops every secret and clears a copied key from the clipboard now: the timer would find
    /// nothing left to compare with.
    pub(crate) fn drop_secrets(&mut self) -> Task<Message> {
        let copied = self.security.copied.take();
        self.security.clear_secrets();
        self.sessions.reauth = None;
        match copied {
            Some(key) => {
                self.flushes_pending += 1;
                clipboard::read().map(move |held| {
                    Message::Security(SecurityMessage::ClipboardFlushed(
                        held.map(RecoveryKey::from),
                        key.clone(),
                    ))
                })
            }
            None => Task::none(),
        }
    }

    /// Answers `true`, with a notice, while a sign-out is pending (see
    /// `refuse_sign_out_during_reset`).
    fn refuse_reset_during_sign_out(&mut self) -> bool {
        if self.sessions.pending.is_none() {
            return false;
        }
        self.security.notice =
            Some("Wait for the sign-out to finish before resetting your identity.".to_owned());
        true
    }

    fn submit_reauth(&mut self) -> Task<Message> {
        let resets = self
            .security
            .reauth
            .as_ref()
            .is_some_and(|p| p.action == ReauthAction::ResetIdentity);
        if resets && self.refuse_reset_during_sign_out() {
            return Task::none();
        }
        let Some(prompt) = self.security.reauth.as_mut() else {
            return Task::none();
        };
        let action = prompt.action;
        let Some(password) = prompt.take_password() else {
            return Task::none();
        };
        let command = match action {
            ReauthAction::ResetIdentity => Command::ResetIdentity {
                password: Some(password),
            },
            ReauthAction::BootstrapCrossSigning => Command::BootstrapCrossSigning {
                password: Some(password),
            },
            // The Sessions screen asks for its own password.
            ReauthAction::DeleteDevices => return Task::none(),
        };
        self.security.busy = Some(Busy::Resetting);
        self.send(command)
    }

    pub(crate) fn on_security_event(&mut self, event: CoreEvent) -> Task<Message> {
        match event {
            CoreEvent::Security(status) => self.on_status(status),
            CoreEvent::IdentityReset => {
                self.on_reset_done();
                Task::none()
            }
            CoreEvent::RecoveryProgress(progress) => {
                if self.security.busy == Some(Busy::SettingUp) {
                    self.security.progress = Some(progress);
                }
                Task::none()
            }
            CoreEvent::RecoveryKeyReady(key) => {
                let model = &mut self.security;
                let changed = model.busy == Some(Busy::ChangingKey);
                if changed && model.overlay == Some(Overlay::ChangeKeyConfirm) {
                    model.overlay = None;
                }
                model.setup = Some(RecoverySetup::new(key, changed));
                model.busy = None;
                model.progress = None;
                model.notice = None;
                Task::none()
            }
            CoreEvent::Recovered => {
                let model = &mut self.security;
                model.restore_input = RecoveryKey::from(String::new());
                model.busy = None;
                model.notice = None;
                if model.overlay == Some(Overlay::Restore) {
                    model.overlay = None;
                }
                Task::none()
            }
            CoreEvent::ReauthRequired {
                action: action @ (ReauthAction::ResetIdentity | ReauthAction::BootstrapCrossSigning),
            } => {
                self.security.busy = None;
                self.security.reauth = Some(ReauthPrompt::new(action));
                operation::focus(REAUTH_INPUT_ID)
            }
            CoreEvent::OpenAccountManagement(url) => self.on_approval_url(&url),
            CoreEvent::ActionFailed {
                action: ActionKind::Recovery,
                error,
                ..
            } => self.on_recovery_failed(&error),
            CoreEvent::ActionFailed {
                action: ActionKind::CrossSigning,
                error,
                ..
            } => {
                self.on_cross_signing_failed(&error);
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn on_status(&mut self, status: SecurityStatus) -> Task<Message> {
        let model = &mut self.security;
        let was_restore = model.overlay == Some(Overlay::Restore);
        // A status never ends a reset: on a new account it is the same before and after.
        // `IdentityReset` ends it.
        model.status = status;
        if status.recovery == RecoveryStatus::Enabled {
            model.progress = None;
        }
        if status.device == DeviceVerification::Verified
            && model.overlay == Some(Overlay::ConfirmIdentity)
        {
            model.overlay = None;
        }
        if model.overlay.is_none()
            && model.setup.is_none()
            && needs_identity_screen(&status, model.fresh_login, model.identity_screen_skipped)
        {
            model.overlay = Some(Overlay::ConfirmIdentity);
        }
        if was_restore && model.overlay != Some(Overlay::Restore) {
            model.restore_input = RecoveryKey::from(String::new());
        }
        Task::none()
    }

    fn on_recovery_failed(&mut self, error: &CoreError) -> Task<Message> {
        let model = &mut self.security;
        if model.busy == Some(Busy::ChangingKey) {
            // Started from the Sessions page, which covers the main view's notice bar.
            model.busy = None;
            if model.overlay == Some(Overlay::ChangeKeyConfirm) {
                model.overlay = None;
            }
            self.sessions.notice = Some(failure_line(error));
            return Task::none();
        }
        model.busy = None;
        model.progress = None;
        model.notice = Some(failure_line(error));
        if is_backup_exists(error) {
            model.overlay = Some(Overlay::Restore);
            return operation::focus(RESTORE_INPUT_ID);
        }
        Task::none()
    }

    fn on_reset_done(&mut self) {
        let model = &mut self.security;
        if model.busy != Some(Busy::Resetting) {
            return;
        }
        model.busy = None;
        model.reset_started = false;
        model.waiting_approval = false;
        model.reauth = None;
        model.notice = None;
        if model.overlay == Some(Overlay::ResetConfirm) {
            model.overlay = None;
        }
    }

    fn on_cross_signing_failed(&mut self, error: &CoreError) {
        let model = &mut self.security;
        let reset = std::mem::take(&mut model.reset_started);
        model.busy = None;
        model.waiting_approval = false;
        let line = match (error, model.reauth.as_mut()) {
            (CoreError::ReauthFailed, Some(prompt)) => {
                prompt.reject();
                model.reset_started = reset;
                "That password was not accepted.".to_owned()
            }
            _ => {
                model.reauth = None;
                if model.overlay == Some(Overlay::ResetConfirm) {
                    model.overlay = model.back_target();
                }
                failure_line(error)
            }
        };
        model.notice = Some(if reset {
            format!("{line} {BACKUP_GONE}")
        } else {
            line
        });
    }

    /// Opens the OAuth approval page of a reset, over `https` only.
    fn on_approval_url(&mut self, url: &AuthUrl) -> Task<Message> {
        if self.security.busy != Some(Busy::Resetting) {
            // The Sessions screen's.
            return Task::none();
        }
        match browser_url::check_browser_url(url.expose()) {
            Ok(link) if link.as_str().starts_with("https://") => {
                self.security.waiting_approval = true;
                Task::perform(async move { browser_url::open_in_browser(&link) }, |ok| {
                    Message::Security(SecurityMessage::BrowserOpened(ok))
                })
            }
            _ => {
                let model = &mut self.security;
                model.busy = None;
                model.reset_started = false;
                model.notice = Some(format!(
                    "The approval page was not opened because its address is not safe. {BACKUP_GONE}"
                ));
                self.send(Command::CancelIdentityReset)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_key_is_drawn_in_groups_of_four_four_to_a_line() {
        let lines = key_lines("ABCD EFGH IJKL MNOP QRST UVWX YZ01");
        let shown: Vec<&str> = lines.iter().map(RecoveryKey::expose).collect();
        assert_eq!(shown, ["ABCD  EFGH  IJKL  MNOP", "QRST  UVWX  YZ01"]);
        assert!(key_lines("").is_empty());
        // Blanks anywhere are dropped; a short last group stays short; wide
        // characters are not cut.
        let odd = key_lines("AB  CD\tEFGHIJ\nK\u{e9}\u{4e2d}");
        let shown: Vec<&str> = odd.iter().map(RecoveryKey::expose).collect();
        assert_eq!(shown, ["ABCD  EFGH  IJK\u{e9}  \u{4e2d}"].map(|s| s));
    }

    #[test]
    fn the_screen_keeps_the_drawn_lines_once_and_its_debug_has_none_of_them() {
        let setup = RecoverySetup::new(RecoveryKey::from("ABCD EFGH IJKL MNOP QRST"), false);
        assert_eq!(
            setup
                .lines()
                .iter()
                .map(RecoveryKey::expose)
                .collect::<Vec<_>>(),
            ["ABCD  EFGH  IJKL  MNOP", "QRST"]
        );
        assert!(!format!("{setup:?}").contains("ABCD"));
    }

    #[test]
    fn a_new_key_screen_starts_hidden_and_its_debug_has_no_key() {
        let setup = RecoverySetup::new(RecoveryKey::from("dummy-key-text"), false);
        assert!(!setup.revealed);
        assert!(!format!("{setup:?}").contains("dummy-key-text"));
    }

    use twicecat_core::api::{
        CrossSigning, DeviceVerification, RecoveryKey, RecoveryStatus, SecurityStatus,
    };

    use super::*;

    fn status(device: DeviceVerification, recovery: RecoveryStatus) -> SecurityStatus {
        SecurityStatus {
            recovery,
            device,
            cross_signing: CrossSigning::Complete,
            has_devices_to_verify_against: true,
            identity_exists: true,
        }
    }

    #[test]
    fn the_banner_table() {
        use DeviceVerification::{Unknown as DUnknown, Unverified, Verified};
        use RecoveryStatus::{Disabled, Enabled, Incomplete, Unknown};
        let cases = [
            (Unverified, Enabled, false, Some(Banner::DeviceUnverified)),
            // Q6: the unverified banner cannot be dismissed.
            (Unverified, Disabled, true, Some(Banner::DeviceUnverified)),
            (Unverified, Enabled, true, Some(Banner::DeviceUnverified)),
            (Verified, Disabled, false, Some(Banner::RecoveryDisabled)),
            (
                Verified,
                Incomplete,
                false,
                Some(Banner::RecoveryIncomplete),
            ),
            (Verified, Disabled, true, None),
            (Verified, Incomplete, true, None),
            (Verified, Enabled, false, None),
            (Verified, Unknown, false, None),
            (DUnknown, Disabled, false, Some(Banner::RecoveryDisabled)),
            (DUnknown, Unknown, false, None),
        ];
        for (device, recovery, dismissed, want) in cases {
            assert_eq!(
                banner(&status(device, recovery), dismissed),
                want,
                "{device:?} {recovery:?} dismissed={dismissed}"
            );
        }
        assert_eq!(banner(&SecurityStatus::default(), false), None);
        assert!(!Banner::DeviceUnverified.dismissible());
        assert!(Banner::RecoveryDisabled.dismissible());
        assert!(Banner::RecoveryIncomplete.dismissible());
    }

    #[test]
    fn the_identity_screen_table() {
        use DeviceVerification::{Unknown, Unverified, Verified};
        let mut s = status(Unverified, RecoveryStatus::Enabled);
        // (device, identity exists, fresh login, skipped, want)
        let cases = [
            (Unverified, true, true, false, true),
            (Unverified, true, true, true, false),
            (Unverified, true, false, false, false),
            (Unverified, false, true, false, false),
            (Verified, true, true, false, false),
            (Unknown, true, true, false, false),
        ];
        for (device, identity, fresh, skipped, want) in cases {
            s.device = device;
            s.identity_exists = identity;
            assert_eq!(
                needs_identity_screen(&s, fresh, skipped),
                want,
                "{device:?} identity={identity} fresh={fresh} skipped={skipped}"
            );
        }
    }

    #[test]
    fn setup_finishes_only_when_ticked() {
        let mut setup = RecoverySetup::new(RecoveryKey::from("secret-key-x"), false);
        assert!(!can_finish_setup(&setup));
        setup.saved_ticked = true;
        assert!(can_finish_setup(&setup));
    }

    #[test]
    fn the_clipboard_is_cleared_only_while_it_still_holds_the_key() {
        let key = RecoveryKey::from("EsTc aaaa bbbb");
        assert!(should_clear_clipboard(Some("EsTc aaaa bbbb"), &key));
        assert!(!should_clear_clipboard(Some("something else"), &key));
        assert!(!should_clear_clipboard(Some("EsTc aaaa bbbb "), &key));
        assert!(!should_clear_clipboard(Some(""), &key));
        assert!(!should_clear_clipboard(None, &key));
    }

    #[test]
    fn the_visible_screen_follows_its_priority() {
        let mut m = SecurityModel::default();
        assert_eq!(m.visible(), Visible::Nothing);
        m.overlay = Some(Overlay::ConfirmIdentity);
        assert_eq!(m.visible(), Visible::Overlay(Overlay::ConfirmIdentity));
        m.reauth = Some(ReauthPrompt::new(
            twicecat_core::api::ReauthAction::ResetIdentity,
        ));
        assert_eq!(m.visible(), Visible::Reauth);
        m.setup = Some(RecoverySetup::new(RecoveryKey::from("secret-key-x"), false));
        assert_eq!(m.visible(), Visible::Key);
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)] // the model has no const-friendly constructor with these fields
    fn debug_prints_no_key_input_or_password() {
        let mut m = SecurityModel::default();
        m.setup = Some(RecoverySetup::new(RecoveryKey::from("secret-key-x"), false));
        m.restore_input = RecoveryKey::from("secret-input-x");
        m.copied = Some(RecoveryKey::from("secret-copied-x"));
        let mut prompt = ReauthPrompt::new(twicecat_core::api::ReauthAction::ResetIdentity);
        prompt.password = twicecat_core::api::Password::from("secret-pw-x");
        m.reauth = Some(prompt);
        let dbg = format!("{m:?}");
        for secret in [
            "secret-key-x",
            "secret-input-x",
            "secret-copied-x",
            "secret-pw-x",
        ] {
            assert!(!dbg.contains(secret), "{dbg}");
        }
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)] // as above: sets secret fields one by one
    fn clearing_secrets_drops_the_key_the_inputs_and_the_copy() {
        let mut m = SecurityModel::default();
        m.setup = Some(RecoverySetup::new(RecoveryKey::from("secret-key-x"), false));
        m.restore_input = RecoveryKey::from("secret-input-x");
        m.copied = Some(RecoveryKey::from("secret-copied-x"));
        m.reauth = Some(ReauthPrompt::new(
            twicecat_core::api::ReauthAction::ResetIdentity,
        ));
        m.clear_secrets();
        assert!(m.setup.is_none() && m.reauth.is_none() && m.copied.is_none());
        assert_eq!(m.restore_input.expose(), "");
    }
}
