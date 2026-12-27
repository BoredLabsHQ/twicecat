//! What a received media message looks like and what an upload carries.
//!
//! No `mxc://` URI or encryption key appears here: a media message is addressed
//! by `(room_id, item_id)` and the core looks it up. Every `Debug` impl hides
//! file names, which are user content.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use super::{EventId, RoomId};

/// Bytes of a media file or thumbnail. Cloning shares the buffer; two values
/// are equal when their contents are. `Debug` shows only the length.
///
/// ```
/// use twicecat_core::api::MediaBytes;
/// let a = MediaBytes::from(vec![1, 2, 3]);
/// assert_eq!(a, MediaBytes::from(vec![1, 2, 3]));
/// assert_eq!(format!("{a:?}"), "MediaBytes(<3 bytes>)");
/// assert_eq!(a.len(), 3);
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct MediaBytes(Arc<[u8]>);

impl MediaBytes {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<Vec<u8>> for MediaBytes {
    fn from(value: Vec<u8>) -> Self {
        Self(Arc::from(value))
    }
}

impl fmt::Debug for MediaBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MediaBytes(<{} bytes>)", self.0.len())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Image,
    Video,
    Audio,
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MediaSize {
    /// Made by the server or supplied by the sender.
    Thumbnail,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadProgress {
    pub sent: u64,
    pub total: u64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct MediaContent {
    pub kind: MediaKind,
    /// As the sender gave it. Untrusted: sanitise before display.
    pub filename: String,
    /// As the sender declared it, like the size and dimensions below.
    pub mimetype: Option<String>,
    pub size: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_ms: Option<u64>,
    /// A thumbnail can be fetched.
    pub has_thumbnail: bool,
    /// Only for the user's own local echoes.
    pub upload: Option<UploadProgress>,
}

impl MediaContent {
    /// A description with only a kind and a file name; everything else is
    /// unknown.
    ///
    /// ```
    /// use twicecat_core::api::{MediaContent, MediaKind};
    /// let m = MediaContent::new(MediaKind::File, "a.txt".into());
    /// assert!(m.size.is_none() && !m.has_thumbnail && m.upload.is_none());
    /// ```
    pub fn new(kind: MediaKind, filename: String) -> Self {
        Self {
            kind,
            filename,
            mimetype: None,
            size: None,
            width: None,
            height: None,
            duration_ms: None,
            has_thumbnail: false,
            upload: None,
        }
    }
}

impl fmt::Debug for MediaContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MediaContent")
            .field("kind", &self.kind)
            .field(
                "filename",
                &format_args!("<redacted, {} bytes>", self.filename.len()),
            )
            .field("mimetype", &self.mimetype)
            .field("size", &self.size)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("duration_ms", &self.duration_ms)
            .field("has_thumbnail", &self.has_thumbnail)
            .field("upload", &self.upload)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum AttachmentData {
    Path(PathBuf),
    Bytes(MediaBytes),
}

impl fmt::Debug for AttachmentData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(_) => f.write_str("Path(<redacted>)"),
            Self::Bytes(bytes) => f.debug_tuple("Bytes").field(bytes).finish(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadThumbnail {
    pub data: MediaBytes,
    pub mimetype: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, PartialEq, Eq)]
pub struct OutgoingAttachment {
    pub room_id: RoomId,
    pub filename: String,
    pub mimetype: String,
    pub data: AttachmentData,
    pub kind: MediaKind,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub thumbnail: Option<UploadThumbnail>,
    pub reply_to: Option<EventId>,
    pub thread_root: Option<EventId>,
}

impl fmt::Debug for OutgoingAttachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutgoingAttachment")
            .field("room_id", &self.room_id)
            .field(
                "filename",
                &format_args!("<redacted, {} bytes>", self.filename.len()),
            )
            .field("mimetype", &self.mimetype)
            .field("data", &self.data)
            .field("kind", &self.kind)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("thumbnail", &self.thumbnail)
            .field("reply_to", &self.reply_to)
            .field("thread_root", &self.thread_root)
            .finish()
    }
}
