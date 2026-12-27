//! The engine's room, profile and notification-setting commands. They run in the
//! background, one job at a time.

use super::*;

impl Engine {
    pub(super) async fn room_command(&mut self, command: Command) {
        match command {
            Command::SetRoomTag { room_id, tag } => {
                self.room_job(room_id.clone(), ActionKind::RoomTag, |client| {
                    Ok(rooms::Job::Tag(joined_room(client, &room_id)?, tag))
                })
                .await;
            }
            Command::CreateRoom(request) => {
                self.room_job(RoomId::from(""), ActionKind::Rooms, |_| {
                    let request = rooms::create_room_request(&request)?;
                    Ok(rooms::Job::Create(Box::new(request)))
                })
                .await;
            }
            Command::CreateDm { user_id } => {
                self.room_job(RoomId::from(""), ActionKind::Rooms, |client| {
                    let user = parse_user_id(user_id.as_str())?;
                    if client.user_id() == Some(&user) {
                        return Err(CoreError::NotAllowed);
                    }
                    Ok(rooms::Job::Dm(user))
                })
                .await;
            }
            Command::JoinRoom { target, via } => {
                self.room_job(RoomId::from(""), ActionKind::Rooms, |_| {
                    let mut target =
                        rooms::parse_room_target(&target).ok_or(CoreError::NotAllowed)?;
                    target.via = rooms::merge_via(std::mem::take(&mut target.via), &via);
                    Ok(rooms::Job::Join(target))
                })
                .await;
            }
            Command::AcceptInvite { room_id } => {
                self.room_job(room_id.clone(), ActionKind::Rooms, |client| {
                    Ok(rooms::Job::Accept(invited_room(client, &room_id)?))
                })
                .await;
            }
            Command::DeclineInvite { room_id } => {
                self.room_job(room_id.clone(), ActionKind::Rooms, |client| {
                    Ok(rooms::Job::Decline(invited_room(client, &room_id)?))
                })
                .await;
            }
            Command::InviteUser { room_id, user_id } => {
                self.room_job(room_id.clone(), ActionKind::Rooms, |client| {
                    let user = parse_user_id(user_id.as_str())?;
                    Ok(rooms::Job::Invite(joined_room(client, &room_id)?, user))
                })
                .await;
            }
            Command::LeaveRoom { room_id } => self.leave_room(room_id).await,
            Command::OpenRoomDetails { room_id } => self.open_room_details(room_id).await,
            Command::SetRoomName { room_id, name } => {
                self.room_job(room_id.clone(), ActionKind::Rooms, |client| {
                    let name = rooms::clean_name(&name)?;
                    Ok(rooms::Job::Name(joined_room(client, &room_id)?, name))
                })
                .await;
            }
            Command::SetRoomTopic { room_id, topic } => {
                self.room_job(room_id.clone(), ActionKind::Rooms, |client| {
                    let topic = match topic {
                        Some(topic) => rooms::clean_topic(&topic)?,
                        None => None,
                    };
                    Ok(rooms::Job::Topic(
                        joined_room(client, &room_id)?,
                        topic.unwrap_or_default(),
                    ))
                })
                .await;
            }
            Command::SetRoomAvatar {
                room_id,
                data,
                mimetype,
            } => {
                self.room_job(room_id.clone(), ActionKind::Rooms, |client| {
                    let mime = rooms::check_image(data.as_bytes(), &mimetype)?;
                    Ok(rooms::Job::RoomAvatar(
                        joined_room(client, &room_id)?,
                        mime,
                        data.as_bytes().to_vec(),
                    ))
                })
                .await;
            }
            Command::EnableRoomEncryption { room_id } => {
                self.room_job(room_id.clone(), ActionKind::Rooms, |client| {
                    Ok(rooms::Job::Encrypt(joined_room(client, &room_id)?))
                })
                .await;
            }
            Command::ListRoomMembers { room_id } => {
                self.room_job(room_id.clone(), ActionKind::Rooms, |client| {
                    Ok(rooms::Job::Members(joined_room(client, &room_id)?))
                })
                .await;
            }
            _ => self.not_supported("this room command").await,
        }
    }

    pub(super) async fn profile_command(&mut self, command: Command) {
        match command {
            Command::SetDisplayName { name } => {
                self.room_job(RoomId::from(""), ActionKind::Profile, |_| {
                    Ok(rooms::Job::DisplayName(rooms::clean_name(&name)?))
                })
                .await;
            }
            Command::SetAvatar { data, mimetype } => {
                self.room_job(RoomId::from(""), ActionKind::Profile, |_| {
                    let mime = rooms::check_image(data.as_bytes(), &mimetype)?;
                    Ok(rooms::Job::OwnAvatar(mime, data.as_bytes().to_vec()))
                })
                .await;
            }
            Command::RemoveAvatar => {
                self.room_job(RoomId::from(""), ActionKind::Profile, |_| {
                    Ok(rooms::Job::RemoveOwnAvatar)
                })
                .await;
            }
            _ => self.not_supported("this profile command").await,
        }
    }

    pub(super) async fn notification_command(&mut self, command: Command) {
        match command {
            Command::SetRoomNotificationMode { room_id, mode } => {
                self.set_room_notification_mode(room_id, mode).await;
            }
            Command::SetDefaultNotificationMode { one_to_one, mode } => {
                self.notification_job(
                    RoomId::from(""),
                    Ok(notifications::Job::DefaultMode { one_to_one, mode }),
                )
                .await;
            }
            Command::AddKeyword { keyword } => {
                self.notification_job(
                    RoomId::from(""),
                    Ok(notifications::Job::AddKeyword(keyword)),
                )
                .await;
            }
            Command::RemoveKeyword { keyword } => {
                self.notification_job(
                    RoomId::from(""),
                    Ok(notifications::Job::RemoveKeyword(keyword)),
                )
                .await;
            }
            _ => self.not_supported("this notification command").await,
        }
    }
}
