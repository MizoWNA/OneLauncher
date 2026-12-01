use freya::prelude::*;
use freya::query::MutationStateData;
use oneclient_auth::{AccountKind, MinecraftAccount};

use crate::components::{
    Avatar, Button, ElyByLoginDialog, Icon, IconType, TextInput, use_microsoft_login,
};
use crate::hooks::{
    AddOfflineAccountKeys, try_default_account, use_add_offline_account, use_current_account,
};
use crate::i18n::t;
use crate::routes::Route;
use crate::theme::{colors, rounded, text_size};
use crate::ui::border_all_color;
use crate::view::onboarding::{
    onboarding_illustration, onboarding_nav, onboarding_page, step_heading,
};

#[derive(PartialEq)]
pub struct OnboardingAccount;

impl Component for OnboardingAccount {
    fn render(&self) -> impl IntoElement {
        let account_query = use_current_account();
        let msa = use_microsoft_login();
        let add_offline = use_add_offline_account();

        let mut show_elyby = use_state(|| false);
        let mut offline_open = use_state(|| false);
        let offline_name = use_state(String::new);
        // After an account is added the choices fold away until asked for again
        let mut choosing = use_state(|| false);

        let account = try_default_account(&account_query);
        let has_account = account.is_some();
        let show_choices = account.is_none() || *choosing.read();

        let offline_error = match &*add_offline.read().state() {
            MutationStateData::Settled { res: Err(err), .. } => Some(err.to_string()),
            _ => None,
        };

        let on_add_offline = move |()| {
            let name = offline_name.peek().trim().to_string();
            if name.is_empty() {
                return;
            }
            add_offline.mutate(AddOfflineAccountKeys { username: name });
        };

        use_side_effect(move || {
            if let MutationStateData::Settled { res: Ok(_), .. } = &*add_offline.read().state() {
                offline_open.set(false);
                choosing.set(false);
            }
        });

        let choices =
            rect()
                .vertical()
                .width(Size::fill())
                .spacing(10.)
                .child(choice_card(
                    IconType::Globe01,
                    t("oneclient.onboarding.account.microsoft.title"),
                    if msa.pending {
                        t("oneclient.onboarding.account.signing_in")
                    } else {
                        t("oneclient.onboarding.account.microsoft.description")
                    },
                    !msa.pending,
                    {
                        let msa = msa.clone();
                        move |()| {
                            choosing.set(false);
                            msa.start();
                        }
                    },
                ))
                .maybe_child(msa.error.clone().map(error_line))
                .child(choice_card(
                    IconType::Key01,
                    t("oneclient.onboarding.account.elyby.title"),
                    t("oneclient.onboarding.account.elyby.description"),
                    true,
                    move |()| show_elyby.set(true),
                ))
                .child(choice_card(
                    IconType::Users01,
                    t("oneclient.onboarding.account.offline.title"),
                    t("oneclient.onboarding.account.offline.description"),
                    true,
                    move |()| {
                        let open = !*offline_open.peek();
                        offline_open.set(open);
                    },
                ))
                .maybe_child(offline_open.read().then(|| {
                    offline_form(offline_name, offline_error, on_add_offline).into_element()
                }));

        let content = rect()
            .vertical()
            .width(Size::fill())
            .spacing(24.)
            .child(step_heading(
                t("oneclient.onboarding.account.title"),
                t("oneclient.onboarding.account.subtitle"),
            ))
            .maybe_child(account.as_ref().map(|account| {
                account_preview(account, !show_choices, move |()| choosing.set(true)).into_element()
            }))
            .maybe_child(show_choices.then(|| choices.into_element()))
            .into_element();

        let page = onboarding_page(
            onboarding_illustration(IconType::OnboardingAccount),
            content,
            onboarding_nav(
                Some(Route::OnboardingLanguage {}),
                Route::OnboardingBundlePicker {},
                has_account,
            ),
        );

        rect()
            .width(Size::fill())
            .height(Size::fill())
            .child(page)
            .maybe_child(msa.popup())
            .maybe_child(show_elyby.read().then(|| {
                ElyByLoginDialog {
                    login: String::new(),
                    on_close: EventHandler::new(move |()| show_elyby.set(false)),
                    on_added: Some(EventHandler::new(move |_| choosing.set(false))),
                }
                .into_element()
            }))
    }
}

fn kind_label(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::Microsoft => t("oneclient.onboarding.account.microsoft.title"),
        AccountKind::ElyBy => t("oneclient.onboarding.account.elyby.title"),
        AccountKind::Offline => t("oneclient.onboarding.account.offline.title"),
    }
}

fn account_preview(
    account: &MinecraftAccount,
    offer_change: bool,
    on_change: impl FnMut(()) + 'static,
) -> impl IntoElement {
    let mut on_change = on_change;
    rect()
        .horizontal()
        .width(Size::fill())
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .spacing(12.)
        .child(
            Avatar::new(account.id.to_string())
                .width(Size::px(48.))
                .height(Size::px(48.)),
        )
        .child(
            rect()
                .vertical()
                .width(Size::flex(1.0))
                .spacing(4.)
                .child(
                    label()
                        .text(account.username.clone())
                        .font_size(text_size(16.))
                        .font_weight(FontWeight::SEMI_BOLD)
                        .color(colors::fg_primary()),
                )
                .child(
                    label()
                        .text(format!("{} · {}", kind_label(account.kind), account.id))
                        .font_size(text_size(12.))
                        .max_lines(1)
                        .color(colors::fg_secondary()),
                ),
        )
        .maybe_child(offer_change.then(|| {
            Button::new()
                .ghost()
                .on_press(move |_| on_change(()))
                .text(t("oneclient.onboarding.account.change"))
                .into_element()
        }))
        .into_element()
}

fn choice_card(
    icon: IconType,
    title: &str,
    description: &str,
    enabled: bool,
    on_press: impl FnMut(()) + 'static,
) -> Element {
    let mut on_press = on_press;
    rect()
        .horizontal()
        .width(Size::fill())
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .spacing(14.)
        .padding(Gaps::new_symmetric(14., 16.))
        .corner_radius(rounded(12.))
        .background(colors::page_elevated())
        .border(border_all_color(1., colors::component_border()))
        .opacity(if enabled { 1. } else { 0.6 })
        .a11y_role(AccessibilityRole::Button)
        .maybe(enabled, |el| {
            el.cursor(CursorIcon::Pointer)
                .on_press(move |_| on_press(()))
        })
        .child(Icon::new(icon).size(20.).color(colors::fg_primary()))
        .child(
            rect()
                .vertical()
                .width(Size::flex(1.0))
                .spacing(2.)
                .child(
                    label()
                        .text(title.to_string())
                        .font_size(text_size(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .color(colors::fg_primary()),
                )
                .child(
                    label()
                        .text(description.to_string())
                        .font_size(text_size(12.))
                        .color(colors::fg_secondary()),
                ),
        )
        .child(
            Icon::new(IconType::ChevronRight)
                .size(16.)
                .color(colors::fg_secondary()),
        )
        .into_element()
}

fn offline_form(
    username: State<String>,
    error: Option<String>,
    on_add: impl FnMut(()) + 'static,
) -> impl IntoElement {
    let on_add = std::rc::Rc::new(std::cell::RefCell::new(on_add));
    let on_submit = on_add.clone();
    let can_add = !username.read().trim().is_empty();

    rect()
        .vertical()
        .width(Size::fill())
        .spacing(8.)
        .padding(Gaps::new(0., 0., 0., 34.))
        .child(
            rect()
                .horizontal()
                .width(Size::fill())
                .content(Content::Flex)
                .cross_align(Alignment::Center)
                .spacing(8.)
                .child(
                    rect().width(Size::flex(1.0)).child(
                        TextInput::new(username)
                            .auto_focus(true)
                            .placeholder(t(
                                "oneclient.settings.accounts.offline.username_placeholder",
                            ))
                            .on_submit(move |_| (on_submit.borrow_mut())(())),
                    ),
                )
                .child(
                    Button::new()
                        .primary()
                        .enabled(can_add)
                        .on_press(move |_| (on_add.borrow_mut())(()))
                        .child(Icon::new(IconType::Plus).size(16.))
                        .text(t("oneclient.settings.accounts.offline.confirm")),
                ),
        )
        .maybe_child(error.map(error_line))
        .into_element()
}

fn error_line(message: String) -> Element {
    rect()
        .horizontal()
        .cross_align(Alignment::Center)
        .spacing(6.)
        .child(
            Icon::new(IconType::AlertTriangle)
                .size(13.)
                .color(colors::danger()),
        )
        .child(
            label()
                .text(message)
                .font_size(text_size(12.))
                .color(colors::danger()),
        )
        .into_element()
}
