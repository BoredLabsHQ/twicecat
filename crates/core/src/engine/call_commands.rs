//! The engine's call and audio commands.

use super::*;

impl Engine {
    pub(super) async fn call_command(&mut self, command: Command) {
        match command {
            Command::JoinCall { room_id, intent } => self.join_call(room_id, intent).await,
            Command::LeaveCall => {
                if self.call.is_some() {
                    self.end_call(false, true).await;
                } else {
                    self.emit(CoreEvent::Error(CoreError::NotInCall)).await;
                }
            }
            Command::SetMicMuted(muted) => {
                if self.call.is_some() {
                    self.mic_muted = muted;
                    self.apply_mute();
                } else {
                    self.emit(CoreEvent::Error(CoreError::NotInCall)).await;
                }
            }
            Command::SetDeafened(deafened) => {
                if self.call.is_some() {
                    self.deafened = deafened;
                    self.apply_mute();
                } else {
                    self.emit(CoreEvent::Error(CoreError::NotInCall)).await;
                }
            }
            Command::DeclineCall { room_id } => self.decline_call(room_id).await,
            Command::SilenceRinging => {
                if let Some(calls) = self.calls() {
                    calls.silence();
                }
            }
            _ => self.not_supported("this call command").await,
        }
    }

    pub(super) async fn audio_command(&mut self, command: Command) {
        match command {
            Command::GetAudioSettings => {
                let settings = self.audio_settings().await.clone();
                self.emit(CoreEvent::AudioSettings(settings)).await;
            }
            Command::ProbeGpuEnhancement => {
                let running = self
                    .audio_session
                    .as_ref()
                    .and_then(|s| s.enhancer_running());
                let events = self.events.clone();
                tokio::spawn(async move {
                    let available = tokio::task::spawn_blocking(|| {
                        twicecat_audio::default_model_dir()
                            .map(|dir| crate::gpu_enhancement::probe(&dir))
                            .unwrap_or_default()
                    })
                    .await
                    .unwrap_or_default();
                    let event = crate::api::GpuEnhancement { available, running };
                    let _ = events.send(CoreEvent::GpuEnhancement(event)).await;
                });
            }
            Command::UpdateAudioSettings(settings) => {
                self.store_audio_settings(settings.validated()).await;
            }
            Command::SetUserVolume {
                user_id,
                source,
                percent,
            } => {
                let mut settings = self.audio_settings().await.clone();
                settings
                    .volumes_of_mut(source)
                    .insert(user_id.clone(), percent);
                let settings = settings.validated();
                let applied = settings
                    .volumes_of(source)
                    .get(&user_id)
                    .copied()
                    .unwrap_or(100);
                self.store_audio_settings(settings).await;
                if let Some(call) = &self.call {
                    call.set_user_volume(&user_id, source, applied);
                }
            }
            Command::SetUserCleaning { user_id, cleaning } => {
                let mut settings = self.audio_settings().await.clone();
                settings.user_cleaning.insert(user_id, cleaning);
                self.store_audio_settings(settings.validated()).await;
            }
            Command::ListAudioDevices => self.list_audio_devices().await,
            Command::StartMicTest { loopback } => self.start_mic_test(loopback).await,
            Command::StopMicTest => {
                // The app may still ask after it sent `JoinCall`, whose audio
                // has replaced the test by then.
                if self
                    .audio_session
                    .as_ref()
                    .is_some_and(|s| s.mode() != Mode::Call)
                    && let Some(session) = self.audio_session.take()
                {
                    session.stop().await;
                }
                self.emit(CoreEvent::MicTest(None)).await;
            }
            Command::PushToTalk { pressed } => {
                if let Some(session) = &self.audio_session {
                    session.push_to_talk(pressed);
                }
            }
            _ => self.not_supported("this audio command").await,
        }
    }
}
