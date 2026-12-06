use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};
use nexa_platform::events::Language;
use nexa_platform::secrets::mask;
use nexa_tool_hssk::ProfileData;

use crate::i18n::{TextKey, format_ttl, tr};
use crate::shared::theme::surface_tint;
use crate::tools::hssk::controllers::{HsskSessionController, SessionState};

fn monogram_from_label(label: &str) -> String {
    let chars: Vec<char> = label
        .split_whitespace()
        .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    if chars.is_empty() {
        "HS".to_string()
    } else {
        chars.into_iter().collect()
    }
}

fn open_portal_label(lang: Language) -> &'static str {
    match lang {
        Language::Vi => "Mở hososuckhoe.com.vn",
        Language::En => "Open hososuckhoe.com.vn",
    }
}

/// Callback requiring both window and app contexts.
pub type WindowActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Callback requiring only the app context.
pub type AppActionCallback = Rc<dyn Fn(&mut App)>;

/// Actions triggered from the HSSK sidebar account switcher dropdown.
#[derive(Clone)]
pub struct AccountSwitcherCallbacks {
    pub on_sign_in: WindowActionCallback,
    pub on_switch_account: WindowActionCallback,
    pub on_retry_profile: AppActionCallback,
    pub on_sign_out: WindowActionCallback,
}

/// Render the HSSK tool-scoped sidebar header account switcher (signed-in facility pill +
/// dropdown or offline Sign-In button).
pub fn render_hssk_account_switcher(
    lang: Language,
    collapsed: bool,
    pipeline_busy: bool,
    login_url: String,
    session: &Entity<HsskSessionController>,
    callbacks: AccountSwitcherCallbacks,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let is_dark = theme.is_dark();

    let sess = session.read(cx);
    let retrying = sess.is_busy();

    let (is_auth, identity, monogram, profile_missing, status_summary) = match sess.state() {
        SessionState::Authenticated { token, profile } => {
            let rem = token.seconds_remaining();
            let state_label = match rem {
                Some(s) if s <= 0 => tr(lang, TextKey::SessionExpired),
                Some(s) if s <= 300 => tr(lang, TextKey::SessionExpiring),
                _ => tr(lang, TextKey::SessionOnline),
            };
            let ttl_text = format_ttl(lang, rem);
            let identity = profile
                .as_ref()
                .map(ProfileData::identity_label)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Token {}", mask(&token.token)));
            let mono = monogram_from_label(&identity);
            let summary = format!("{state_label} · {ttl_text}");
            (true, identity, Some(mono), profile.is_none(), summary)
        }
        SessionState::Offline => (
            false,
            tr(lang, TextKey::SessionOffline).to_string(),
            None,
            false,
            tr(lang, TextKey::SessionOffline).to_string(),
        ),
    };

    let primary = theme.primary;
    let primary_tint = surface_tint(primary, is_dark);
    let fg = theme.foreground;
    let muted = theme.muted;
    let muted_fg = theme.muted_foreground;

    let avatar = div()
        .flex()
        .items_center()
        .justify_center()
        .size(rems(1.125))
        .rounded(theme.radius_tokens().sm)
        .flex_shrink_0()
        .bg(if is_auth { primary_tint } else { muted })
        .text_color(if is_auth { primary } else { muted_fg })
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .child(match monogram {
            Some(ref m) => div().child(m.clone()).into_any_element(),
            None => Icon::new(IconName::User)
                .with_size(Size::XSmall)
                .into_any_element(),
        });

    let identity_for_menu = identity.clone();
    let identity_for_tip = identity.clone();
    let login_url_menu = login_url;

    let acct_button = Button::new("hssk-sidebar-account-switcher")
        .ghost()
        .compact()
        .xsmall()
        .when(!collapsed, |b| b.dropdown_caret(true))
        .child(
            h_flex()
                .items_center()
                .gap_1p5()
                .min_w_0()
                .child(avatar)
                .when(!collapsed, |row| {
                    row.child(
                        div()
                            .max_w(rems(9.5))
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child(identity),
                    )
                }),
        )
        .dropdown_menu(move |mut menu, _, _| {
            if is_auth {
                menu = menu
                    .item(PopupMenuItem::new(identity_for_menu.clone()).disabled(true))
                    .item(PopupMenuItem::new(status_summary.clone()).disabled(true))
                    .separator();
                if profile_missing {
                    let on_retry = callbacks.on_retry_profile.clone();
                    menu = menu.item(
                        PopupMenuItem::new(tr(lang, TextKey::RetryProfileCta))
                            .icon(Icon::new(IconName::RefreshCw))
                            .disabled(retrying)
                            .on_click(move |_, _, cx| {
                                on_retry(cx);
                            }),
                    );
                }
                let portal_url = login_url_menu.clone();
                let on_switch = callbacks.on_switch_account.clone();
                let on_signout = callbacks.on_sign_out.clone();
                menu.item(
                    PopupMenuItem::new(open_portal_label(lang))
                        .icon(Icon::new(IconName::ExternalLink))
                        .on_click(move |_, _, _| {
                            let _ = open::that(&portal_url);
                        }),
                )
                .item(
                    PopupMenuItem::new(tr(lang, TextKey::SwitchAccountCta))
                        .icon(Icon::new(IconName::User))
                        .disabled(pipeline_busy)
                        .on_click(move |_, window, cx| {
                            on_switch(window, cx);
                        }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(tr(lang, TextKey::SignOutCta))
                        .icon(Icon::new(IconName::ArrowLeft))
                        .disabled(pipeline_busy)
                        .on_click(move |_, window, cx| {
                            on_signout(window, cx);
                        }),
                )
            } else {
                let on_signin = callbacks.on_sign_in.clone();
                let portal_url = login_url_menu.clone();
                menu.item(PopupMenuItem::new(status_summary.clone()).disabled(true))
                    .separator()
                    .item(
                        PopupMenuItem::new(tr(lang, TextKey::HsskSignInCta))
                            .icon(Icon::new(IconName::User))
                            .disabled(pipeline_busy)
                            .on_click(move |_, window, cx| {
                                on_signin(window, cx);
                            }),
                    )
                    .item(
                        PopupMenuItem::new(open_portal_label(lang))
                            .icon(Icon::new(IconName::ExternalLink))
                            .on_click(move |_, _, _| {
                                let _ = open::that(&portal_url);
                            }),
                    )
            }
        });

    let acct_wrapped = div()
        .id("hssk-sidebar-account-switcher-wrap")
        .min_w_0()
        .when(collapsed, |el| {
            el.tooltip(move |window, cx| Tooltip::new(identity_for_tip.clone()).build(window, cx))
        })
        .child(acct_button);

    h_flex()
        .w_full()
        .items_center()
        .when(collapsed, |el| el.justify_center())
        .when(!collapsed, |el| el.justify_between().gap_1().px_0p5())
        .child(acct_wrapped)
        .into_any_element()
}
