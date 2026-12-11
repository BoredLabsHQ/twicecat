//! The LiveKit access token, from a homeserver's MatrixRTC authorization
//! service (lk-jwt-service), in exchange for a Matrix OpenID token.
//!
//! Element Call's compatibility mode uses the legacy `/sfu/get` endpoint for
//! the SFU it publishes to; the LiveKit identity is then `user:device`
//! (the membership's `membershipID`). For other members' SFUs, where it only
//! subscribes, it tries the Matrix 2.0 `/get_token` first.

use std::fmt;

use matrix_sdk::Client;
use matrix_sdk::ruma::api::client::account::request_openid_token;
use serde::Deserialize;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::api::CoreError;

/// Where and how to connect to the SFU. `Debug` hides the token.
pub(crate) struct SfuAccess {
    /// LiveKit signalling URL (`wss://`, or `ws://` on loopback).
    pub url: String,
    pub jwt: Zeroizing<String>,
}

impl fmt::Debug for SfuAccess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SfuAccess")
            .field("url", &self.url)
            .field("jwt", &format_args!("<redacted, {} bytes>", self.jwt.len()))
            .finish()
    }
}

/// `https`, or `http`/`ws` only towards loopback, as for homeservers.
fn allowed(url: &str, secure: &str, plain: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() == secure {
        return parsed.host().is_some();
    }
    parsed.scheme() == plain
        && match parsed.host() {
            Some(url::Host::Domain(d)) => d == "localhost",
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        }
}

/// Our own homeserver's call service URL, as it advertises it: `https`, or
/// `http` to loopback. (Another member's is held to more: see
/// [`plain_base`].)
pub(crate) fn service_url_allowed(url: &str) -> bool {
    allowed(url, "https", "http")
}

/// Whether `url` is a plain base the request path can be appended to: no
/// query (`?` would turn the path into one), fragment or userinfo. Asked of
/// other members' services only, whose URLs we do not control.
pub(crate) fn plain_base(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    parsed.query().is_none()
        && parsed.fragment().is_none()
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && !url.contains(['?', '#'])
}

pub(crate) fn livekit_url_allowed(url: &str) -> bool {
    allowed(url, "wss", "ws")
}

#[derive(Deserialize)]
struct SfuReply {
    url: String,
    jwt: String,
}

/// A fresh OpenID token for us, in the shape the services expect. The
/// value holds a secret: callers keep it inside `Zeroizing` request bodies.
async fn openid_token(client: &Client) -> Result<Value, CoreError> {
    let user_id = client.user_id().ok_or(CoreError::NotLoggedIn)?.to_owned();
    let openid = client
        .send(request_openid_token::v3::Request::new(user_id))
        .await
        .map_err(|_| CoreError::Call("could not get an OpenID token".into()))?;
    Ok(json!({
        "access_token": openid.access_token,
        "token_type": openid.token_type,
        "matrix_server_name": openid.matrix_server_name,
        "expires_in": openid.expires_in.as_secs(),
    }))
}

/// Body of the legacy `/sfu/get` request (the LiveKit identity becomes
/// `user:device`).
fn legacy_body(room_id: &str, openid: Value, device_id: &str) -> Value {
    json!({ "room": room_id, "openid_token": openid, "device_id": device_id })
}

/// Body of the Matrix 2.0 `/get_token` request, as Element Call sends it
/// (`getLiveKitJWT`, slot `m.call#ROOM`).
fn get_token_body(
    room_id: &str,
    openid: Value,
    user_id: &str,
    device_id: &str,
    member_id: &str,
) -> Value {
    json!({
        "room_id": room_id,
        "slot_id": "m.call#ROOM",
        "openid_token": openid,
        "member": { "id": member_id, "claimed_user_id": user_id, "claimed_device_id": device_id },
    })
}

/// Whose call service a request goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    /// Our own homeserver's service (from its `.well-known`).
    Own,
    /// Another member's service, named in their membership event: nothing
    /// they say may take our token to this machine or its network.
    Other { allow_local: bool },
}

/// The most a call service may answer: a token reply is well under 4 KiB,
/// and a member's service is somebody else's server.
const MAX_REPLY: usize = 64 * 1024;

/// Reads the reply's body, refusing more than [`MAX_REPLY`] bytes (by its
/// announced length, or as it comes in). The body holds a token: it is
/// wiped when dropped.
async fn read_limited(
    mut response: matrix_sdk::reqwest::Response,
) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    let too_big = || CoreError::Call("the call service reply is too large".into());
    if response
        .content_length()
        .is_some_and(|n| n > MAX_REPLY as u64)
    {
        return Err(too_big());
    }
    // Reserved at once, so that it never moves (and leaves a copy) as it
    // grows.
    let mut body = Zeroizing::new(Vec::with_capacity(MAX_REPLY));
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| CoreError::Call("the call service reply was cut off".into()))?
    {
        if body.len() + chunk.len() > MAX_REPLY {
            return Err(too_big());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// POSTs `body` to `service_url` + `path` and checks the reply.
async fn request(
    service_url: &str,
    path: &str,
    body: Value,
    reach: Reach,
) -> Result<SfuAccess, CoreError> {
    let service_ok = match reach {
        Reach::Own => service_url_allowed(service_url),
        Reach::Other { allow_local } => {
            super::membership::remote_service_allowed(service_url, allow_local)
        }
    };
    if !service_ok {
        return Err(CoreError::Call("the call service must use https".into()));
    }
    let body = Zeroizing::new(body.to_string());
    let endpoint = format!("{}{path}", service_url.trim_end_matches('/'));
    // Bounded like the other steps of a join (`CALL_STEP_LIMIT`): a service
    // that accepts the connection and never answers must not hold the core.
    let mut builder = matrix_sdk::reqwest::Client::builder().timeout(super::CALL_STEP_LIMIT);
    if matches!(reach, Reach::Other { .. }) {
        // A redirect would send our OpenID token wherever the service says,
        // past the address rule `service_url` passed.
        builder = builder.redirect(matrix_sdk::reqwest::redirect::Policy::none());
    }
    let client = builder
        .build()
        .map_err(|_| CoreError::Call("the call service is unreachable".into()))?;
    let response = client
        .post(endpoint)
        .header("content-type", "application/json")
        .body(body.as_str().to_owned())
        .send()
        .await
        .map_err(|_| CoreError::Call("the call service is unreachable".into()))?;
    if !response.status().is_success() {
        return Err(CoreError::Call(format!(
            "the call service refused the token request (HTTP {})",
            response.status().as_u16()
        )));
    }
    let text = read_limited(response).await?;
    let reply: SfuReply = serde_json::from_slice(&text)
        .map_err(|_| CoreError::Call("the call service sent an invalid reply".into()))?;
    let url_ok = match reach {
        Reach::Own => livekit_url_allowed(&reply.url),
        Reach::Other { allow_local } => {
            super::membership::remote_livekit_url_allowed(&reply.url, allow_local)
        }
    };
    if !url_ok {
        return Err(CoreError::Call(
            "the call server must use a secure connection".into(),
        ));
    }
    Ok(SfuAccess {
        url: reply.url,
        jwt: Zeroizing::new(reply.jwt),
    })
}

/// A token to publish on our own service, through the legacy `/sfu/get`
/// (Element Call's compatibility mode does the same for its own SFU).
pub(crate) async fn sfu_access(
    client: &Client,
    service_url: &str,
    room_id: &str,
) -> Result<SfuAccess, CoreError> {
    let device_id = client.device_id().ok_or(CoreError::NotLoggedIn)?.to_owned();
    let openid = openid_token(client).await?;
    request(
        service_url,
        "/sfu/get",
        legacy_body(room_id, openid, device_id.as_str()),
        Reach::Own,
    )
    .await
}

/// A token to subscribe on another member's service. As Element Call for
/// SFUs it does not publish to: `/get_token` first, then `/sfu/get`. A
/// service for another homeserver grants subscribe-only access.
pub(crate) async fn subscribe_access(
    client: &Client,
    service_url: &str,
    room_id: &str,
    allow_local: bool,
) -> Result<SfuAccess, CoreError> {
    let reach = Reach::Other { allow_local };
    let user_id = client.user_id().ok_or(CoreError::NotLoggedIn)?.to_owned();
    let device_id = client.device_id().ok_or(CoreError::NotLoggedIn)?.to_owned();
    let member_id = super::membership::member_id(user_id.as_str(), device_id.as_str());
    let body = get_token_body(
        room_id,
        openid_token(client).await?,
        user_id.as_str(),
        device_id.as_str(),
        &member_id,
    );
    match request(service_url, "/get_token", body, reach).await {
        Ok(access) => Ok(access),
        Err(_) => {
            let openid = openid_token(client).await?;
            request(
                service_url,
                "/sfu/get",
                legacy_body(room_id, openid, device_id.as_str()),
                reach,
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_policy() {
        assert!(service_url_allowed("https://rtc.example.org/livekit/jwt"));
        assert!(service_url_allowed("http://127.0.0.1:8080"));
        assert!(service_url_allowed("http://localhost:8080"));
        assert!(!service_url_allowed("http://rtc.example.org"));
        assert!(!service_url_allowed("ftp://x"));
        // Our own homeserver's service is taken as it is advertised (as on
        // `main`); only other members' services are held to a plain base.
        assert!(service_url_allowed("https://rtc.example.org/jwt?x=1"));
        assert!(service_url_allowed("https://rtc.example.org/jwt#x"));
        assert!(service_url_allowed("https://u:p@rtc.example.org/jwt"));
        assert!(!super::super::membership::remote_service_allowed(
            "https://rtc.example.org/jwt?x=1",
            false
        ));
        assert!(livekit_url_allowed("wss://sfu.example.org"));
        assert!(livekit_url_allowed("ws://127.0.0.1:7880"));
        assert!(livekit_url_allowed("ws://[::1]:7880"));
        assert!(!livekit_url_allowed("ws://sfu.example.org"));
        assert!(!livekit_url_allowed("https://sfu.example.org"));
    }

    #[test]
    fn token_request_bodies_match_element_call() {
        let openid = json!({ "access_token": "t" });
        assert_eq!(
            legacy_body("!r:x", openid.clone(), "DEV"),
            json!({ "room": "!r:x", "openid_token": { "access_token": "t" }, "device_id": "DEV" })
        );
        assert_eq!(
            get_token_body("!r:x", openid, "@a:x", "DEV", "@a:x:DEV"),
            json!({
                "room_id": "!r:x",
                "slot_id": "m.call#ROOM",
                "openid_token": { "access_token": "t" },
                "member": { "id": "@a:x:DEV", "claimed_user_id": "@a:x", "claimed_device_id": "DEV" },
            })
        );
    }

    #[test]
    fn debug_hides_the_token() {
        let access = SfuAccess {
            url: "wss://sfu".into(),
            jwt: Zeroizing::new("secret-jwt-x".into()),
        };
        let dbg = format!("{access:?}");
        assert!(!dbg.contains("secret-jwt-x"), "{dbg}");
        assert!(dbg.contains("wss://sfu"));
    }

    /// A one-thread HTTP server on loopback answering every request with
    /// `reply`; returns its port and how many requests it got.
    fn serve(reply: String) -> (u16, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let hits = std::sync::Arc::new(AtomicUsize::new(0));
        let seen = hits.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                seen.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (port, hits)
    }

    fn json_reply(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[tokio::test]
    async fn a_reply_over_64_kib_is_refused() {
        let pad = "a".repeat(MAX_REPLY + 1);
        let big = format!(r#"{{"url":"ws://127.0.0.1:7880","jwt":"x","pad":"{pad}"}}"#);
        // Announced by its length.
        let (port, _) = serve(json_reply(&big));
        let url = format!("http://127.0.0.1:{port}");
        let got = request(&url, "/sfu/get", json!({}), Reach::Own).await;
        assert_eq!(
            got.err(),
            Some(CoreError::Call(
                "the call service reply is too large".into()
            ))
        );
        // Not announced: the body just goes on until the connection closes.
        let (port, _) = serve(format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{big}"
        ));
        let url = format!("http://127.0.0.1:{port}");
        let got = request(&url, "/sfu/get", json!({}), Reach::Own).await;
        assert_eq!(
            got.err(),
            Some(CoreError::Call(
                "the call service reply is too large".into()
            ))
        );
        // A normal one is read.
        let (port, _) = serve(json_reply(r#"{"url":"ws://127.0.0.1:7880","jwt":"x"}"#));
        let url = format!("http://127.0.0.1:{port}");
        assert!(
            request(&url, "/sfu/get", json!({}), Reach::Own)
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn only_another_members_service_url_must_be_a_plain_base() {
        use std::sync::atomic::Ordering;
        let (port, hits) = serve(json_reply(r#"{"url":"ws://127.0.0.1:7880","jwt":"x"}"#));
        let urls = [
            format!("http://127.0.0.1:{port}/x?"),
            format!("http://127.0.0.1:{port}?"),
            format!("http://127.0.0.1:{port}/#"),
            format!("http://user@127.0.0.1:{port}"),
        ];
        // Another member's: a query, a fragment or userinfo is refused,
        // without a request.
        for url in &urls {
            let other = Reach::Other { allow_local: true };
            assert!(request(url, "/get_token", json!({}), other).await.is_err());
        }
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        // Our own homeserver's service is called as advertised, as before.
        for (n, url) in urls.iter().enumerate() {
            let got = request(url, "/get_token", json!({}), Reach::Own).await;
            assert!(got.is_ok(), "{url}: {:?}", got.err());
            assert_eq!(hits.load(Ordering::SeqCst), n + 1);
        }
    }

    #[tokio::test]
    async fn another_members_service_cannot_redirect_our_token() {
        use std::sync::atomic::Ordering;
        let (target, target_hits) = serve(json_reply(r#"{"url":"ws://127.0.0.1:1","jwt":"x"}"#));
        let (port, hits) = serve(format!(
            "HTTP/1.1 307 Temporary Redirect\r\nlocation: http://127.0.0.1:{target}/get_token\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        ));
        let url = format!("http://127.0.0.1:{port}");
        let got = request(
            &url,
            "/get_token",
            json!({}),
            Reach::Other { allow_local: true },
        )
        .await;
        assert!(got.is_err(), "a redirect is a failure");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(target_hits.load(Ordering::SeqCst), 0, "not followed");
    }

    #[tokio::test]
    async fn the_reply_url_of_another_members_service_follows_the_address_rule() {
        let reply = json_reply(r#"{"url":"ws://127.0.0.1:7880","jwt":"x"}"#);
        let (port, _) = serve(reply);
        let url = format!("http://127.0.0.1:{port}");
        let other = |allow_local| Reach::Other { allow_local };
        assert!(
            request(&url, "/get_token", json!({}), other(false))
                .await
                .is_err(),
            "loopback is not for other members' services without allow_local"
        );
        let ok = request(&url, "/get_token", json!({}), other(true))
            .await
            .expect("allowed on a local stack");
        assert_eq!(ok.url, "ws://127.0.0.1:7880");
        assert!(
            request(&url, "/sfu/get", json!({}), Reach::Own)
                .await
                .is_ok(),
            "our own service keeps the old rule"
        );
        let private = json_reply(r#"{"url":"wss://10.0.0.5","jwt":"x"}"#);
        let (port, _) = serve(private);
        let url = format!("http://127.0.0.1:{port}");
        assert!(
            request(&url, "/get_token", json!({}), other(true))
                .await
                .is_err()
        );
    }
}
