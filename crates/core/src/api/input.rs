//! What the core accepts as input. The app checks its forms against the same
//! rules, so it never offers what the core refuses.

/// For room and display names.
pub const MAX_NAME_CHARS: usize = 255;
pub const MAX_TOPIC_CHARS: usize = 1000;
pub const MAX_ALIAS_CHARS: usize = 64;
pub const MAX_INVITEES: usize = 100;
/// For a room address or link typed by the user.
pub const MAX_ROOM_TARGET_BYTES: usize = 512;
/// The `via` servers kept from a room link.
pub const MAX_VIA: usize = 8;
pub const MAX_KEYWORD_CHARS: usize = 64;
pub const MAX_KEYWORDS: usize = 50;
pub const MAX_DEVICE_NAME_CHARS: usize = 64;
pub const MAX_LINK_URL_BYTES: usize = 2048;
/// Used until the server states its own limit.
pub const DEFAULT_MAX_UPLOAD_BYTES: u64 = 100 * 1024 * 1024;

pub const MIN_TEXT_SCALE: u16 = 80;
pub const MAX_TEXT_SCALE: u16 = 200;
pub const TEXT_SCALE_STEP: u16 = 10;

/// Characters that reorder the text around them, which can disguise a name.
pub fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// Characters that draw nothing or reorder what is drawn. Emoji and some scripts
/// need the joiners and variation selectors, so do not drop these from a text.
pub fn is_invisible(c: char) -> bool {
    is_bidi_control(c)
        || matches!(
            c,
            '\u{00AD}'
                | '\u{034F}'
                | '\u{115F}'
                | '\u{1160}'
                | '\u{17B4}'
                | '\u{17B5}'
                | '\u{180B}'..='\u{180F}'
                | '\u{200B}'..='\u{200D}'
                | '\u{2060}'..='\u{206F}'
                | '\u{3164}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E01EF}'
        )
}

/// Control or bidirectional characters.
pub fn has_unsafe_char(text: &str, allow_newline: bool) -> bool {
    text.chars()
        .any(|c| (c.is_control() && !(allow_newline && c == '\n')) || is_bidi_control(c))
}

/// The part of `#alias:server` between `#` and `:`.
pub fn is_valid_alias_local_part(alias: &str) -> bool {
    !alias.is_empty()
        && alias.len() <= MAX_ALIAS_CHARS
        && alias
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._=-".contains(&b))
}

/// The MIME type of a picture the app can show, by signature.
pub fn sniff_image(head: &[u8]) -> Option<&'static str> {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}
