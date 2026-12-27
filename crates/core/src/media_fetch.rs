//! The client's media fetcher: it reads a body in chunks and stops at a cap,
//! where the SDK's default fetcher buffers whatever the server sends.
//!
//! A message's declared size is only the sender's word, so the download itself
//! must be bounded: the caller sets the limit with [`with_cap`]. An encrypted
//! file is decrypted into a second buffer, so memory can reach twice the cap.
//! The request and the endpoint choice follow the SDK's `DefaultMediaFetcher`;
//! the SDK media cache still sits in front of this.
//!
//! Nothing here logs, and the errors carry no server text.

use std::borrow::Cow;
use std::fmt;
use std::future::Future;
use std::io::{Cursor, Read};

use futures_util::future::BoxFuture;
use matrix_sdk::config::RequestConfig;
use matrix_sdk::media::{MediaFetcher, MediaFormat, MediaRequestParameters};
use matrix_sdk::reqwest;
use matrix_sdk::ruma::api::auth_scheme::SendAccessToken;
use matrix_sdk::ruma::api::client::{authenticated_media, media};
use matrix_sdk::ruma::api::{Metadata, OutgoingRequestExt, SupportedVersions};
use matrix_sdk::ruma::events::room::MediaSource;
use matrix_sdk::{Client, Error, SharedObservable, TransmissionProgress};
use matrix_sdk_crypto::{AttachmentDecryptor, MediaEncryptionInfo};

use crate::media::MAX_THUMBNAIL_BYTES;

tokio::task_local! {
    static CAP: u64;
}

/// Runs `work` (a `Media::get_media_content` call) with its downloads limited
/// to `cap` bytes. Without it the limit is [`MAX_THUMBNAIL_BYTES`], so a caller
/// that forgets fails closed.
pub(crate) fn with_cap<F: Future>(cap: u64, work: F) -> impl Future<Output = F::Output> {
    CAP.scope(cap, work)
}

/// Fixed texts only.
#[derive(Debug, PartialEq, Eq)]
enum Fail {
    Request,
    /// Unreachable, or the body broke off.
    Network,
    /// The server refused the token.
    Unauthorized,
    Status,
    /// The body is, or says it is, over the cap.
    TooBig,
    Decrypt,
}

impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Request => "the media request could not be built",
            Self::Network => "the media could not be downloaded",
            Self::Unauthorized => "the media server refused the session",
            Self::Status => "the media server did not return the file",
            Self::TooBig => "the media is over the size limit",
            Self::Decrypt => "the media could not be decrypted",
        })
    }
}

impl std::error::Error for Fail {}

impl From<Fail> for Error {
    fn from(fail: Fail) -> Self {
        Self::UnknownError(Box::new(fail))
    }
}

async fn read_capped(mut response: reqwest::Response, cap: u64) -> Result<Vec<u8>, Fail> {
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(Fail::Unauthorized);
    }
    if !status.is_success() {
        return Err(Fail::Status);
    }
    if response.content_length().is_some_and(|len| len > cap) {
        return Err(Fail::TooBig);
    }
    // A lying Content-Length must not reserve memory.
    let mut body = Vec::with_capacity(usize::try_from(cap.min(256 * 1024)).unwrap_or(0));
    while let Some(chunk) = response.chunk().await.map_err(|_| Fail::Network)? {
        let total = u64::try_from(body.len()).unwrap_or(u64::MAX);
        let next = u64::try_from(chunk.len()).unwrap_or(u64::MAX);
        if total.saturating_add(next) > cap {
            return Err(Fail::TooBig);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// A macro, not a function: the media endpoints have different request types,
/// and the bounds that would unify them are private to the SDK.
macro_rules! build {
    ($request:expr, $base:expr, $token:expr, $versions:expr) => {
        $request
            .map_err(|_| Fail::Request)?
            .try_into_http_request::<Vec<u8>>(
                $base,
                SendAccessToken::Always($token),
                Cow::Borrowed($versions),
            )
            .map_err(|_| Fail::Request)
            .and_then(|http| reqwest::Request::try_from(http).map_err(|_| Fail::Request))
    };
}

/// Uses the authenticated media endpoints when the server has them, as the SDK
/// does.
fn http_request(
    request: &MediaRequestParameters,
    base: &str,
    token: &str,
    versions: &SupportedVersions,
) -> Result<reqwest::Request, Fail> {
    let auth = authenticated_media::get_content::v1::Request::PATH_BUILDER.is_supported(versions);
    #[allow(deprecated)] // the pre-1.11 endpoints, for servers without authenticated media
    match &request.source {
        MediaSource::Encrypted(file) => {
            if auth {
                build!(
                    authenticated_media::get_content::v1::Request::from_uri(&file.url),
                    base,
                    token,
                    versions
                )
            } else {
                build!(
                    media::get_content::v3::Request::from_url(&file.url),
                    base,
                    token,
                    versions
                )
            }
        }
        MediaSource::Plain(uri) => match &request.format {
            MediaFormat::Thumbnail(settings) => {
                if auth {
                    build!(
                        authenticated_media::get_content_thumbnail::v1::Request::from_uri(
                            uri,
                            settings.width,
                            settings.height,
                        )
                        .map(|mut request| {
                            request.method = Some(settings.method.clone());
                            request.animated = Some(settings.animated);
                            request
                        }),
                        base,
                        token,
                        versions
                    )
                } else {
                    build!(
                        media::get_content_thumbnail::v3::Request::from_url(
                            uri,
                            settings.width,
                            settings.height,
                        )
                        .map(|mut request| {
                            request.method = Some(settings.method.clone());
                            request.animated = Some(settings.animated);
                            request
                        }),
                        base,
                        token,
                        versions
                    )
                }
            }
            _ if auth => build!(
                authenticated_media::get_content::v1::Request::from_uri(uri),
                base,
                token,
                versions
            ),
            _ => build!(
                media::get_content::v3::Request::from_url(uri),
                base,
                token,
                versions
            ),
        },
    }
}

/// Downloads and, for an encrypted file, decrypts. A refused token is refreshed
/// once and the request resent.
async fn download(
    client: &Client,
    request: &MediaRequestParameters,
    cap: u64,
) -> Result<Vec<u8>, Fail> {
    let versions = client
        .supported_versions()
        .await
        .map_err(|_| Fail::Network)?;
    let base = client.homeserver().to_string();
    let mut refreshed = false;
    let body = loop {
        let token = client.access_token().ok_or(Fail::Unauthorized)?;
        let http = http_request(request, &base, &token, &versions)?;
        let response = client
            .http_client()
            .raw()
            .execute(http)
            .await
            .map_err(|_| Fail::Network)?;
        match read_capped(response, cap).await {
            Err(Fail::Unauthorized) if !refreshed => {
                refreshed = true;
                client
                    .refresh_access_token()
                    .await
                    .map_err(|_| Fail::Unauthorized)?;
            }
            other => break other?,
        }
    };
    let MediaSource::Encrypted(file) = &request.source else {
        return Ok(body);
    };
    let info = MediaEncryptionInfo::from(file.as_ref().clone());
    // Up to the cap in size: CPU work for a blocking thread.
    tokio::task::spawn_blocking(move || {
        let mut cursor = Cursor::new(body);
        let mut reader = AttachmentDecryptor::new(&mut cursor, info).map_err(|_| Fail::Decrypt)?;
        let mut plain = Vec::new();
        reader.read_to_end(&mut plain).map_err(|_| Fail::Decrypt)?;
        Ok(plain)
    })
    .await
    .map_err(|_| Fail::Decrypt)?
}

#[derive(Debug)]
pub(crate) struct CappedMediaFetcher;

impl MediaFetcher for CappedMediaFetcher {
    fn fetch_media_content<'a>(
        &'a self,
        client: &'a Client,
        request: &'a MediaRequestParameters,
        _progress: Option<SharedObservable<TransmissionProgress>>,
    ) -> BoxFuture<'a, Result<Vec<u8>, Error>> {
        Box::pin(async move {
            let cap = CAP.try_with(|cap| *cap).unwrap_or(MAX_THUMBNAIL_BYTES);
            Ok(download(client, request, cap).await?)
        })
    }

    /// The SDK's request config (timeouts, retries) is not used: the cap and
    /// the token refresh are this fetcher's own limits.
    fn fetch_media_content_with_config<'a>(
        &'a self,
        client: &'a Client,
        request: &'a MediaRequestParameters,
        _request_config: RequestConfig,
        progress: Option<SharedObservable<TransmissionProgress>>,
    ) -> BoxFuture<'a, Result<Vec<u8>, Error>> {
        self.fetch_media_content(client, request, progress)
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    /// Serves one canned HTTP response, then closes. `Some(len)` writes a
    /// `Content-Length` header, `None` streams the body unframed until close.
    async fn serve(status: &str, announced: Option<u64>, body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let url = format!("http://{}/", listener.local_addr().expect("addr"));
        let head = match announced {
            Some(len) => {
                format!("HTTP/1.1 {status}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n")
            }
            None => format!("HTTP/1.1 {status}\r\nConnection: close\r\n\r\n"),
        };
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut request = [0_u8; 1024];
            let _ = socket.read(&mut request).await;
            let _ = socket.write_all(head.as_bytes()).await;
            // The client may hang up at the cap: a failed write is fine.
            for chunk in body.chunks(8192) {
                if socket.write_all(chunk).await.is_err() {
                    return;
                }
            }
        });
        url
    }

    async fn get(url: &str) -> reqwest::Response {
        reqwest::Client::new()
            .get(url)
            .send()
            .await
            .expect("response")
    }

    #[tokio::test]
    async fn a_body_within_the_cap_is_read_whole() {
        let url = serve("200 OK", Some(1000), vec![7; 1000]).await;
        assert_eq!(read_capped(get(&url).await, 1000).await, Ok(vec![7; 1000]));
    }

    #[tokio::test]
    async fn a_body_over_the_cap_is_dropped_at_the_cap() {
        // No Content-Length: only the stream tells.
        let url = serve("200 OK", None, vec![7; 1_000_000]).await;
        assert_eq!(
            read_capped(get(&url).await, 100_000).await,
            Err(Fail::TooBig)
        );
    }

    #[tokio::test]
    async fn an_announced_length_over_the_cap_is_refused_before_the_body() {
        // The body never comes: reading it would hang, so the refusal must
        // not wait for it.
        let url = serve("200 OK", Some(5_000_000), Vec::new()).await;
        assert_eq!(read_capped(get(&url).await, 1000).await, Err(Fail::TooBig));
    }

    #[tokio::test]
    async fn a_lying_small_length_cannot_smuggle_a_big_body() {
        // A server that announces 10 bytes and sends more is stopped by the
        // HTTP layer or by the cap; either way the caller gets no more than
        // the cap.
        let url = serve("200 OK", Some(10), vec![7; 1_000_000]).await;
        let got = read_capped(get(&url).await, 100).await;
        assert!(
            matches!(got, Ok(ref b) if b.len() <= 100) || got.is_err(),
            "{got:?}"
        );
    }

    #[tokio::test]
    async fn statuses_map_to_fixed_failures() {
        let url = serve("401 Unauthorized", Some(0), Vec::new()).await;
        assert_eq!(
            read_capped(get(&url).await, 10).await,
            Err(Fail::Unauthorized)
        );
        let url = serve("404 Not Found", Some(0), Vec::new()).await;
        assert_eq!(read_capped(get(&url).await, 10).await, Err(Fail::Status));
    }

    #[tokio::test]
    async fn the_cap_defaults_closed_and_follows_the_scope() {
        assert!(CAP.try_with(|_| ()).is_err(), "no scope outside with_cap");
        let inside = with_cap(42, async { CAP.try_with(|cap| *cap) }).await;
        assert_eq!(inside, Ok(42));
    }

    #[test]
    fn failures_carry_no_server_text() {
        for fail in [
            Fail::Request,
            Fail::Network,
            Fail::Unauthorized,
            Fail::Status,
            Fail::TooBig,
            Fail::Decrypt,
        ] {
            assert!(!fail.to_string().is_empty());
        }
    }
}
