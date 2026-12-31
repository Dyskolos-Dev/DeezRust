//! Settings page. Every change is applied at once (live) and saved shortly after. Under every
//! section, "À propos".
mod about;
mod look;
mod phone;
mod privacy;
mod sections;

use crate::app::{App, Ctx, Element, Message};
use crate::pages::{padded, page_title};
use crate::ui::style;
use crate::ui::theme::{size, space};
use dz_core::settings::{
    AppIcon, Appearance, Language, Remote, StartPage, ThemePreset, UpdateChannel, WindowBackdrop,
};
use dz_core::{AudioQuality, Settings};
use iced::widget::{button, column, row, text};
#[cfg(test)]
pub use phone::PORT_INPUT;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    Appearance,
    Audio,
    Discord,
    Downloads,
    Updates,
    System,
    Phone,
    Language,
    Account,
    Privacy,
}

impl SettingsSection {
    pub const ALL: [SettingsSection; 10] = [
        SettingsSection::Appearance,
        SettingsSection::Audio,
        SettingsSection::Discord,
        SettingsSection::Downloads,
        SettingsSection::Updates,
        SettingsSection::System,
        SettingsSection::Phone,
        SettingsSection::Language,
        SettingsSection::Account,
        SettingsSection::Privacy,
    ];

    pub fn label(self, cx: &Ctx<'_>) -> &'static str {
        match self {
            SettingsSection::Appearance => cx.t("settings.appearance"),
            SettingsSection::Audio => cx.t("settings.audio"),
            SettingsSection::Discord => cx.t("settings.discord"),
            SettingsSection::Downloads => cx.t("settings.downloads"),
            SettingsSection::Updates => cx.t("settings.updates"),
            SettingsSection::System => cx.t("settings.system"),
            SettingsSection::Phone => cx.t("settings.phone"),
            SettingsSection::Language => cx.t("settings.language"),
            SettingsSection::Account => cx.t("settings.account"),
            SettingsSection::Privacy => cx.t("settings.privacy"),
        }
    }
}

/// One change to the settings.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsMsg {
    Theme(ThemePreset),
    Accent(String),
    DynamicAccent(bool),
    Scale(f32),
    CompactLists(bool),
    Animations(bool),
    Backdrop(WindowBackdrop),
    AppIcon(AppIcon),
    StartPage(StartPage),

    OutputDevice(Option<String>),
    StreamingQuality(AudioQuality),
    DownloadQuality(AudioQuality),
    Normalize(bool),
    Gapless(bool),
    Crossfade(f32),
    ExclusiveMode(bool),
    EqEnabled(bool),
    EqPreset(EqPreset),
    EqBand(usize, f32),
    EqPreamp(f32),

    DiscordEnabled(bool),
    DiscordWhenPaused(bool),
    DiscordCover(bool),
    DiscordButtons(bool),

    DownloadFolder(Option<PathBuf>),
    Concurrent(u8),
    OnMetered(bool),
    MaxSizeMb(u64),

    AutoCheck(bool),
    AutoInstall(bool),
    Channel(UpdateChannel),

    CloseToTray(bool),
    StartWithWindows(bool),
    StartMinimized(bool),
    MediaKeys(bool),
    GlobalHotkeys(bool),
    Notifications(bool),

    Language(Language),

    RecordStats(bool),

    /// DeezRust can be controlled from a phone.
    RemoteEnabled(bool),
    RemotePort(u16),
}

/// Equalizer presets; their id is what `Equalizer.preset` stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqPreset {
    Flat,
    BassBoost,
    TrebleBoost,
    Vocal,
    Rock,
    Pop,
    Electronic,
    Jazz,
    Classical,
    Loudness,
    Custom,
}

impl EqPreset {
    pub const ALL: [EqPreset; 11] = [
        EqPreset::Flat,
        EqPreset::BassBoost,
        EqPreset::TrebleBoost,
        EqPreset::Vocal,
        EqPreset::Rock,
        EqPreset::Pop,
        EqPreset::Electronic,
        EqPreset::Jazz,
        EqPreset::Classical,
        EqPreset::Loudness,
        EqPreset::Custom,
    ];

    pub fn id(self) -> &'static str {
        match self {
            EqPreset::Flat => "Flat",
            EqPreset::BassBoost => "Bass boost",
            EqPreset::TrebleBoost => "Treble boost",
            EqPreset::Vocal => "Vocal",
            EqPreset::Rock => "Rock",
            EqPreset::Pop => "Pop",
            EqPreset::Electronic => "Electronic",
            EqPreset::Jazz => "Jazz",
            EqPreset::Classical => "Classical",
            EqPreset::Loudness => "Loudness",
            EqPreset::Custom => "Custom",
        }
    }

    pub fn from_id(id: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|p| p.id() == id)
            .unwrap_or(EqPreset::Custom)
    }

    /// Gains for 31 Hz … 16 kHz; None for Custom.
    pub fn bands(self) -> Option<[f32; 10]> {
        Some(match self {
            EqPreset::Flat => [0.0; 10],
            EqPreset::BassBoost => [6.0, 5.0, 4.0, 2.5, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            EqPreset::TrebleBoost => [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 4.0, 5.0, 6.0],
            EqPreset::Vocal => [-2.0, -1.5, -1.0, 1.0, 3.0, 3.5, 3.0, 1.5, 0.0, -1.0],
            EqPreset::Rock => [4.5, 3.5, 2.0, 0.5, -1.0, -0.5, 1.0, 2.5, 3.5, 4.0],
            EqPreset::Pop => [-1.0, 0.0, 1.5, 3.0, 3.5, 2.5, 1.0, 0.0, -0.5, -1.0],
            EqPreset::Electronic => [5.0, 4.0, 1.5, 0.0, -1.5, 1.0, 0.5, 1.5, 4.0, 4.5],
            EqPreset::Jazz => [3.0, 2.0, 1.0, 2.0, -1.5, -1.5, 0.0, 1.5, 2.5, 3.0],
            EqPreset::Classical => [4.0, 3.0, 2.5, 1.5, -1.0, -1.0, 0.0, 2.0, 3.0, 3.5],
            EqPreset::Loudness => [6.0, 4.0, 0.0, 0.0, -2.0, 0.0, -1.0, -3.0, 5.0, 1.0],
            EqPreset::Custom => return None,
        })
    }

    pub fn label(self, cx: &Ctx<'_>) -> &'static str {
        match self {
            EqPreset::Flat => cx.t("eq.flat"),
            EqPreset::BassBoost => cx.t("eq.bass_boost"),
            EqPreset::TrebleBoost => cx.t("eq.treble_boost"),
            EqPreset::Vocal => cx.t("eq.vocal"),
            EqPreset::Rock => cx.t("eq.rock"),
            EqPreset::Pop => cx.t("eq.pop"),
            EqPreset::Electronic => cx.t("eq.electronic"),
            EqPreset::Jazz => cx.t("eq.jazz"),
            EqPreset::Classical => cx.t("eq.classical"),
            EqPreset::Loudness => cx.t("eq.loudness"),
            EqPreset::Custom => cx.t("eq.custom"),
        }
    }
}

/// Applies one change; values are clamped to their valid range.
pub fn apply(s: &mut Settings, msg: SettingsMsg) {
    match msg {
        SettingsMsg::Theme(t) => s.appearance.theme = t,
        SettingsMsg::Accent(hex) => {
            if let Some(color) = crate::ui::theme::parse_hex(&hex) {
                s.appearance.accent = crate::ui::theme::to_hex(color);
            }
        }
        SettingsMsg::DynamicAccent(on) => s.appearance.dynamic_accent = on,
        SettingsMsg::Scale(scale) => {
            let range = Appearance::SCALES;
            s.appearance.scale = scale.clamp(*range.start(), *range.end());
        }
        SettingsMsg::CompactLists(on) => s.appearance.compact_lists = on,
        SettingsMsg::Animations(on) => s.appearance.animations = on,
        SettingsMsg::Backdrop(backdrop) => s.appearance.backdrop = backdrop,
        SettingsMsg::AppIcon(icon) => s.appearance.app_icon = icon,
        SettingsMsg::StartPage(page) => s.appearance.start_page = page,

        SettingsMsg::OutputDevice(device) => s.audio.output_device = device,
        SettingsMsg::StreamingQuality(q) => s.audio.streaming_quality = q,
        SettingsMsg::DownloadQuality(q) => s.audio.download_quality = q,
        SettingsMsg::Normalize(on) => s.audio.normalize = on,
        SettingsMsg::Gapless(on) => s.audio.gapless = on,
        SettingsMsg::Crossfade(secs) => s.audio.crossfade_secs = secs.clamp(0.0, 12.0),
        SettingsMsg::ExclusiveMode(on) => s.audio.exclusive_mode = on,
        SettingsMsg::EqEnabled(on) => s.audio.equalizer.enabled = on,
        SettingsMsg::EqPreset(preset) => {
            s.audio.equalizer.preset = preset.id().to_owned();
            if let Some(bands) = preset.bands() {
                s.audio.equalizer.bands_db = bands;
            }
        }
        SettingsMsg::EqBand(band, db) => {
            if let Some(gain) = s.audio.equalizer.bands_db.get_mut(band) {
                *gain = db.clamp(-12.0, 12.0);
                s.audio.equalizer.preset = EqPreset::Custom.id().to_owned();
            }
        }
        SettingsMsg::EqPreamp(db) => s.audio.equalizer.preamp_db = db.clamp(-12.0, 12.0),

        SettingsMsg::DiscordEnabled(on) => s.discord.enabled = on,
        SettingsMsg::DiscordWhenPaused(on) => s.discord.show_when_paused = on,
        SettingsMsg::DiscordCover(on) => s.discord.show_cover = on,
        SettingsMsg::DiscordButtons(on) => s.discord.show_buttons = on,

        SettingsMsg::DownloadFolder(folder) => s.downloads.folder = folder,
        SettingsMsg::Concurrent(n) => s.downloads.concurrent = n.clamp(1, 8),
        SettingsMsg::OnMetered(on) => s.downloads.on_metered = on,
        SettingsMsg::MaxSizeMb(mb) => s.downloads.max_size_mb = mb,

        SettingsMsg::AutoCheck(on) => s.updates.auto_check = on,
        SettingsMsg::AutoInstall(on) => s.updates.auto_install = on,
        SettingsMsg::Channel(c) => s.updates.channel = c,

        SettingsMsg::CloseToTray(on) => s.system.close_to_tray = on,
        SettingsMsg::StartWithWindows(on) => s.system.start_with_windows = on,
        SettingsMsg::StartMinimized(on) => s.system.start_minimized = on,
        SettingsMsg::MediaKeys(on) => s.system.media_keys = on,
        SettingsMsg::GlobalHotkeys(on) => s.system.global_hotkeys = on,
        SettingsMsg::Notifications(on) => s.system.notifications_on_track_change = on,

        SettingsMsg::Language(l) => s.language = l,

        SettingsMsg::RecordStats(on) => s.privacy.record_stats = on,

        SettingsMsg::RemoteEnabled(on) => s.remote.enabled = on,
        SettingsMsg::RemotePort(port) => {
            let range = Remote::PORTS;
            s.remote.port = port.clamp(*range.start(), *range.end());
        }
    }
}

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let tabs = row(SettingsSection::ALL.iter().map(|section| {
        button(text(section.label(cx)).size(size::SMALL + 0.5))
            .padding([space::XS + 2.0, space::M + 2.0])
            .style(style::chip(cx.pal, *section == app.settings_section))
            .on_press(Message::SettingsSection(*section))
            .into()
    }))
    .spacing(space::S)
    .wrap()
    .vertical_spacing(space::S);
    let body = match app.settings_section {
        SettingsSection::Appearance => look::view(app, cx),
        SettingsSection::Audio => sections::audio(app, cx),
        SettingsSection::Discord => sections::discord(app, cx),
        SettingsSection::Downloads => sections::downloads(app, cx),
        SettingsSection::Updates => sections::updates(app, cx),
        SettingsSection::System => sections::system(app, cx),
        SettingsSection::Phone => phone::view(app, cx),
        SettingsSection::Language => sections::language(app, cx),
        SettingsSection::Account => sections::account(app, cx),
        SettingsSection::Privacy => privacy::view(app, cx),
    };
    padded(
        column![
            page_title(cx.t("nav.settings")),
            tabs,
            body,
            about::view(app, cx)
        ]
        .spacing(space::XL)
        .max_width(920),
    )
}
