//! What the Server field of the login screen holds, and whether it may be used.

use crate::text_safety::elide_middle;

/// Shown instead of a destination when the address hides its real server.
pub const HIDDEN_SERVER: &str = "This address hides its real server. Enter just the server name.";

/// For a server name that is honest but cannot be used as typed (an underscore,
/// an accent), so it is not mistaken for a trick.
pub const UNSUPPORTED_SERVER: &str =
    "Use letters, digits, dots and hyphens only; write international names in punycode.";

/// For `http://` to anywhere but this computer. The core refuses it too, but
/// only after the password has left the form.
pub const INSECURE_SERVER: &str =
    "Plain http:// is only allowed for localhost. Use https:// or just the server name.";

/// Most characters of `scheme://host[:port]` the echo shows before it cuts the
/// middle out.
const ECHO_BUDGET: usize = 120;

/// What the Server field holds, judged the way the core reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerInput {
    /// The server comes from the user ID.
    Empty,
    /// The real host could be hidden (userinfo, a backslash, a percent sign, an
    /// odd number or port): never echoed, and no sign-in is sent.
    Hidden,
    /// No trick, but not a plain host name either: refused with
    /// [`UNSUPPORTED_SERVER`].
    Unsupported,
    /// `http://` to a host that is not this computer: refused with
    /// [`INSECURE_SERVER`].
    Insecure,
    /// `scheme://host[:port]` for a URL, the bare authority for a server name.
    /// Not yet cleaned for display.
    Target(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Authority {
    /// A DNS name, a decimal IPv4 address or an `[ipv6]` literal, with an
    /// optional port: contacted as shown.
    Plain,
    /// Could hide the real host (`user@`, `%`, `\`, `0x7f.1`, a bad port):
    /// never echoed.
    Hides,
    /// A character no host name has, or an empty label, but nothing that looks
    /// like a trick.
    Unsupported,
}

/// The SDK's URL parser percent-decodes and IDNA-maps the host, reads `0x7f.1`
/// as an address and takes look-alike characters as separators, so only
/// [`Authority::Plain`] is contacted.
fn read_authority(authority: &str) -> Authority {
    if authority.contains(['@', '\\', '%']) {
        return Authority::Hides;
    }
    let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
        let Some((v6, after)) = inner.split_once(']') else {
            return Authority::Hides;
        };
        let literal = !v6.is_empty()
            && v6.contains(':')
            && v6
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.');
        if !literal {
            return Authority::Hides;
        }
        match after.strip_prefix(':') {
            Some(p) => ("", Some(p)),
            None if after.is_empty() => ("", None),
            None => return Authority::Hides,
        }
    } else {
        match authority.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        }
    };
    if let Some(p) = port {
        let digits = !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit());
        if !digits || p.parse::<u32>().map_or(true, |n| n > 65535) {
            return Authority::Hides;
        }
    }
    if authority.starts_with('[') {
        return Authority::Plain;
    }
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        || host.split('.').any(str::is_empty)
    {
        return Authority::Unsupported;
    }
    // The parser reads a last label that starts with a digit as an IPv4 address
    // (`127.1`, `0x7f.1`, `2130706433`): only a plain quad is kept.
    let numeric_last = host
        .rsplit('.')
        .next()
        .is_some_and(|l| l.starts_with(|c: char| c.is_ascii_digit()));
    if numeric_last {
        let parts: Vec<&str> = host.split('.').collect();
        let quad = parts.len() == 4
            && parts.iter().all(|p| {
                !p.is_empty()
                    && p.bytes().all(|b| b.is_ascii_digit())
                    && (p.len() == 1 || !p.starts_with('0'))
                    && p.parse::<u16>().is_ok_and(|n| n <= 255)
            });
        return if quad {
            Authority::Plain
        } else {
            Authority::Hides
        };
    }
    Authority::Plain
}

/// Whether a plain authority is this computer, as the core's transport policy
/// reads it.
fn is_loopback_host(authority: &str) -> bool {
    if let Some(inner) = authority.strip_prefix('[') {
        let v6 = inner.split_once(']').map_or(inner, |(v6, _)| v6);
        return v6
            .parse::<std::net::Ipv6Addr>()
            .is_ok_and(|ip| ip.is_loopback());
    }
    let host = authority.split(':').next().unwrap_or_default();
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Characters that draw nothing or reorder what is drawn: a trick, not an
/// international name.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{115f}'..='\u{1160}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e0fff}'
    )
}

/// The authority of an already trimmed `s`, and its scheme. `Err` is the
/// refusal for a form that cannot be read at all.
fn locate_authority(
    s: &str,
) -> Result<(Option<&'static str>, std::ops::Range<usize>), ServerInput> {
    if s.chars()
        .any(|c| c.is_whitespace() || c.is_control() || is_invisible(c))
    {
        return Err(ServerInput::Hidden);
    }
    let lower = s.to_ascii_lowercase();
    let scheme = ["https", "http"]
        .into_iter()
        .find(|name| lower.strip_prefix(name).is_some_and(|r| r.starts_with(':')));
    // The core takes no other scheme.
    if scheme.is_none()
        && lower
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|a| a.contains("://"))
    {
        return Err(ServerInput::Hidden);
    }
    let start = match scheme {
        Some(name) => {
            let rest = &s[name.len() + 1..];
            match rest.strip_prefix("//") {
                Some(r) if !r.starts_with(['/', '\\']) => s.len() - r.len(),
                _ => return Err(ServerInput::Hidden),
            }
        }
        None => 0,
    };
    let end = s[start..]
        .find(['/', '?', '#'])
        .map_or(s.len(), |at| start + at);
    Ok((scheme, start..end))
}

/// Takes off one trailing dot only: `matrix.org.` is `matrix.org`, but
/// `matrix.org..` keeps one and fails.
fn without_one_trailing_dot(authority: &str) -> String {
    match authority.rsplit_once(':') {
        Some((host, port)) if !authority.ends_with(']') && !port.contains(']') => {
            format!("{}:{port}", host.strip_suffix('.').unwrap_or(host))
        }
        _ => authority.strip_suffix('.').unwrap_or(authority).to_owned(),
    }
}

/// Reads the Server field: a bare server name or an `http(s)` URL.
///
/// The authority ends at the first `/`, `?` or `#`. A `@` in it starts a
/// userinfo part that moves the real host to the end, and the URL parser also
/// accepts `https:host` and backslashes and drops tabs, so all of those are
/// [`ServerInput::Hidden`].
pub fn classify_server(raw: &str) -> ServerInput {
    let s = raw.trim();
    if s.is_empty() {
        return ServerInput::Empty;
    }
    let (scheme, range) = match locate_authority(s) {
        Ok(found) => found,
        Err(refused) => return refused,
    };
    let authority = without_one_trailing_dot(&s[range]);
    match read_authority(&authority) {
        Authority::Hides => return ServerInput::Hidden,
        Authority::Unsupported => return ServerInput::Unsupported,
        Authority::Plain => {}
    }
    if scheme == Some("http") && !is_loopback_host(&authority) {
        return ServerInput::Insecure;
    }
    ServerInput::Target(match scheme {
        Some(name) => format!("{name}://{authority}"),
        None => authority,
    })
}

/// The trimmed field with one trailing dot taken off the host, the rest as
/// typed. `None` for an empty field.
pub fn server_to_send(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let Ok((_, range)) = locate_authority(s) else {
        return Some(s.to_owned());
    };
    Some(format!(
        "{}{}{}",
        &s[..range.start],
        without_one_trailing_dot(&s[range.clone()]),
        &s[range.end..]
    ))
}

/// The notice for an input [`classify_server`] refused, `None` when it can be
/// used.
pub fn server_refusal(raw: &str) -> Option<&'static str> {
    match classify_server(raw) {
        ServerInput::Hidden => Some(HIDDEN_SERVER),
        ServerInput::Unsupported => Some(UNSUPPORTED_SERVER),
        ServerInput::Insecure => Some(INSECURE_SERVER),
        ServerInput::Empty | ServerInput::Target(_) => None,
    }
}

/// The line under the server field: where the sign-in will go. A long host is
/// cut in the middle, since its end names the real server.
pub fn server_echo(server: &str) -> String {
    match classify_server(server) {
        ServerInput::Empty => "Leave it empty to use the server of your user ID.".to_owned(),
        ServerInput::Hidden => HIDDEN_SERVER.to_owned(),
        ServerInput::Unsupported => UNSUPPORTED_SERVER.to_owned(),
        ServerInput::Insecure => INSECURE_SERVER.to_owned(),
        ServerInput::Target(target) => {
            format!(
                "Signs in with the server of {}",
                elide_middle(&target, ECHO_BUDGET)
            )
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_server_echo_names_the_host_that_is_contacted() {
        assert!(server_echo("  ").starts_with("Leave it empty"));
        assert_eq!(
            server_echo("matrix.org"),
            "Signs in with the server of matrix.org"
        );
        assert_eq!(
            server_echo(" matrix.org "),
            "Signs in with the server of matrix.org"
        );
        assert_eq!(
            server_echo("https://matrix.example:8448"),
            "Signs in with the server of https://matrix.example:8448"
        );
        // The path is not part of what is contacted first; it is not echoed.
        assert_eq!(
            server_echo("HTTPS://Matrix.Example/x?y=1#z"),
            "Signs in with the server of https://Matrix.Example"
        );
        assert_eq!(
            server_echo("http://localhost:8008"),
            "Signs in with the server of http://localhost:8008"
        );
    }

    #[test]
    fn a_long_host_is_cut_in_the_middle_and_its_last_label_stays_visible() {
        let long = format!("https://{}.example.org:8448", "a".repeat(400));
        let echo = server_echo(&long);
        assert!(
            echo.starts_with("Signs in with the server of https://aaa"),
            "{echo}"
        );
        assert!(echo.ends_with(".example.org:8448"), "{echo}");
        assert!(echo.contains('\u{2026}'), "{echo}");
        assert!(echo.chars().count() < ECHO_BUDGET + 40, "{echo}");
        // A short one is whole.
        assert!(!server_echo("https://a.example.org").contains('\u{2026}'));
    }

    #[test]
    fn hidden_characters_in_the_input_are_refused_not_echoed() {
        for input in [
            "mat\u{200b}rix.\u{202e}org",
            "https://mat\u{2066}rix.org\u{feff}:8448/x",
        ] {
            assert_eq!(classify_server(input), ServerInput::Hidden, "{input:?}");
            assert_eq!(server_echo(input), HIDDEN_SERVER, "{input:?}");
        }
    }

    #[test]
    fn an_address_with_userinfo_is_hidden_not_echoed() {
        let long = format!("https://matrix.org{}@evil.example", "a".repeat(300));
        for input in [
            long.as_str(),
            "https://matrix.org@evil.example",
            "https://user:pw@evil.example",
            "https://@evil.example",
            "http://localhost@evil.example/x",
            "HTTPS://matrix.org@evil.example",
            "matrix.org@evil.example",
            "user@evil.example",
            "https://matrix.org\\@evil.example",
            "https://evil.example\\@matrix.org",
            "https://matrix.org%20@evil.example",
            "https://matrix.org @evil.example",
            "https://matrix.org\t@evil.example",
            "https://matrix.org\u{a0}@evil.example",
            "https:matrix.org@evil.example",
            "https:/matrix.org@evil.example",
            "https:\\\\matrix.org@evil.example",
            "https:///matrix.org@evil.example",
        ] {
            assert_eq!(classify_server(input), ServerInput::Hidden, "{input:?}");
            let echo = server_echo(input);
            assert_eq!(echo, HIDDEN_SERVER, "{input:?}");
            assert!(!echo.contains("Signs in with the server of"));
        }
        // Look-alikes the URL parser maps to another host: always refused
        // (never echoed as a destination), with the notice that fits.
        for input in LOOKALIKES {
            let class = classify_server(input);
            assert!(
                matches!(class, ServerInput::Hidden | ServerInput::Unsupported),
                "{input:?}: {class:?}"
            );
            assert!(server_refusal(input).is_some(), "{input:?}");
            assert!(!server_echo(input).contains("Signs in with"), "{input:?}");
        }
        // Percent signs, look-alike numbers and other schemes hide a host;
        // the rest of the list is plain characters outside the allow-list.
        for input in [
            "https://matrix.org%2eevil.com",
            "matrix.org%2eevil.com",
            "https://0x7f.1",
            "0x7f.1",
            "2130706433",
            "http://127.1",
            "ftp://evil",
            "https://[::1]x:80",
            "matrix.org:80x",
        ] {
            assert_eq!(classify_server(input), ServerInput::Hidden, "{input:?}");
        }
        for input in [
            "https://m\u{430}trix.org",
            "m\u{430}trix.org",
            "https://matrix.org\u{2044}login.evil.com",
            "https://matrix.org\u{2215}x.evil.com",
            "https://matrix.org\u{a789}8448",
        ] {
            assert_eq!(
                classify_server(input),
                ServerInput::Unsupported,
                "{input:?}"
            );
        }
        // '@' after the authority is path, query or fragment, not userinfo.
        assert!(matches!(
            classify_server("https://matrix.org/@user"),
            ServerInput::Target(_)
        ));
        assert!(matches!(
            classify_server("https://matrix.org?a=b@c"),
            ServerInput::Target(_)
        ));
        assert!(matches!(
            classify_server("https://matrix.org#@x"),
            ServerInput::Target(_)
        ));
    }

    /// Typed addresses whose contacted host differs from what is shown.
    pub(crate) const LOOKALIKES: [&str; 14] = [
        "https://m\u{430}trix.org",
        "https://matrix.org\u{2044}login.evil.com",
        "https://matrix.org\u{2215}x.evil.com",
        "https://matrix.org%2eevil.com",
        "https://matrix.org\u{a789}8448",
        "https://0x7f.1",
        "ftp://evil",
        "m\u{430}trix.org",
        "matrix.org%2eevil.com",
        "0x7f.1",
        "2130706433",
        "http://127.1",
        "https://[::1]x:80",
        "matrix.org:80x",
    ];

    #[test]
    fn honest_names_the_allow_list_refuses_get_an_accurate_notice_not_hides_its_server() {
        // A trailing dot is the same name: exactly one is taken off.
        assert_eq!(
            classify_server("matrix.org."),
            ServerInput::Target("matrix.org".into())
        );
        assert_eq!(
            classify_server("https://matrix.org.:8448/x"),
            ServerInput::Target("https://matrix.org:8448".into())
        );
        assert_eq!(
            server_to_send(" matrix.org. ").as_deref(),
            Some("matrix.org")
        );
        assert_eq!(
            server_to_send("https://matrix.org.:8448/x").as_deref(),
            Some("https://matrix.org:8448/x")
        );
        assert_eq!(server_to_send("  "), None);
        assert_eq!(classify_server("matrix.org.."), ServerInput::Unsupported);
        assert_eq!(classify_server("."), ServerInput::Unsupported);
        // An underscore and an international name are refused, and say why.
        for input in [
            "my_synapse",
            "my_synapse.example",
            "b\u{fc}cher.de",
            "https://b\u{fc}cher.de",
        ] {
            assert_eq!(
                classify_server(input),
                ServerInput::Unsupported,
                "{input:?}"
            );
            assert_eq!(server_refusal(input), Some(UNSUPPORTED_SERVER), "{input:?}");
            assert_eq!(server_echo(input), UNSUPPORTED_SERVER);
            assert!(!UNSUPPORTED_SERVER.contains("hides"));
        }
        // The written-out form of the same name is fine.
        assert_eq!(
            classify_server("xn--bcher-kva.de"),
            ServerInput::Target("xn--bcher-kva.de".into())
        );
        // "Hides its real server" stays for the tricks.
        for input in [
            "matrix.org@evil.example",
            "matrix.org\\evil.example",
            "matrix.org%2eevil.com",
            "matrix .org",
            "mat\u{200b}rix.org",
            "ftp://matrix.org",
        ] {
            assert_eq!(server_refusal(input), Some(HIDDEN_SERVER), "{input:?}");
        }
    }

    #[test]
    fn plain_http_is_for_this_computer_only() {
        for input in [
            "http://matrix.org",
            "http://localhost.evil.com",
            "http://192.168.0.5:8008",
            "http://[2001:db8::1]",
            "HTTP://example.org",
        ] {
            assert_eq!(classify_server(input), ServerInput::Insecure, "{input:?}");
            assert_eq!(server_refusal(input), Some(INSECURE_SERVER), "{input:?}");
        }
        for input in [
            "http://localhost:8008",
            "http://LOCALHOST",
            "http://127.0.0.1",
            "http://127.1.2.3:8008",
            "http://[::1]:8008",
            "https://matrix.org",
        ] {
            assert!(
                matches!(classify_server(input), ServerInput::Target(_)),
                "{input:?}"
            );
        }
    }

    #[test]
    fn plain_ascii_servers_and_the_dev_homeserver_stay_targets() {
        for (input, target) in [
            ("matrix.org", "matrix.org"),
            ("matrix.org:8448", "matrix.org:8448"),
            (
                "https://matrix.example:8448/",
                "https://matrix.example:8448",
            ),
            ("[::1]:8008", "[::1]:8008"),
            ("http://localhost:8008", "http://localhost:8008"),
            ("localhost:8008", "localhost:8008"),
            ("127.0.0.1:8008", "127.0.0.1:8008"),
            ("http://127.0.0.1:8008", "http://127.0.0.1:8008"),
        ] {
            assert_eq!(
                classify_server(input),
                ServerInput::Target(target.into()),
                "{input:?}"
            );
        }
        assert_eq!(
            server_echo("matrix.org"),
            "Signs in with the server of matrix.org"
        );
    }

    #[test]
    fn classify_server_trims_and_tells_empty_from_target() {
        assert_eq!(classify_server("   "), ServerInput::Empty);
        assert_eq!(
            classify_server(" matrix.org "),
            ServerInput::Target("matrix.org".into())
        );
        assert_eq!(
            classify_server("https://matrix.example:8448/"),
            ServerInput::Target("https://matrix.example:8448".into())
        );
    }
}
