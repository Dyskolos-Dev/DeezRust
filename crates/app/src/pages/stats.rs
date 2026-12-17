//! « Mes stats »: what was listened to over a period, from the stats kept on this computer
//! ([`crate::stats`]).
use crate::app::{App, Collection, Ctx, Element, Loadable, Message, TrackSource};
use crate::pages::{inset, notice, padded, page_title};
use crate::route::Route;
use crate::stats::chart::{duration, BarData, Bars, Heatmap};
use crate::stats::{civil_from_days, weekday, Bucket, Period, Report, StatsMsg};
use crate::ui::style;
use crate::ui::theme::{size, space, BLACK, BOLD, SEMIBOLD};
use crate::ui::widgets::buttons::link;
use crate::ui::widgets::carousel::section;
use crate::ui::widgets::controls::segmented;
use crate::ui::widgets::cover::{card, CardTarget};
use crate::ui::widgets::icons::{icon, Icon};
use crate::ui::widgets::skeleton;
use crate::ui::widgets::track_row::{track_row, RowOptions};
use iced::widget::{canvas, column, container, row, space as gap, text, Column};
use iced::{Alignment, Length};

const WEEKDAYS: [&str; 7] = [
    "stats.day.mon",
    "stats.day.tue",
    "stats.day.wed",
    "stats.day.thu",
    "stats.day.fri",
    "stats.day.sat",
    "stats.day.sun",
];

const MONTHS: [&str; 12] = [
    "stats.month.jan",
    "stats.month.feb",
    "stats.month.mar",
    "stats.month.apr",
    "stats.month.may",
    "stats.month.jun",
    "stats.month.jul",
    "stats.month.aug",
    "stats.month.sep",
    "stats.month.oct",
    "stats.month.nov",
    "stats.month.dec",
];

fn period_label(cx: &Ctx<'_>, period: Period) -> &'static str {
    match period {
        Period::Week => cx.t("stats.period.week"),
        Period::Month => cx.t("stats.period.month"),
        Period::Year => cx.t("stats.period.year"),
        Period::All => cx.t("stats.period.all"),
    }
}

fn send(msg: StatsMsg) -> Message {
    Message::Stats(msg)
}

/// "lun. 14 déc." / "Mon Dec 14".
fn date(cx: &Ctx<'_>, day: i64) -> String {
    let (_, month, d) = civil_from_days(day);
    cx.i18n.tf(
        "stats.date",
        &[
            ("weekday", cx.t(WEEKDAYS[weekday(day)])),
            ("day", &d.to_string()),
            ("month", cx.t(MONTHS[month as usize - 1])),
        ],
    )
}

/// 12 345, spaced the way the language does.
fn number(cx: &Ctx<'_>, n: u64) -> String {
    let digits = n.to_string();
    let sep = cx.t("stats.thousands");
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push_str(sep);
        }
        out.push(c);
    }
    out
}

fn plays(cx: &Ctx<'_>, n: u64) -> String {
    cx.i18n.count(n as usize, "stats.plays_one", "stats.plays")
}

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let periods = Period::ALL
        .iter()
        .map(|p| (*p, period_label(cx, *p).to_owned()))
        .collect();
    let head = row![
        column![
            page_title(cx.t("nav.stats")),
            text(cx.t("stats.subtitle"))
                .size(size::BODY)
                .color(cx.pal.muted),
        ]
        .spacing(space::XS)
        .width(Length::Fill),
        segmented(cx, periods, app.stats.period, |p| send(StatsMsg::Period(p))),
    ]
    .spacing(space::XL)
    .align_y(Alignment::Center);

    let recording = app.settings.privacy.record_stats;
    let body = match &app.stats.report {
        Loadable::Loading => column![skeleton::cards(cx, 4), skeleton::rows(cx, 6)]
            .spacing(space::XXL)
            .into(),
        Loadable::Failed(error) => {
            notice(cx, Icon::CircleAlert, cx.t("error.title"), error.clone())
        }
        Loadable::Loaded(report) if report.plays == 0 => empty(cx, report, recording),
        Loadable::Loaded(report) => filled(cx, report),
    };

    let manage = row![
        icon(Icon::ShieldCheck, 14.0).color(cx.pal.faint),
        text(if recording {
            cx.t("stats.private")
        } else {
            cx.t("stats.off")
        })
        .size(size::SMALL + 0.5)
        .color(cx.pal.muted),
        link(
            cx.pal,
            cx.t("stats.manage"),
            size::SMALL + 0.5,
            cx.pal.accent_text,
            send(StatsMsg::OpenSettings),
        ),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);

    padded(
        column![inset(head), body, inset(manage)]
            .spacing(space::XL)
            .padding(iced::Padding::default().bottom(space::XL)),
    )
}

/// Nothing yet, or nothing in this period.
fn empty<'a>(cx: &Ctx<'a>, report: &Report, recording: bool) -> Element<'a> {
    let (title, body) = match (report.ever, recording) {
        (true, _) => (cx.t("stats.empty_period"), cx.t("stats.empty_period_body")),
        (false, true) => (cx.t("stats.empty"), cx.t("stats.empty_body")),
        (false, false) => (cx.t("stats.empty"), cx.t("stats.empty_off")),
    };
    notice(cx, Icon::ChartColumn, title, body.to_owned())
}

/// A big number on a card, what it counts under it, and a detail.
fn tile<'a>(
    cx: &Ctx<'a>,
    glyph: Icon,
    value: String,
    label: &'a str,
    detail: String,
) -> Element<'a> {
    container(
        column![
            container(icon(glyph, 18.0).color(cx.pal.accent))
                .center(36)
                .style(style::filled(
                    crate::ui::theme::alpha(cx.pal.accent, 0.14),
                    18.0
                )),
            column![
                text(value)
                    .size(size::H1 - 4.0)
                    .font(BLACK)
                    .wrapping(text::Wrapping::None),
                text(label).size(size::BODY).font(SEMIBOLD),
                text(detail)
                    .size(size::SMALL)
                    .color(cx.pal.muted)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(space::XXS),
        ]
        .spacing(space::M),
    )
    .padding(space::L + 4.0)
    .width(Length::Fill)
    .clip(true)
    .style(style::card_box(cx.pal))
    .into()
}

fn heroes<'a>(cx: &Ctx<'a>, r: &Report) -> Element<'a> {
    let (day_value, day_detail) = match r.busiest_day {
        Some((day, seconds)) => {
            let (_, month, d) = civil_from_days(day);
            (
                format!("{d} {}", cx.t(MONTHS[month as usize - 1])),
                format!("{} · {}", cx.t(WEEKDAYS[weekday(day)]), duration(seconds)),
            )
        }
        None => ("—".to_owned(), String::new()),
    };
    let skips = cx
        .i18n
        .count(r.skips as usize, "stats.skips_one", "stats.skips");
    row![
        tile(
            cx,
            Icon::Clock3,
            number(cx, r.seconds / 60),
            cx.t("stats.minutes"),
            plays(cx, r.plays),
        ),
        tile(
            cx,
            Icon::Music,
            number(cx, r.tracks),
            cx.t("stats.tracks"),
            skips,
        ),
        tile(
            cx,
            Icon::MicVocal,
            number(cx, r.artists),
            cx.t("stats.artists"),
            String::new(),
        ),
        tile(
            cx,
            Icon::CalendarDays,
            day_value,
            cx.t("stats.busiest_day"),
            day_detail
        ),
    ]
    .spacing(space::M)
    .into()
}

/// A card with a title (and something on its right) over `content`.
fn panel<'a>(
    cx: &Ctx<'a>,
    title: &'a str,
    aside: String,
    content: impl Into<Element<'a>>,
) -> Element<'a> {
    container(
        column![
            row![
                text(title).size(size::H3).font(BOLD),
                gap().width(Length::Fill),
                text(aside).size(size::SMALL + 0.5).color(cx.pal.muted),
            ]
            .align_y(Alignment::Center),
            content.into(),
        ]
        .spacing(space::S),
    )
    .padding([space::L + 4.0, space::XL])
    .width(Length::Fill)
    .style(style::card_box(cx.pal))
    .into()
}

fn chart<'a>(cx: &Ctx<'a>, r: &Report) -> Element<'a> {
    let many_months = r.chart.len() > 12;
    let bars = r
        .chart
        .iter()
        .map(|bar| {
            let (label, when) = match bar.bucket {
                Bucket::Day(day) => {
                    let label = if r.period == Period::Week {
                        cx.t(WEEKDAYS[weekday(day)]).to_owned()
                    } else {
                        civil_from_days(day).2.to_string()
                    };
                    (Some(label), date(cx, day))
                }
                Bucket::Month { year, month } => {
                    let name = cx.t(MONTHS[month as usize - 1]);
                    let label = match month {
                        1 if many_months => Some(year.to_string()),
                        _ if many_months && month % 3 != 1 => None,
                        _ => Some(name.to_owned()),
                    };
                    (label, format!("{name} {year}"))
                }
            };
            BarData {
                seconds: bar.seconds,
                label,
                tip: format!("{when} · {}", duration(bar.seconds)),
            }
        })
        .collect();
    let per = if r.period.daily() {
        cx.t("stats.per_day")
    } else {
        cx.t("stats.per_month")
    };
    panel(
        cx,
        cx.t("stats.listening_time"),
        format!(
            "{} · {} {per}",
            cx.i18n
                .tf("stats.in_total", &[("time", &duration(r.seconds))]),
            duration(r.seconds / r.chart.len().max(1) as u64),
        ),
        canvas(Bars { bars, pal: cx.pal })
            .width(Length::Fill)
            .height(250),
    )
}

fn heatmap<'a>(cx: &Ctx<'a>, r: &Report) -> Element<'a> {
    let days = WEEKDAYS.map(|key| cx.t(key).to_owned());
    panel(
        cx,
        cx.t("stats.hours"),
        cx.t("stats.hours_hint").to_owned(),
        canvas(Heatmap {
            hours: r.hours,
            days,
            pal: cx.pal,
        })
        .width(Length::Fill)
        .height(260),
    )
}

fn top_artists<'a>(cx: &Ctx<'a>, r: &'a Report) -> Element<'a> {
    let cards = r
        .top_artists
        .iter()
        .map(|top| {
            let a = &top.artist;
            let known = a.id != 0;
            card(
                cx,
                &a.picture,
                a.name.clone(),
                plays(cx, top.plays),
                CardTarget {
                    open: known.then_some(Message::Navigate(Route::Artist(a.id))),
                    play: known.then_some(Message::PlayCollection(Collection::Artist(a.id), false)),
                    round: true,
                },
            )
        })
        .collect();
    section(cx, cx.t("stats.top_artists").to_owned(), None, cards, None)
}

fn top_albums<'a>(cx: &Ctx<'a>, r: &'a Report) -> Element<'a> {
    let cards = r
        .top_albums
        .iter()
        .map(|top| {
            let a = &top.album;
            card(
                cx,
                &a.cover,
                a.title.clone(),
                format!("{} · {}", top.artist, plays(cx, top.plays)),
                CardTarget {
                    open: Some(Message::Navigate(Route::Album(a.id))),
                    play: Some(Message::PlayCollection(Collection::Album(a.id), false)),
                    round: false,
                },
            )
        })
        .collect();
    section(cx, cx.t("stats.top_albums").to_owned(), None, cards, None)
}

fn top_tracks<'a>(cx: &Ctx<'a>, r: &'a Report) -> Element<'a> {
    let rows = r
        .top_tracks
        .iter()
        .zip(&r.track_plays)
        .enumerate()
        .map(|(i, (track, n))| {
            row![
                container(track_row(
                    cx,
                    track,
                    TrackSource::Stats,
                    i,
                    RowOptions {
                        number: i + 1,
                        show_album: true,
                        show_cover: true,
                    },
                ))
                .width(Length::Fill),
                container(
                    text(plays(cx, *n))
                        .size(size::SMALL + 0.5)
                        .color(cx.pal.muted)
                        .wrapping(text::Wrapping::None)
                )
                .width(96)
                .align_x(Alignment::End),
            ]
            .spacing(space::S)
            .align_y(Alignment::Center)
            .into()
        });
    column![
        inset(text(cx.t("stats.top_tracks")).size(size::H2).font(BOLD)),
        Column::with_children(rows).spacing(space::XXS),
    ]
    .spacing(space::M)
    .into()
}

fn filled<'a>(cx: &Ctx<'a>, r: &'a Report) -> Element<'a> {
    column![
        inset(heroes(cx, r)),
        inset(chart(cx, r)),
        top_artists(cx, r),
        top_tracks(cx, r),
        top_albums(cx, r),
        inset(heatmap(cx, r)),
    ]
    .spacing(space::XXL)
    .into()
}
