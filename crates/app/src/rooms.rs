//! Rooms in the app: the create, direct message and join dialogs, the settings
//! and member panels, the user card, the join bar and the labels of pills.
//!
//! Names, topics, aliases, member names and typed IDs belong to people: nothing
//! here logs them and every `Debug` shows counts.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::LazyLock;

use iced::Task;
use iced::widget::operation;
use twicecat_core::api::AvatarId;
use twicecat_core::api::input::{
    MAX_INVITEES, MAX_NAME_CHARS, MAX_TOPIC_CHARS, has_unsafe_char, is_valid_alias_local_part,
};
use twicecat_core::api::{
    Command, CoreError, CreateRoomRequest, MediaBytes, MembershipView, MentionTarget, MessageText,
    PowerLevelView, Role, RoomDetailsView, RoomEncryption, RoomId, RoomMemberView, RoomSummary,
    RoomVisibility, TimelineItemKind, UserId,
};

use crate::blocking;
use crate::links::{parse_room_target, parse_user_id};
use crate::media::SavePath;
use crate::room_panel::{RoomPanelMessage, RoomPanelTab};
use crate::screens::room_dialogs::{CREATE_NAME_ID, DM_INPUT_ID, JOIN_INPUT_ID};
use crate::state::{App, Message};
use crate::text_safety::{name_or_placeholder, one_line_capped};
use crate::verification::elide_middle;

pub const MAX_ID_CHARS: usize = 256;

pub const MAX_PILL_CHARS: usize = 48;

/// The words are fixed; they never repeat the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormError {
    NameEmpty,
    NameTooLong,
    NameUnsafe,
    TopicTooLong,
    TopicUnsafe,
    AliasEmpty,
    AliasInvalid,
    TooManyInvitees,
    BadInvitee,
}

impl FormError {
    pub fn text(self) -> &'static str {
        match self {
            Self::NameEmpty => "Give the room a name.",
            Self::NameTooLong => "The name can have at most 255 characters.",
            Self::NameUnsafe => "The name has characters that cannot be used.",
            Self::TopicTooLong => "The topic can have at most 1,000 characters.",
            Self::TopicUnsafe => "The topic has characters that cannot be used.",
            Self::AliasEmpty => "A public room needs an address.",
            Self::AliasInvalid => {
                "The address can use a-z, 0-9 and . _ = - only, up to 64 characters."
            }
            Self::TooManyInvitees => "You can invite at most 100 people when creating a room.",
            Self::BadInvitee => "Invite people by their full user ID, such as @name:server.",
        }
    }
}

/// `Debug` shows lengths only.
#[derive(Clone, PartialEq, Eq)]
pub struct CreateRoomForm {
    pub name: String,
    pub topic: String,
    /// On by default, and not reversible later.
    pub encrypted: bool,
    pub public: bool,
    /// Without `#` and without the server.
    pub alias: String,
    /// User IDs separated by spaces, commas or lines.
    pub invitees: String,
}

impl Default for CreateRoomForm {
    fn default() -> Self {
        Self {
            name: String::new(),
            topic: String::new(),
            encrypted: true,
            public: false,
            alias: String::new(),
            invitees: String::new(),
        }
    }
}

impl fmt::Debug for CreateRoomForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreateRoomForm")
            .field("name", &self.name.len())
            .field("topic", &self.topic.len())
            .field("encrypted", &self.encrypted)
            .field("public", &self.public)
            .field("alias", &self.alias.len())
            .field("invitees", &self.invitees.len())
            .finish()
    }
}

impl CreateRoomForm {
    /// Checks the form as the core will.
    pub fn validate(&self) -> Result<CreateRoomRequest, FormError> {
        let name = check_name(&self.name)?;
        let topic = check_topic(&self.topic)?;
        let visibility = if self.public {
            let alias = self.alias.trim();
            if alias.is_empty() {
                return Err(FormError::AliasEmpty);
            }
            if !is_valid_alias_local_part(alias) {
                return Err(FormError::AliasInvalid);
            }
            RoomVisibility::Public {
                alias: alias.to_owned(),
            }
        } else {
            RoomVisibility::Private
        };
        Ok(CreateRoomRequest {
            name,
            topic,
            encrypted: self.encrypted,
            visibility,
            invitees: parse_invitees(&self.invitees)?,
        })
    }
}

pub fn check_name(name: &str) -> Result<String, FormError> {
    let name = name.trim();
    let count = name.chars().count();
    if count == 0 {
        return Err(FormError::NameEmpty);
    }
    if count > MAX_NAME_CHARS {
        return Err(FormError::NameTooLong);
    }
    if has_unsafe_char(name, false) {
        return Err(FormError::NameUnsafe);
    }
    Ok(name.to_owned())
}

/// Blank is `None`, which clears the topic.
pub fn check_topic(topic: &str) -> Result<Option<String>, FormError> {
    let topic = topic.trim();
    if topic.chars().count() > MAX_TOPIC_CHARS {
        return Err(FormError::TopicTooLong);
    }
    if has_unsafe_char(topic, true) {
        return Err(FormError::TopicUnsafe);
    }
    Ok((!topic.is_empty()).then(|| topic.to_owned()))
}

/// Separated by whitespace, commas or semicolons; each once, in order.
pub fn parse_invitees(text: &str) -> Result<Vec<UserId>, FormError> {
    let mut out: Vec<UserId> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        if word.is_empty() {
            continue;
        }
        let user = parse_user_id(word).ok_or(FormError::BadInvitee)?;
        if !out.contains(&user) {
            if out.len() >= MAX_INVITEES {
                return Err(FormError::TooManyInvitees);
            }
            out.push(user);
        }
    }
    Ok(out)
}

pub const MAX_MEMBER_CHARS: usize = 48;

/// The level is shown when it is not the role's usual one. `None` for a plain
/// member.
pub fn role_badge(member: &RoomMemberView) -> Option<String> {
    let role = match (member.role, member.power) {
        (Role::Creator, _) => Some("Creator".to_owned()),
        (Role::Admin, PowerLevelView::Level(n)) if n != 100 => Some(format!("Admin ({n})")),
        (Role::Admin, _) => Some("Admin".to_owned()),
        (Role::Moderator, PowerLevelView::Level(n)) if n != 50 => Some(format!("Moderator ({n})")),
        (Role::Moderator, _) => Some("Moderator".to_owned()),
        (Role::User, PowerLevelView::Level(n)) if n != 0 => Some(format!("Level {n}")),
        (Role::User, _) => None,
    };
    match (role, member.membership) {
        (role, MembershipView::Joined) => role,
        (Some(role), MembershipView::Invited) => Some(format!("{role}, invited")),
        (None, MembershipView::Invited) => Some("Invited".to_owned()),
    }
}

/// The sanitised name (the ID when there is none), then the ID.
pub fn member_lines(member: &RoomMemberView) -> (String, String) {
    let id = elide_middle(member.user_id.as_str(), MAX_MEMBER_CHARS);
    let name = match member
        .display_name
        .as_deref()
        .filter(|n| !n.trim().is_empty())
    {
        // A display name can be huge and is searched on every key, so only its
        // head is cleaned, with room for the characters the cleaning drops.
        Some(name) => {
            let head: String = name.chars().take(MAX_MEMBER_CHARS * 4).collect();
            name_or_placeholder(&head, MAX_MEMBER_CHARS)
        }
        None => id.clone(),
    };
    (name, id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberSection {
    /// The creator and everyone at level 100 or more.
    Admins,
    /// Level 50 or more.
    Moderators,
    Members,
    /// Whatever their level.
    Invited,
}

impl MemberSection {
    /// In the order drawn.
    pub const ALL: [Self; 4] = [Self::Admins, Self::Moderators, Self::Members, Self::Invited];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Admins => "Admins",
            Self::Moderators => "Moderators",
            Self::Members => "Members",
            Self::Invited => "Invited",
        }
    }

    /// From the core's `role`, not from the level.
    pub const fn of(member: &RoomMemberView) -> Self {
        match (member.membership, member.role) {
            (MembershipView::Invited, _) => Self::Invited,
            (MembershipView::Joined, Role::Creator | Role::Admin) => Self::Admins,
            (MembershipView::Joined, Role::Moderator) => Self::Moderators,
            (MembershipView::Joined, Role::User) => Self::Members,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberGroup {
    pub section: MemberSection,
    /// How many the section holds for the search, which can be more than
    /// `indices`.
    pub total: usize,
    /// The rows to draw, as indices into the member list.
    pub indices: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MemberPage {
    pub groups: Vec<MemberGroup>,
    pub matched: usize,
}

impl MemberPage {
    pub fn shown_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.groups.iter().flat_map(|g| g.indices.iter().copied())
    }
}

/// Part of the cleaned name or of the user ID. `query` is already folded.
fn member_matches(member: &RoomMemberView, query: &str) -> bool {
    let (name, _) = member_lines(member);
    // The whole user ID is searched, not the cut one a row draws.
    crate::switcher::fold(&name).contains(query)
        || crate::switcher::fold(member.user_id.as_str()).contains(query)
}

/// Sorts `members` into sections, at most `shown` rows in all. A blank `query`
/// matches everyone, and the creator comes first among the admins.
pub fn member_page(members: &[RoomMemberView], query: &str, shown: usize) -> MemberPage {
    let query = crate::switcher::fold(query.trim());
    let mut found: [Vec<usize>; 4] = Default::default();
    let mut matched = 0;
    for (at, member) in members.iter().enumerate() {
        if !query.is_empty() && !member_matches(member, &query) {
            continue;
        }
        matched += 1;
        found[MemberSection::of(member) as usize].push(at);
    }
    // Stable: the others stay as the core listed them.
    found[MemberSection::Admins as usize]
        .sort_by_key(|&at| !matches!(members[at].role, Role::Creator));
    let mut left = shown;
    let mut groups = Vec::new();
    for (section, indices) in MemberSection::ALL.into_iter().zip(found) {
        if indices.is_empty() {
            continue;
        }
        let total = indices.len();
        let take = total.min(left);
        left -= take;
        groups.push(MemberGroup {
            section,
            total,
            indices: indices.into_iter().take(take).collect(),
        });
    }
    MemberPage { groups, matched }
}

/// What leaving a room costs; each field is a line of the confirmation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LeaveWarning {
    pub encrypted: bool,
    /// The only admin, while others stay.
    pub last_admin: bool,
    pub only_member: bool,
    /// The room or its members are not known yet, so the checks are incomplete.
    pub unknown: bool,
}

impl LeaveWarning {
    pub fn lines(&self) -> Vec<&'static str> {
        let mut lines = Vec::new();
        if self.encrypted {
            lines.push(
                "This room is encrypted. If you leave, you may not be able to read its \
                 earlier messages again, even if you join back.",
            );
        }
        if self.last_admin {
            lines.push(
                "You are the only admin. After you leave, nobody can change the room's \
                 roles.",
            );
        }
        if self.only_member {
            lines.push("You are the only member. The room will be empty after you leave.");
        }
        if self.unknown {
            lines.push(
                "Twicecat could not check whether this room is encrypted or whether you \
                 are its last admin.",
            );
        }
        lines
    }
}

/// `Unknown` when the room is not in the list.
pub fn room_encryption(rooms: &[RoomSummary], room: &RoomId) -> RoomEncryption {
    rooms
        .iter()
        .find(|r| r.id == *room)
        .map_or(RoomEncryption::Unknown, |r| r.encryption)
}

pub fn leave_warning(
    details: Option<&RoomDetailsView>,
    members: Option<&[RoomMemberView]>,
    own: Option<&UserId>,
) -> LeaveWarning {
    let (Some(details), Some(members), Some(own)) = (details, members, own) else {
        return LeaveWarning {
            encrypted: details.is_some_and(|d| d.is_encrypted),
            unknown: true,
            ..LeaveWarning::default()
        };
    };
    let is_admin = |m: &RoomMemberView| matches!(m.role, Role::Admin | Role::Creator);
    let others = members
        .iter()
        .filter(|m| m.membership == MembershipView::Joined && m.user_id != *own);
    let mut other_members = 0usize;
    let mut other_admins = 0usize;
    for member in others {
        other_members += 1;
        if is_admin(member) {
            other_admins += 1;
        }
    }
    let own_admin = members
        .iter()
        .any(|m| m.user_id == *own && m.membership == MembershipView::Joined && is_admin(m));
    LeaveWarning {
        encrypted: details.is_encrypted,
        last_admin: own_admin && other_members > 0 && other_admins == 0,
        only_member: other_members == 0,
        unknown: false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PillLabel {
    pub text: String,
    /// The full ID, for a tooltip or the user card.
    pub id: String,
}

/// Built from the target, never from the label the sender wrote: a sender can
/// name anyone. Known users and rooms show their name, others their ID or
/// alias.
pub fn pill_label(
    target: &MentionTarget,
    members: &[RoomMemberView],
    rooms: &[RoomSummary],
) -> PillLabel {
    match target {
        MentionTarget::User(user) => {
            let name = members
                .iter()
                .find(|m| m.user_id == *user)
                .and_then(|m| m.display_name.as_deref())
                .filter(|name| !name.trim().is_empty());
            PillLabel {
                text: match name {
                    Some(name) => name_or_placeholder(name, MAX_PILL_CHARS),
                    None => elide_middle(user.as_str(), MAX_PILL_CHARS),
                },
                id: one_line_capped(user.as_str(), MAX_ID_CHARS),
            }
        }
        MentionTarget::Room(room) => {
            let name = rooms
                .iter()
                .find(|r| r.id.as_str() == room)
                .map(|r| r.name.as_str())
                .filter(|name| !name.trim().is_empty());
            PillLabel {
                text: match name {
                    Some(name) => name_or_placeholder(name, MAX_PILL_CHARS),
                    None => elide_middle(room, MAX_PILL_CHARS),
                },
                id: one_line_capped(room, MAX_ID_CHARS),
            }
        }
    }
}

/// By role (creator first), then name ignoring case, with nameless members last
/// by ID.
pub fn sort_members(members: &mut [RoomMemberView]) {
    fn key(m: &RoomMemberView) -> (bool, String) {
        match m.display_name.as_deref().filter(|n| !n.trim().is_empty()) {
            Some(name) => (false, name.to_lowercase()),
            None => (true, m.user_id.as_str().to_lowercase()),
        }
    }
    members.sort_by(|a, b| {
        a.role
            .cmp(&b.role)
            .then_with(|| key(a).cmp(&key(b)))
            .then_with(|| a.user_id.as_str().cmp(b.user_id.as_str()))
    });
}

#[derive(Debug, Clone)]
pub enum Dialog {
    Create(CreateDialog),
    Dm(InputDialog),
    Join(InputDialog),
}

#[derive(Debug, Clone)]
pub struct CreateDialog {
    pub form: CreateRoomForm,
    pub error: Option<&'static str>,
    /// The command was sent and the core has not answered.
    pub busy: bool,
}

#[derive(Clone)]
pub struct InputDialog {
    pub input: String,
    pub error: Option<&'static str>,
    pub busy: bool,
}

impl fmt::Debug for InputDialog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InputDialog")
            .field("input", &self.input.len())
            .field("error", &self.error)
            .field("busy", &self.busy)
            .finish()
    }
}

impl InputDialog {
    fn new() -> Self {
        Self {
            input: String::new(),
            error: None,
            busy: false,
        }
    }
}

#[derive(Clone)]
pub struct SettingsPanel {
    pub room: RoomId,
    pub name: String,
    pub topic: String,
    /// The user changed it, so a new report from the core does not overwrite
    /// it.
    pub name_edited: bool,
    pub topic_edited: bool,
    pub encrypt_ask: bool,
    pub leave_ask: bool,
    /// A picture is being read or sent.
    pub avatar_busy: bool,
    /// Why the last change failed.
    pub error: Option<&'static str>,
}

impl fmt::Debug for SettingsPanel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SettingsPanel")
            .field("room", &self.room)
            .field("name", &self.name.len())
            .field("topic", &self.topic.len())
            .field("encrypt_ask", &self.encrypt_ask)
            .field("leave_ask", &self.leave_ask)
            .field("avatar_busy", &self.avatar_busy)
            .finish_non_exhaustive()
    }
}

/// Members shown at first; **Show more** adds twice as many.
pub const MEMBERS_PAGE: usize = 100;
pub const MAX_MEMBER_SEARCH_CHARS: usize = 64;

#[derive(Clone)]
pub struct MembersPanel {
    pub room: RoomId,
    pub invite: String,
    pub shown: usize,
    pub status: Option<&'static str>,
}

impl fmt::Debug for MembersPanel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MembersPanel")
            .field("room", &self.room)
            .field("invite", &self.invite.len())
            .field("shown", &self.shown)
            .finish_non_exhaustive()
    }
}

/// The members of the open room, as the core last listed them.
#[derive(Clone)]
pub struct KnownMembers {
    pub room: RoomId,
    /// Sorted by role, then name.
    pub members: Vec<RoomMemberView>,
    /// The room has more members than the list holds.
    pub truncated: bool,
    /// Built once with the list, so looking a sender up needs no scan.
    avatars: MemberAvatars,
}

pub type MemberAvatars = HashMap<UserId, AvatarId>;

pub fn no_member_avatars() -> &'static MemberAvatars {
    static EMPTY: LazyLock<MemberAvatars> = LazyLock::new(HashMap::new);
    &EMPTY
}

impl KnownMembers {
    pub fn new(room: RoomId, members: Vec<RoomMemberView>, truncated: bool) -> Self {
        // The first row of a user wins, as in the member list itself.
        let mut avatars = MemberAvatars::new();
        for m in &members {
            if let Some(avatar) = &m.avatar {
                avatars
                    .entry(m.user_id.clone())
                    .or_insert_with(|| avatar.clone());
            }
        }
        Self {
            room,
            members,
            truncated,
            avatars,
        }
    }

    pub fn avatars(&self) -> &MemberAvatars {
        &self.avatars
    }
}

impl fmt::Debug for KnownMembers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KnownMembers")
            .field("room", &self.room)
            .field("members", &self.members.len())
            .field("truncated", &self.truncated)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserCard {
    /// The user the pill points at, not what its label said.
    pub user: UserId,
    pub busy: bool,
    pub error: Option<&'static str>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct JoinBar {
    /// `!id:server` or `#alias:server`.
    pub id: String,
    /// Servers to try.
    pub via: Vec<String>,
    pub busy: bool,
}

impl fmt::Debug for JoinBar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JoinBar")
            .field("id", &"<redacted>")
            .field("busy", &self.busy)
            .finish()
    }
}

#[derive(Default)]
pub struct RoomsModel {
    pub dialog: Option<Dialog>,
    pub settings: Option<SettingsPanel>,
    pub members_panel: Option<MembersPanel>,
    pub details: Option<RoomDetailsView>,
    pub known: Option<KnownMembers>,
    /// Asked for once per room selection.
    pub members_requested: Option<RoomId>,
    /// View state only: it is sent nowhere.
    pub member_search: String,
    pub card: Option<UserCard>,
    pub join_bar: Option<JoinBar>,
    /// A room just created or joined, to select once the list has it.
    pub select_when_listed: Option<RoomId>,
    /// Invitations whose answer was sent and not yet seen.
    pub invite_busy: HashSet<RoomId>,
}

impl fmt::Debug for RoomsModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoomsModel")
            .field("dialog", &self.dialog)
            .field("settings", &self.settings)
            .field("members_panel", &self.members_panel)
            .field("details", &self.details.is_some())
            .field("known", &self.known)
            .field("member_search", &self.member_search.chars().count())
            .field("card", &self.card.is_some())
            .field("join_bar", &self.join_bar)
            .field("select_when_listed", &self.select_when_listed.is_some())
            .field("invite_busy", &self.invite_busy.len())
            .finish()
    }
}

impl RoomsModel {
    /// Dialogs stay.
    pub fn reset_room(&mut self) {
        self.settings = None;
        self.members_panel = None;
        self.details = None;
        self.known = None;
        self.members_requested = None;
        self.card = None;
        self.join_bar = None;
    }

    /// The room's details stay while the Info tab needs them.
    pub fn close_members(&mut self) {
        self.members_panel = None;
        if self.settings.is_none() {
            self.details = None;
        }
    }

    /// The room's details stay while the Members tab needs them.
    pub fn close_info(&mut self) {
        self.settings = None;
        if self.members_panel.is_none() {
            self.details = None;
        }
    }

    /// The Members and Info tabs are side panels and cover nothing.
    pub fn overlay_open(&self) -> bool {
        self.dialog.is_some() || self.card.is_some()
    }

    /// A question about something that cannot be undone (turn encryption on,
    /// leave). Esc cancels it before it closes the panel.
    pub fn question_open(&self) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|panel| panel.encrypt_ask || panel.leave_ask)
    }
}

/// Typed text is `MessageText`, which hides it from `Debug`.
#[derive(Debug, Clone)]
pub enum RoomsMessage {
    OpenCreate,
    OpenDm,
    OpenJoin,
    CloseDialog,
    CreateName(MessageText),
    CreateTopic(MessageText),
    CreateEncrypted(bool),
    CreatePublic(bool),
    CreateAlias(MessageText),
    CreateInvitees(MessageText),
    CreateSubmit,
    DmInput(MessageText),
    DmSubmit,
    JoinInput(MessageText),
    JoinSubmit,
    Accept(RoomId),
    Decline(RoomId),
    OpenSettings,
    NameInput(MessageText),
    TopicInput(MessageText),
    SaveName,
    SaveTopic,
    ChooseAvatar,
    /// The path is redacted in `Debug`.
    AvatarPicked(Option<SavePath>),
    AvatarReady {
        /// The room it was meant for.
        room: RoomId,
        result: Result<Box<AvatarUpload>, AvatarRefusal>,
    },
    EncryptAsk,
    EncryptConfirm,
    EncryptCancel,
    LeaveAsk,
    LeaveConfirm,
    LeaveCancel,
    OpenMembers,
    CloseMembers,
    MemberSearch(MessageText),
    InviteInput(MessageText),
    InviteSubmit,
    ShowMoreMembers,
    CardMessage,
    CardClose,
    JoinBarJoin,
    JoinBarCancel,
    Escape,
}

/// The core's text is never shown: it can name rooms and users.
pub fn failure_text(error: &CoreError) -> &'static str {
    match error {
        CoreError::NotAllowed => "Not allowed: check the details and your permissions.",
        CoreError::Busy => "Another room action is still running. Try again in a moment.",
        CoreError::Network(_) => "The server could not be reached.",
        CoreError::UnknownRoom(_) | CoreError::NoRoomSelected => "That room is not available.",
        _ => "That did not work. The server may have refused it.",
    }
}

impl App {
    pub(crate) fn on_rooms(&mut self, message: RoomsMessage) -> Task<Message> {
        use RoomsMessage as R;
        match message {
            R::OpenCreate => {
                self.rooms_ui.dialog = Some(Dialog::Create(CreateDialog {
                    form: CreateRoomForm::default(),
                    error: None,
                    busy: false,
                }));
                operation::focus(CREATE_NAME_ID)
            }
            R::OpenDm => {
                self.rooms_ui.dialog = Some(Dialog::Dm(InputDialog::new()));
                operation::focus(DM_INPUT_ID)
            }
            R::OpenJoin => {
                self.rooms_ui.dialog = Some(Dialog::Join(InputDialog::new()));
                operation::focus(JOIN_INPUT_ID)
            }
            R::CloseDialog => {
                self.rooms_ui.dialog = None;
                Task::none()
            }
            R::CreateName(text) => self.edit_create(|form| form.name = text.expose().to_owned()),
            R::CreateTopic(text) => self.edit_create(|form| form.topic = text.expose().to_owned()),
            R::CreateEncrypted(on) => self.edit_create(|form| form.encrypted = on),
            R::CreatePublic(on) => self.edit_create(|form| form.public = on),
            R::CreateAlias(text) => self.edit_create(|form| form.alias = text.expose().to_owned()),
            R::CreateInvitees(text) => {
                self.edit_create(|form| form.invitees = text.expose().to_owned())
            }
            R::CreateSubmit => self.create_submit(),
            R::DmInput(text) => self.edit_input(|dialog| matches!(dialog, Dialog::Dm(_)), text),
            R::DmSubmit => self.dm_submit(),
            R::JoinInput(text) => self.edit_input(|dialog| matches!(dialog, Dialog::Join(_)), text),
            R::JoinSubmit => self.join_submit(),
            R::Accept(room) => self.answer_invite(room, true),
            R::Decline(room) => self.answer_invite(room, false),
            R::OpenSettings => self.toggle_settings(),
            R::NameInput(text) => {
                if let Some(panel) = &mut self.rooms_ui.settings {
                    panel.name = text.expose().to_owned();
                    panel.name_edited = true;
                    panel.error = None;
                }
                Task::none()
            }
            R::TopicInput(text) => {
                if let Some(panel) = &mut self.rooms_ui.settings {
                    panel.topic = text.expose().to_owned();
                    panel.topic_edited = true;
                    panel.error = None;
                }
                Task::none()
            }
            R::SaveName => self.save_name(),
            R::SaveTopic => self.save_topic(),
            R::ChooseAvatar => self.choose_avatar(),
            R::AvatarPicked(path) => self.avatar_picked(path),
            R::AvatarReady { room, result } => self.avatar_ready(&room, result),
            R::EncryptAsk => {
                let allowed = self.encryption_allowed();
                if let Some(panel) = &mut self.rooms_ui.settings
                    && allowed
                {
                    panel.encrypt_ask = true;
                }
                Task::none()
            }
            R::EncryptCancel => {
                if let Some(panel) = &mut self.rooms_ui.settings {
                    panel.encrypt_ask = false;
                }
                Task::none()
            }
            R::EncryptConfirm => self.encrypt_confirm(),
            R::LeaveAsk => {
                if let Some(panel) = &mut self.rooms_ui.settings {
                    panel.leave_ask = true;
                }
                Task::none()
            }
            R::LeaveCancel => {
                if let Some(panel) = &mut self.rooms_ui.settings {
                    panel.leave_ask = false;
                }
                Task::none()
            }
            R::LeaveConfirm => self.leave_confirm(),
            R::OpenMembers => self.toggle_members(),
            R::CloseMembers => {
                if self.room_panel.tab == RoomPanelTab::Members {
                    self.on_room_panel(RoomPanelMessage::Close)
                } else {
                    Task::none()
                }
            }
            R::MemberSearch(text) => {
                if self.rooms_ui.members_panel.is_some() {
                    self.rooms_ui.member_search = text
                        .expose()
                        .chars()
                        .take(MAX_MEMBER_SEARCH_CHARS)
                        .collect();
                    // A narrower search starts from its first page.
                    if let Some(panel) = &mut self.rooms_ui.members_panel {
                        panel.shown = MEMBERS_PAGE;
                    }
                    return self.fetch_member_avatars();
                }
                Task::none()
            }
            R::InviteInput(text) => {
                if let Some(panel) = &mut self.rooms_ui.members_panel {
                    panel.invite = text.expose().to_owned();
                    panel.status = None;
                }
                Task::none()
            }
            R::InviteSubmit => self.invite_submit(),
            R::ShowMoreMembers => {
                let total = self.rooms_ui.known.as_ref().map_or(0, |k| k.members.len());
                if let Some(panel) = &mut self.rooms_ui.members_panel {
                    panel.shown = (panel.shown + 2 * MEMBERS_PAGE).min(total.max(MEMBERS_PAGE));
                }
                self.fetch_member_avatars()
            }
            R::CardMessage => self.card_message(),
            R::CardClose => {
                self.rooms_ui.card = None;
                Task::none()
            }
            R::JoinBarJoin => self.join_bar_join(),
            R::JoinBarCancel => {
                self.rooms_ui.join_bar = None;
                Task::none()
            }
            R::Escape => {
                self.escape();
                Task::none()
            }
        }
    }

    fn edit_create(&mut self, edit: impl FnOnce(&mut CreateRoomForm)) -> Task<Message> {
        if let Some(Dialog::Create(dialog)) = &mut self.rooms_ui.dialog {
            edit(&mut dialog.form);
            dialog.error = None;
        }
        Task::none()
    }

    fn edit_input(&mut self, is_open: fn(&Dialog) -> bool, text: MessageText) -> Task<Message> {
        if let Some(dialog) = &mut self.rooms_ui.dialog
            && is_open(dialog)
            && let Dialog::Dm(d) | Dialog::Join(d) = dialog
        {
            d.input = text.expose().to_owned();
            d.error = None;
        }
        Task::none()
    }

    fn create_submit(&mut self) -> Task<Message> {
        let Some(Dialog::Create(dialog)) = &mut self.rooms_ui.dialog else {
            return Task::none();
        };
        if dialog.busy {
            return Task::none();
        }
        match dialog.form.validate() {
            Ok(request) => {
                dialog.busy = true;
                dialog.error = None;
                self.send(Command::CreateRoom(request))
            }
            Err(error) => {
                dialog.error = Some(error.text());
                Task::none()
            }
        }
    }

    fn dm_submit(&mut self) -> Task<Message> {
        let own = self.user_id.clone();
        let Some(Dialog::Dm(dialog)) = &mut self.rooms_ui.dialog else {
            return Task::none();
        };
        if dialog.busy {
            return Task::none();
        }
        match parse_user_id(&dialog.input) {
            Some(user) if own.as_ref() != Some(&user) => {
                dialog.busy = true;
                dialog.error = None;
                self.send(Command::CreateDm { user_id: user })
            }
            Some(_) => {
                dialog.error = Some("That is your own user ID.");
                Task::none()
            }
            None => {
                dialog.error = Some(USER_ID_HELP);
                Task::none()
            }
        }
    }

    fn join_submit(&mut self) -> Task<Message> {
        let Some(Dialog::Join(dialog)) = &mut self.rooms_ui.dialog else {
            return Task::none();
        };
        if dialog.busy {
            return Task::none();
        }
        match parse_room_target(&dialog.input) {
            Some(target) => {
                dialog.busy = true;
                dialog.error = None;
                self.send(Command::JoinRoom {
                    target: target.id,
                    via: target.via,
                })
            }
            None => {
                dialog.error = Some(
                    "Enter an address such as #room:server, a room ID such as !id:server, \
                     or a matrix.to link.",
                );
                Task::none()
            }
        }
    }

    /// Sent once until answered.
    fn answer_invite(&mut self, room: RoomId, accept: bool) -> Task<Message> {
        let invited = self.rooms.iter().any(|r| r.id == room && r.is_invite);
        if !invited || !self.rooms_ui.invite_busy.insert(room.clone()) {
            return Task::none();
        }
        self.send(if accept {
            Command::AcceptInvite { room_id: room }
        } else {
            Command::DeclineInvite { room_id: room }
        })
    }

    /// As the room list has it; `Unknown` when the room is not in the list.
    pub fn settings_encryption(&self) -> RoomEncryption {
        self.rooms_ui
            .settings
            .as_ref()
            .map_or(RoomEncryption::Unknown, |panel| {
                room_encryption(&self.rooms, &panel.room)
            })
    }

    /// Only for a room known to be unencrypted, and only with the permission.
    fn encryption_allowed(&self) -> bool {
        self.settings_encryption() == RoomEncryption::NotEncrypted
            && self
                .settings_details()
                .is_some_and(|d| d.permissions.can_enable_encryption)
    }

    fn settings_details(&self) -> Option<&RoomDetailsView> {
        let panel = self.rooms_ui.settings.as_ref()?;
        self.rooms_ui
            .details
            .as_ref()
            .filter(|d| d.room_id == panel.room)
    }

    /// The open room, unless it is an invitation.
    pub(crate) fn panel_room(&self) -> Option<RoomId> {
        let id = self.selected.as_ref()?;
        self.rooms
            .iter()
            .find(|r| r.id == *id && !r.is_invite)
            .map(|r| r.id.clone())
    }

    /// Closes the panel when Info is already shown.
    fn toggle_settings(&mut self) -> Task<Message> {
        if self.panel_room().is_none() {
            return Task::none();
        }
        if self.room_panel_shown()
            && self.room_panel.tab == RoomPanelTab::Info
            && self.rooms_ui.settings.is_some()
        {
            return self.on_room_panel(RoomPanelMessage::Close);
        }
        self.on_room_panel(RoomPanelMessage::Open(RoomPanelTab::Info))
    }

    pub(crate) fn open_info(&mut self) -> Task<Message> {
        let Some(room) = self.panel_room() else {
            return Task::none();
        };
        if self
            .rooms_ui
            .details
            .as_ref()
            .is_some_and(|d| d.room_id != room)
        {
            self.rooms_ui.details = None;
        }
        self.rooms_ui.settings = Some(SettingsPanel {
            room: room.clone(),
            name: String::new(),
            topic: String::new(),
            name_edited: false,
            topic_edited: false,
            encrypt_ask: false,
            leave_ask: false,
            avatar_busy: false,
            error: None,
        });
        self.rooms_ui.members_requested = Some(room.clone());
        Task::batch([
            self.send(Command::OpenRoomDetails {
                room_id: room.clone(),
            }),
            self.send(Command::ListRoomMembers { room_id: room }),
        ])
    }

    fn save_name(&mut self) -> Task<Message> {
        let allowed = self
            .settings_details()
            .is_some_and(|d| d.permissions.can_set_name);
        let Some(panel) = &mut self.rooms_ui.settings else {
            return Task::none();
        };
        if !allowed {
            return Task::none();
        }
        match check_name(&panel.name) {
            Ok(name) => {
                panel.name_edited = false;
                panel.error = None;
                let room_id = panel.room.clone();
                self.send(Command::SetRoomName { room_id, name })
            }
            Err(error) => {
                panel.error = Some(error.text());
                Task::none()
            }
        }
    }

    fn save_topic(&mut self) -> Task<Message> {
        let allowed = self
            .settings_details()
            .is_some_and(|d| d.permissions.can_set_topic);
        let Some(panel) = &mut self.rooms_ui.settings else {
            return Task::none();
        };
        if !allowed {
            return Task::none();
        }
        match check_topic(&panel.topic) {
            Ok(topic) => {
                panel.topic_edited = false;
                panel.error = None;
                let room_id = panel.room.clone();
                self.send(Command::SetRoomTopic { room_id, topic })
            }
            Err(error) => {
                panel.error = Some(error.text());
                Task::none()
            }
        }
    }

    fn choose_avatar(&mut self) -> Task<Message> {
        let allowed = self
            .settings_details()
            .is_some_and(|d| d.permissions.can_set_avatar);
        let Some(panel) = &mut self.rooms_ui.settings else {
            return Task::none();
        };
        if !allowed || panel.avatar_busy {
            return Task::none();
        }
        panel.avatar_busy = true;
        panel.error = None;
        self.dialogs
            .pick_image()
            .map(|path| Message::Rooms(RoomsMessage::AvatarPicked(path.map(SavePath::from))))
    }

    /// Reads and scales the picture off the UI thread.
    fn avatar_picked(&mut self, path: Option<SavePath>) -> Task<Message> {
        let Some(panel) = &mut self.rooms_ui.settings else {
            return Task::none();
        };
        let Some(path) = path else {
            panel.avatar_busy = false;
            return Task::none();
        };
        panel.avatar_busy = true;
        let room = panel.room.clone();
        let path = path.as_path().to_path_buf();
        Task::future(async move {
            let result = match blocking::run(move || read_avatar_file(&path)).await {
                Some(Ok(upload)) => Ok(Box::new(upload)),
                Some(Err(refusal)) => Err(refusal),
                None => Err(AvatarRefusal::Unreadable),
            };
            Message::Rooms(RoomsMessage::AvatarReady { room, result })
        })
    }

    fn avatar_ready(
        &mut self,
        room: &RoomId,
        result: Result<Box<AvatarUpload>, AvatarRefusal>,
    ) -> Task<Message> {
        let Some(panel) = &mut self.rooms_ui.settings else {
            return Task::none();
        };
        if panel.room != *room || !panel.avatar_busy {
            return Task::none();
        }
        panel.avatar_busy = false;
        match result {
            Ok(upload) => {
                let upload = *upload;
                self.send(Command::SetRoomAvatar {
                    room_id: room.clone(),
                    data: MediaBytes::from(upload.data),
                    mimetype: upload.mimetype.to_owned(),
                })
            }
            Err(refusal) => {
                panel.error = Some(refusal.text());
                Task::none()
            }
        }
    }

    fn encrypt_confirm(&mut self) -> Task<Message> {
        let allowed = self.encryption_allowed();
        let Some(panel) = &mut self.rooms_ui.settings else {
            return Task::none();
        };
        if !panel.encrypt_ask || !allowed {
            return Task::none();
        }
        panel.encrypt_ask = false;
        let room_id = panel.room.clone();
        self.send(Command::EnableRoomEncryption { room_id })
    }

    /// The room stays in the list until the next sync says it is left.
    fn leave_confirm(&mut self) -> Task<Message> {
        let Some(panel) = &self.rooms_ui.settings else {
            return Task::none();
        };
        if !panel.leave_ask {
            return Task::none();
        }
        let room_id = panel.room.clone();
        let task = self.send(Command::LeaveRoom {
            room_id: room_id.clone(),
        });
        if self.selected.as_ref() == Some(&room_id) {
            self.deselect();
        }
        self.rooms_ui.reset_room();
        task
    }

    /// Closes the panel when Members is already shown.
    fn toggle_members(&mut self) -> Task<Message> {
        if self.panel_room().is_none() {
            return Task::none();
        }
        if self.room_panel_shown()
            && self.room_panel.tab == RoomPanelTab::Members
            && self.rooms_ui.members_panel.is_some()
        {
            return self.on_room_panel(RoomPanelMessage::Close);
        }
        self.on_room_panel(RoomPanelMessage::Open(RoomPanelTab::Members))
    }

    pub(crate) fn open_members(&mut self) -> Task<Message> {
        let Some(room) = self.panel_room() else {
            return Task::none();
        };
        self.rooms_ui.settings = None;
        if self
            .rooms_ui
            .details
            .as_ref()
            .is_some_and(|d| d.room_id != room)
        {
            self.rooms_ui.details = None;
        }
        self.rooms_ui.member_search.clear();
        self.rooms_ui.members_panel = Some(MembersPanel {
            room: room.clone(),
            invite: String::new(),
            shown: MEMBERS_PAGE,
            status: None,
        });
        self.rooms_ui.members_requested = Some(room.clone());
        Task::batch([
            self.send(Command::OpenRoomDetails {
                room_id: room.clone(),
            }),
            self.send(Command::ListRoomMembers { room_id: room }),
            self.fetch_member_avatars(),
        ])
    }

    fn invite_submit(&mut self) -> Task<Message> {
        let can_invite = self
            .rooms_ui
            .members_panel
            .as_ref()
            .and_then(|panel| {
                self.rooms_ui
                    .details
                    .as_ref()
                    .filter(|d| d.room_id == panel.room)
            })
            .is_some_and(|d| d.permissions.can_invite);
        let Some(panel) = &mut self.rooms_ui.members_panel else {
            return Task::none();
        };
        if !can_invite {
            return Task::none();
        }
        let Some(user) = parse_user_id(&panel.invite) else {
            panel.status = Some(USER_ID_HELP);
            return Task::none();
        };
        panel.invite.clear();
        panel.status = Some("Invitation requested.");
        let room_id = panel.room.clone();
        self.send(Command::InviteUser {
            room_id,
            user_id: user,
        })
    }

    fn card_message(&mut self) -> Task<Message> {
        let Some(card) = &mut self.rooms_ui.card else {
            return Task::none();
        };
        if card.busy {
            return Task::none();
        }
        card.busy = true;
        card.error = None;
        let user_id = card.user.clone();
        self.send(Command::CreateDm { user_id })
    }

    fn join_bar_join(&mut self) -> Task<Message> {
        let Some(bar) = &mut self.rooms_ui.join_bar else {
            return Task::none();
        };
        if bar.busy {
            return Task::none();
        }
        bar.busy = true;
        let (target, via) = (bar.id.clone(), bar.via.clone());
        self.send(Command::JoinRoom { target, via })
    }

    /// Closes the topmost: the dialog, the card, the questions of the Info tab,
    /// then the join bar. The panel has its own Esc turn.
    fn escape(&mut self) {
        let ui = &mut self.rooms_ui;
        if ui.dialog.is_some() {
            ui.dialog = None;
        } else if ui.card.is_some() {
            ui.card = None;
        } else if let Some(panel) = &mut ui.settings
            && (panel.encrypt_ask || panel.leave_ask)
        {
            panel.encrypt_ask = false;
            panel.leave_ask = false;
        } else if ui.join_bar.is_some() {
            ui.join_bar = None;
        }
    }

    pub(crate) fn on_room_created(&mut self, room: RoomId) -> Task<Message> {
        if matches!(
            self.rooms_ui.dialog,
            Some(Dialog::Create(_) | Dialog::Dm(_))
        ) {
            self.rooms_ui.dialog = None;
        }
        self.rooms_ui.card = None;
        self.select_when_listed(room)
    }

    pub(crate) fn on_room_joined(&mut self, room: RoomId) -> Task<Message> {
        if matches!(self.rooms_ui.dialog, Some(Dialog::Join(_))) {
            self.rooms_ui.dialog = None;
        }
        self.rooms_ui.join_bar = None;
        self.rooms_ui.invite_busy.remove(&room);
        self.select_when_listed(room)
    }

    fn select_when_listed(&mut self, room: RoomId) -> Task<Message> {
        if crate::room_list::contains(&self.rooms, &room) {
            self.rooms_ui.select_when_listed = None;
            self.update(Message::SelectRoom(room))
        } else {
            self.rooms_ui.select_when_listed = Some(room);
            Task::none()
        }
    }

    pub(crate) fn on_room_details(&mut self, details: RoomDetailsView) -> Task<Message> {
        let wanted = self
            .rooms_ui
            .settings
            .as_ref()
            .map(|p| &p.room)
            .or(self.rooms_ui.members_panel.as_ref().map(|p| &p.room))
            .is_some_and(|room| *room == details.room_id);
        if !wanted {
            return Task::none();
        }
        if let Some(panel) = &mut self.rooms_ui.settings {
            if !panel.name_edited {
                panel.name.clone_from(&details.name);
            }
            if !panel.topic_edited {
                panel.topic = details.topic.clone().unwrap_or_default();
            }
        }
        let avatar = details.avatar.clone();
        self.rooms_ui.details = Some(details);
        let ids = self.avatars.take_unrequested(avatar);
        if ids.is_empty() {
            Task::none()
        } else {
            self.send(Command::FetchAvatars(ids))
        }
    }

    /// Kept for pills, the leave warning and the panel, and for the
    /// participants panel when it is the call's room.
    pub(crate) fn on_room_members(
        &mut self,
        room: RoomId,
        mut members: Vec<RoomMemberView>,
        truncated: bool,
    ) -> Task<Message> {
        let call = self.on_call_members(&room, &members);
        if self.selected.as_ref() != Some(&room) {
            return call;
        }
        sort_members(&mut members);
        self.rooms_ui.known = Some(KnownMembers::new(room, members, truncated));
        Task::batch([call, self.fetch_member_avatars()])
    }

    /// For the member rows on screen, the card's user and the senders of the
    /// timeline rows that are built. Each ID is asked for once, at most
    /// `MAX_REQUEST_BATCH` at a time.
    pub(crate) fn fetch_member_avatars(&mut self) -> Task<Message> {
        let Some(known) = &self.rooms_ui.known else {
            return Task::none();
        };
        let shown = self
            .rooms_ui
            .members_panel
            .as_ref()
            .map_or(0, |panel| panel.shown);
        let card = self.rooms_ui.card.as_ref().map(|card| &card.user);
        let senders: HashSet<&UserId> = self
            .timeline
            .items
            .get(self.timeline.window())
            .unwrap_or_default()
            .iter()
            .filter_map(|item| match &item.kind {
                TimelineItemKind::Message { sender, .. }
                | TimelineItemKind::Placeholder { sender, .. } => Some(sender),
                _ => None,
            })
            .collect();
        // The rows on screen are the sections of the search, not the first
        // `shown` members.
        let page = member_page(&known.members, &self.rooms_ui.member_search, shown);
        let mut wanted: Vec<AvatarId> = page
            .shown_indices()
            .filter_map(|i| known.members.get(i)?.avatar.clone())
            .collect();
        wanted.extend(
            card.into_iter()
                .chain(senders)
                .filter_map(|user| known.avatars.get(user).cloned()),
        );
        let ids = self.avatars.take_unrequested(wanted);
        if ids.is_empty() {
            Task::none()
        } else {
            self.send(Command::FetchAvatars(ids))
        }
    }

    /// The words go to the screen that asked.
    pub(crate) fn on_rooms_failed(&mut self, room: &RoomId, error: &CoreError) -> Task<Message> {
        let text = failure_text(error);
        self.rooms_ui.invite_busy.remove(room);
        let ui = &mut self.rooms_ui;
        match &mut ui.dialog {
            Some(Dialog::Create(d)) if d.busy => {
                d.busy = false;
                d.error = Some(text);
                return Task::none();
            }
            Some(Dialog::Dm(d) | Dialog::Join(d)) if d.busy => {
                d.busy = false;
                d.error = Some(text);
                return Task::none();
            }
            _ => {}
        }
        if let Some(card) = &mut ui.card
            && card.busy
        {
            card.busy = false;
            card.error = Some(text);
            return Task::none();
        }
        if let Some(bar) = &mut ui.join_bar
            && bar.busy
        {
            bar.busy = false;
            return self.show_notice_text(text.to_owned());
        }
        if let Some(panel) = &mut ui.settings {
            panel.avatar_busy = false;
            panel.error = Some(text);
            return Task::none();
        }
        if let Some(panel) = &mut ui.members_panel {
            panel.status = Some(text);
            return Task::none();
        }
        self.show_notice_text(text.to_owned())
    }

    /// Selects a room just created or joined, and forgets answered invitations.
    pub(crate) fn rooms_after_list_change(&mut self) -> Task<Message> {
        let rooms = &self.rooms;
        self.rooms_ui
            .invite_busy
            .retain(|id| rooms.iter().any(|r| r.id == *id && r.is_invite));
        match self.rooms_ui.select_when_listed.clone() {
            Some(room) if crate::room_list::contains(&self.rooms, &room) => {
                self.rooms_ui.select_when_listed = None;
                self.update(Message::SelectRoom(room))
            }
            _ => Task::none(),
        }
    }

    /// Nothing for the user's own pill.
    pub(crate) fn user_pill_clicked(&mut self, user: UserId) -> Task<Message> {
        if self.user_id.as_ref() == Some(&user) {
            return Task::none();
        }
        self.rooms_ui.card = Some(UserCard {
            user,
            busy: false,
            error: None,
        });
        self.fetch_member_avatars()
    }

    /// For a room that is not in the list.
    pub(crate) fn room_pill_clicked(&mut self, target: &str) -> Task<Message> {
        if let Some(target) = parse_room_target(target) {
            self.rooms_ui.join_bar = Some(JoinBar {
                id: target.id,
                via: target.via,
                busy: false,
            });
        }
        Task::none()
    }

    /// Asks once, when the timeline holds a message: the names label the pills
    /// and the pictures sit on group headers.
    pub(crate) fn members_for_timeline(&mut self) -> Task<Message> {
        let Some(room) = self.selected.clone() else {
            return Task::none();
        };
        if self.rooms_ui.members_requested.as_ref() == Some(&room) {
            return Task::none();
        }
        let has_message = self
            .timeline
            .items
            .iter()
            .any(|item| matches!(item.kind, TimelineItemKind::Message { .. }));
        if !has_message {
            return Task::none();
        }
        self.rooms_ui.members_requested = Some(room.clone());
        self.send(Command::ListRoomMembers { room_id: room })
    }

    pub fn known_member_avatars(&self) -> &MemberAvatars {
        match (&self.rooms_ui.known, &self.selected) {
            (Some(known), Some(room)) if known.room == *room => &known.avatars,
            _ => no_member_avatars(),
        }
    }

    pub fn known_members(&self) -> &[RoomMemberView] {
        match (&self.rooms_ui.known, &self.selected) {
            (Some(known), Some(room)) if known.room == *room => &known.members,
            _ => &[],
        }
    }

    pub fn leave_warning_now(&self) -> LeaveWarning {
        let room = self.selected.as_ref();
        let details = self
            .rooms_ui
            .details
            .as_ref()
            .filter(|d| Some(&d.room_id) == room);
        let members = self
            .rooms_ui
            .known
            .as_ref()
            .filter(|k| Some(&k.room) == room)
            .map(|k| k.members.as_slice());
        leave_warning(details, members, self.user_id.as_ref())
    }
}

const USER_ID_HELP: &str = "Enter a full user ID, such as @name:server.";

/// In pixels, after the downscale.
pub const AVATAR_SIDE: u32 = 512;
/// The core's limit too.
pub const AVATAR_MAX_BYTES: usize = 1024 * 1024;
/// Tried in turn when a PNG is too big.
const AVATAR_JPEG_QUALITIES: [u8; 3] = [90, 75, 55];

/// `Debug` shows the size only.
#[derive(Clone, PartialEq, Eq)]
pub struct AvatarUpload {
    pub data: Vec<u8>,
    pub mimetype: &'static str,
    pub width: u32,
    pub height: u32,
}

impl fmt::Debug for AvatarUpload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "AvatarUpload({}x{}, {} bytes)",
            self.width,
            self.height,
            self.data.len()
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvatarRefusal {
    Unreadable,
    NotAFile,
    TooLarge,
    NotAPicture,
    StillTooBig,
}

impl AvatarRefusal {
    pub fn text(self) -> &'static str {
        match self {
            Self::Unreadable => "The picture could not be read.",
            Self::NotAFile => "Choose a picture file, not a folder.",
            Self::TooLarge => "That file is too large to use as a picture.",
            Self::NotAPicture => "Use a PNG, JPEG, WebP or GIF picture.",
            Self::StillTooBig => "The picture is too detailed to fit in 1 MiB.",
        }
    }
}

/// Decodes untrusted bytes within the limits of [`crate::media::decode_rgba`]
/// (first frame of a GIF), scales the picture down to [`AVATAR_SIDE`], never
/// up, and encodes it. Blocking: run it with [`crate::blocking::run`].
pub fn downscale_avatar(bytes: &[u8]) -> Result<AvatarUpload, AvatarRefusal> {
    let rgba = crate::media::decode_rgba(bytes, crate::media::decode_limits())
        .ok_or(AvatarRefusal::NotAPicture)?;
    let mut picture = image::DynamicImage::ImageRgba8(rgba);
    if picture.width() == 0 || picture.height() == 0 {
        return Err(AvatarRefusal::NotAPicture);
    }
    let mut side = AVATAR_SIDE;
    // The second round halves the side: fine noise can stay over 1 MiB as a 512
    // pixel JPEG at the lowest quality.
    for _ in 0..2 {
        if picture.width() > side || picture.height() > side {
            picture = picture.resize(side, side, image::imageops::FilterType::Lanczos3);
        }
        if let Some(upload) = encode_avatar(&picture) {
            return Ok(upload);
        }
        side /= 2;
    }
    Err(AvatarRefusal::StillTooBig)
}

/// A PNG if it fits, else the best JPEG that does.
fn encode_avatar(picture: &image::DynamicImage) -> Option<AvatarUpload> {
    use image::codecs::jpeg::JpegEncoder;
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder as _};

    let (width, height) = (picture.width(), picture.height());
    let rgba = picture.to_rgba8();
    let mut png = Vec::new();
    let encoded = PngEncoder::new(&mut png).write_image(
        rgba.as_raw(),
        width,
        height,
        ExtendedColorType::Rgba8,
    );
    if encoded.is_ok() && png.len() <= AVATAR_MAX_BYTES {
        return Some(AvatarUpload {
            data: png,
            mimetype: "image/png",
            width,
            height,
        });
    }
    // JPEG has no alpha: lay the picture over white.
    let flat: Vec<u8> = rgba
        .pixels()
        .flat_map(|p| {
            let a = u32::from(p.0[3]);
            [p.0[0], p.0[1], p.0[2]].map(|c| ((u32::from(c) * a + 255 * (255 - a)) / 255) as u8)
        })
        .collect();
    for quality in AVATAR_JPEG_QUALITIES {
        let mut jpeg = Vec::new();
        let encoded = JpegEncoder::new_with_quality(&mut jpeg, quality).write_image(
            &flat,
            width,
            height,
            ExtendedColorType::Rgb8,
        );
        if encoded.is_ok() && jpeg.len() <= AVATAR_MAX_BYTES {
            return Some(AvatarUpload {
                data: jpeg,
                mimetype: "image/jpeg",
                width,
                height,
            });
        }
    }
    None
}

/// Reads a regular file of at most [`crate::upload::MAX_INSPECT_BYTES`].
/// Blocking.
pub fn read_avatar_file(path: &std::path::Path) -> Result<AvatarUpload, AvatarRefusal> {
    use std::io::Read as _;

    use crate::upload::MAX_INSPECT_BYTES;

    // The type is checked before the file is opened: opening a FIFO for
    // reading would block this worker until someone writes to it.
    let meta = std::fs::metadata(path).map_err(|_| AvatarRefusal::Unreadable)?;
    if !meta.is_file() {
        return Err(AvatarRefusal::NotAFile);
    }
    if meta.len() > MAX_INSPECT_BYTES {
        return Err(AvatarRefusal::TooLarge);
    }
    let file = std::fs::File::open(path).map_err(|_| AvatarRefusal::Unreadable)?;
    let mut bytes = Vec::new();
    file.take(MAX_INSPECT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| AvatarRefusal::Unreadable)?;
    if bytes.len() as u64 > MAX_INSPECT_BYTES {
        return Err(AvatarRefusal::TooLarge);
    }
    downscale_avatar(&bytes)
}

#[cfg(test)]
mod tests {
    use twicecat_core::api::{PowerLevelView, RoomId};

    use super::*;

    fn form(name: &str) -> CreateRoomForm {
        CreateRoomForm {
            name: name.into(),
            ..CreateRoomForm::default()
        }
    }

    #[test]
    fn encryption_is_on_by_default() {
        assert!(CreateRoomForm::default().encrypted);
        let request = form("Lounge").validate().expect("valid");
        assert!(request.encrypted);
        assert_eq!(request.visibility, RoomVisibility::Private);
    }

    #[test]
    fn names_are_trimmed_one_to_255_characters_without_controls() {
        assert_eq!(form("  Lounge ").validate().expect("ok").name, "Lounge");
        assert_eq!(form("").validate().unwrap_err(), FormError::NameEmpty);
        assert_eq!(form("   ").validate().unwrap_err(), FormError::NameEmpty);
        assert!(form(&"n".repeat(255)).validate().is_ok());
        assert_eq!(
            form(&"n".repeat(256)).validate().unwrap_err(),
            FormError::NameTooLong
        );
        for bad in ["a\nb", "a\u{0}b", "a\u{202E}b", "a\u{2066}b"] {
            assert_eq!(form(bad).validate().unwrap_err(), FormError::NameUnsafe);
        }
    }

    #[test]
    fn topics_may_have_lines_and_blank_means_none() {
        let mut f = form("Lounge");
        f.topic = "  line one\nline two ".into();
        assert_eq!(
            f.validate().expect("ok").topic.as_deref(),
            Some("line one\nline two")
        );
        f.topic = "   ".into();
        assert_eq!(f.validate().expect("ok").topic, None);
        f.topic = "t".repeat(1001);
        assert_eq!(f.validate().unwrap_err(), FormError::TopicTooLong);
        f.topic = "a\u{202E}b".into();
        assert_eq!(f.validate().unwrap_err(), FormError::TopicUnsafe);
        f.topic = "a\u{7}b".into();
        assert_eq!(f.validate().unwrap_err(), FormError::TopicUnsafe);
    }

    #[test]
    fn a_public_room_needs_a_valid_alias_local_part() {
        let mut f = form("Lounge");
        f.public = true;
        assert_eq!(f.validate().unwrap_err(), FormError::AliasEmpty);
        for bad in ["Lounge", "a b", "a:b", "#a", "a/b", &"a".repeat(65)] {
            f.alias = bad.into();
            assert_eq!(f.validate().unwrap_err(), FormError::AliasInvalid, "{bad}");
        }
        f.alias = "lounge._=-9".into();
        assert_eq!(
            f.validate().expect("ok").visibility,
            RoomVisibility::Public {
                alias: "lounge._=-9".into()
            }
        );
        // The alias of a private room is ignored.
        f.public = false;
        f.alias = "Not Valid".into();
        assert_eq!(
            f.validate().expect("ok").visibility,
            RoomVisibility::Private
        );
    }

    #[test]
    fn invitees_are_user_ids_each_once() {
        let mut f = form("Lounge");
        f.invitees = "@bob:localhost, @carol:localhost\n@bob:localhost;  @dan:x ".into();
        let ids: Vec<String> = f
            .validate()
            .expect("ok")
            .invitees
            .iter()
            .map(|u| u.as_str().to_owned())
            .collect();
        assert_eq!(ids, ["@bob:localhost", "@carol:localhost", "@dan:x"]);
        for bad in ["bob", "@bob", "@bob:localhost, nope", "!room:x"] {
            f.invitees = bad.into();
            assert_eq!(f.validate().unwrap_err(), FormError::BadInvitee, "{bad}");
        }
        f.invitees = (0..101)
            .map(|i| format!("@u{i}:x"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(f.validate().unwrap_err(), FormError::TooManyInvitees);
        f.invitees = (0..100)
            .map(|i| format!("@u{i}:x"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(f.validate().expect("ok").invitees.len(), 100);
        f.invitees = String::new();
        assert!(f.validate().expect("ok").invitees.is_empty());
    }

    #[test]
    fn the_form_debug_shows_lengths_only() {
        let mut f = form("sentinel-name");
        f.topic = "sentinel-topic".into();
        f.alias = "sentinel-alias".into();
        f.invitees = "@sentinel:x".into();
        let shown = format!("{f:?}");
        assert!(!shown.contains("sentinel"), "{shown}");
    }

    fn member(id: &str, name: Option<&str>, role: Role, state: MembershipView) -> RoomMemberView {
        RoomMemberView {
            user_id: UserId::from(id),
            display_name: name.map(str::to_owned),
            avatar: None,
            power: match role {
                Role::Creator => PowerLevelView::Creator,
                Role::Admin => PowerLevelView::Level(100),
                Role::Moderator => PowerLevelView::Level(50),
                Role::User => PowerLevelView::Level(0),
            },
            role,
            membership: state,
        }
    }

    #[test]
    fn duplicate_user_ids_keep_the_first_avatar() {
        let mut first = member("@a:x", Some("A"), Role::User, MembershipView::Joined);
        first.avatar = Some(AvatarId::from("mxc://x/first"));
        let mut second = first.clone();
        second.avatar = Some(AvatarId::from("mxc://x/second"));
        let known = KnownMembers::new(RoomId::from("!r:x"), vec![first, second], false);
        assert_eq!(
            known.avatars().get(&UserId::from("@a:x")),
            Some(&AvatarId::from("mxc://x/first"))
        );
    }

    fn joined(id: &str, role: Role) -> RoomMemberView {
        member(id, None, role, MembershipView::Joined)
    }

    fn listed(id: &str, name: &str, role: Role, state: MembershipView) -> RoomMemberView {
        member(id, Some(name), role, state)
    }

    #[test]
    fn members_sort_into_sections_by_role_and_membership_creator_first() {
        use MembershipView::{Invited, Joined};
        let all = [
            listed("@u:x", "U", Role::User, Joined),
            listed("@a:x", "A", Role::Admin, Joined),
            listed("@m:x", "M", Role::Moderator, Joined),
            listed("@c:x", "C", Role::Creator, Joined),
            listed("@i:x", "I", Role::Moderator, Invited),
            listed("@j:x", "J", Role::User, Invited),
        ];
        let page = member_page(&all, "", 100);
        let shape: Vec<(MemberSection, Vec<usize>)> = page
            .groups
            .iter()
            .map(|g| (g.section, g.indices.clone()))
            .collect();
        assert_eq!(
            shape,
            [
                (MemberSection::Admins, vec![3, 1]),
                (MemberSection::Moderators, vec![2]),
                (MemberSection::Members, vec![0]),
                (MemberSection::Invited, vec![4, 5]),
            ]
        );
        assert_eq!(page.matched, 6);
        assert_eq!(
            MemberSection::ALL.map(MemberSection::title),
            ["Admins", "Moderators", "Members", "Invited"]
        );
    }

    #[test]
    fn the_member_search_matches_a_name_or_an_id_ignoring_case_and_accents() {
        use MembershipView::Joined;
        let all = [
            listed("@a:x", "\u{c9}lodie", Role::User, Joined),
            listed("@bob:example.org", "Bob", Role::User, Joined),
            listed("@c:x", "Cy", Role::Admin, Joined),
        ];
        let found =
            |query: &str| -> Vec<usize> { member_page(&all, query, 100).shown_indices().collect() };
        assert_eq!(found("elodie"), [0]);
        assert_eq!(found("ELO"), [0]);
        assert_eq!(found("EXAMPLE.org"), [1], "part of an ID");
        assert_eq!(found("  cy "), [2], "the query is trimmed");
        assert!(found("nobody").is_empty());
        assert_eq!(found("").len(), 3);
        assert_eq!(member_page(&all, "nobody", 100).matched, 0);
    }

    #[test]
    fn a_page_cuts_across_sections_in_order_and_still_counts_every_match() {
        use MembershipView::Joined;
        let mut all: Vec<RoomMemberView> = (0..300)
            .map(|i| listed(&format!("@u{i}:x"), &format!("U{i}"), Role::User, Joined))
            .collect();
        all.push(listed("@boss:x", "Boss", Role::Admin, Joined));
        let page = member_page(&all, "", 100);
        assert_eq!(page.matched, 301);
        assert_eq!(page.shown_indices().count(), 100);
        assert_eq!(page.groups[0].section, MemberSection::Admins);
        assert_eq!(page.groups[0].indices, [300], "the admin is listed first");
        assert_eq!(page.groups[1].total, 300);
        assert_eq!(page.groups[1].indices.len(), 99);
    }

    fn details(encrypted: bool) -> RoomDetailsView {
        RoomDetailsView {
            room_id: RoomId::from("!r:x"),
            name: "Lounge".into(),
            topic: None,
            avatar: None,
            is_encrypted: encrypted,
            alias: None,
            permissions: twicecat_core::api::RoomPermissions::default(),
        }
    }

    #[test]
    fn leaving_a_plain_room_with_other_admins_warns_of_nothing() {
        let own = UserId::from("@me:x");
        let members = [
            joined("@me:x", Role::Admin),
            joined("@other:x", Role::Admin),
            joined("@u:x", Role::User),
        ];
        let w = leave_warning(Some(&details(false)), Some(&members), Some(&own));
        assert_eq!(w, LeaveWarning::default());
        assert!(w.lines().is_empty());
    }

    #[test]
    fn leaving_an_encrypted_room_warns() {
        let own = UserId::from("@me:x");
        let members = [joined("@me:x", Role::User), joined("@a:x", Role::Admin)];
        let w = leave_warning(Some(&details(true)), Some(&members), Some(&own));
        assert!(w.encrypted && !w.last_admin && !w.only_member && !w.unknown);
        assert_eq!(w.lines().len(), 1);
        assert!(w.lines()[0].contains("encrypted"));
    }

    #[test]
    fn the_last_admin_is_warned_and_a_moderator_does_not_count() {
        let own = UserId::from("@me:x");
        let members = [
            joined("@me:x", Role::Admin),
            joined("@mod:x", Role::Moderator),
            joined("@u:x", Role::User),
        ];
        let w = leave_warning(Some(&details(false)), Some(&members), Some(&own));
        assert!(w.last_admin && !w.only_member);
        assert!(w.lines()[0].contains("admin"));
        // The creator counts as an admin seat, too.
        let members = [joined("@me:x", Role::Creator), joined("@u:x", Role::User)];
        assert!(leave_warning(Some(&details(false)), Some(&members), Some(&own)).last_admin);
        // An invited admin has not taken the seat.
        let members = [
            joined("@me:x", Role::Admin),
            member("@inv:x", None, Role::Admin, MembershipView::Invited),
            joined("@u:x", Role::User),
        ];
        assert!(leave_warning(Some(&details(false)), Some(&members), Some(&own)).last_admin);
        // An ordinary member is never the last admin.
        let members = [joined("@me:x", Role::User), joined("@a:x", Role::Admin)];
        assert!(!leave_warning(Some(&details(false)), Some(&members), Some(&own)).last_admin);
    }

    #[test]
    fn the_only_member_is_told_the_room_will_be_empty() {
        let own = UserId::from("@me:x");
        let members = [joined("@me:x", Role::Admin)];
        let w = leave_warning(Some(&details(false)), Some(&members), Some(&own));
        assert!(w.only_member && !w.last_admin);
        assert!(w.lines()[0].contains("only member"));
    }

    #[test]
    fn warnings_combine_and_unknowns_are_said() {
        let own = UserId::from("@me:x");
        let members = [joined("@me:x", Role::Admin), joined("@u:x", Role::User)];
        let w = leave_warning(Some(&details(true)), Some(&members), Some(&own));
        assert_eq!(w.lines().len(), 2);
        let w = leave_warning(None, Some(&members), Some(&own));
        assert!(w.unknown);
        let w = leave_warning(Some(&details(false)), None, Some(&own));
        assert!(w.unknown && !w.last_admin);
        let w = leave_warning(Some(&details(false)), Some(&members), None);
        assert!(w.unknown);
        assert!(!w.lines().is_empty());
    }

    fn room(id: &str, name: &str) -> RoomSummary {
        RoomSummary::new(RoomId::from(id), name.into())
    }

    #[test]
    fn a_user_pill_shows_the_known_display_name() {
        let members = [member(
            "@bob:x",
            Some("Bob"),
            Role::User,
            MembershipView::Joined,
        )];
        let pill = pill_label(&MentionTarget::User(UserId::from("@bob:x")), &members, &[]);
        assert_eq!(pill.text, "Bob");
        assert_eq!(pill.id, "@bob:x");
    }

    #[test]
    fn an_unknown_user_or_a_nameless_member_shows_the_full_id() {
        let members = [joined("@nameless:x", Role::User)];
        let unknown = pill_label(&MentionTarget::User(UserId::from("@eve:x")), &members, &[]);
        assert_eq!(unknown.text, "@eve:x");
        let nameless = pill_label(
            &MentionTarget::User(UserId::from("@nameless:x")),
            &members,
            &[],
        );
        assert_eq!(nameless.text, "@nameless:x");
        let blank = [member(
            "@b:x",
            Some("  "),
            Role::User,
            MembershipView::Joined,
        )];
        let pill = pill_label(&MentionTarget::User(UserId::from("@b:x")), &blank, &[]);
        assert_eq!(pill.text, "@b:x");
    }

    #[test]
    fn a_long_id_is_cut_in_the_middle_and_keeps_the_server() {
        let id = format!("@{}:evil.example", "a".repeat(200));
        let pill = pill_label(&MentionTarget::User(UserId::from(id.as_str())), &[], &[]);
        assert!(pill.text.chars().count() <= MAX_PILL_CHARS, "{}", pill.text);
        assert!(pill.text.ends_with(":evil.example"), "{}", pill.text);
        assert!(pill.text.starts_with("@aaa"), "{}", pill.text);
        assert!(pill.text.contains('\u{2026}'));
        assert_eq!(pill.id, id.as_str(), "the tooltip keeps the whole ID");
    }

    #[test]
    fn the_senders_label_has_no_way_in() {
        // The function takes no label at all; a member named like someone
        // else still shows the target's own name.
        let members = [
            member(
                "@alice:x",
                Some("Alice"),
                Role::User,
                MembershipView::Joined,
            ),
            member("@bob:x", Some("Bob"), Role::User, MembershipView::Joined),
        ];
        let pill = pill_label(&MentionTarget::User(UserId::from("@bob:x")), &members, &[]);
        assert_eq!(pill.text, "Bob");
    }

    #[test]
    fn names_on_pills_are_one_clean_line() {
        let members = [member(
            "@m:x",
            Some("Ma\u{202E}llory\nRoot"),
            Role::User,
            MembershipView::Joined,
        )];
        let pill = pill_label(&MentionTarget::User(UserId::from("@m:x")), &members, &[]);
        assert!(!pill.text.contains('\n'));
        assert!(!pill.text.contains('\u{202E}'));
        let long = [member(
            "@l:x",
            Some(&"w".repeat(500)),
            Role::User,
            MembershipView::Joined,
        )];
        let pill = pill_label(&MentionTarget::User(UserId::from("@l:x")), &long, &[]);
        assert!(pill.text.chars().count() <= MAX_PILL_CHARS);
    }

    #[test]
    fn a_room_pill_shows_the_listed_name_else_the_alias_or_id() {
        let rooms = [room("!lounge:x", "Lounge")];
        let listed = pill_label(&MentionTarget::Room("!lounge:x".into()), &[], &rooms);
        assert_eq!(listed.text, "Lounge");
        assert_eq!(listed.id, "!lounge:x");
        let alias = pill_label(&MentionTarget::Room("#other:x".into()), &[], &rooms);
        assert_eq!(alias.text, "#other:x");
        let id = pill_label(&MentionTarget::Room("!unknown:x".into()), &[], &rooms);
        assert_eq!(id.text, "!unknown:x");
        let long = format!("#{}:server.example", "r".repeat(200));
        let cut = pill_label(&MentionTarget::Room(long.clone()), &[], &rooms);
        assert!(cut.text.chars().count() <= MAX_PILL_CHARS);
        assert!(cut.text.ends_with(":server.example"));
        assert_eq!(cut.id, long);
        // A listed room whose name is blank falls back to the ID.
        let rooms = [room("!blank:x", "   ")];
        let blank = pill_label(&MentionTarget::Room("!blank:x".into()), &[], &rooms);
        assert_eq!(blank.text, "!blank:x");
    }

    #[test]
    fn members_sort_by_role_then_name_ignoring_case() {
        let mut list = vec![
            member("@z:x", Some("zed"), Role::User, MembershipView::Joined),
            member("@a:x", Some("Alice"), Role::User, MembershipView::Joined),
            member("@n:x", None, Role::User, MembershipView::Joined),
            member("@m:x", Some("mod"), Role::Moderator, MembershipView::Joined),
            member("@c:x", Some("Boss"), Role::Creator, MembershipView::Joined),
            member("@d:x", Some("Admin"), Role::Admin, MembershipView::Invited),
        ];
        sort_members(&mut list);
        let ids: Vec<&str> = list.iter().map(|m| m.user_id.as_str()).collect();
        assert_eq!(ids, ["@c:x", "@d:x", "@m:x", "@a:x", "@z:x", "@n:x"]);
    }

    fn png_of(width: u32, height: u32, noisy: bool) -> Vec<u8> {
        use image::{ExtendedColorType, ImageEncoder as _, codecs::png::PngEncoder};
        let mut seed = 0x1234_5678_u32;
        let pixels: Vec<u8> = (0..width * height * 4)
            .map(|i| {
                if noisy {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 24) as u8
                } else {
                    [10, 120, 200, 255][(i % 4) as usize]
                }
            })
            .collect();
        let mut out = Vec::new();
        PngEncoder::new(&mut out)
            .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
            .expect("encode");
        out
    }

    fn size_of_encoded(upload: &AvatarUpload) -> (u32, u32) {
        let image = crate::media::decode_rgba(&upload.data, crate::media::decode_limits())
            .expect("the result decodes");
        image.dimensions()
    }

    #[test]
    fn a_big_picture_is_scaled_to_fit_512_keeping_its_shape() {
        let up = downscale_avatar(&png_of(1024, 768, false)).expect("ok");
        assert_eq!((up.width, up.height), (512, 384));
        assert_eq!(size_of_encoded(&up), (512, 384));
        let up = downscale_avatar(&png_of(600, 1200, false)).expect("ok");
        assert_eq!((up.width, up.height), (256, 512));
        assert_eq!(size_of_encoded(&up), (256, 512));
    }

    #[test]
    fn a_small_picture_is_not_scaled_up() {
        let up = downscale_avatar(&png_of(100, 50, false)).expect("ok");
        assert_eq!((up.width, up.height), (100, 50));
        assert_eq!(up.mimetype, "image/png");
        assert!(up.data.starts_with(b"\x89PNG"));
        assert!(up.data.len() <= AVATAR_MAX_BYTES);
    }

    #[test]
    fn a_picture_whose_png_is_over_1_mib_becomes_a_jpeg_under_1_mib() {
        let up = downscale_avatar(&png_of(900, 900, true)).expect("ok");
        assert_eq!((up.width, up.height), (512, 512));
        assert_eq!(up.mimetype, "image/jpeg");
        assert!(up.data.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert!(up.data.len() <= AVATAR_MAX_BYTES, "{}", up.data.len());
        assert_eq!(size_of_encoded(&up), (512, 512));
    }

    #[test]
    fn anything_that_is_not_an_accepted_picture_is_refused() {
        assert_eq!(downscale_avatar(b""), Err(AvatarRefusal::NotAPicture));
        assert_eq!(
            downscale_avatar(b"not a picture at all"),
            Err(AvatarRefusal::NotAPicture)
        );
        // A header that promises more than the decoder limits allow.
        let mut huge = png_of(8, 8, false);
        huge[16..20].copy_from_slice(&40_000_u32.to_be_bytes());
        huge[20..24].copy_from_slice(&40_000_u32.to_be_bytes());
        assert_eq!(downscale_avatar(&huge), Err(AvatarRefusal::NotAPicture));
        // Truncated data.
        let png = png_of(64, 64, true);
        assert_eq!(
            downscale_avatar(&png[..png.len() / 2]),
            Err(AvatarRefusal::NotAPicture)
        );
    }

    #[test]
    fn the_avatar_file_must_be_a_regular_file() {
        let dir = std::env::temp_dir().join(format!("twicecat-avatar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("a.png");
        std::fs::write(&file, png_of(32, 32, false)).expect("write");
        let up = read_avatar_file(&file).expect("ok");
        assert_eq!((up.width, up.height), (32, 32));
        assert_eq!(read_avatar_file(&dir), Err(AvatarRefusal::NotAFile));
        assert_eq!(
            read_avatar_file(&dir.join("missing.png")),
            Err(AvatarRefusal::Unreadable)
        );
        let junk = dir.join("junk.png");
        std::fs::write(&junk, b"junk").expect("write");
        assert_eq!(read_avatar_file(&junk), Err(AvatarRefusal::NotAPicture));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_role_badge_names_unusual_levels_and_invitations() {
        let mut m = member("@a:x", Some("A"), Role::User, MembershipView::Joined);
        assert_eq!(role_badge(&m), None);
        m.power = PowerLevelView::Level(25);
        assert_eq!(role_badge(&m).as_deref(), Some("Level 25"));
        m.role = Role::Moderator;
        m.power = PowerLevelView::Level(50);
        assert_eq!(role_badge(&m).as_deref(), Some("Moderator"));
        m.role = Role::Admin;
        m.power = PowerLevelView::Level(100);
        assert_eq!(role_badge(&m).as_deref(), Some("Admin"));
        m.power = PowerLevelView::Level(200);
        assert_eq!(role_badge(&m).as_deref(), Some("Admin (200)"));
        m.role = Role::Creator;
        m.power = PowerLevelView::Creator;
        assert_eq!(role_badge(&m).as_deref(), Some("Creator"));
        let invited = member("@i:x", None, Role::User, MembershipView::Invited);
        assert_eq!(role_badge(&invited).as_deref(), Some("Invited"));
    }

    #[test]
    fn a_member_row_shows_a_clean_name_and_an_elided_id() {
        let m = member(
            &format!("@{}:evil.example", "a".repeat(200)),
            Some("Ma\u{202E}l\nlory"),
            Role::User,
            MembershipView::Joined,
        );
        let (name, id) = member_lines(&m);
        assert!(!name.contains(['\u{202E}', '\n']), "{name:?}");
        assert!(id.chars().count() <= MAX_MEMBER_CHARS);
        assert!(id.ends_with(":evil.example"));
        let nameless = member("@n:x", None, Role::User, MembershipView::Joined);
        assert_eq!(
            member_lines(&nameless),
            ("@n:x".to_owned(), "@n:x".to_owned())
        );
    }

    #[test]
    fn only_the_head_of_a_huge_display_name_is_cleaned_and_searched() {
        // A name of a few million characters costs one cut, not one full
        // cleaning per member per key.
        let huge = format!("Alice{}", "x".repeat(3_000_000));
        let m = member("@a:x", Some(&huge), Role::User, MembershipView::Joined);
        let started = std::time::Instant::now();
        let (name, _) = member_lines(&m);
        assert!(name.chars().count() <= MAX_MEMBER_CHARS, "{}", name.len());
        assert!(name.starts_with("Alice"));
        for _ in 0..50 {
            let page = member_page(std::slice::from_ref(&m), "alice", 100);
            assert_eq!(page.matched, 1);
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "searching a huge name took {:?}",
            started.elapsed()
        );
        // The search reads the head, as the row draws it.
        assert_eq!(member_page(std::slice::from_ref(&m), "zzz", 100).matched, 0);
    }
}
