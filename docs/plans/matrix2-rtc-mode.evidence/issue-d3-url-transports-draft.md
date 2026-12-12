Filed as #115.

# Title
Matrix 2.0 calls: members whose only transport is a `url` get no SFU subscription

# Body
Follow-up of `docs/plans/matrix2-rtc-mode.md` (decision D3, issue #17).

Twicecat reads sticky `m.rtc.member` events (MSC4354) from Element Call, but it only connects to members whose transport is `{ type: "m.livekit", livekit_service_url, livekit_alias }`. A member whose only published transport has a `url` and no `livekit_service_url` is listed as a participant (call pill, participants panel, room list count) but Twicecat does not subscribe to its audio or video. The core logs the transport kind at debug level and nothing else.

What supporting these needs:
- **Hashed LiveKit identities.** Such members join the SFU under a hash of the user ID and member ID (js-sdk `computeRtcIdentityRaw`: unpadded base64 of SHA-256 over the JSON array `[userId, memberId]`) instead of `user:device`. The participant matching, the key provider identities and the "participant without a membership is not played" check key on `user:device` today. `sha2` would become a direct dependency of `crates/core` (it is only transitive now), which needs approval (AGENTS.md rule 3).
- **The homeserver token endpoint.** For a `url` transport the token comes from an endpoint the format does not name in the way the call service does (`/sfu/get`). The request, the auth (OpenID token) and the reply shape have to be confirmed against Element Call's source and a homeserver that offers it, then checked against the remote-service URL rules of Task 3 (no private or loopback addresses, no redirects, reply size cap).
- **Tests.** The local stack has no homeserver with such an endpoint; an integration test needs one (or a small test server).

Acceptance: a call with a `url`-only Element Call member is heard in both directions, in plain and encrypted rooms, and the security rules for remote transports still hold.
