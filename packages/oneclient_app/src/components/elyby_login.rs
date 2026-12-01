use freya::prelude::*;
use freya::query::MutationStateData;
use oneclient_auth::MinecraftAccount;

use crate::components::{Button, Icon, IconType, OverlayPopup, TextInput};
use crate::hooks::{AddElyByAccountKeys, elyby_needs_two_factor, use_add_elyby_account};
use crate::i18n::t;
use crate::theme::{colors, rounded, text_size};
use crate::ui::border_all_color;

/// Logs in to an Ely.by account with its nickname or email and password, then
/// asks for the authenticator code if Ely.by wants one. Also signs a listed
/// account back in when `login` is filled with its name
#[derive(PartialEq)]
pub struct ElyByLoginDialog {
    pub login: String,
    pub on_close: EventHandler<()>,
    pub on_added: Option<EventHandler<MinecraftAccount>>,
}

impl Component for ElyByLoginDialog {
    fn render(&self) -> impl IntoElement {
        let add = use_add_elyby_account();
        let initial_login = self.login.clone();
        let login = use_state(move || initial_login);
        let mut password = use_state(String::new);
        let code = use_state(String::new);
        let mut needs_code = use_state(|| false);
        let mut submitted = use_state(|| false);

        let on_close = self.on_close.clone();
        let on_added = self.on_added.clone();

        let settled_close = on_close.clone();
        use_side_effect(move || {
            if !*submitted.read() {
                return;
            }
            match &*add.read().state() {
                MutationStateData::Settled {
                    res: Ok(account), ..
                } => {
                    submitted.set(false);
                    password.set(String::new());
                    if let Some(on_added) = &on_added {
                        on_added.call(account.clone());
                    }
                    settled_close.call(());
                }
                MutationStateData::Settled { res: Err(err), .. } => {
                    submitted.set(false);
                    if elyby_needs_two_factor(err) {
                        needs_code.set(true);
                    }
                }
                _ => {}
            }
        });

        let pending = *submitted.read();
        let error = match &*add.read().state() {
            MutationStateData::Settled { res: Err(err), .. } if !elyby_needs_two_factor(err) => {
                Some(err.to_string())
            }
            _ => None,
        };
        let asking_code = *needs_code.read();
        let can_submit = !pending
            && !login.read().trim().is_empty()
            && !password.read().is_empty()
            && (!asking_code || !code.read().trim().is_empty());

        let mut submit = move || {
            if *submitted.peek() || login.peek().trim().is_empty() || password.peek().is_empty() {
                return;
            }
            let two_factor = needs_code
                .peek()
                .then(|| code.peek().trim().to_string())
                .filter(|code| !code.is_empty());
            if *needs_code.peek() && two_factor.is_none() {
                return;
            }
            add.mutate(AddElyByAccountKeys {
                login: login.peek().trim().to_string(),
                password: password.peek().clone(),
                two_factor,
            });
            submitted.set(true);
        };

        OverlayPopup::new()
            .on_close({
                let on_close = on_close.clone();
                move |()| on_close.call(())
            })
            .child(
                rect()
                    .width(Size::window_percent(100.))
                    .height(Size::window_percent(100.))
                    .center()
                    .child(
                        rect()
                            .vertical()
                            .width(Size::px(380.))
                            .max_width(Size::window_percent(90.))
                            .spacing(16.)
                            .padding(Gaps::new_all(20.))
                            .corner_radius(rounded(16.))
                            .background(colors::page_elevated())
                            .border(border_all_color(1., colors::component_border()))
                            .child(
                                label()
                                    .text(t("oneclient.components.elyby_login.title"))
                                    .font_size(text_size(18.))
                                    .font_weight(FontWeight::SEMI_BOLD)
                                    .color(colors::fg_primary()),
                            )
                            .child(field(
                                t("oneclient.components.elyby_login.login"),
                                TextInput::new(login)
                                    .enabled(!pending)
                                    .auto_focus(self.login.is_empty())
                                    .placeholder(t(
                                        "oneclient.components.elyby_login.login_placeholder",
                                    ))
                                    .into_element(),
                            ))
                            .child(field(
                                t("oneclient.components.elyby_login.password"),
                                TextInput::new(password)
                                    .enabled(!pending)
                                    .auto_focus(!self.login.is_empty())
                                    .mode(InputMode::new_password())
                                    .on_submit(move |_| submit())
                                    .into_element(),
                            ))
                            .maybe_child(asking_code.then(|| {
                                field(
                                    t("oneclient.components.elyby_login.code"),
                                    rect()
                                        .vertical()
                                        .width(Size::fill())
                                        .spacing(6.)
                                        .child(
                                            TextInput::new(code)
                                                .enabled(!pending)
                                                .auto_focus(true)
                                                .placeholder("123456")
                                                .on_submit(move |_| submit()),
                                        )
                                        .child(hint(
                                            IconType::Lock01,
                                            t("oneclient.components.elyby_login.code_hint")
                                                .to_string(),
                                            colors::fg_secondary(),
                                        ))
                                        .into_element(),
                                )
                            }))
                            .child(hint(
                                IconType::InfoCircle,
                                t("oneclient.components.elyby_login.password_note").to_string(),
                                colors::fg_secondary(),
                            ))
                            .map(error, |el, msg| {
                                el.child(hint(IconType::AlertTriangle, msg, colors::danger()))
                            })
                            .child(
                                rect()
                                    .horizontal()
                                    .width(Size::fill())
                                    .main_align(Alignment::End)
                                    .spacing(8.)
                                    .child(
                                        Button::new()
                                            .ghost()
                                            .on_press(move |_| on_close.call(()))
                                            .text(t("oneclient.common.cancel")),
                                    )
                                    .child(
                                        Button::new()
                                            .primary()
                                            .enabled(can_submit)
                                            .on_press(move |_| submit())
                                            .child(Icon::new(IconType::Key01).size(16.))
                                            .text(if pending {
                                                t("oneclient.components.elyby_login.signing_in")
                                            } else {
                                                t("oneclient.components.elyby_login.confirm")
                                            }),
                                    ),
                            ),
                    ),
            )
            .into_element()
    }
}

fn field(title: &str, input: Element) -> Element {
    rect()
        .vertical()
        .width(Size::fill())
        .spacing(6.)
        .child(
            label()
                .text(title.to_string())
                .font_size(text_size(11.))
                .font_weight(FontWeight::MEDIUM)
                .color(colors::fg_secondary()),
        )
        .child(input)
        .into_element()
}

fn hint(icon: IconType, text: String, color: Color) -> Element {
    rect()
        .horizontal()
        .width(Size::fill())
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .spacing(6.)
        .child(Icon::new(icon).size(13.).color(color))
        .child(
            label()
                .text(text)
                .font_size(text_size(12.))
                .width(Size::flex(1.0))
                .color(color),
        )
        .into_element()
}
