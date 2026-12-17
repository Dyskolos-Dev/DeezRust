//! The full-screen "Now Playing" player: one column centred in the window, on a blurred copy of
//! the cover. From the top: the large cover (or the synced lyrics in big type, in the same
//! place), the title, artists and album, the seek bar, the transport, then a discreet row of
//! secondary controls. "Up next" slides in from the right over it, on demand, without moving it.
//! Its state is [`crate::app::FullScreen`].
//!
//! It is always dark: it sits on the darkened cover, in the colours of the theme when the theme
//! is dark, of Sombre otherwise ([`Pal::stage`]). While it opens or closes, every colour is seen through how far along it is ([`Pal::faded`]); the controls fade
//! the same way once the mouse rests.
use crate::app::TrackSource;
use crate::app::{App, Ctx, Element, FsMsg, FsView, FullScreen, Layer, Loadable, Message};
use crate::backend::{is_episode, PlayerCommand, RepeatMode};
use crate::pages::notice;
use crate::route::Route;
use crate::ui::player_bar::{seek_bar, volume};
use crate::ui::shell::device_picker;
use crate::ui::style;
use crate::ui::theme::{alpha, mix, radius, size, space, Pal, BLACK, BOLD, SEMIBOLD};
use crate::ui::widgets::buttons::{artist_links, heart, icon_button_tip, link};
use crate::ui::widgets::cover::art_faded;
use crate::ui::widgets::icons::{icon, solid, Icon, Solid};
use crate::ui::widgets::{ellipsize, format_time, skeleton};
use dz_core::{LyricLine, Track};
use iced::widget::{
    button, column, container, float, image, mouse_area, responsive, row, scrollable, space as gap,
    stack, text, Column,
};
use iced::{
    gradient, mouse, Alignment, Background, Border, Color, ContentFit, Length, Padding, Pixels,
    Radians, Shadow, Size, Vector,
};

/// Height of the top bar; the column never goes under it.
pub const TOP: f32 = 64.0;
/// The least room under the column.
const BOTTOM: f32 = 36.0;
/// Room on each side of the column.
const SIDES: f32 = space::XXXL;
/// The share of the window's height the cover takes, when it fits.
const COVER_SHARE: f32 = 0.5;
const MIN_COVER: f32 = 120.0;
/// Under the cover, from the top: the gap, the title, the gap, artists · album, the gap, the
/// seek bar, the gap, the transport, the gap, the secondary row. Fixed: nothing moves when the
/// title or the lyrics change.
const COVER_GAP: f32 = 30.0;
const TITLE: f32 = 46.0;
const TITLE_GAP: f32 = 2.0;
const SUBTITLE: f32 = 28.0;
const INFO_GAP: f32 = 22.0;
const SEEK: f32 = 24.0;
const SEEK_GAP: f32 = 10.0;
const TRANSPORT: f32 = 64.0;
const TRANSPORT_GAP: f32 = 12.0;
const SECONDARY: f32 = 36.0;
const INFO: f32 = TITLE + TITLE_GAP + SUBTITLE;
const CONTROLS: f32 = SEEK + SEEK_GAP + TRANSPORT + TRANSPORT_GAP + SECONDARY;
/// All of the column under the cover.
pub const BELOW: f32 = COVER_GAP + INFO + INFO_GAP + CONTROLS;
/// Width of the seek bar, and of the title and artists line at most.
pub const SEEK_WIDTH: f32 = 680.0;
/// The ♥ beside the title (and the same room on its other side, to keep the title centred).
const HEART: f32 = 40.0;
/// Width of the "up next" panel, and its room from the window's edges.
pub const SIDE: f32 = 340.0;
const SIDE_MARGIN: f32 = space::L;
/// How many tracks "up next" lists at most: past them, how many more there are.
pub const UP_NEXT: usize = 500;
/// Lyrics: type size, height of one row of text, room around each line, widest column.
const LYRIC: f32 = 30.0;
const LYRIC_ROW: f32 = 40.0;
const LYRIC_GAP: f32 = 14.0;
const LYRICS_WIDTH: f32 = 820.0;
const MIN_LYRICS_WIDTH: f32 = 320.0;

/// Where the column sits in a window of `room`: the side of the cover (or of the lyrics' height)
/// and the room above it.
pub fn placement(room: Size) -> (f32, f32) {
    let fits = room.height - BELOW - TOP - BOTTOM;
    let side = (room.height * COVER_SHARE)
        .min(fits)
        .min(room.width * 0.55)
        .max(MIN_COVER);
    // Centred in the window, unless the top bar is in the way: then just under it.
    let top = ((room.height - side - BELOW) / 2.0).max(TOP);
    (side.floor(), top.floor())
}

/// Width of the title, artists line and seek bar in a window `width` pixels wide.
fn info_width(width: f32) -> f32 {
    SEEK_WIDTH.min(width - 2.0 * SIDES).max(240.0)
}

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>, fs: &'a FullScreen) -> Element<'a> {
    let animations = cx.animations;
    let shown = fs.shown(animations);
    let controls = fs.controls(animations);
    let stage = cx.pal.stage();
    let info = Ctx {
        pal: stage.faded(shown),
        ..*cx
    };
    let ctl = Ctx {
        pal: stage.faded(shown * controls),
        ..*cx
    };
    // The controls are gone (and the cursor with them) once faded out.
    let interactive = controls > 0.0;
    // Opening, the content rises into place.
    let rise = (1.0 - shown) * 40.0;

    let centre =
        responsive(move |room: Size| centre(app, &info, &ctl, fs, room, rise, shown, interactive));
    let mut layers = vec![backdrop(stage, fs, shown, animations), centre.into()];
    if interactive {
        layers.push(column![top_bar(app, &ctl, fs), gap().height(Length::Fill)].into());
    }
    let slid = fs.up_next_shown(animations);
    let panel_controls = fs.up_next_controls(animations);
    if slid > 0.0 && panel_controls > 0.0 {
        let panel = Ctx {
            pal: stage.faded(shown * panel_controls),
            ..*cx
        };
        layers.push(up_next(app, &panel, shown * panel_controls, slid));
    }
    let area = mouse_area(
        container(stack(layers).width(Length::Fill).height(Length::Fill)).style(move |_| {
            container::Style {
                text_color: Some(info.pal.text),
                ..container::Style::default()
            }
        }),
    )
    .on_move(|_| Message::FullScreen(FsMsg::Motion));
    if interactive || fs.over_up_next {
        area.into()
    } else {
        area.interaction(mouse::Interaction::Hidden).into()
    }
}

/// The blurred cover (or a gradient of its colour), fading from the last one, under a scrim
/// that keeps the text readable; all of it on the window colour of `stage`.
fn backdrop<'a>(stage: Pal, fs: &FullScreen, shown: f32, animations: bool) -> Element<'a> {
    let fill = |color: Color| -> Element<'a> {
        container(gap())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::filled(color, 0.0))
            .into()
    };
    let mut layers = vec![fill(alpha(stage.bg, shown))];
    match fs.crossfade(animations) {
        Some((previous, t)) => {
            layers.push(layer(stage, previous, shown));
            layers.push(layer(stage, &fs.backdrop, shown * t));
        }
        None => layers.push(layer(stage, &fs.backdrop, shown)),
    }
    let scrim = gradient::Linear::new(Radians(std::f32::consts::PI))
        .add_stop(0.0, alpha(stage.shade, 0.30 * shown))
        .add_stop(0.5, alpha(stage.shade, 0.36 * shown))
        .add_stop(1.0, alpha(stage.shade, 0.62 * shown));
    layers.push(
        container(gap())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Gradient(scrim.into())),
                ..container::Style::default()
            })
            .into(),
    );
    stack(layers).into()
}

fn layer<'a>(stage: Pal, layer: &Layer, opacity: f32) -> Element<'a> {
    match layer {
        Layer::Plain => gap().into(),
        Layer::Blur(_, handle) => image(handle.clone())
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(ContentFit::Cover)
            .opacity(opacity)
            .into(),
        Layer::Tint(color) => {
            let color = *color;
            let tint = gradient::Linear::new(Radians(std::f32::consts::PI * 0.8))
                .add_stop(0.0, alpha(mix(color, stage.shade, 0.3), opacity))
                .add_stop(1.0, alpha(mix(color, stage.bg, 0.88), opacity));
            container(gap())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(Background::Gradient(tint.into())),
                    ..container::Style::default()
                })
                .into()
        }
    }
}

/// The centred column: what is shown (cover or lyrics), the track, and the controls.
#[allow(clippy::too_many_arguments)]
fn centre<'a>(
    app: &'a App,
    info: &Ctx<'a>,
    ctl: &Ctx<'a>,
    fs: &'a FullScreen,
    room: Size,
    rise: f32,
    shown: f32,
    interactive: bool,
) -> Element<'a> {
    let (side, top) = placement(room);
    // Without the controls, the cover and the title come down to be centred again.
    let alone = ((room.height - side - (BELOW - INFO_GAP - CONTROLS)) / 2.0).max(TOP);
    let top =
        top + (alone.floor() - top).max(0.0) * fs.recentred(app.settings.appearance.animations);
    let width = info_width(room.width);
    let track = app.playback.track.as_ref();
    let main: Element<'a> = match (track, fs.view) {
        (None, _) => nothing(info, side),
        (Some(track), FsView::Cover) => big_cover(info, track, side, shown),
        (Some(track), FsView::Lyrics) => {
            // Narrower while "up next" is out, so that no line goes under it.
            let panel = if fs.up_next {
                2.0 * (SIDE + SIDE_MARGIN + space::L)
            } else {
                0.0
            };
            let lyrics_width = LYRICS_WIDTH
                .min(room.width - 2.0 * SIDES - panel)
                .max(MIN_LYRICS_WIDTH);
            lyrics(app, info, track, Size::new(lyrics_width, side), interactive)
        }
    };
    let details: Element<'a> = match track {
        Some(track) => details(info, track, width, interactive),
        None => gap().height(INFO).into(),
    };
    let controls: Element<'a> = if interactive {
        controls(app, ctl, fs, width)
    } else {
        // Hidden, they keep their room: nothing above them moves.
        gap().height(CONTROLS).into()
    };
    container(
        column![
            container(main).center_x(Length::Fill).height(side),
            gap().height(COVER_GAP),
            details,
            gap().height(INFO_GAP),
            controls,
        ]
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(Padding {
        top: top + rise,
        right: SIDES,
        bottom: 0.0,
        left: SIDES,
    })
    .clip(true)
    .into()
}

/// The cover, lifted off the backdrop by a soft shadow.
fn big_cover<'a>(cx: &Ctx<'a>, track: &Track, side: f32, shown: f32) -> Element<'a> {
    let r = (side * 0.025).clamp(6.0, 14.0);
    let shade = cx.pal.shade;
    container(art_faded(cx, &track.album.cover, side, r, shown))
        .style(move |_| container::Style {
            background: Some(Background::Color(alpha(shade, 0.3 * shown))),
            border: iced::border::rounded(r),
            shadow: Shadow {
                color: alpha(shade, 0.55 * shown),
                offset: Vector::new(0.0, 24.0),
                blur_radius: 64.0,
            },
            ..container::Style::default()
        })
        .into()
}

/// How many characters of `size`-pixel bold type fit `width` pixels, on the safe side.
fn fitting(width: f32, size: f32) -> usize {
    (width / (size * 0.6)).max(8.0) as usize
}

/// The title with its ♥, then artists · album, all centred and of a fixed height. Artists and
/// album lead to their page (which closes the player), unless the controls are hidden: then
/// nothing reacts under the hidden cursor.
fn details<'a>(cx: &Ctx<'a>, track: &'a Track, width: f32, interactive: bool) -> Element<'a> {
    let pal = cx.pal;
    let episode = is_episode(track);
    let soft = alpha(pal.text, pal.text.a * 0.72);
    let room = width - 2.0 * HEART;
    let title = text(ellipsize(&track.title, fitting(room, size::H1)))
        .size(size::H1)
        .font(BLACK)
        .color(pal.text)
        .wrapping(text::Wrapping::None)
        .width(Length::Fill)
        .align_x(Alignment::Center);
    let love: Element<'a> = match (episode, interactive) {
        (true, _) => gap().into(),
        (false, true) => heart(pal, track, cx.favourites.contains(&track.id)),
        // Hidden controls: the same heart, that does nothing.
        (false, false) => {
            let glyph: Element<'a> = if cx.favourites.contains(&track.id) {
                solid(Solid::Heart, 16.0, pal.accent).into()
            } else {
                icon(Icon::Heart, 16.0).color(pal.muted).into()
            };
            container(glyph).center(32).into()
        }
    };
    // The ♥ sits at the end of the line, the same room left empty at its start: the title is
    // centred, and the ♥ does not move with its length.
    let head = row![
        gap().width(HEART),
        container(title).width(room).clip(true),
        container(love).width(HEART).align_x(Alignment::End),
    ]
    .height(TITLE)
    .align_y(Alignment::Center);

    let lead = size::LEAD + 1.0;
    let page = if episode {
        Route::Podcast(track.album.id)
    } else {
        Route::Album(track.album.id)
    };
    let album_label = ellipsize(&track.album.title, fitting(room * 0.5, lead));
    let album: Element<'a> = if interactive {
        link(pal, album_label, lead, soft, Message::Navigate(page)).into()
    } else {
        text(album_label)
            .size(lead)
            .color(soft)
            .wrapping(text::Wrapping::None)
            .into()
    };
    let mut line = row![].align_y(Alignment::Center);
    if !episode {
        let artists: Element<'a> = if interactive {
            artist_links(cx, &track.artists, lead, pal.text)
        } else {
            text(ellipsize(&track.artist_names(), fitting(room * 0.5, lead)))
                .size(lead)
                .color(pal.text)
                .wrapping(text::Wrapping::None)
                .into()
        };
        line = line.push(artists).push(
            text("  ·  ")
                .size(lead)
                .color(alpha(pal.text, pal.text.a * 0.5)),
        );
    }
    line = line.push(album);
    column![
        head,
        gap().height(TITLE_GAP),
        container(line)
            .center_x(Length::Fixed(room))
            .height(SUBTITLE)
            .clip(true),
    ]
    .width(width)
    .align_x(Alignment::Center)
    .into()
}

/// Nothing plays: in the cover's place.
fn nothing<'a>(cx: &Ctx<'a>, side: f32) -> Element<'a> {
    container(
        column![
            icon(Icon::AudioLines, 64.0).color(cx.pal.muted),
            text(cx.t("player.nothing"))
                .size(size::H2)
                .font(BOLD)
                .color(cx.pal.text),
        ]
        .spacing(space::L)
        .align_x(Alignment::Center),
    )
    .center_x(Length::Fill)
    .center_y(side)
    .into()
}

/// The lyrics in the cover's place, `room` large: the synced ones with the current line in the
/// middle, highlighted.
fn lyrics<'a>(
    app: &'a App,
    cx: &Ctx<'a>,
    track: &Track,
    room: Size,
    interactive: bool,
) -> Element<'a> {
    let pal = cx.pal;
    let body: Element<'a> = match app.lyrics.get(&track.id) {
        None | Some(Loadable::Loading) => container(skeleton::rows(cx, 5))
            .center_y(Length::Fill)
            .into(),
        Some(Loadable::Failed(e)) => notice(cx, Icon::CircleAlert, cx.t("error.title"), e.clone()),
        Some(Loadable::Loaded(None)) => notice(
            cx,
            Icon::MicVocal,
            cx.t("lyrics.none_title"),
            cx.t("lyrics.none").to_owned(),
        ),
        Some(Loadable::Loaded(Some(l))) if l.synced.is_empty() => scrollable(
            container(
                text(l.plain.clone().unwrap_or_default())
                    .size(size::H2)
                    .font(BOLD)
                    .line_height(1.5)
                    .color(pal.text)
                    .width(Length::Fill)
                    .align_x(Alignment::Center),
            )
            .padding([space::XL, space::L]),
        )
        .direction(style::slim())
        .height(Length::Fill)
        .style(style::scroll(pal))
        .into(),
        Some(Loadable::Loaded(Some(l))) => {
            synced(cx, &l.synced, app.current_lyric_line(), room, interactive)
        }
    };
    container(body)
        .width(room.width)
        .height(room.height)
        .clip(true)
        .into()
}

/// The height a lyric takes `width` pixels wide: estimated from its length on the generous
/// side, so that the lines chosen always fit.
fn lyric_height(line: &LyricLine, width: f32) -> f32 {
    let per_row = (width / (LYRIC * 0.62)).max(6.0) as usize;
    let rows = line.text.chars().count().div_ceil(per_row).max(1);
    rows as f32 * LYRIC_ROW + LYRIC_GAP
}

/// The synced lyrics, the current line in the middle: the lines before it fill the upper half
/// from the bottom, those after it the lower half from the top, as many as fit.
fn synced<'a>(
    cx: &Ctx<'a>,
    lines: &'a [LyricLine],
    current: Option<usize>,
    room: Size,
    interactive: bool,
) -> Element<'a> {
    let pal = cx.pal;
    let width = room.width - 2.0 * space::S;
    let line = |i: usize, distance: usize| -> Element<'a> {
        let lyric = &lines[i];
        let strength = match distance {
            0 => 1.0,
            1 => 0.5,
            2 => 0.34,
            _ => 0.22,
        };
        let label = if lyric.text.is_empty() {
            "♪"
        } else {
            lyric.text.as_str()
        };
        button(
            text(label)
                .size(LYRIC)
                .line_height(Pixels(LYRIC_ROW))
                .font(if distance == 0 { BLACK } else { BOLD })
                .color(alpha(pal.text, pal.text.a * strength))
                .width(Length::Fill)
                .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([LYRIC_GAP / 2.0, space::S])
        .style(style::ghost(pal, 10.0))
        .on_press_maybe(interactive.then_some(Message::Player(PlayerCommand::Seek(lyric.start_ms))))
        .into()
    };
    let (middle, middle_height, after_from): (Element<'a>, f32, usize) = match current {
        Some(c) => (line(c, 0), lyric_height(&lines[c], width), c + 1),
        // Before the first line.
        None => (
            container(
                text("♪")
                    .size(LYRIC)
                    .line_height(Pixels(LYRIC_ROW))
                    .color(alpha(pal.text, pal.text.a * 0.5)),
            )
            .center_x(Length::Fill)
            .padding([LYRIC_GAP / 2.0, space::S])
            .into(),
            LYRIC_ROW + LYRIC_GAP,
            0,
        ),
    };
    let half = ((room.height - middle_height) / 2.0).max(0.0);
    let mut before = Vec::new();
    let mut used = 0.0;
    for i in (0..current.unwrap_or(0)).rev() {
        used += lyric_height(&lines[i], width);
        if used > half {
            break;
        }
        before.push(i);
    }
    let mut after = Vec::new();
    used = 0.0;
    for (i, lyric) in lines.iter().enumerate().skip(after_from) {
        used += lyric_height(lyric, width);
        if used > half {
            break;
        }
        after.push(i);
    }
    let distance = |i: usize| current.map_or(i + 1, |c| c.abs_diff(i));
    let before = Column::with_children(before.into_iter().rev().map(|i| line(i, distance(i))));
    let after = Column::with_children(after.into_iter().map(|i| line(i, distance(i))));
    column![
        container(before)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Alignment::End)
            .clip(true),
        middle,
        container(after)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Alignment::Start)
            .clip(true),
    ]
    .into()
}

/// Leave, what is shown (cover or lyrics), and the window filling the screen or not.
fn top_bar<'a>(app: &'a App, cx: &Ctx<'a>, fs: &FullScreen) -> Element<'a> {
    let pal = cx.pal;
    let has_lyrics = app.playback.track.as_ref().is_some_and(|t| t.has_lyrics);
    let collapse = icon_button_tip(
        cx,
        Icon::ChevronDown,
        22.0,
        false,
        cx.t("fullscreen.close"),
        Some(Message::FullScreen(FsMsg::Close)),
    );
    let label = text(cx.t("queue.now"))
        .size(size::SMALL)
        .font(SEMIBOLD)
        .color(pal.muted);
    let option = |view: FsView, glyph: Icon, key: &'static str, enabled: bool| -> Element<'a> {
        button(
            row![
                icon(glyph, 15.0),
                text(cx.t(key)).size(size::SMALL + 0.5).font(SEMIBOLD)
            ]
            .spacing(space::S)
            .align_y(Alignment::Center),
        )
        .padding([space::XS + 2.0, space::L])
        .style(style::glass_segment(pal, fs.view == view))
        .on_press_maybe(enabled.then_some(Message::FullScreen(FsMsg::View(view))))
        .into()
    };
    let toggle = container(
        row![
            option(FsView::Cover, Icon::Disc3, "fullscreen.cover", true),
            option(FsView::Lyrics, Icon::MicVocal, "player.lyrics", has_lyrics),
        ]
        .spacing(space::XXS),
    )
    .padding(3)
    .style(style::glass(pal));
    let (glyph, tip) = if fs.os {
        (Icon::Shrink, "fullscreen.unfill")
    } else {
        (Icon::Expand, "fullscreen.fill")
    };
    let window = icon_button_tip(
        cx,
        glyph,
        20.0,
        false,
        cx.t(tip),
        Some(Message::FullScreen(FsMsg::ToggleOs)),
    );
    row![
        container(
            row![collapse, label]
                .spacing(space::S)
                .align_y(Alignment::Center)
        )
        .width(Length::FillPortion(1)),
        container(toggle).center_x(Length::FillPortion(1)),
        container(window)
            .width(Length::FillPortion(1))
            .align_x(Alignment::End),
    ]
    .height(TOP)
    .padding([space::S, space::XL])
    .align_y(Alignment::Center)
    .into()
}

/// The seek bar, the transport, then lyrics, "up next", the output and the volume: each row
/// centred, of a fixed height.
fn controls<'a>(app: &'a App, cx: &Ctx<'a>, fs: &FullScreen, width: f32) -> Element<'a> {
    let pal = cx.pal;
    let pb = &app.playback;
    let has_track = pb.track.is_some();
    let has_lyrics = pb.track.as_ref().is_some_and(|t| t.has_lyrics);
    let toggle = |glyph, glyph_size, on, tip: &'static str, message| {
        icon_button_tip(cx, glyph, glyph_size, on, cx.t(tip), Some(message))
    };
    let skip = |glyph, tip: &'static str, command| {
        icon_button_tip(
            cx,
            glyph,
            26.0,
            false,
            cx.t(tip),
            has_track.then_some(Message::Player(command)),
        )
    };
    let play = button(
        container(solid(
            if pb.playing {
                Solid::Pause
            } else {
                Solid::Play
            },
            26.0,
            pal.bg,
        ))
        .center(TRANSPORT),
    )
    .padding(0)
    .style(style::transport(pal))
    .on_press_maybe(has_track.then_some(Message::Player(PlayerCommand::TogglePause)));
    let (repeat_glyph, repeat_tip) = match pb.repeat {
        RepeatMode::Off => (Icon::Repeat, "player.repeat_off"),
        RepeatMode::All => (Icon::Repeat, "player.repeat_all"),
        RepeatMode::One => (Icon::Repeat1, "player.repeat_one"),
    };
    let transport = row![
        toggle(
            Icon::Shuffle,
            20.0,
            pb.shuffle,
            "player.shuffle",
            Message::Player(PlayerCommand::SetShuffle(!pb.shuffle)),
        ),
        skip(Icon::SkipBack, "player.previous", PlayerCommand::Previous),
        play,
        skip(Icon::SkipForward, "player.next", PlayerCommand::Next),
        toggle(
            repeat_glyph,
            20.0,
            pb.repeat != RepeatMode::Off,
            repeat_tip,
            Message::CycleRepeat,
        ),
    ]
    .spacing(space::XL)
    .align_y(Alignment::Center);
    let lyrics = icon_button_tip(
        cx,
        Icon::MicVocal,
        18.0,
        fs.view == FsView::Lyrics,
        cx.t("player.lyrics"),
        has_lyrics.then_some(Message::FullScreen(FsMsg::View(match fs.view {
            FsView::Lyrics => FsView::Cover,
            FsView::Cover => FsView::Lyrics,
        }))),
    );
    let queue = toggle(
        Icon::ListMusic,
        18.0,
        fs.up_next,
        if fs.up_next {
            "fullscreen.hide_next"
        } else {
            "fullscreen.show_next"
        },
        Message::FullScreen(FsMsg::ToggleUpNext),
    );
    let secondary = row![
        lyrics,
        queue,
        device_picker(app, cx),
        container(gap().width(1).height(18))
            .style(style::filled(alpha(pal.text, 0.14 * pal.text.a), 0.0)),
        volume(app, cx),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);
    column![
        container(seek_bar(app, cx, true))
            .width(width)
            .height(SEEK)
            .center_y(SEEK),
        gap().height(SEEK_GAP),
        container(transport).center_x(width).height(TRANSPORT),
        gap().height(TRANSPORT_GAP),
        container(secondary).center_x(width).height(SECONDARY),
    ]
    .align_x(Alignment::Center)
    .into()
}

/// "Up next", over the right of the window: the tracks after the current one, a click plays
/// one. `slid` is how far it came in from the right, 0 to 1.
fn up_next<'a>(app: &'a App, cx: &Ctx<'a>, opacity: f32, slid: f32) -> Element<'a> {
    let pal = cx.pal;
    let header = row![
        text(cx.t("queue.next"))
            .size(size::H3)
            .font(BOLD)
            .color(pal.text)
            .width(Length::Fill),
        icon_button_tip(
            cx,
            Icon::X,
            16.0,
            false,
            cx.t("fullscreen.hide_next"),
            Some(Message::FullScreen(FsMsg::UpNext(false))),
        ),
    ]
    .align_y(Alignment::Center)
    .padding(Padding {
        top: space::M,
        right: space::S,
        bottom: space::S,
        left: space::L,
    });
    let mut list = Column::new().spacing(space::XXS);
    let mut listed = 0;
    for (index, track) in app.up_next(UP_NEXT) {
        listed += 1;
        let entry = row![
            art_faded(cx, &track.album.cover, 44.0, radius::S, opacity),
            column![
                text(ellipsize(&track.title, 28))
                    .size(size::BODY)
                    .font(SEMIBOLD)
                    .color(pal.text)
                    .wrapping(text::Wrapping::None),
                text(ellipsize(&track.artist_names(), 32))
                    .size(size::SMALL)
                    .color(pal.muted)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(space::XXS)
            .width(Length::Fill),
            text(format_time(u64::from(track.duration_secs) * 1000))
                .size(size::SMALL)
                .color(pal.muted),
        ]
        .spacing(space::M)
        .align_y(Alignment::Center);
        list = list.push(
            button(entry)
                .width(Length::Fill)
                .padding([space::XS + 1.0, space::S])
                .style(style::glass_row(pal))
                .on_press(Message::PlayFrom(TrackSource::Queue, index)),
        );
    }
    if listed == 0 {
        list = list.push(
            container(
                text(cx.t("fullscreen.end"))
                    .size(size::BODY)
                    .color(pal.muted),
            )
            .padding([space::M, space::S]),
        );
    }
    let start = app.playback.index.map_or(0, |i| i + 1);
    let more = app.playback.queue.len().saturating_sub(start + listed);
    if more > 0 {
        let more = cx.i18n.tf("queue.more", &[("n", &more.to_string())]);
        list = list.push(
            container(text(more).size(size::SMALL).color(pal.faint)).padding([space::S, space::S]),
        );
    }
    let body = scrollable(container(list).padding(Padding {
        top: 0.0,
        right: space::M,
        bottom: space::M,
        left: space::S,
    }))
    .direction(style::slim())
    .height(Length::Fill)
    .style(style::scroll_quiet(pal));
    let a = pal.text.a;
    let surface = gradient::Linear::new(Radians(std::f32::consts::PI))
        .add_stop(0.0, alpha(pal.surface, 0.86 * a))
        .add_stop(1.0, alpha(pal.bg, 0.93 * a));
    let panel = container(column![header, body])
        .width(SIDE)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Gradient(surface.into())),
            border: Border {
                color: alpha(pal.glass, 0.09 * a),
                width: 1.0,
                radius: 18.0.into(),
            },
            shadow: Shadow {
                color: alpha(pal.shade, 0.45 * a),
                offset: Vector::new(0.0, 16.0),
                blur_radius: 48.0,
            },
            text_color: Some(pal.text),
            ..container::Style::default()
        });
    let panel = mouse_area(panel)
        .on_enter(Message::FullScreen(FsMsg::OverUpNext(true)))
        .on_exit(Message::FullScreen(FsMsg::OverUpNext(false)));
    // Sliding, it is drawn moved to the right, out of the window.
    let away = (1.0 - slid) * (SIDE + SIDE_MARGIN + 24.0);
    let panel = float(panel).translate(move |_, _| Vector::new(away, 0.0));
    row![gap().width(Length::Fill), panel]
        .height(Length::Fill)
        .padding(Padding {
            top: TOP,
            right: SIDE_MARGIN,
            bottom: SIDE_MARGIN,
            left: 0.0,
        })
        .into()
}
