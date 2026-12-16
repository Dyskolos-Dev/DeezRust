//! The settings sections, one function each.
use super::{EqPreset, SettingsMsg};
use crate::app::{App, Ctx, Element, LoginMsg, Message, Session};
use crate::backend::UpdateStatus;
use crate::ui::style;
use crate::ui::theme::{self, radius, size, space, SEMIBOLD};
use crate::ui::widgets::buttons::{danger, link, primary, secondary};
use crate::ui::widgets::controls::{group, segmented, setting_row, slider_row, toggle_row};
use crate::ui::widgets::cover::art;
use crate::ui::widgets::icons::{icon, Icon};
use dz_core::settings::{Language, ThemeMode, UpdateChannel};
use dz_core::AudioQuality;
use iced::widget::{button, column, container, pick_list, row, text, text_input, vertical_slider};
use iced::{Alignment, Element as IcedElement, Length};
use std::fmt;

fn s(msg: SettingsMsg) -> Message {
    Message::Settings(msg)
}

/// A pick-list option with a translated label.
#[derive(Debug, Clone, PartialEq)]
struct Choice<T> {
    value: T,
    label: String,
}

impl<T> fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

fn stack<'a>(groups: Vec<Element<'a>>) -> Element<'a> {
    column(groups).spacing(space::XXL).into()
}

fn quality_options(cx: &Ctx<'_>) -> Vec<(AudioQuality, String)> {
    vec![
        (AudioQuality::Mp3_128, cx.t("quality.mp3_128").to_owned()),
        (AudioQuality::Mp3_320, cx.t("quality.mp3_320").to_owned()),
        (AudioQuality::Flac, cx.t("quality.flac").to_owned()),
    ]
}

pub fn appearance<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let a = &app.settings.appearance;
    let pal = cx.pal;
    let theme = segmented(
        cx,
        vec![
            (ThemeMode::Dark, cx.t("settings.theme.dark").to_owned()),
            (ThemeMode::Light, cx.t("settings.theme.light").to_owned()),
            (ThemeMode::System, cx.t("settings.theme.system").to_owned()),
        ],
        a.theme,
        |t| s(SettingsMsg::Theme(t)),
    );
    let swatches = row(theme::ACCENTS.iter().map(|hex| {
        let color = theme::parse_hex(hex).unwrap_or(theme::DEFAULT_ACCENT);
        let selected = a.accent.eq_ignore_ascii_case(hex);
        button(
            container(if selected {
                IcedElement::from(icon(Icon::Check, 14.0).color(pal.on_accent))
            } else {
                iced::widget::space().into()
            })
            .center(26),
        )
        .padding(0)
        .style(style::swatch(pal, color, selected))
        .on_press(s(SettingsMsg::Accent((*hex).to_owned())))
        .into()
    }))
    .spacing(space::S)
    .align_y(Alignment::Center);
    let hex = text_input("#A238FF", &app.accent_input)
        .on_input(Message::AccentInput)
        .width(104)
        .padding([space::XS + 2.0, space::M])
        .size(size::SMALL + 0.5)
        .style(style::field(pal));
    let accent = row![swatches, hex]
        .spacing(space::L)
        .align_y(Alignment::Center);
    let scale = segmented(
        cx,
        [0.9f32, 1.0, 1.1, 1.25, 1.5]
            .iter()
            .map(|v| {
                (
                    (v * 100.0).round() as u32,
                    format!("{} %", (v * 100.0).round()),
                )
            })
            .collect(),
        (a.scale * 100.0).round() as u32,
        |v| s(SettingsMsg::Scale(v as f32 / 100.0)),
    );
    stack(vec![
        group(
            cx,
            cx.t("settings.appearance.look"),
            vec![
                setting_row(cx, cx.t("settings.theme"), None, theme),
                setting_row(
                    cx,
                    cx.t("settings.accent"),
                    Some(cx.t("settings.accent_desc")),
                    accent,
                ),
                toggle_row(
                    cx,
                    cx.t("settings.dynamic_accent"),
                    Some(cx.t("settings.dynamic_accent_desc")),
                    a.dynamic_accent,
                    Some(|v| s(SettingsMsg::DynamicAccent(v))),
                ),
            ],
        ),
        group(
            cx,
            cx.t("settings.appearance.layout"),
            vec![
                setting_row(
                    cx,
                    cx.t("settings.scale"),
                    Some(cx.t("settings.scale_desc")),
                    scale,
                ),
                toggle_row(
                    cx,
                    cx.t("settings.compact"),
                    Some(cx.t("settings.compact_desc")),
                    a.compact_lists,
                    Some(|v| s(SettingsMsg::CompactLists(v))),
                ),
                toggle_row(
                    cx,
                    cx.t("settings.animations"),
                    Some(cx.t("settings.animations_desc")),
                    a.animations,
                    Some(|v| s(SettingsMsg::Animations(v))),
                ),
            ],
        ),
    ])
}

fn equalizer<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let eq = &app.settings.audio.equalizer;
    let pal = cx.pal;
    let presets: Vec<Choice<EqPreset>> = EqPreset::ALL
        .iter()
        .map(|p| Choice {
            value: *p,
            label: p.label(cx).to_owned(),
        })
        .collect();
    let current = EqPreset::from_id(&eq.preset);
    let selected = presets.iter().find(|c| c.value == current).cloned();
    let preset = pick_list(presets, selected, |c: Choice<EqPreset>| {
        s(SettingsMsg::EqPreset(c.value))
    })
    .width(200)
    .text_size(size::BODY)
    .padding([space::S, space::M])
    .style(style::pick(pal))
    .menu_style(style::pick_menu(pal));
    let bands = row(dz_core::settings::Equalizer::FREQUENCIES_HZ
        .iter()
        .enumerate()
        .map(|(i, hz)| {
            let gain = eq.bands_db[i];
            let label = if *hz >= 1000.0 {
                format!("{}k", hz / 1000.0)
            } else {
                format!("{hz}")
            };
            column![
                text(format!("{gain:+.1}"))
                    .size(size::TINY)
                    .color(pal.muted),
                vertical_slider(-12.0..=12.0, gain, move |v| s(SettingsMsg::EqBand(i, v)))
                    .step(0.5)
                    .height(150)
                    .style(style::slider(pal, true)),
                text(label).size(size::TINY).color(pal.muted),
            ]
            .spacing(space::S)
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .into()
        }))
    .width(Length::Fill);
    let preamp = slider_row(
        cx,
        -12.0..=12.0,
        eq.preamp_db,
        0.5,
        240.0,
        format!("{:+.1} dB", eq.preamp_db),
        |v| s(SettingsMsg::EqPreamp(v)),
    );
    let enabled = eq.enabled;
    column![
        toggle_row(
            cx,
            cx.t("settings.eq.enabled"),
            Some(cx.t("settings.eq.enabled_desc")),
            enabled,
            Some(|v| s(SettingsMsg::EqEnabled(v))),
        ),
        setting_row(
            cx,
            cx.t("settings.eq.preset"),
            None,
            row![
                preset,
                secondary(
                    pal,
                    Some(Icon::RefreshCw),
                    cx.t("settings.eq.reset"),
                    Some(s(SettingsMsg::EqPreset(EqPreset::Flat)))
                ),
            ]
            .spacing(space::S)
            .align_y(Alignment::Center),
        ),
        container(bands).padding([space::M, 0.0]),
        setting_row(cx, cx.t("settings.eq.preamp"), None, preamp),
    ]
    .into()
}

pub fn audio<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let a = &app.settings.audio;
    let pal = cx.pal;
    let mut devices = vec![Choice {
        value: None,
        label: cx.t("settings.audio.default_device").to_owned(),
    }];
    if let Some(list) = app.devices.get() {
        devices.extend(list.iter().map(|d| Choice {
            value: Some(d.clone()),
            label: d.clone(),
        }));
    }
    let selected = devices.iter().find(|c| c.value == a.output_device).cloned();
    let device = pick_list(devices, selected, |c: Choice<Option<String>>| {
        s(SettingsMsg::OutputDevice(c.value))
    })
    .width(320)
    .text_size(size::BODY)
    .padding([space::S, space::M])
    .style(style::pick(pal))
    .menu_style(style::pick_menu(pal));
    let crossfade_label = if a.crossfade_secs <= 0.0 {
        cx.t("settings.off").to_owned()
    } else {
        cx.i18n.tf(
            "settings.seconds",
            &[("n", &format!("{:.1}", a.crossfade_secs))],
        )
    };
    stack(vec![
        group(
            cx,
            cx.t("settings.audio.output"),
            vec![
                setting_row(
                    cx,
                    cx.t("settings.audio.device"),
                    Some(cx.t("settings.audio.device_desc")),
                    device,
                ),
                toggle_row(
                    cx,
                    cx.t("settings.audio.exclusive"),
                    Some(cx.t("settings.audio.exclusive_desc")),
                    a.exclusive_mode,
                    Some(|v| s(SettingsMsg::ExclusiveMode(v))),
                ),
            ],
        ),
        group(
            cx,
            cx.t("settings.audio.quality"),
            vec![
                setting_row(
                    cx,
                    cx.t("settings.audio.streaming"),
                    Some(cx.t("settings.audio.streaming_desc")),
                    segmented(cx, quality_options(cx), a.streaming_quality, |q| {
                        s(SettingsMsg::StreamingQuality(q))
                    }),
                ),
                setting_row(
                    cx,
                    cx.t("settings.audio.download"),
                    None,
                    segmented(cx, quality_options(cx), a.download_quality, |q| {
                        s(SettingsMsg::DownloadQuality(q))
                    }),
                ),
            ],
        ),
        group(
            cx,
            cx.t("settings.audio.playback"),
            vec![
                toggle_row(
                    cx,
                    cx.t("settings.audio.normalize"),
                    Some(cx.t("settings.audio.normalize_desc")),
                    a.normalize,
                    Some(|v| s(SettingsMsg::Normalize(v))),
                ),
                toggle_row(
                    cx,
                    cx.t("settings.audio.gapless"),
                    Some(cx.t("settings.audio.gapless_desc")),
                    a.gapless,
                    Some(|v| s(SettingsMsg::Gapless(v))),
                ),
                setting_row(
                    cx,
                    cx.t("settings.audio.crossfade"),
                    Some(cx.t("settings.audio.crossfade_desc")),
                    slider_row(
                        cx,
                        0.0..=12.0,
                        a.crossfade_secs,
                        0.5,
                        200.0,
                        crossfade_label,
                        |v| s(SettingsMsg::Crossfade(v)),
                    ),
                ),
            ],
        ),
        group(cx, cx.t("settings.eq"), vec![equalizer(app, cx)]),
    ])
}

pub fn discord<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let d = &app.settings.discord;
    let when = |f: fn(bool) -> Message| d.enabled.then_some(f);
    stack(vec![group(
        cx,
        cx.t("settings.discord.title"),
        vec![
            toggle_row(
                cx,
                cx.t("settings.discord.enabled"),
                Some(cx.t("settings.discord.enabled_desc")),
                d.enabled,
                Some(|v| s(SettingsMsg::DiscordEnabled(v))),
            ),
            toggle_row(
                cx,
                cx.t("settings.discord.paused"),
                None,
                d.show_when_paused,
                when(|v| s(SettingsMsg::DiscordWhenPaused(v))),
            ),
            toggle_row(
                cx,
                cx.t("settings.discord.cover"),
                None,
                d.show_cover,
                when(|v| s(SettingsMsg::DiscordCover(v))),
            ),
            toggle_row(
                cx,
                cx.t("settings.discord.buttons"),
                Some(cx.t("settings.discord.buttons_desc")),
                d.show_buttons,
                when(|v| s(SettingsMsg::DiscordButtons(v))),
            ),
        ],
    )])
}

pub fn downloads<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let d = &app.settings.downloads;
    let pal = cx.pal;
    let folder = d
        .folder
        .clone()
        .unwrap_or_else(dz_core::paths::offline_dir)
        .display()
        .to_string();
    let mut folder_buttons = row![secondary(
        pal,
        Some(Icon::FolderOpen),
        cx.t(if app.moving_library {
            "settings.downloads.moving"
        } else {
            "settings.downloads.choose"
        }),
        (!app.moving_library).then_some(Message::PickFolder)
    )]
    .spacing(space::S);
    if d.folder.is_some() {
        folder_buttons = folder_buttons.push(secondary(
            pal,
            None,
            cx.t("settings.downloads.default"),
            (!app.moving_library).then(|| s(SettingsMsg::DownloadFolder(None))),
        ));
    }
    let folder_row = column![
        setting_row(cx, cx.t("settings.downloads.folder"), None, folder_buttons),
        container(text(folder).size(size::SMALL).color(pal.muted))
            .padding([space::S, space::M])
            .width(Length::Fill)
            .style(style::filled(pal.surface, radius::S)),
    ]
    .padding(iced::Padding::default().bottom(space::M));
    let clear: Element<'a> = if app.confirm_clear {
        row![
            secondary(
                pal,
                None,
                cx.t("action.cancel"),
                Some(Message::ConfirmClearOffline(false))
            ),
            danger(
                pal,
                Some(Icon::Trash2),
                cx.t("settings.downloads.clear_confirm"),
                Some(Message::ClearOffline)
            ),
        ]
        .spacing(space::S)
        .into()
    } else {
        danger(
            pal,
            Some(Icon::Trash2),
            cx.t("settings.downloads.clear_button"),
            Some(Message::ConfirmClearOffline(true)),
        )
        .into()
    };
    let sizes: Vec<(u64, String)> = [0u64, 1_000, 5_000, 10_000, 25_000, 50_000]
        .iter()
        .map(|mb| {
            let label = if *mb == 0 {
                cx.t("settings.downloads.unlimited").to_owned()
            } else {
                cx.i18n.tf("size.gb", &[("n", &(mb / 1000).to_string())])
            };
            (*mb, label)
        })
        .collect();
    stack(vec![
        group(
            cx,
            cx.t("settings.downloads.title"),
            vec![
                folder_row.into(),
                setting_row(
                    cx,
                    cx.t("settings.downloads.concurrent"),
                    Some(cx.t("settings.downloads.concurrent_desc")),
                    segmented(
                        cx,
                        [1u8, 2, 3, 4, 6, 8]
                            .iter()
                            .map(|n| (*n, n.to_string()))
                            .collect(),
                        d.concurrent,
                        |n| s(SettingsMsg::Concurrent(n)),
                    ),
                ),
                toggle_row(
                    cx,
                    cx.t("settings.downloads.metered"),
                    Some(cx.t("settings.downloads.metered_desc")),
                    d.on_metered,
                    Some(|v| s(SettingsMsg::OnMetered(v))),
                ),
                setting_row(
                    cx,
                    cx.t("settings.downloads.max_size"),
                    Some(cx.t("settings.downloads.max_size_desc")),
                    segmented(cx, sizes, d.max_size_mb, |mb| s(SettingsMsg::MaxSizeMb(mb))),
                ),
            ],
        ),
        group(
            cx,
            cx.t("settings.downloads.library"),
            vec![setting_row(
                cx,
                cx.t("settings.downloads.clear"),
                Some(cx.t("settings.downloads.clear_desc")),
                clear,
            )],
        ),
    ])
}

pub fn updates<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let u = &app.settings.updates;
    let pal = cx.pal;
    let (status, color): (String, _) = match &app.update_status {
        UpdateStatus::Idle => (String::new(), pal.muted),
        UpdateStatus::Checking => (cx.t("updates.checking").to_owned(), pal.muted),
        UpdateStatus::UpToDate => (cx.t("updates.up_to_date").to_owned(), pal.success),
        UpdateStatus::Available { version, .. } => (
            cx.i18n.tf("updates.available", &[("version", version)]),
            pal.accent,
        ),
        UpdateStatus::Downloading { version, progress } => (
            cx.i18n.tf(
                "updates.downloading",
                &[
                    ("version", version),
                    ("percent", &format!("{:.0}", progress * 100.0)),
                ],
            ),
            pal.accent,
        ),
        UpdateStatus::Ready { version, .. } => {
            let key = if u.auto_install {
                "updates.ready_on_exit"
            } else {
                "updates.ready"
            };
            (cx.i18n.tf(key, &[("version", version)]), pal.success)
        }
        UpdateStatus::Failed(e) => (cx.i18n.tf("updates.failed", &[("error", e)]), pal.danger),
    };
    let busy = matches!(
        app.update_status,
        UpdateStatus::Checking | UpdateStatus::Downloading { .. }
    );
    let check = |main: bool| {
        let (glyph, label) = (Some(Icon::RefreshCw), cx.t("updates.check_now"));
        let message = (!busy).then_some(Message::CheckUpdate);
        if main {
            primary(pal, glyph, label, message)
        } else {
            secondary(pal, glyph, label, message)
        }
    };
    let next = match &app.update_status {
        UpdateStatus::Available { .. } => {
            Some((Icon::Download, "updates.download", Message::DownloadUpdate))
        }
        UpdateStatus::Ready { .. } => {
            Some((Icon::Sparkles, "updates.install", Message::InstallUpdate))
        }
        _ => None,
    };
    let mut buttons = row![].spacing(space::S);
    if let Some((glyph, label, message)) = next {
        let skip = secondary(pal, None, cx.t("updates.skip"), Some(Message::SkipUpdate));
        buttons = buttons.push(check(false)).push(skip).push(primary(
            pal,
            Some(glyph),
            cx.t(label),
            Some(message),
        ));
    } else {
        buttons = buttons.push(check(true));
    }
    let notes = app
        .update_offer()
        .filter(|(_, notes)| !notes.trim().is_empty())
        .map(|_| {
            let show = Message::ShowUpdateNotes;
            link(
                pal,
                cx.t("updates.notes"),
                size::SMALL + 0.5,
                pal.accent,
                show,
            )
        });
    let version = column![
        text(
            cx.i18n
                .tf("updates.current", &[("version", env!("CARGO_PKG_VERSION"))])
        )
        .size(size::BODY + 0.5)
        .font(SEMIBOLD),
        text(status).size(size::SMALL + 0.5).color(color),
        notes,
    ]
    .spacing(space::XS)
    .width(Length::Fill);
    stack(vec![group(
        cx,
        cx.t("settings.updates.title"),
        vec![
            container(
                row![version, buttons]
                    .spacing(space::L)
                    .align_y(Alignment::Center),
            )
            .padding([space::M, 0.0])
            .into(),
            toggle_row(
                cx,
                cx.t("settings.updates.auto_check"),
                None,
                u.auto_check,
                Some(|v| s(SettingsMsg::AutoCheck(v))),
            ),
            toggle_row(
                cx,
                cx.t("settings.updates.auto_install"),
                Some(cx.t("settings.updates.auto_install_desc")),
                u.auto_install,
                Some(|v| s(SettingsMsg::AutoInstall(v))),
            ),
            setting_row(
                cx,
                cx.t("settings.updates.channel"),
                Some(cx.t("settings.updates.channel_desc")),
                segmented(
                    cx,
                    vec![
                        (
                            UpdateChannel::Stable,
                            cx.t("settings.updates.stable").to_owned(),
                        ),
                        (
                            UpdateChannel::Beta,
                            cx.t("settings.updates.beta").to_owned(),
                        ),
                    ],
                    u.channel,
                    |c| s(SettingsMsg::Channel(c)),
                ),
            ),
        ],
    )])
}

fn shortcut<'a>(cx: &Ctx<'a>, keys: &'a str, action: &'a str) -> Element<'a> {
    setting_row(
        cx,
        action,
        None,
        container(text(keys).size(size::SMALL).font(SEMIBOLD))
            .padding([space::XS, space::S])
            .style(style::filled(cx.pal.surface, radius::S)),
    )
}

pub fn system<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let y = &app.settings.system;
    stack(vec![
        group(
            cx,
            cx.t("settings.system.window"),
            vec![
                toggle_row(
                    cx,
                    cx.t("settings.system.close_to_tray"),
                    Some(cx.t("settings.system.close_to_tray_desc")),
                    y.close_to_tray,
                    Some(|v| s(SettingsMsg::CloseToTray(v))),
                ),
                toggle_row(
                    cx,
                    cx.t("settings.system.start_with_windows"),
                    Some(cx.t("settings.system.start_with_windows_desc")),
                    y.start_with_windows,
                    Some(|v| s(SettingsMsg::StartWithWindows(v))),
                ),
                toggle_row(
                    cx,
                    cx.t("settings.system.start_minimized"),
                    None,
                    y.start_minimized,
                    Some(|v| s(SettingsMsg::StartMinimized(v))),
                ),
                toggle_row(
                    cx,
                    cx.t("settings.system.notifications"),
                    Some(cx.t("settings.system.notifications_desc")),
                    y.notifications_on_track_change,
                    Some(|v| s(SettingsMsg::Notifications(v))),
                ),
            ],
        ),
        group(
            cx,
            cx.t("settings.system.keys"),
            vec![
                toggle_row(
                    cx,
                    cx.t("settings.system.media_keys"),
                    Some(cx.t("settings.system.media_keys_desc")),
                    y.media_keys,
                    Some(|v| s(SettingsMsg::MediaKeys(v))),
                ),
                toggle_row(
                    cx,
                    cx.t("settings.system.global_hotkeys"),
                    Some(cx.t("settings.system.global_hotkeys_desc")),
                    y.global_hotkeys,
                    Some(|v| s(SettingsMsg::GlobalHotkeys(v))),
                ),
                shortcut(cx, cx.t("keys.space"), cx.t("shortcut.play_pause")),
                shortcut(cx, "Ctrl + F", cx.t("shortcut.search")),
                shortcut(cx, "Ctrl + → / ←", cx.t("shortcut.next_previous")),
                shortcut(cx, "Alt + ← / →", cx.t("shortcut.back_forward")),
            ],
        ),
        group(
            cx,
            cx.t("settings.system.global_hotkeys"),
            vec![
                shortcut(cx, "Ctrl + Alt + Space", cx.t("shortcut.play_pause")),
                shortcut(cx, "Ctrl + Alt + → / ←", cx.t("shortcut.next_previous")),
                shortcut(cx, "Ctrl + Alt + ↑ / ↓", cx.t("shortcut.volume")),
            ],
        ),
    ])
}

pub fn language<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    stack(vec![group(
        cx,
        cx.t("settings.language"),
        vec![setting_row(
            cx,
            cx.t("settings.language.ui"),
            Some(cx.t("settings.language.desc")),
            segmented(
                cx,
                vec![
                    (
                        Language::System,
                        cx.t("settings.language.system").to_owned(),
                    ),
                    (Language::French, cx.t("lang.fr").to_owned()),
                    (Language::English, cx.t("lang.en").to_owned()),
                ],
                app.settings.language,
                |l| s(SettingsMsg::Language(l)),
            ),
        )],
    )])
}

pub fn account<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    let Session::LoggedIn(user) = &app.session else {
        return text(cx.t("account.signed_out")).into();
    };
    let quality = match user.max_quality {
        AudioQuality::Mp3_128 => cx.t("quality.mp3_128"),
        AudioQuality::Mp3_320 => cx.t("quality.mp3_320"),
        AudioQuality::Flac => cx.t("quality.flac"),
    };
    let identity = row![
        art(cx, &user.picture, 72.0, 36.0),
        column![
            text(user.name.as_str()).size(size::H2).font(SEMIBOLD),
            text(
                user.offer_name
                    .clone()
                    .unwrap_or_else(|| cx.t("account.free").to_owned())
            )
            .size(size::BODY)
            .color(pal.accent),
            text(cx.i18n.tf(
                "account.details",
                &[
                    ("country", user.country.as_deref().unwrap_or("—")),
                    ("quality", quality),
                ],
            ))
            .size(size::SMALL + 0.5)
            .color(pal.muted),
        ]
        .spacing(space::XS)
        .width(Length::Fill),
        danger(
            pal,
            Some(Icon::LogOut),
            cx.t("account.logout"),
            Some(Message::Login(LoginMsg::Logout))
        ),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center);
    stack(vec![group(
        cx,
        cx.t("settings.account"),
        vec![container(identity).padding([space::L, 0.0]).into()],
    )])
}
