//! The persistent player bar at the bottom of the main window.
use crate::app::{App, Ctx, Element, FsMsg, Message, Panel};
use crate::backend::{is_episode, PlayerCommand, RepeatMode};
use crate::route::Route;
use crate::ui::shell::{device_picker, toggle_icon};
use crate::ui::style;
use crate::ui::theme::{layout, radius, size, space};
use crate::ui::widgets::buttons::{artist_links, heart, icon_button_tip, link, with_tip};
use crate::ui::widgets::cover::art;
use crate::ui::widgets::format_time;
use crate::ui::widgets::icons::{solid, Icon, Solid};
use iced::widget::{button, column, container, row, slider, text};
use iced::{Alignment, Length};

/// Previous / play-pause / next, plus shuffle and repeat when `full`.
pub fn transport<'a>(app: &'a App, cx: &Ctx<'a>, full: bool) -> Element<'a> {
    let pal = cx.pal;
    let has_track = app.playback.track.is_some();
    let play = button(
        container(solid(
            if app.playback.playing {
                Solid::Pause
            } else {
                Solid::Play
            },
            18.0,
            pal.bg,
        ))
        .center(36),
    )
    .padding(0)
    .style(style::transport(pal))
    .on_press_maybe(has_track.then_some(Message::Player(PlayerCommand::TogglePause)));
    let prev = icon_button_tip(
        cx,
        Icon::SkipBack,
        20.0,
        false,
        cx.t("player.previous"),
        has_track.then_some(Message::Player(PlayerCommand::Previous)),
    );
    let next = icon_button_tip(
        cx,
        Icon::SkipForward,
        20.0,
        false,
        cx.t("player.next"),
        has_track.then_some(Message::Player(PlayerCommand::Next)),
    );
    let mut r = row![].spacing(space::S).align_y(Alignment::Center);
    if full {
        r = r.push(toggle_icon(
            cx,
            Icon::Shuffle,
            app.playback.shuffle,
            cx.t("player.shuffle"),
            Message::Player(PlayerCommand::SetShuffle(!app.playback.shuffle)),
        ));
    }
    r = r.push(prev).push(play).push(next);
    if full {
        let (glyph, tip) = match app.playback.repeat {
            RepeatMode::Off => (Icon::Repeat, cx.t("player.repeat_off")),
            RepeatMode::All => (Icon::Repeat, cx.t("player.repeat_all")),
            RepeatMode::One => (Icon::Repeat1, cx.t("player.repeat_one")),
        };
        r = r.push(toggle_icon(
            cx,
            glyph,
            app.playback.repeat != RepeatMode::Off,
            tip,
            Message::CycleRepeat,
        ));
    }
    r.into()
}

/// Seek bar with elapsed and total times.
pub fn seek_bar<'a>(app: &'a App, cx: &Ctx<'a>, with_times: bool) -> Element<'a> {
    let pb = &app.playback;
    let fraction = if pb.duration_ms > 0 {
        pb.shown_position() as f32 / pb.duration_ms as f32
    } else {
        0.0
    };
    let bar = slider(0.0..=1.0, fraction.clamp(0.0, 1.0), Message::SeekDrag)
        .on_release(Message::SeekRelease)
        .step(0.001_f32)
        .width(Length::Fill)
        .style(style::slider(cx.pal, false));
    if !with_times {
        return bar.into();
    }
    let time = |ms: u64| {
        container(
            text(format_time(ms))
                .size(size::TINY + 0.5)
                .color(cx.pal.muted),
        )
        .width(44)
    };
    row![
        time(pb.shown_position()).align_x(Alignment::End),
        bar,
        time(pb.duration_ms),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center)
    .into()
}

fn now_playing<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let pal = cx.pal;
    let Some(track) = &app.playback.track else {
        return text(cx.t("player.nothing"))
            .size(size::BODY)
            .color(pal.muted)
            .into();
    };
    let episode = is_episode(track);
    let page = if episode {
        Route::Podcast(track.album.id)
    } else {
        Route::Album(track.album.id)
    };
    let artists: Element<'a> = if episode {
        text(track.album.title.as_str())
            .size(size::SMALL)
            .color(pal.muted)
            .into()
    } else {
        artist_links(cx, &track.artists, size::SMALL, pal.muted)
    };
    let favourite = cx.favourites.contains(&track.id);
    let cover = button(art(cx, &track.album.cover, 56.0, radius::S))
        .padding(0)
        .style(style::ghost(pal, radius::S))
        .on_press(Message::FullScreen(FsMsg::Open(false)));
    let cover = with_tip(cx, cover, cx.t("fullscreen.open"));
    row![
        cover,
        column![
            container(link(
                pal,
                track.title.as_str(),
                size::BODY,
                pal.text,
                Message::Navigate(page),
            ))
            .clip(true),
            artists,
        ]
        .spacing(space::XXS)
        .width(Length::Shrink),
        (!episode).then(|| heart(pal, track, favourite)),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center)
    .into()
}

pub fn volume<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let v = app.playback.volume;
    let glyph = if v <= 0.001 {
        Icon::VolumeX
    } else if v < 0.5 {
        Icon::Volume1
    } else {
        Icon::Volume2
    };
    row![
        icon_button_tip(
            cx,
            glyph,
            18.0,
            false,
            cx.t("player.mute"),
            Some(Message::ToggleMute)
        ),
        slider(0.0..=1.0, v, Message::Volume)
            .step(0.01_f32)
            .width(104)
            .style(style::slider(cx.pal, false)),
    ]
    .spacing(space::XS)
    .align_y(Alignment::Center)
    .into()
}

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let has_lyrics = app.playback.track.as_ref().is_some_and(|t| t.has_lyrics);
    let center = column![transport(app, cx, true), seek_bar(app, cx, true)]
        .spacing(space::XS)
        .align_x(Alignment::Center)
        .max_width(620);
    let right = row![
        icon_button_tip(
            cx,
            Icon::MicVocal,
            18.0,
            app.panel == Some(Panel::Lyrics),
            cx.t("player.lyrics"),
            has_lyrics.then_some(Message::TogglePanel(Panel::Lyrics)),
        ),
        toggle_icon(
            cx,
            Icon::ListMusic,
            app.panel == Some(Panel::Queue),
            cx.t("player.queue"),
            Message::TogglePanel(Panel::Queue),
        ),
        device_picker(app, cx),
        volume(app, cx),
        toggle_icon(
            cx,
            Icon::PictureInPicture2,
            app.mini_window.is_some(),
            cx.t("player.mini"),
            Message::ToggleMini,
        ),
        icon_button_tip(
            cx,
            Icon::Maximize2,
            18.0,
            false,
            cx.t("fullscreen.open"),
            app.playback
                .track
                .is_some()
                .then_some(Message::FullScreen(FsMsg::Open(false))),
        ),
    ]
    .spacing(space::XS)
    .align_y(Alignment::Center);

    container(
        row![
            container(now_playing(app, cx))
                .width(Length::FillPortion(3))
                .clip(true),
            container(center)
                .width(Length::FillPortion(4))
                .center_x(Length::FillPortion(4)),
            container(right)
                .width(Length::FillPortion(3))
                .align_x(Alignment::End),
        ]
        .spacing(space::L)
        .align_y(Alignment::Center),
    )
    .height(layout::PLAYER_BAR)
    .padding([space::M, space::L])
    .center_y(layout::PLAYER_BAR)
    .into()
}
