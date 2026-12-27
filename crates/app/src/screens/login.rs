//! The login screen and the "continue in your browser" screen.

use std::fmt;

use iced::widget::button::Status;
use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, text, text_input};
use iced::{Element, Fill, Theme};
use twicecat_core::api::Password;

use crate::server_name::{server_echo, server_refusal};
use crate::state::{App, Message};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, Severity};
use crate::ui::{fonts, tokens};

pub struct LoginForm {
    /// Empty means "from the user ID".
    pub server: String,
    /// Localpart or full MXID.
    pub username: String,
    /// Cleared on submit and on failure.
    pub password: Password,
    pub server_open: bool,
}

impl LoginForm {
    pub fn new() -> Self {
        Self {
            server: String::new(),
            username: String::new(),
            password: Password::from(String::new()),
            server_open: false,
        }
    }
}

impl Default for LoginForm {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for LoginForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginForm")
            .field("server", &self.server)
            .field("username", &self.username)
            .field("password", &self.password)
            .finish()
    }
}

pub const CARD_WIDTH: f32 = 420.0;

pub const USER_ID: &str = "login-user";
pub const PASSWORD_ID: &str = "login-password";
pub const SERVER_ID: &str = "login-server";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginStop {
    User,
    Password,
    LogIn,
    Browser,
    Disclosure,
    Server,
}

impl LoginStop {
    /// Whether Tab stops here. Buttons do not take focus in iced 0.14, only
    /// text inputs do.
    pub const fn is_input(self) -> bool {
        matches!(self, Self::User | Self::Password | Self::Server)
    }
}

/// Top to bottom, the order the view builds its widgets in and so the order Tab
/// walks them.
pub fn focus_order(server_open: bool) -> Vec<LoginStop> {
    let mut order = vec![
        LoginStop::User,
        LoginStop::Password,
        LoginStop::LogIn,
        LoginStop::Browser,
        LoginStop::Disclosure,
    ];
    if server_open {
        order.push(LoginStop::Server);
    }
    order
}

/// Whether the notice names the server or the network, so that the server field
/// must be in view.
pub fn notice_is_about_server(notice: &str) -> bool {
    let lower = notice.to_lowercase();
    ["server", "network", "sign-in address"]
        .iter()
        .any(|word| lower.contains(word))
}

/// Shown when the user opened it, when it holds something, or when the notice
/// is about it.
pub fn server_field_open(opened: bool, server: &str, notice: Option<&str>) -> bool {
    opened || !server.trim().is_empty() || notice.is_some_and(notice_is_about_server)
}

/// Whether Enter may send the login. **Log in** itself stays pressable on an
/// empty form, to explain what is missing.
pub fn can_submit(username: &str, password: &str, busy: bool) -> bool {
    !busy && !username.trim().is_empty() && !password.is_empty()
}

/// Whether the Server field must stay in view, which switches its disclosure
/// button off.
pub fn server_held(server: &str, notice: Option<&str>) -> bool {
    !server.trim().is_empty() || notice.is_some_and(notice_is_about_server)
}

fn wide_button<'a>(
    label: &'a str,
    on_press: Option<Message>,
    style: fn(&Theme, Status) -> button::Style,
) -> Element<'a, Message> {
    button(
        text(label)
            .width(Fill)
            .align_x(iced::Center)
            .wrapping(Wrapping::None),
    )
    .padding([tokens::S, tokens::M])
    .width(Fill)
    .on_press_maybe(on_press)
    .style(style)
    .into()
}

/// `content` in a [`kit::card`] of at most [`CARD_WIDTH`], in the middle of the
/// window.
pub fn centered_card<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(container(kit::card(content.into())).max_width(CARD_WIDTH))
        .padding(tokens::L)
        .center_x(Fill)
        .center_y(Fill)
        .into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let form = &app.login;
    let busy = app.login_in_flight;
    let notice = app.notice.as_deref();
    let open = server_field_open(form.server_open, &form.server, notice);
    let refused = server_refusal(&form.server).is_some();
    let held = server_held(&form.server, notice);
    let enter = (can_submit(&form.username, form.password.expose(), busy) && !refused)
        .then_some(Message::LoginSubmitted);

    let mut card = column![
        text("Twicecat")
            .size(tokens::DISPLAY)
            .font(fonts::BODY_SEMIBOLD),
        text("Chat and voice calls on Matrix.")
            .size(tokens::CAPTION)
            .style(kit::muted),
    ]
    .spacing(tokens::XS);
    let mut body = column![].spacing(tokens::M).width(Fill);
    if let Some(notice) = notice {
        body = body.push(kit::banner(Severity::Danger, notice));
    }
    body = body
        .push(credential_fields(form, busy, enter.clone()))
        .push(wide_button(
            if busy { "Signing in\u{2026}" } else { "Log in" },
            (!busy).then_some(Message::LoginSubmitted),
            kit::primary_style,
        ))
        .push(
            row![
                kit::divider(),
                text("or").size(tokens::CAPTION).style(kit::muted),
                kit::divider()
            ]
            .spacing(tokens::S)
            .align_y(iced::Center),
        )
        .push(wide_button(
            "Sign in with browser",
            (!busy).then_some(Message::OAuthRequested),
            kit::secondary_style,
        ))
        .push(
            button(
                row![
                    icons::icon(if open {
                        Icon::Minus
                    } else {
                        Icon::ChevronRight
                    }),
                    text("Use another server")
                ]
                .spacing(tokens::S),
            )
            .padding([tokens::XS, tokens::S])
            .on_press_maybe((!busy && !held).then_some(Message::ToggleServerField))
            .style(kit::ghost_style),
        );
    body = body.push(if open {
        server_section(&form.server, busy, enter)
    } else {
        Space::new().into()
    });
    card = card.push(body);
    centered_card(card.spacing(tokens::L).width(Fill))
}

fn credential_fields(form: &LoginForm, busy: bool, enter: Option<Message>) -> Element<'_, Message> {
    column![
        kit::field(
            "User name",
            text_input("alice or @alice:example.org", &form.username)
                .style(kit::text_input_style)
                .id(USER_ID)
                .on_input_maybe((!busy).then_some(Message::UsernameChanged))
                .on_submit_maybe(enter.clone())
                .padding(tokens::S),
        ),
        kit::field(
            "Password",
            // Never shown and never copied.
            text_input("Password", form.password.expose())
                .style(kit::text_input_style)
                .id(PASSWORD_ID)
                .secure(true)
                .on_input_maybe(
                    (!busy).then_some(|s: String| Message::PasswordChanged(Password::from(s))),
                )
                .on_submit_maybe(enter.clone())
                .padding(tokens::S),
        ),
    ]
    .spacing(tokens::M)
    .into()
}

fn server_section(server: &str, busy: bool, enter: Option<Message>) -> Element<'_, Message> {
    column![
        kit::field(
            "Server",
            text_input("matrix.example.org", server)
                .style(kit::text_input_style)
                .id(SERVER_ID)
                .on_input_maybe((!busy).then_some(Message::ServerChanged))
                .on_submit_maybe(enter)
                .padding(tokens::S)
        ),
        // The field scrolls and would hide the end of the address, so
        // where the sign-in goes is written out here.
        if let Some(refusal) = server_refusal(server) {
            kit::banner(Severity::Danger, refusal)
        } else {
            text(server_echo(server))
                .size(tokens::CAPTION)
                .style(kit::muted)
                .width(Fill)
                .wrapping(Wrapping::WordOrGlyph)
                .into()
        },
    ]
    .spacing(tokens::XS)
    .into()
}

/// **Copy link** is there only when the browser could not be started. The URL
/// itself is never shown.
pub fn waiting_view(app: &App) -> Element<'_, Message> {
    let status = match app.browser_opened {
        None => "Opening your browser\u{2026}",
        Some(true) => "Finish signing in in the browser window, then come back here.",
        Some(false) => "The browser could not be started. Copy the link and open it yourself.",
    };
    let mut buttons = row![].spacing(tokens::S);
    if app.browser_opened == Some(false) && app.browser_link.is_some() {
        buttons = buttons.push(kit::secondary_button("Copy link", Some(Message::CopyLink)));
    }
    buttons = buttons.push(kit::ghost_button("Cancel", Some(Message::CancelOAuth)));
    centered_card(
        column![
            text("Continue in your browser")
                .size(tokens::HEADLINE)
                .wrapping(kit::BANNER_WRAPPING),
            if app.browser_opened == Some(false) {
                kit::banner(Severity::Warning, status)
            } else {
                text(status)
                    .width(Fill)
                    .wrapping(kit::BANNER_WRAPPING)
                    .into()
            },
            buttons
        ]
        .spacing(tokens::L)
        .width(Fill),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server_name::HIDDEN_SERVER;

    #[test]
    fn login_form_debug_hides_the_password() {
        let mut form = LoginForm::new();
        form.username = "alice".into();
        form.password = Password::from("hunter2-x");
        let dbg = format!("{form:?}");
        assert!(!dbg.contains("hunter2-x"), "{dbg}");
        assert!(dbg.contains("alice"));
    }

    #[test]
    fn the_focus_order_is_user_password_log_in_browser_disclosure_then_server() {
        use LoginStop::*;
        assert_eq!(
            focus_order(false),
            [User, Password, LogIn, Browser, Disclosure]
        );
        assert_eq!(
            focus_order(true),
            [User, Password, LogIn, Browser, Disclosure, Server]
        );
    }

    #[test]
    fn only_the_text_inputs_take_tab_in_this_iced() {
        use LoginStop::*;
        let tabbed: Vec<_> = focus_order(true)
            .into_iter()
            .filter(|s| s.is_input())
            .collect();
        assert_eq!(tabbed, [User, Password, Server]);
    }

    #[test]
    fn the_server_field_opens_on_its_own_for_a_server_or_a_server_notice() {
        assert!(!server_field_open(false, "  ", None));
        assert!(!server_field_open(false, "", Some("Your session expired.")));
        assert!(server_field_open(true, "", None));
        assert!(server_field_open(false, "matrix.example.org", None));
        for notice in [
            "Enter a server name to sign in with the browser.",
            "Sign-in failed: network error: dns error",
            "Sign-in stopped: the sign-in address is malformed.",
            "login failed: the homeserver is not reachable",
        ] {
            assert!(notice_is_about_server(notice), "{notice}");
            assert!(server_field_open(false, "", Some(notice)));
        }
        for notice in ["login failed: wrong password", "You were logged out."] {
            assert!(!notice_is_about_server(notice), "{notice}");
        }
    }

    #[test]
    fn a_held_field_is_one_with_text_or_a_server_notice() {
        assert!(!server_held("", None));
        assert!(!server_held("  ", Some("You were logged out.")));
        assert!(server_held("matrix.org", None));
        assert!(server_held(
            "",
            Some("login failed: the homeserver is not reachable")
        ));
        assert!(server_held("", Some(HIDDEN_SERVER)));
    }

    #[test]
    fn enter_submits_only_a_complete_idle_form() {
        assert!(can_submit("alice", "pw", false));
        assert!(!can_submit("alice", "pw", true));
        assert!(!can_submit("  ", "pw", false));
        assert!(!can_submit("alice", "", false));
    }
}
