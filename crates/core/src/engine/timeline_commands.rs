//! The engine's commands on the open room's timeline and its thread.

use super::*;

impl Engine {
    pub(super) async fn timeline_command(&mut self, command: Command) {
        match command {
            Command::Send(message) => {
                let room_id = message.room_id.clone();
                // A threaded message goes through the thread's timeline, which
                // adds the relation.
                let root = match message.thread_root.as_ref().map(parse_event_id) {
                    None => None,
                    Some(Ok(root)) => Some(root),
                    Some(Err(error)) => {
                        self.fail(room_id, ActionKind::Send, error).await;
                        return;
                    }
                };
                let target = root
                    .as_deref()
                    .map_or(TimelineTarget::Main, TimelineTarget::Thread);
                self.run_action_on(room_id, ActionKind::Send, target, |timeline| {
                    send_task(timeline, message)
                })
                .await;
            }
            Command::RetrySend { room_id, item_id } => {
                let target = TimelineTarget::Item(&item_id);
                self.run_action_on(room_id, ActionKind::Retry, target, |timeline| {
                    retry_task(timeline, item_id.clone())
                })
                .await;
            }
            Command::DiscardSend { room_id, item_id } => {
                let target = TimelineTarget::Item(&item_id);
                self.run_action_on(room_id, ActionKind::Discard, target, |timeline| {
                    discard_task(timeline, item_id.clone())
                })
                .await;
            }
            Command::Edit { item_id, message } => {
                let room_id = message.room_id.clone();
                let target = TimelineTarget::Item(&item_id);
                self.run_action_on(room_id, ActionKind::Edit, target, |timeline| {
                    edit_task(timeline, item_id.clone(), message)
                })
                .await;
            }
            Command::Redact {
                room_id,
                item_id,
                reason,
            } => {
                let target = TimelineTarget::Item(&item_id);
                self.run_action_on(room_id, ActionKind::Redact, target, |timeline| {
                    redact_task(timeline, item_id.clone(), reason)
                })
                .await;
            }
            Command::ToggleReaction {
                room_id,
                item_id,
                key,
            } => {
                let target = TimelineTarget::Item(&item_id);
                self.run_action_on(room_id, ActionKind::React, target, |timeline| {
                    react_task(timeline, item_id.clone(), key)
                })
                .await;
            }
            Command::SearchMembers { room_id, query } => {
                let query = MessageText::from(query);
                let events = self.events.clone();
                let synced = self
                    .active
                    .as_ref()
                    .and_then(|a| a.selected.as_ref())
                    .map(|s| s.members_synced.clone());
                self.run_action(room_id, ActionKind::Members, |timeline| {
                    // `run_action` only calls this with a selected room, so
                    // `synced` is present then.
                    members_task(timeline, synced.unwrap_or_default(), events, query)
                })
                .await;
            }
            Command::PaginateBackwards { room_id } => {
                let flag = self
                    .active
                    .as_ref()
                    .and_then(|a| a.selected.as_ref())
                    .map(|s| s.paginating.clone())
                    .unwrap_or_default();
                self.run_action(room_id, ActionKind::Paginate, |timeline| {
                    paginate_task(timeline, flag)
                })
                .await;
            }
            Command::MarkRead {
                room_id,
                fully_read,
            } => {
                self.run_action(room_id, ActionKind::Receipt, |timeline| {
                    mark_read_task(timeline, fully_read)
                })
                .await;
            }
            Command::MoveReadMarker { room_id } => {
                self.run_action(room_id, ActionKind::Receipt, move_marker_task)
                    .await;
            }
            Command::SetTyping { room_id, typing } => {
                self.run_action(room_id, ActionKind::Typing, |timeline| {
                    typing_task(timeline, typing)
                })
                .await;
            }
            _ => self.not_supported("this timeline command").await,
        }
    }
}
