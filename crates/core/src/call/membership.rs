//! MatrixRTC call memberships in Element Call's "compatibility" format
//! (Element Call 0.26 default; matrix-js-sdk v43 `MembershipManager` for
//! session events): one `org.matrix.msc3401.call.member` state event per
//! device, with a delayed empty event as crash-safe leave.
//!
//! Built and parsed as plain JSON because the content carries
//! `membershipID`, which ruma's `SessionMembershipData` does not model.
//!
//! Also read here: Matrix 2.0 memberships, sticky `m.rtc.member` events
//! (MSC4354) in the format of matrix-js-sdk `3821d897` (Element Call
//! 0.30.1), parsed as JSON too since ruma has no type for them.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{CallIntent, RtcMode, RtcModeChoice};

/// The state event type (MSC3401, unstable prefix, as Element sends it).
pub(crate) const CALL_MEMBER_EVENT: &str = "org.matrix.msc3401.call.member";

/// The Matrix 2.0 membership event type (sticky, MSC4354).
pub(crate) const RTC_MEMBER_EVENT: &str = "m.rtc.member";

/// The slot an `m.rtc.member` must be in (the room call).
const RTC_SLOT_ID: &str = super::ringing::SLOT_ID;

/// Delay of the crash-safe leave event, and how often it is restarted
/// (Element Call `delayed_leave` defaults).
pub(crate) const DELAYED_LEAVE: Duration = Duration::from_secs(18);
pub(crate) const DELAYED_LEAVE_RESTART: Duration = Duration::from_secs(4);

/// Validity of a membership, counted from when it was created
/// (js-sdk `DEFAULT_EXPIRE_DURATION`, 4 h); refreshed before it runs out.
pub(crate) const MEMBERSHIP_EXPIRES: Duration = Duration::from_secs(4 * 3600);

/// The state key of `user_id`'s membership on `device_id` for the room call:
/// `_{user}_{device}_m.call`, without the leading `_` in room versions
/// (MSC3757/MSC3779) that let state keys starting with a user ID be owned
/// by that user.
pub(crate) fn state_key(user_id: &str, device_id: &str, room_version: &str) -> String {
    let key = format!("{user_id}_{device_id}_m.call");
    if room_version.starts_with("org.matrix.msc3757")
        || room_version.starts_with("org.matrix.msc3779")
    {
        key
    } else {
        format!("_{key}")
    }
}

/// The longest device ID we accept, in bytes.
const MAX_DEVICE_ID: usize = 255;

/// Sticky memberships kept per sender, oldest first: a sender can publish
/// thousands of sticky keys, each a "device".
pub(crate) const MAX_STICKY_PER_SENDER: usize = 8;

/// Sticky memberships kept in all: each costs a member lookup and, when
/// active, a place in the call.
pub(crate) const MAX_STICKY_MEMBERS: usize = 256;

/// Other members' SFUs we connect to at most (oldest members first): each
/// costs a token request and a connection.
pub(crate) const MAX_REMOTE_SFUS: usize = 8;

/// Longest `membershipID` / `member.id` taken, in bytes.
const MAX_MEMBER_ID: usize = 255;

/// Whether `device_id` is usable: non-empty, without `:` (which would make
/// `user:device` identities ambiguous), at most 255 bytes.
fn valid_device_id(device_id: &str) -> bool {
    !device_id.is_empty() && device_id.len() <= MAX_DEVICE_ID && !device_id.contains(':')
}

/// The member ID (and, for this format, the LiveKit identity) of a device.
pub(crate) fn member_id(user_id: &str, device_id: &str) -> String {
    format!("{user_id}:{device_id}")
}

/// Our join content. `created_ts` is copied from the first join when the
/// membership is refreshed; `expires_ms` grows with each refresh. `intent`
/// is what rings and call lists show (a voice or a video call).
pub(crate) fn join_content(
    user_id: &str,
    device_id: &str,
    livekit_service_url: &str,
    room_id: &str,
    created_ts: Option<u64>,
    expires: Duration,
    intent: CallIntent,
) -> Value {
    let mut content = json!({
        "application": "m.call",
        "call_id": "",
        "scope": "m.room",
        "device_id": device_id,
        "membershipID": member_id(user_id, device_id),
        "expires": u64::try_from(expires.as_millis()).unwrap_or(u64::MAX),
        "m.call.intent": intent.as_str(),
        "focus_active": { "type": "livekit", "focus_selection": "multi_sfu" },
        "foci_preferred": [{
            "type": "livekit",
            "livekit_service_url": livekit_service_url,
            "livekit_alias": room_id,
        }],
    });
    if let Some(ts) = created_ts {
        content["created_ts"] = json!(ts);
    }
    content
}

/// How long our sticky membership event lasts (the SDK clamps to one hour):
/// re-sent before it ends.
pub(crate) const STICKY_DURATION: Duration = Duration::from_secs(3600);

/// A new member ID for one join of the Matrix 2.0 format: a random UUID v4,
/// as matrix-js-sdk makes them. It is also the sticky key.
pub(crate) fn new_member_id() -> String {
    let mut b = [0u8; 16];
    rand::fill(&mut b[..]);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// The stable spelling of the intent, as matrix-js-sdk `toStableCallIntent`
/// writes it in a sticky membership (the state format keeps `audio`/`video`).
fn stable_intent(intent: CallIntent) -> &'static str {
    match intent {
        CallIntent::Audio => "m.audio",
        CallIntent::Video => "m.video",
    }
}

/// Our Matrix 2.0 join: the content of a sticky `m.rtc.member`, as Element
/// Call 0.30.1 sends it, with one `m.livekit` transport of our call service.
/// `member_id` is fresh per join and is the sticky key.
pub(crate) fn rtc_join_content(
    user_id: &str,
    device_id: &str,
    member_id: &str,
    livekit_service_url: &str,
    room_id: &str,
    intent: CallIntent,
) -> Value {
    json!({
        "slot_id": RTC_SLOT_ID,
        "application": { "type": "m.call", "intent": stable_intent(intent) },
        "member": {
            "user_id": user_id,
            "device_id": device_id,
            "id": member_id,
            "membership": "join",
        },
        "transports": {
            "published": [{
                "type": "m.livekit",
                "livekit_service_url": livekit_service_url,
                "livekit_alias": room_id,
            }],
            "can_subscribe": ["m.livekit"],
        },
        "msc4354_sticky_key": member_id,
    })
}

/// Our Matrix 2.0 leave: the same sticky key, so it replaces the join.
/// Readers ignore it (it is not a join).
pub(crate) fn rtc_leave_content(member_id: &str) -> Value {
    json!({
        "slot_id": RTC_SLOT_ID,
        "member": { "id": member_id, "membership": "leave" },
        "msc4354_sticky_key": member_id,
    })
}

/// How a member picks its SFU (`focus_active.focus_selection`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FocusSelection {
    /// Its own `foci_preferred[0]` (Element Call's default).
    MultiSfu,
    /// The oldest membership's SFU (older Element Call versions).
    OldestMembership,
}

/// Where a membership was read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// An `org.matrix.msc3401.call.member` state event (Compatibility).
    State,
    /// A sticky `m.rtc.member` event (Matrix 2.0).
    Sticky,
}

/// One device's membership, as read from the room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Membership {
    pub kind: Kind,
    pub user_id: String,
    pub device_id: String,
    /// `membershipID`, or `user:device` when absent.
    pub member_id: String,
    /// The LiveKit identity of this device: `sender:device_id`, as
    /// matrix-js-sdk's `CallMembership.rtcBackendIdentity` for these
    /// (session) memberships, whatever `membershipID` says.
    pub backend_identity: String,
    /// `foci_preferred[0]` when it is a LiveKit focus.
    pub livekit_service_url: Option<String>,
    /// `None` when `focus_active` is missing or not understood: such a
    /// member has no SFU we can find (as in Element Call).
    pub focus: Option<FocusSelection>,
    /// When the membership started, ms since the epoch.
    pub joined_ms: u64,
    /// Validity from `joined_ms`.
    pub expires_ms: u64,
}

impl Membership {
    /// The API participant ID, and the tag of the member's video tracks:
    /// the LiveKit identity (`sender:device_id`), unique per device and tied
    /// to the sender. Never `member_id`, which any sender can set to another
    /// member's (or our own) and so take their tile.
    pub(crate) fn participant_id(&self) -> &str {
        &self.backend_identity
    }

    /// Still valid at `now_ms`.
    pub(crate) fn is_active(&self, now_ms: u64) -> bool {
        self.expires_at() > now_ms
    }

    /// When the membership stops being valid, ms since the epoch.
    pub(crate) fn expires_at(&self) -> u64 {
        self.joined_ms.saturating_add(self.expires_ms)
    }
}

/// Parses one state event's fields. `None` for left (empty) memberships,
/// other applications or calls, malformed content, and state keys not owned
/// by `sender` (another user cannot announce a membership for someone else).
pub(crate) fn parse(
    sender: &str,
    state_key: &str,
    origin_server_ts: u64,
    content: &Value,
) -> Option<Membership> {
    let key = state_key.strip_prefix('_').unwrap_or(state_key);
    let rest = key.strip_prefix(sender)?.strip_prefix('_')?;
    let device_id = content.get("device_id")?.as_str()?;
    if !valid_device_id(device_id) {
        return None;
    }
    if rest != format!("{device_id}_m.call") {
        return None;
    }
    if content.get("application")?.as_str()? != "m.call"
        || !content.get("call_id")?.as_str()?.is_empty()
        || content
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("m.room")
            != "m.room"
    {
        return None;
    }
    let expires_ms = content.get("expires")?.as_u64()?;
    let created = content.get("created_ts").and_then(Value::as_u64);
    let joined_ms = created.map_or(origin_server_ts, |c| c.min(origin_server_ts));
    let member_id = match content.get("membershipID").and_then(Value::as_str) {
        Some(id) if id.len() > MAX_MEMBER_ID => return None,
        Some(id) => id.to_owned(),
        None => member_id(sender, device_id),
    };
    let focus = content
        .get("focus_active")
        .filter(|f| f.get("type").and_then(Value::as_str) == Some("livekit"))
        .and_then(|f| f.get("focus_selection"))
        .and_then(Value::as_str)
        .and_then(|s| match s {
            "multi_sfu" => Some(FocusSelection::MultiSfu),
            "oldest_membership" => Some(FocusSelection::OldestMembership),
            _ => None,
        });
    let livekit_service_url = content
        .get("foci_preferred")
        .and_then(Value::as_array)
        .and_then(|foci| foci.first())
        .filter(|f| f.get("type").and_then(Value::as_str) == Some("livekit"))
        .and_then(|f| f.get("livekit_service_url"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    Some(Membership {
        kind: Kind::State,
        user_id: sender.to_owned(),
        device_id: device_id.to_owned(),
        member_id,
        backend_identity: format!("{sender}:{device_id}"),
        livekit_service_url,
        focus,
        joined_ms,
        expires_ms,
    })
}

/// Parses one sticky `m.rtc.member` event, by matrix-js-sdk's
/// `checkRtcMembershipData` rules for the room call: slot `m.call#ROOM`,
/// `member.user_id` the sender, `member.membership` `join`, an array of
/// typed `transports.published`, and a sticky key. `None` for a `leave`
/// (which the SDK keeps as a live entry) and anything else invalid.
///
/// `expires_at_ms` is when the event stops being sticky. A member whose
/// transports have no `livekit_service_url` (MSC4195 `url` ones) is still a
/// member, but has no SFU we can use.
pub(crate) fn parse_rtc(
    sender: &str,
    event_id: &str,
    expires_at_ms: u64,
    event: &RtcEvent,
) -> Option<Membership> {
    let parsed = parse_rtc_content(
        sender,
        event.origin_server_ts,
        expires_at_ms,
        &event.content,
    );
    if parsed.is_none() {
        tracing::debug!(
            event = event_id,
            "ignoring an m.rtc.member that is not a join"
        );
    }
    parsed
}

/// The fields of a sticky `m.rtc.member` event we read, and nothing else:
/// deserialized straight from the event's JSON, so that what a sender adds
/// (up to 64 KiB an event) is skipped, not built into a value tree.
#[derive(Deserialize)]
pub(crate) struct RtcEvent {
    origin_server_ts: u64,
    content: RtcContent,
}

#[derive(Deserialize)]
struct RtcContent {
    application: Option<RtcApplication>,
    slot_id: Option<String>,
    member: Option<RtcMember>,
    msc4354_sticky_key: Option<String>,
    sticky_key: Option<String>,
    transports: Option<RtcTransports>,
}

#[derive(Deserialize)]
struct RtcApplication {
    #[serde(rename = "type")]
    kind: Option<String>,
}

#[derive(Deserialize)]
struct RtcMember {
    id: Option<String>,
    membership: Option<String>,
    user_id: Option<String>,
    device_id: Option<String>,
}

#[derive(Deserialize)]
struct RtcTransports {
    published: Option<Vec<RtcTransport>>,
}

#[derive(Deserialize)]
struct RtcTransport {
    #[serde(rename = "type")]
    kind: Option<String>,
    livekit_service_url: Option<String>,
}

fn parse_rtc_content(
    sender: &str,
    origin_server_ts: u64,
    expires_at_ms: u64,
    content: &RtcContent,
) -> Option<Membership> {
    let application = content.application.as_ref()?.kind.as_deref()?;
    if application != "m.call" || content.slot_id.as_deref()? != RTC_SLOT_ID {
        return None;
    }
    let member = content.member.as_ref()?;
    if member.membership.as_deref()? != "join" || member.user_id.as_deref()? != sender {
        return None;
    }
    let device_id = member.device_id.as_deref()?;
    if !valid_device_id(device_id) {
        return None;
    }
    let member_id = member
        .id
        .as_deref()
        .filter(|id| id.len() <= MAX_MEMBER_ID)?;
    // Any sticky key will do: the SDK keys its map by it.
    content
        .msc4354_sticky_key
        .as_deref()
        .or(content.sticky_key.as_deref())?;
    let published = content.transports.as_ref()?.published.as_ref()?;
    if published.iter().any(|t| t.kind.is_none()) {
        return None;
    }
    let service_url = |kind: &str| {
        published
            .iter()
            .filter(|t| t.kind.as_deref() == Some(kind))
            .find_map(|t| t.livekit_service_url.as_deref())
    };
    let livekit_service_url = service_url("m.livekit")
        .or_else(|| service_url("livekit"))
        .map(str::to_owned);
    Some(Membership {
        kind: Kind::Sticky,
        user_id: sender.to_owned(),
        device_id: device_id.to_owned(),
        member_id: member_id.to_owned(),
        backend_identity: format!("{sender}:{device_id}"),
        livekit_service_url,
        focus: Some(FocusSelection::MultiSfu),
        joined_ms: origin_server_ts,
        expires_ms: expires_at_ms.saturating_sub(origin_server_ts),
    })
}

/// The format a call uses (decision D4). `others` are the other active
/// members, merged (a device with both kinds counts as sticky), without
/// this device.
///
/// - `Compatibility` is always Compatibility; `Matrix2` is Matrix 2.0 when
///   the server supports sticky events.
/// - `Automatic` is Matrix 2.0 only when the server supports sticky events,
///   someone else is in the call and nobody there is state-only. An empty
///   call is Compatibility (Element Call's default).
///
/// Whoever is in the room can keep a call in Compatibility with a state
/// membership; that is the rule, and it keeps every member able to see
/// the others. Nothing here asks the server.
pub(crate) fn choose_mode(
    choice: RtcModeChoice,
    server_supports_sticky: bool,
    others: &[Membership],
) -> RtcMode {
    let matrix2 = match choice {
        RtcModeChoice::Compatibility => false,
        RtcModeChoice::Matrix2 => server_supports_sticky,
        RtcModeChoice::Automatic => server_supports_sticky && all_sticky(others),
    };
    if matrix2 {
        RtcMode::Matrix2
    } else {
        RtcMode::Compatibility
    }
}

/// At least one member, and every one is sticky: what `Automatic` needs
/// before it asks whether the server supports sticky events.
pub(crate) fn all_sticky(others: &[Membership]) -> bool {
    !others.is_empty() && others.iter().all(|m| m.kind == Kind::Sticky)
}

/// Merges the state and the sticky memberships, oldest first. Both kinds
/// are always read, whatever our own mode. Sticky ones count only while the
/// room call's slot is open (`slot`, as `ringing::slot_open`) and when their
/// sender is joined to the room (`joined`); a device with both kinds counts
/// once, as its sticky one (the js-sdk rule). At most [`MAX_STICKY_PER_SENDER`]
/// sticky ones per sender and [`MAX_STICKY_MEMBERS`] in all are kept, after
/// those filters: the ones that stay valid longest, as the SDK clamps their
/// expiry (`joined_ms` is the sender's own timestamp: a backdated event
/// would otherwise sort first and push real members out).
pub(crate) fn merge_memberships(
    state: Vec<Membership>,
    sticky: Vec<Membership>,
    slot: Option<&Value>,
    joined: impl Fn(&str) -> bool,
) -> Vec<Membership> {
    let sticky_counts = super::ringing::slot_open(slot);
    let mut sticky = sticky;
    sticky.sort_by(|a, b| (a.joined_ms, &a.device_id).cmp(&(b.joined_ms, &b.device_id)));
    let mut per_sender: BTreeMap<String, usize> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut sticky: Vec<Membership> = sticky
        .into_iter()
        .filter(|m| sticky_counts && joined(&m.user_id))
        .filter(|m| {
            let n = per_sender.entry(m.user_id.clone()).or_default();
            *n += 1;
            *n <= MAX_STICKY_PER_SENDER
        })
        .collect();
    if sticky.len() > MAX_STICKY_MEMBERS {
        sticky.sort_by(|a, b| {
            b.expires_at()
                .cmp(&a.expires_at())
                .then_with(|| (&a.user_id, &a.device_id).cmp(&(&b.user_id, &b.device_id)))
        });
        sticky.truncate(MAX_STICKY_MEMBERS);
    }
    let mut merged: Vec<Membership> = sticky
        .into_iter()
        .chain(state)
        .filter(|m| seen.insert((m.user_id.clone(), m.device_id.clone())))
        .collect();
    merged.sort_by(|a, b| (a.joined_ms, &a.member_id).cmp(&(b.joined_ms, &b.member_id)));
    merged
}

/// The SFU (call service URL) `member` publishes to, as matrix-js-sdk's
/// `CallMembership.getTransport`: its own `foci_preferred[0]` in multi-SFU
/// mode, the oldest membership's in `oldest_membership` mode. `oldest` is
/// the active membership that joined first.
pub(crate) fn transport_of<'a>(member: &'a Membership, oldest: &'a Membership) -> Option<&'a str> {
    match member.focus? {
        FocusSelection::MultiSfu => member.livekit_service_url.as_deref(),
        FocusSelection::OldestMembership if member == oldest => {
            member.livekit_service_url.as_deref()
        }
        FocusSelection::OldestMembership => transport_of(oldest, oldest),
    }
}

/// Whether we may send our OpenID token to another member's call service
/// `url`. It must be a usable service URL (`https`, or `http` to loopback),
/// a plain base (no query, fragment or userinfo: `jwt::plain_base`), and
/// not point into the local machine or network: loopback only when
/// `allow_local` (the explicit developer setting for the local
/// development stack, see `allow_local_sfu`), never private, link-local or
/// `.local`/`.internal` addresses. A name that merely resolves to a private
/// address is not caught.
pub(crate) fn remote_service_allowed(url: &str, allow_local: bool) -> bool {
    super::jwt::service_url_allowed(url)
        && super::jwt::plain_base(url)
        && remote_host_allowed(url, allow_local)
}

/// The address half of [`remote_service_allowed`], for any URL.
fn remote_host_allowed(url: &str, allow_local: bool) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    match parsed.host() {
        Some(url::Host::Domain(d)) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            if d == "localhost" || d.ends_with(".localhost") {
                allow_local
            } else {
                !d.ends_with(".local") && !d.ends_with(".internal")
            }
        }
        Some(url::Host::Ipv4(ip)) => ipv4_allowed(ip, allow_local),
        Some(url::Host::Ipv6(ip)) => ipv6_allowed(ip, allow_local),
        None => false,
    }
}

/// A public unicast IPv4 address (loopback only when `allow_local`).
fn ipv4_allowed(ip: std::net::Ipv4Addr, allow_local: bool) -> bool {
    if ip.is_loopback() {
        return allow_local;
    }
    let o = ip.octets();
    !(o[0] == 0 // 0.0.0.0/8
        || ip.is_private()
        || ip.is_link_local()
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64/10, CGNAT
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // 198.18/15, benchmarking
        || o[0] >= 224) // multicast, reserved, broadcast
}

/// A public unicast IPv6 address (loopback only when `allow_local`). The
/// forms that embed an IPv4 address (IPv4-mapped, IPv4-compatible, NAT64,
/// 6to4) are judged by it, never as loopback.
fn ipv6_allowed(ip: std::net::Ipv6Addr, allow_local: bool) -> bool {
    if ip.is_loopback() {
        return allow_local;
    }
    let s = ip.segments();
    let v4 = |hi: u16, lo: u16| {
        let [a, b] = hi.to_be_bytes();
        let [c, d] = lo.to_be_bytes();
        ipv4_allowed(std::net::Ipv4Addr::new(a, b, c, d), false)
    };
    if ip.is_unspecified()
        || (s[0] & 0xfe00) == 0xfc00 // fc00::/7, unique local
        || (s[0] & 0xffc0) == 0xfe80 // fe80::/10, link-local
        || (s[0] & 0xffc0) == 0xfec0 // fec0::/10, site-local
        || (s[0] & 0xff00) == 0xff00
    // ff00::/8, multicast
    {
        return false;
    }
    match s {
        // ::ffff:a.b.c.d (mapped) and ::a.b.c.d (compatible)
        [0, 0, 0, 0, 0, 0xffff | 0, hi, lo] => v4(hi, lo),
        // 64:ff9b::/96 (NAT64)
        [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] => v4(hi, lo),
        // 2002::/16 (6to4): the IPv4 address is in the next 32 bits
        [0x2002, hi, lo, ..] => v4(hi, lo),
        _ => true,
    }
}

/// Whether we may open the LiveKit URL another member's service gave us:
/// the same address rule as [`remote_service_allowed`], with `wss`
/// (or `ws` to loopback when `allow_local`).
pub(crate) fn remote_livekit_url_allowed(url: &str, allow_local: bool) -> bool {
    super::jwt::livekit_url_allowed(url) && remote_host_allowed(url, allow_local)
}

/// For each SFU, the LiveKit identities of the members publishing there,
/// for every active member but `own_identity` (`active` oldest first). Our
/// own service is always present, maybe empty: we publish there. Other
/// members' services must pass [`remote_service_allowed`], each sender may
/// bring one new one, and only the first [`MAX_REMOTE_SFUS`] of them (by
/// oldest member) are kept.
pub(crate) fn expected_by_sfu(
    active: &[Membership],
    own_identity: &str,
    own_service: &str,
    allow_local: bool,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut out = BTreeMap::from([(own_service.to_owned(), BTreeSet::new())]);
    let Some(oldest) = active.first() else {
        return out;
    };
    let mut remotes = 0;
    // Senders that already brought a new remote SFU: one each, whatever
    // their (sender-chosen) timestamps say, so that one account cannot
    // fill the slots with several devices.
    let mut brought: BTreeSet<&str> = BTreeSet::new();
    for m in active {
        if m.backend_identity == own_identity {
            continue;
        }
        let Some(url) = transport_of(m, oldest) else {
            continue;
        };
        if url != own_service && !out.contains_key(url) {
            if remotes >= MAX_REMOTE_SFUS
                || brought.contains(m.user_id.as_str())
                || !remote_service_allowed(url, allow_local)
            {
                continue;
            }
            brought.insert(m.user_id.as_str());
            remotes += 1;
        }
        out.entry(url.to_owned())
            .or_default()
            .insert(m.backend_identity.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALICE: &str = "@alice:example.org";

    #[test]
    fn state_keys_follow_the_room_version() {
        assert_eq!(
            state_key(ALICE, "DEV", "11"),
            "_@alice:example.org_DEV_m.call"
        );
        assert_eq!(
            state_key(ALICE, "DEV", "org.matrix.msc3757.11"),
            "@alice:example.org_DEV_m.call"
        );
    }

    #[test]
    fn join_content_matches_element_call_compatibility_mode() {
        let c = join_content(
            ALICE,
            "DEV",
            "https://rtc.example.org/livekit/jwt",
            "!room:example.org",
            None,
            MEMBERSHIP_EXPIRES,
            CallIntent::Audio,
        );
        assert_eq!(
            c,
            json!({
                "application": "m.call",
                "call_id": "",
                "scope": "m.room",
                "device_id": "DEV",
                "membershipID": "@alice:example.org:DEV",
                "expires": 14_400_000,
                "m.call.intent": "audio",
                "focus_active": { "type": "livekit", "focus_selection": "multi_sfu" },
                "foci_preferred": [{
                    "type": "livekit",
                    "livekit_service_url": "https://rtc.example.org/livekit/jwt",
                    "livekit_alias": "!room:example.org",
                }],
            })
        );
        let refreshed = join_content(
            ALICE,
            "DEV",
            "u",
            "!r:x",
            Some(5),
            MEMBERSHIP_EXPIRES * 2,
            CallIntent::Audio,
        );
        assert_eq!(refreshed["created_ts"], 5);
        assert_eq!(refreshed["expires"], 28_800_000);
    }

    #[test]
    fn a_video_call_says_so_in_the_membership() {
        let c = join_content(
            ALICE,
            "DEV",
            "u",
            "!r:x",
            None,
            MEMBERSHIP_EXPIRES,
            CallIntent::Video,
        );
        assert_eq!(c["m.call.intent"], "video");
    }

    #[test]
    fn our_own_content_parses_back() {
        let c = join_content(
            ALICE,
            "DEV",
            "https://sfu",
            "!r:x",
            None,
            MEMBERSHIP_EXPIRES,
            CallIntent::Audio,
        );
        let key = state_key(ALICE, "DEV", "11");
        let m = parse(ALICE, &key, 1_000, &c).expect("valid");
        assert_eq!(m.member_id, "@alice:example.org:DEV");
        assert_eq!(m.livekit_service_url.as_deref(), Some("https://sfu"));
        assert_eq!(m.joined_ms, 1_000);
        assert!(m.is_active(1_000 + 14_399_999));
        assert!(!m.is_active(1_000 + 14_400_000));
    }

    #[test]
    fn element_call_membership_without_membership_id_uses_user_and_device() {
        // Shape of an older Element Call membership (no membershipID,
        // oldest_membership focus selection), created before it was sent.
        let c = json!({
            "application": "m.call", "call_id": "", "scope": "m.room",
            "device_id": "EC", "expires": 14_400_000, "created_ts": 500,
            "focus_active": { "type": "livekit", "focus_selection": "oldest_membership" },
            "foci_preferred": [{ "type": "livekit", "livekit_service_url": "https://a", "livekit_alias": "!r:x" }],
        });
        let m = parse(ALICE, "_@alice:example.org_EC_m.call", 900, &c).unwrap();
        assert_eq!(m.member_id, "@alice:example.org:EC");
        assert_eq!(m.joined_ms, 500, "min(created_ts, origin_server_ts)");
    }

    fn member(user: &str, url: &str, focus: Option<FocusSelection>) -> Membership {
        Membership {
            kind: Kind::State,
            user_id: user.into(),
            device_id: "D".into(),
            member_id: format!("{user}:D"),
            backend_identity: format!("{user}:D"),
            livekit_service_url: Some(url.into()),
            focus,
            joined_ms: 0,
            expires_ms: 1,
        }
    }

    #[test]
    fn transports_follow_the_focus_selection() {
        use FocusSelection::{MultiSfu, OldestMembership};
        let first = member("@a:x", "https://a", Some(OldestMembership));
        let multi = member("@b:y", "https://b", Some(MultiSfu));
        let follower = member("@c:z", "https://c", Some(OldestMembership));
        let unknown = member("@d:w", "https://d", None);
        assert_eq!(transport_of(&first, &first), Some("https://a"));
        assert_eq!(transport_of(&multi, &first), Some("https://b"));
        assert_eq!(transport_of(&follower, &first), Some("https://a"));
        assert_eq!(transport_of(&unknown, &first), None);
        // A follower of a multi-SFU oldest member uses that member's SFU.
        assert_eq!(transport_of(&follower, &multi), Some("https://b"));
    }

    #[test]
    fn members_are_expected_on_their_sfu_but_not_us() {
        use FocusSelection::MultiSfu;
        let us = member("@us:x", "https://own", Some(MultiSfu));
        let near = member("@near:x", "https://own", Some(MultiSfu));
        let far = member("@far:y", "https://far", Some(MultiSfu));
        let lost = member("@lost:z", "https://lost", None);
        let got = expected_by_sfu(&[us, near, far, lost], "@us:x:D", "https://own", false);
        let ids = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<BTreeSet<_>>();
        assert_eq!(
            got,
            BTreeMap::from([
                ("https://far".to_owned(), ids(&["@far:y:D"])),
                ("https://own".to_owned(), ids(&["@near:x:D"])),
            ])
        );
        assert_eq!(
            expected_by_sfu(&[], "@us:x:D", "https://own", false),
            BTreeMap::from([("https://own".to_owned(), BTreeSet::new())])
        );
    }

    #[test]
    fn the_livekit_identity_is_sender_and_device_whatever_membership_id_says() {
        let mut c = join_content(
            ALICE,
            "DEV",
            "https://sfu",
            "!r:x",
            None,
            MEMBERSHIP_EXPIRES,
            CallIntent::Audio,
        );
        c["membershipID"] = json!("a-random-uuid");
        let m = parse(ALICE, &state_key(ALICE, "DEV", "11"), 0, &c).unwrap();
        assert_eq!(m.member_id, "a-random-uuid");
        assert_eq!(m.backend_identity, "@alice:example.org:DEV");
        assert_eq!(m.focus, Some(FocusSelection::MultiSfu));
    }

    #[test]
    fn left_foreign_or_spoofed_memberships_are_ignored() {
        let good = join_content(
            ALICE,
            "DEV",
            "u",
            "!r:x",
            None,
            MEMBERSHIP_EXPIRES,
            CallIntent::Audio,
        );
        let key = state_key(ALICE, "DEV", "11");
        assert!(parse(ALICE, &key, 0, &json!({})).is_none(), "left");
        assert!(
            parse("@mallory:x", &key, 0, &good).is_none(),
            "key owned by someone else"
        );
        assert!(
            parse(ALICE, "_@alice:example.org_OTHER_m.call", 0, &good).is_none(),
            "device does not match the key"
        );
        let mut other_call = good.clone();
        other_call["call_id"] = json!("abc");
        assert!(parse(ALICE, &key, 0, &other_call).is_none());
        let mut other_app = good.clone();
        other_app["application"] = json!("io.example.whiteboard");
        assert!(parse(ALICE, &key, 0, &other_app).is_none());
        let mut no_expiry = good;
        no_expiry.as_object_mut().unwrap().remove("expires");
        assert!(parse(ALICE, &key, 0, &no_expiry).is_none());
    }

    #[test]
    fn device_ids_that_could_collide_or_flood_are_rejected() {
        let with = |d: &str| {
            let mut c = ec_join();
            c["member"]["device_id"] = json!(d);
            c
        };
        assert!(rtc(&with("")).is_none(), "empty");
        assert!(rtc(&with("A:B")).is_none(), "colon");
        assert!(rtc(&with(&"x".repeat(256))).is_none(), "too long");
        assert!(rtc(&with(&"x".repeat(255))).is_some(), "255 bytes is fine");
        let key = state_key(ALICE, "A:B", "11");
        let mut c = join_content(
            ALICE,
            "A:B",
            "u",
            "!r:x",
            None,
            MEMBERSHIP_EXPIRES,
            CallIntent::Audio,
        );
        assert!(parse(ALICE, &key, 0, &c).is_none(), "state: colon");
        c["device_id"] = json!("");
        assert!(parse(ALICE, &state_key(ALICE, "", "11"), 0, &c).is_none());
    }

    #[test]
    fn backdated_senders_cannot_push_real_members_out_of_the_cap() {
        let backdated = |i: usize| {
            let mut m = sticky_member(&format!("@bad{:02}:x", i / 8), &format!("D{}", i % 8), 1);
            m.expires_ms = 1_000;
            m
        };
        let mut sticky: Vec<Membership> = (0..MAX_STICKY_MEMBERS).map(backdated).collect();
        let honest: Vec<Membership> = (0..10)
            .map(|i| {
                let mut m = sticky_member(&format!("@ok{i}:x"), "D", 5_000_000 + i);
                m.expires_ms = 3_600_000;
                m
            })
            .collect();
        sticky.extend(honest);
        let merged = merge_memberships(Vec::new(), sticky, None, |_| true);
        assert_eq!(merged.len(), MAX_STICKY_MEMBERS);
        assert_eq!(
            merged
                .iter()
                .filter(|m| m.user_id.starts_with("@ok"))
                .count(),
            10,
            "every honest member stays"
        );
        // Still oldest first.
        assert!(merged.windows(2).all(|w| w[0].joined_ms <= w[1].joined_ms));
    }

    #[test]
    fn service_urls_with_a_query_fragment_or_userinfo_are_refused() {
        for bad in [
            "https://rtc.example.org/jwt?x=1",
            "https://rtc.example.org?",
            "https://rtc.example.org/jwt#frag",
            "https://user@rtc.example.org",
            "https://user:pw@rtc.example.org/jwt",
            "http://127.0.0.1:8081/?path=",
        ] {
            assert!(!remote_service_allowed(bad, true), "{bad}");
            assert!(!remote_service_allowed(bad, false), "{bad}");
        }
        assert!(remote_service_allowed(
            "https://rtc.example.org/jwt/",
            false
        ));
    }

    #[test]
    fn a_sender_keeps_only_its_oldest_sticky_devices() {
        let sticky: Vec<Membership> = (0..20)
            .map(|i| sticky_member("@a:x", &format!("D{i:02}"), 100 - i))
            .chain([sticky_member("@b:x", "D", 500)])
            .collect();
        let merged = merge_memberships(Vec::new(), sticky, None, |_| true);
        let a: Vec<&str> = merged
            .iter()
            .filter(|m| m.user_id == "@a:x")
            .map(|m| m.device_id.as_str())
            .collect();
        assert_eq!(a.len(), MAX_STICKY_PER_SENDER);
        assert!(a.contains(&"D19"), "the oldest are kept: {a:?}");
        assert!(!a.contains(&"D00"));
        assert!(merged.iter().any(|m| m.user_id == "@b:x"));
    }

    #[test]
    fn only_so_many_remote_sfus_are_expected() {
        use FocusSelection::MultiSfu;
        let active: Vec<Membership> = (0..30)
            .map(|i| {
                let mut m = member(
                    &format!("@u{i:02}:y"),
                    &format!("https://sfu{i:02}.example"),
                    Some(MultiSfu),
                );
                m.joined_ms = i;
                m
            })
            .collect();
        let got = expected_by_sfu(&active, "@us:x:D", "https://own", false);
        assert_eq!(got.len(), MAX_REMOTE_SFUS + 1, "plus our own");
        assert!(got.contains_key("https://sfu00.example"), "oldest first");
        assert!(!got.contains_key("https://sfu29.example"));
        // Members of an SFU we already follow still count.
        let mut more = active.clone();
        more.push(member("@late:y", "https://sfu00.example", Some(MultiSfu)));
        more.last_mut().unwrap().joined_ms = 99;
        let got = expected_by_sfu(&more, "@us:x:D", "https://own", false);
        assert!(got["https://sfu00.example"].contains("@late:y:D"));
    }

    #[test]
    fn other_members_cannot_point_our_token_at_internal_addresses() {
        for bad in [
            "http://127.0.0.1:8080",
            "http://localhost:8080",
            "http://[::1]:8080",
            "https://10.0.0.5",
            "https://192.168.1.1/x",
            "https://169.254.169.254",
            "https://[fd00::1]",
            "https://[fe80::1]",
            "https://0.0.0.0",
            "https://100.64.0.1",
            "https://printer.local",
            "https://db.internal",
            "https://localhost",
            "https://foo.localhost",
            "http://rtc.example.org",
            "ftp://x",
        ] {
            assert!(!remote_service_allowed(bad, false), "{bad}");
        }
        assert!(remote_service_allowed(
            "https://rtc.example.org/livekit/jwt",
            false
        ));
        assert!(remote_service_allowed("http://127.0.0.1:8081", true));
        assert!(remote_service_allowed("http://localhost:8081", true));
        assert!(!remote_service_allowed("https://10.0.0.5", true));
        // Unusable URLs are not connected to.
        use FocusSelection::MultiSfu;
        let evil = member("@e:y", "http://127.0.0.1:1", Some(MultiSfu));
        let got = expected_by_sfu(std::slice::from_ref(&evil), "@us:x:D", "https://own", false);
        assert_eq!(got.len(), 1);
        let got = expected_by_sfu(&[evil], "@us:x:D", "https://own", true);
        assert_eq!(got.len(), 2);
    }

    const EC_JOIN: &str = include_str!("../../tests/fixtures/ec_rtc_member_join.json");
    const CAROL: &str = "@carol:example.org";

    fn ec_join() -> Value {
        serde_json::from_str(EC_JOIN).expect("fixture is JSON")
    }

    fn rtc(content: &Value) -> Option<Membership> {
        let event: RtcEvent =
            serde_json::from_value(json!({ "origin_server_ts": 1_000, "content": content }))
                .ok()?;
        parse_rtc(CAROL, "$e", 3_601_000, &event)
    }

    #[test]
    fn element_calls_sticky_join_parses() {
        let m = rtc(&ec_join()).expect("valid");
        assert_eq!(m.kind, Kind::Sticky);
        assert_eq!(m.user_id, CAROL);
        assert_eq!(m.device_id, "ECDEVICE");
        assert_eq!(m.member_id, "5c1f3f0e-6f6e-4a53-9a58-1f3a1c1f2f11");
        assert_eq!(m.backend_identity, "@carol:example.org:ECDEVICE");
        assert_eq!(m.focus, Some(FocusSelection::MultiSfu));
        assert_eq!(
            m.livekit_service_url.as_deref(),
            Some("https://rtc.example.org/livekit/jwt")
        );
        assert_eq!(m.joined_ms, 1_000);
        assert!(m.is_active(3_600_999));
        assert!(!m.is_active(3_601_000));
    }

    #[test]
    fn invalid_sticky_memberships_are_ignored() {
        let mut leave = ec_join();
        leave["member"] = json!({ "id": "x", "membership": "leave" });
        assert!(rtc(&leave).is_none(), "leave");
        let mut wrong_slot = ec_join();
        wrong_slot["slot_id"] = json!("m.call#OTHER");
        assert!(rtc(&wrong_slot).is_none(), "slot");
        let mut other_app = ec_join();
        other_app["application"]["type"] = json!("m.whiteboard");
        other_app["slot_id"] = json!("m.whiteboard#ROOM");
        assert!(rtc(&other_app).is_none(), "application");
        let mut spoof = ec_join();
        spoof["member"]["user_id"] = json!("@mallory:example.org");
        assert!(rtc(&spoof).is_none(), "user_id is not the sender");
        let mut no_key = ec_join();
        no_key.as_object_mut().unwrap().remove("msc4354_sticky_key");
        assert!(rtc(&no_key).is_none(), "sticky key");
        let mut stable_key = no_key;
        stable_key["sticky_key"] = json!("k");
        assert!(rtc(&stable_key).is_some(), "the stable key name counts");
        let mut bad_transports = ec_join();
        bad_transports["transports"]["published"] = json!([{ "no": "type" }]);
        assert!(rtc(&bad_transports).is_none(), "transport without a type");
        let mut no_transports = ec_join();
        no_transports.as_object_mut().unwrap().remove("transports");
        assert!(rtc(&no_transports).is_none(), "transports");
        let mut no_device = ec_join();
        no_device["member"]
            .as_object_mut()
            .unwrap()
            .remove("device_id");
        assert!(rtc(&no_device).is_none(), "device");
    }

    #[test]
    fn a_url_only_transport_is_a_member_without_an_sfu_we_can_use() {
        let mut c = ec_join();
        c["transports"]["published"] =
            json!([{ "type": "m.livekit", "url": "https://hs.example.org/rtc" }]);
        let m = rtc(&c).expect("still a member");
        assert_eq!(m.livekit_service_url, None);
        assert_eq!(m.focus, Some(FocusSelection::MultiSfu));
    }

    #[test]
    fn the_stable_livekit_transport_wins_over_the_legacy_one() {
        let mut c = ec_join();
        c["transports"]["published"] = json!([
            { "type": "livekit", "livekit_service_url": "https://legacy" },
            { "type": "other", "livekit_service_url": "https://other" },
            { "type": "m.livekit", "livekit_service_url": "https://stable" },
        ]);
        assert_eq!(
            rtc(&c).unwrap().livekit_service_url.as_deref(),
            Some("https://stable")
        );
        c["transports"]["published"] = json!([
            { "type": "other", "livekit_service_url": "https://other" },
            { "type": "livekit", "livekit_service_url": "https://legacy" },
        ]);
        assert_eq!(
            rtc(&c).unwrap().livekit_service_url.as_deref(),
            Some("https://legacy")
        );
    }

    fn sticky_member(user: &str, device: &str, joined_ms: u64) -> Membership {
        Membership {
            device_id: device.into(),
            member_id: format!("uuid-{user}-{device}"),
            joined_ms,
            kind: Kind::Sticky,
            ..member(user, "https://sfu", Some(FocusSelection::MultiSfu))
        }
    }

    fn state_member(user: &str, device: &str, joined_ms: u64) -> Membership {
        Membership {
            device_id: device.into(),
            member_id: format!("{user}:{device}"),
            joined_ms,
            ..member(user, "https://sfu", Some(FocusSelection::MultiSfu))
        }
    }

    #[test]
    fn choose_mode_follows_the_rule() {
        use RtcMode::{Compatibility as C, Matrix2 as M};
        use RtcModeChoice as Ch;
        let sticky = vec![
            sticky_member("@a:x", "D1", 1),
            sticky_member("@b:x", "D1", 2),
        ];
        let mixed = vec![
            sticky_member("@a:x", "D1", 1),
            state_member("@b:x", "D1", 2),
        ];
        let state = vec![state_member("@a:x", "D1", 1)];
        let cases = [
            (Ch::Compatibility, true, &sticky, C),
            (Ch::Compatibility, true, &vec![], C),
            (Ch::Matrix2, true, &vec![], M),
            (Ch::Matrix2, true, &state, M),
            (Ch::Matrix2, false, &sticky, C),
            (Ch::Automatic, true, &vec![], C),
            (Ch::Automatic, true, &sticky, M),
            (Ch::Automatic, true, &mixed, C),
            (Ch::Automatic, true, &state, C),
            (Ch::Automatic, false, &sticky, C),
        ];
        for (choice, supported, others, want) in cases {
            assert_eq!(
                choose_mode(choice, supported, others),
                want,
                "{choice:?} {supported} {others:?}"
            );
        }
        assert!(all_sticky(&sticky) && !all_sticky(&mixed) && !all_sticky(&[]));
    }

    #[test]
    fn merging_puts_sticky_first_per_device_and_oldest_first() {
        let state = vec![
            state_member("@a:x", "D1", 30),
            state_member("@b:x", "D1", 10),
        ];
        let sticky = vec![
            sticky_member("@a:x", "D1", 40),
            sticky_member("@c:x", "D1", 20),
        ];
        let merged = merge_memberships(state, sticky, None, |_| true);
        let got: Vec<(&str, Kind)> = merged
            .iter()
            .map(|m| (m.user_id.as_str(), m.kind))
            .collect();
        assert_eq!(
            got,
            [
                ("@b:x", Kind::State),
                ("@c:x", Kind::Sticky),
                ("@a:x", Kind::Sticky),
            ]
        );
    }

    #[test]
    fn a_closed_slot_or_a_sender_who_left_hides_sticky_members_only() {
        let state = vec![state_member("@a:x", "D1", 10)];
        let sticky = vec![
            sticky_member("@b:x", "D1", 20),
            sticky_member("@gone:x", "D1", 30),
        ];
        let open = json!({ "status": "open", "application": { "type": "m.call" } });
        let merged = merge_memberships(state.clone(), sticky.clone(), Some(&open), |u| {
            u != "@gone:x"
        });
        let users: Vec<&str> = merged.iter().map(|m| m.user_id.as_str()).collect();
        assert_eq!(users, ["@a:x", "@b:x"]);
        let closed = json!({ "status": "closed", "application": { "type": "m.call" } });
        let merged = merge_memberships(state, sticky, Some(&closed), |_| true);
        let users: Vec<&str> = merged.iter().map(|m| m.user_id.as_str()).collect();
        assert_eq!(users, ["@a:x"]);
    }

    #[test]
    fn more_internal_ranges_are_refused() {
        for bad in [
            "https://0.1.2.3",
            "https://198.18.0.1",
            "https://198.19.255.255",
            "https://192.0.0.8",
            "https://224.0.0.1",
            "https://239.1.2.3",
            "https://240.0.0.1",
            "https://255.255.255.255",
            "https://[::10.0.0.1]",
            "https://[::127.0.0.1]",
            "https://[::a00:1]",
            "https://[64:ff9b::a00:1]",
            "https://[64:ff9b::7f00:1]",
            "https://[64:ff9b::a9fe:a9fe]",
            "https://[2002:a00:1::]",
            "https://[2002:7f00:1::1]",
            "https://[2002:a9fe:a9fe::]",
            "https://[fec0::1]",
            "https://[feff::1]",
            "https://[ff02::1]",
            "https://[ff00::]",
            "https://[::ffff:10.0.0.1]",
        ] {
            assert!(!remote_service_allowed(bad, true), "{bad}");
        }
        for good in [
            "https://8.8.8.8",
            "https://198.17.0.1",
            "https://198.20.0.1",
            "https://192.0.2.1",
            "https://[2001:db8::1]",
            "https://[64:ff9b::808:808]",
            "https://[2002:808:808::]",
            "https://[2606:4700::1111]",
        ] {
            assert!(remote_service_allowed(good, false), "{good}");
        }
    }

    #[test]
    fn the_livekit_url_another_service_gives_follows_the_address_rule() {
        for bad in [
            "wss://10.0.0.5",
            "wss://169.254.169.254",
            "wss://[fd00::1]",
            "wss://printer.local",
            "wss://127.0.0.1:7880",
            "ws://127.0.0.1:7880",
            "ws://localhost:7880",
            "ws://[::1]:7880",
            "ws://sfu.example.org",
            "https://sfu.example.org",
        ] {
            assert!(!remote_livekit_url_allowed(bad, false), "{bad}");
        }
        assert!(remote_livekit_url_allowed("wss://sfu.example.org", false));
        assert!(remote_livekit_url_allowed("ws://127.0.0.1:7880", true));
        assert!(remote_livekit_url_allowed("wss://localhost:7880", true));
        assert!(!remote_livekit_url_allowed("wss://10.0.0.5", true));
        assert!(!remote_livekit_url_allowed("ws://sfu.example.org", true));
    }

    #[test]
    fn one_sender_cannot_take_the_remote_sfu_slots_by_backdating() {
        use FocusSelection::MultiSfu;
        // Mallory: 8 devices on 8 SFUs, all backdated before everyone.
        let mut active: Vec<Membership> = (0..8u64)
            .map(|i| {
                let mut m = member(
                    "@mallory:evil",
                    &format!("https://evil{i}.example"),
                    Some(MultiSfu),
                );
                m.device_id = format!("D{i}");
                m.backend_identity = format!("@mallory:evil:D{i}");
                m.joined_ms = i;
                m
            })
            .collect();
        for i in 0..3u64 {
            let mut m = member(
                &format!("@honest{i}:y"),
                &format!("https://honest{i}.example"),
                Some(MultiSfu),
            );
            m.joined_ms = 100 + i;
            active.push(m);
        }
        let got = expected_by_sfu(&active, "@us:x:D", "https://own", false);
        for i in 0..3 {
            assert!(
                got.contains_key(&format!("https://honest{i}.example")),
                "honest {i} is connected"
            );
        }
        let evil = got.keys().filter(|u| u.contains("evil")).count();
        assert_eq!(evil, 1, "one new remote SFU per sender");
    }

    #[test]
    fn a_copied_member_id_cannot_take_another_participants_id() {
        let alice = rtc_for("@alice:example.org", "same-id").expect("valid");
        let mallory = rtc_for("@mallory:evil.org", "same-id").expect("valid");
        assert_eq!(alice.member_id, mallory.member_id, "the sender chose it");
        assert_ne!(alice.participant_id(), mallory.participant_id());
        assert_eq!(alice.participant_id(), "@alice:example.org:ECDEVICE");
        assert_eq!(mallory.participant_id(), "@mallory:evil.org:ECDEVICE");
    }

    #[test]
    fn our_own_participant_id_cannot_be_taken() {
        let own = member_id("@me:example.org", "OWN");
        let mallory = rtc_for("@mallory:evil.org", &own).expect("valid");
        assert_ne!(mallory.participant_id(), own);
        // And through merging: every participant ID is distinct.
        let mut state = state_member("@me:example.org", "OWN", 5);
        state.backend_identity = own.clone();
        let merged = merge_memberships(vec![state], vec![mallory], None, |_| true);
        let ids: BTreeSet<&str> = merged.iter().map(Membership::participant_id).collect();
        assert_eq!(ids.len(), merged.len());
        assert!(ids.contains(own.as_str()));
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn a_member_id_longer_than_255_bytes_is_refused() {
        assert!(rtc_for(CAROL, &"i".repeat(255)).is_some());
        assert!(rtc_for(CAROL, &"i".repeat(256)).is_none());
        let key = state_key(ALICE, "DEV", "11");
        let mut c = join_content(
            ALICE,
            "DEV",
            "https://sfu",
            "!r:x",
            None,
            MEMBERSHIP_EXPIRES,
            CallIntent::Audio,
        );
        c["membershipID"] = json!("i".repeat(255));
        assert!(parse(ALICE, &key, 1_000, &c).is_some());
        c["membershipID"] = json!("i".repeat(256));
        assert!(parse(ALICE, &key, 1_000, &c).is_none());
    }

    fn rtc_for(sender: &str, id: &str) -> Option<Membership> {
        let mut c = ec_join();
        c["member"]["id"] = json!(id);
        c["member"]["user_id"] = json!(sender);
        let event: RtcEvent =
            serde_json::from_value(json!({ "origin_server_ts": 1_000, "content": c })).ok()?;
        parse_rtc(sender, "$e", 3_601_000, &event)
    }

    const ALICE_ID: &str = "0b9f1c52-3d0e-4b57-8a66-7f1d2c3e4a5b";

    fn ours(intent: CallIntent) -> Value {
        rtc_join_content(
            CAROL,
            "ECDEVICE",
            ALICE_ID,
            "https://rtc.example.org/livekit/jwt",
            "!room:example.org",
            intent,
        )
    }

    #[test]
    fn our_sticky_join_is_a_valid_member_for_our_own_parser() {
        let m = rtc(&ours(CallIntent::Video)).expect("valid");
        assert_eq!(m.kind, Kind::Sticky);
        assert_eq!(m.user_id, CAROL);
        assert_eq!(m.device_id, "ECDEVICE");
        assert_eq!(m.member_id, ALICE_ID);
        assert_eq!(m.backend_identity, "@carol:example.org:ECDEVICE");
        assert_eq!(m.focus, Some(FocusSelection::MultiSfu));
        assert_eq!(
            m.livekit_service_url.as_deref(),
            Some("https://rtc.example.org/livekit/jwt")
        );
    }

    #[test]
    fn our_sticky_join_has_element_calls_fields() {
        // Element's content, but for the IDs (the URLs are the same).
        let mut theirs = ec_join();
        theirs["member"]["id"] = json!(ALICE_ID);
        theirs["msc4354_sticky_key"] = json!(ALICE_ID);
        assert_eq!(ours(CallIntent::Video), theirs);
        // The stable spelling, as js-sdk `toStableCallIntent` writes it.
        assert_eq!(
            ours(CallIntent::Audio)["application"],
            json!({ "type": "m.call", "intent": "m.audio" })
        );
    }

    #[test]
    fn our_sticky_leave_is_a_tombstone_the_parser_ignores() {
        let leave = rtc_leave_content(ALICE_ID);
        assert_eq!(
            leave,
            json!({
                "slot_id": "m.call#ROOM",
                "member": { "id": ALICE_ID, "membership": "leave" },
                "msc4354_sticky_key": ALICE_ID,
            })
        );
        assert!(rtc(&leave).is_none());
    }

    #[test]
    fn member_ids_are_random_uuid_v4() {
        let a = new_member_id();
        let b = new_member_id();
        assert_ne!(a, b);
        let parts: Vec<&str> = a.split('-').collect();
        assert_eq!(
            parts.iter().map(|p| p.len()).collect::<Vec<_>>(),
            [8, 4, 4, 4, 12]
        );
        assert!(a.chars().all(|c| c == '-' || c.is_ascii_hexdigit()));
        assert!(a.chars().all(|c| !c.is_ascii_uppercase()));
        assert_eq!(parts[2].as_bytes()[0], b'4', "version");
        assert!(matches!(parts[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'));
    }
}
