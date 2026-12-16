//! The full-screen "Now Playing" player: a large cover (or the synced lyrics in big type) on a
//! blurred copy of it, the controls, and what comes next. Its state is
//! [`crate::app::FullScreen`].
//!
//! It is always dark, whatever the theme: it sits on the darkened cover. While it opens or
//! closes, every colour is seen through how far along it is ([`Pal::faded`]); the controls fade
//! the same way once the mouse rests.
use crate::app::TrackSource;
use crate::app::{App, Ctx, Element, FsMsg, FsView, FullScreen, Layer, Loadable, Message};
use crate::backend::{is_episode, PlayerCommand, RepeatMode};
use crate::pages::notice;
use crate::route::Route;
use crate::ui::player_bar::{seek_bar, volume};
use crate::ui::shell::device_picker;
use crate::ui::style;
use crate::ui::theme::{alpha, mix, size, space, Pal, BLACK, BOLD, SEMIBOLD};
use crate::ui::widgets::buttons::{artist_links, heart, icon_button_tip, link};
use crate::ui::widgets::cover::art_faded;
use crate::ui::widgets::icons::{icon, solid, Icon, Solid};
use crate::ui::widgets::{ellipsize, format_time, skeleton};
use dz_core::{LyricLine, Track};
use iced::widget::{
    button, column, container, image, mouse_area, responsive, row, scrollable, space as gap, stack,
    text, Column,
};
use iced::{
    gradient, mouse, Alignment, Background, Color, ContentFit, Length, Padding, Pixels, Radians,
    Shadow, Size, Vector,
};

/// Height of the top bar and of the controls at the bottom.
const TOP: f32 = 76.0;
const BOTTOM: f32 = 148.0;
/// Width of the "up next" list.
const SIDE: f32 = 340.0;
/// How many tracks "up next" lists.
pub const UP_NEXT: usize = 5;
/// The window behind everything.
const STAGE: Color = Color {
    r: 0x09 as f32 / 255.0,
    g: 0x08 as f32 / 255.0,
    b: 0x0C as f32 / 255.0,
    a: 1.0,
};
/// Lyrics: type size, height of one row of text, room around each line, widest column.
const LYRIC: f32 = 34.0;
const LYRIC_ROW: f32 = 44.0;
const LYRIC_GAP: f32 = 18.0;
const LYRICS_WIDTH: f32 = 820.0;

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>, fs: &'a FullScreen) -> Element<'a> {
    let animations = cx.animations;
    let shown = fs.shown(animations);
    let controls = fs.controls(animations);
    let stage = Pal::new(true, cx.pal.accent);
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

    let main = match fs.view {
        FsView::Cover => cover_view(app, &info, shown, interactive),
        FsView::Lyrics => lyrics_view(app, &info, shown, interactive),
    };
    let main = container(main)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top: TOP + rise,
            right: if fs.up_next {
                SIDE + space::XXL
            } else {
                space::XXXL
            },
            bottom: BOTTOM - rise,
            left: space::XXXL,
        });

    let mut layers = vec![backdrop(fs, shown, animations), main.into()];
    if interactive {
        let middle: Element<'a> = if fs.up_next {
            row![
                gap().width(Length::Fill),
                container(up_next(app, &ctl, shown * controls))
                    .width(SIDE)
                    .height(Length::Fill)
                    .padding(Padding::default().bottom(space::L)),
            ]
            .padding(Padding::default().right(space::XL))
            .into()
        } else {
            gap().into()
        };
        layers.push(
            column![
                top_bar(app, &ctl, fs),
                container(middle).height(Length::Fill),
                bottom_bar(app, &ctl, fs),
            ]
            .into(),
        );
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
    if interactive {
        area.into()
    } else {
        area.interaction(mouse::Interaction::Hidden).into()
    }
}

/// The blurred cover (or a gradient of its colour), fading from the last one, under a scrim
/// that keeps the text readable.
fn backdrop<'a>(fs: &FullScreen, shown: f32, animations: bool) -> Element<'a> {
    let fill = |color: Color| -> Element<'a> {
        container(gap())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::filled(color, 0.0))
            .into()
    };
    let mut layers = vec![fill(alpha(STAGE, shown))];
    match fs.crossfade(animations) {
        Some((previous, t)) => {
            layers.push(layer(previous, shown));
            layers.push(layer(&fs.backdrop, shown * t));
        }
        None => layers.push(layer(&fs.backdrop, shown)),
    }
    let scrim = gradient::Linear::new(Radians(std::f32::consts::PI))
        .add_stop(0.0, Color::from_rgba(0.0, 0.0, 0.0, 0.28 * shown))
        .add_stop(0.55, Color::from_rgba(0.0, 0.0, 0.0, 0.40 * shown))
        .add_stop(1.0, Color::from_rgba(0.0, 0.0, 0.0, 0.72 * shown));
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

fn layer<'a>(layer: &Layer, opacity: f32) -> Element<'a> {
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
                .add_stop(0.0, alpha(mix(color, Color::BLACK, 0.3), opacity))
                .add_stop(1.0, alpha(mix(color, STAGE, 0.88), opacity));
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

/// The cover, lifted off the backdrop by a soft shadow.
fn big_cover<'a>(cx: &Ctx<'a>, track: &Track, side: f32, shown: f32) -> Element<'a> {
    let r = (side * 0.025).clamp(6.0, 14.0);
    container(art_faded(cx, &track.album.cover, side, r, shown))
        .style(move |_| container::Style {
            background: Some(Background::Color(Color::from_rgba(
                0.0,
                0.0,
                0.0,
                0.3 * shown,
            ))),
            border: iced::border::rounded(r),
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.55 * shown),
                offset: Vector::new(0.0, 24.0),
                blur_radius: 64.0,
            },
            ..container::Style::default()
        })
        .into()
}

/// Title, ♥, artists and album. Artists and album lead to their page (which closes the player),
/// unless the controls are hidden: then nothing reacts under the hidden cursor.
fn info<'a>(
    cx: &Ctx<'a>,
    track: &'a Track,
    title_size: f32,
    centred: bool,
    interactive: bool,
) -> Element<'a> {
    let pal = cx.pal;
    let episode = is_episode(track);
    let soft = alpha(pal.text, pal.text.a * 0.78);
    let title = text(ellipsize(&track.title, if centred { 44 } else { 26 }))
        .size(title_size)
        .font(BLACK)
        .color(pal.text)
        .wrapping(text::Wrapping::None);
    let mut head = row![title].spacing(space::M).align_y(Alignment::Center);
    if !episode {
        head = head.push(heart(pal, track, cx.favourites.contains(&track.id)));
    }
    let lead = size::LEAD + 2.0;
    let page = if episode {
        Route::Podcast(track.album.id)
    } else {
        Route::Album(track.album.id)
    };
    let album_label = ellipsize(&track.album.title, 40);
    let album: Element<'a> = if interactive {
        link(pal, album_label, size::LEAD, soft, Message::Navigate(page)).into()
    } else {
        text(album_label).size(size::LEAD).color(soft).into()
    };
    let mut lines = column![head].spacing(space::XS);
    if !episode {
        let artists: Element<'a> = if interactive {
            artist_links(cx, &track.artists, lead, pal.text)
        } else {
            text(track.artist_names())
                .size(lead)
                .color(pal.text)
                .wrapping(text::Wrapping::None)
                .into()
        };
        lines = lines.push(artists);
    }
    lines = lines.push(album);
    if centred {
        lines.align_x(Alignment::Center).into()
    } else {
        lines.into()
    }
}

fn nothing<'a>(cx: &Ctx<'a>) -> Element<'a> {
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
    .center(Length::Fill)
    .into()
}

fn cover_view<'a>(app: &'a App, cx: &Ctx<'a>, shown: f32, interactive: bool) -> Element<'a> {
    let Some(track) = &app.playback.track else {
        return nothing(cx);
    };
    let cx = *cx;
    responsive(move |room: Size| {
        let side = (room.height - 150.0)
            .min(room.width * 0.9)
            .clamp(120.0, 640.0);
        container(
            column![
                big_cover(&cx, track, side, shown),
                info(&cx, track, size::H1, true, interactive),
            ]
            .spacing(space::XL + 4.0)
            .align_x(Alignment::Center),
        )
        .center(Length::Fill)
        .into()
    })
    .into()
}

fn lyrics_view<'a>(app: &'a App, cx: &Ctx<'a>, shown: f32, interactive: bool) -> Element<'a> {
    let Some(track) = &app.playback.track else {
        return nothing(cx);
    };
    let pal = cx.pal;
    let side = column![
        big_cover(cx, track, 260.0, shown),
        info(cx, track, size::H2, false, interactive),
    ]
    .spacing(space::XL)
    .width(300);
    let lyrics: Element<'a> = match app.lyrics.get(&track.id) {
        None | Some(Loadable::Loading) => container(skeleton::rows(cx, 6))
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
                    .size(size::H2 + 2.0)
                    .font(BOLD)
                    .line_height(1.5)
                    .color(pal.text),
            )
            .padding([space::XXL, space::L]),
        )
        .direction(style::slim())
        .height(Length::Fill)
        .style(style::scroll(pal))
        .into(),
        Some(Loadable::Loaded(Some(l))) => {
            let cx = *cx;
            let lines = &l.synced;
            let current = app.current_lyric_line();
            responsive(move |room: Size| synced(&cx, lines, current, room, interactive)).into()
        }
    };
    row![
        container(side).center_y(Length::Fill),
        container(lyrics)
            .width(Length::Fill)
            .height(Length::Fill)
            .max_width(LYRICS_WIDTH),
    ]
    .spacing(space::XXXL + space::L)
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
    let width = room.width.min(LYRICS_WIDTH) - 2.0 * space::S;
    let line = |i: usize, distance: usize| -> Element<'a> {
        let lyric = &lines[i];
        let strength = match distance {
            0 => 1.0,
            1 => 0.5,
            2 => 0.36,
            _ => 0.26,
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
                .color(alpha(pal.text, pal.text.a * strength)),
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
    .padding([space::M, space::XL])
    .align_y(Alignment::Center)
    .into()
}

/// Seek bar, transport, and the rest of the controls.
fn bottom_bar<'a>(app: &'a App, cx: &Ctx<'a>, fs: &FullScreen) -> Element<'a> {
    let pal = cx.pal;
    let pb = &app.playback;
    let has_track = pb.track.is_some();
    let has_lyrics = pb.track.as_ref().is_some_and(|t| t.has_lyrics);
    let toggle = |glyph, on, tip: &'static str, message| {
        icon_button_tip(cx, glyph, 20.0, on, cx.t(tip), Some(message))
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
        .center(60),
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
            pb.shuffle,
            "player.shuffle",
            Message::Player(PlayerCommand::SetShuffle(!pb.shuffle)),
        ),
        skip(Icon::SkipBack, "player.previous", PlayerCommand::Previous),
        play,
        skip(Icon::SkipForward, "player.next", PlayerCommand::Next),
        toggle(
            repeat_glyph,
            pb.repeat != RepeatMode::Off,
            repeat_tip,
            Message::CycleRepeat,
        ),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center);
    let lyrics = icon_button_tip(
        cx,
        Icon::MicVocal,
        20.0,
        fs.view == FsView::Lyrics,
        cx.t("player.lyrics"),
        has_lyrics.then_some(Message::FullScreen(FsMsg::View(match fs.view {
            FsView::Lyrics => FsView::Cover,
            FsView::Cover => FsView::Lyrics,
        }))),
    );
    let left = row![
        lyrics,
        toggle(
            Icon::ListMusic,
            fs.up_next,
            "player.queue",
            Message::FullScreen(FsMsg::ToggleUpNext),
        ),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);
    let right = row![device_picker(app, cx), volume(app, cx)]
        .spacing(space::S)
        .align_y(Alignment::Center);
    column![
        container(seek_bar(app, cx, true))
            .center_x(Length::Fill)
            .max_width(980),
        row![
            container(left).width(Length::FillPortion(1)),
            container(transport).center_x(Length::FillPortion(1)),
            container(right)
                .width(Length::FillPortion(1))
                .align_x(Alignment::End),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(space::M)
    .height(BOTTOM)
    .padding(Padding {
        top: space::M,
        right: space::XXL,
        bottom: space::XL,
        left: space::XXL,
    })
    .into()
}

/// The next tracks of the queue; a click plays one.
fn up_next<'a>(app: &'a App, cx: &Ctx<'a>, opacity: f32) -> Element<'a> {
    let pal = cx.pal;
    let mut list = column![container(
        text(cx.t("queue.next"))
            .size(size::H3)
            .font(BOLD)
            .color(pal.text)
    )
    .padding(Padding::default().bottom(space::XS))]
    .spacing(space::XS);
    let mut any = false;
    for (index, track) in app.up_next(UP_NEXT) {
        any = true;
        let entry = row![
            art_faded(cx, &track.album.cover, 44.0, 6.0, opacity),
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
    if !any {
        list = list.push(
            container(
                text(cx.t("fullscreen.end"))
                    .size(size::BODY)
                    .color(pal.muted),
            )
            .padding([space::M, space::S]),
        );
    }
    container(list)
        .width(Length::Fill)
        .padding(space::L)
        .style(style::glass(pal))
        .into()
}
