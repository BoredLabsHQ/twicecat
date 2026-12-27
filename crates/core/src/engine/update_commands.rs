//! The engine's update commands. None waits for the network.

use super::*;

impl Engine {
    pub(super) async fn update_command(&mut self, command: Command) {
        match command {
            Command::CheckForUpdates => {
                let events = self.events.clone();
                tokio::spawn(async move {
                    if let Some(event) = crate::updates::check().await {
                        let _ = events.send(event).await;
                    }
                });
            }
            Command::ScheduleUpdateChecks { last_checked_at } => {
                if let Some(old) = self.update_checks.take() {
                    old.abort();
                }
                let events = self.events.clone();
                self.update_checks = Some(tokio::spawn(crate::updates::run_schedule(
                    last_checked_at,
                    crate::updates::unix_now,
                    crate::updates::check,
                    events,
                )));
            }
            Command::StopUpdateChecks => {
                if let Some(old) = self.update_checks.take() {
                    old.abort();
                }
            }
            Command::InstallUpdate => {
                let events = self.events.clone();
                tokio::spawn(async move {
                    let _ = events.send(crate::updates::install().await).await;
                });
            }
            _ => self.not_supported("this update command").await,
        }
    }
}
