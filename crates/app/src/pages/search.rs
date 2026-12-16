//! Search: results as you type, with a tab per type.
use crate::app::{App, Ctx, Element, Loadable, Message, TrackSource};
use crate::pages::{inset, notice, padded, page_title};
use crate::ui::style;
use crate::ui::theme::{radius, size, space, BLACK, BOLD};
use crate::ui::widgets::carousel::{grid, section};
use crate::ui::widgets::cover::{art, item_card, labels, target};
use crate::ui::widgets::icons::{icon, Icon};
use crate::ui::widgets::skeleton;
use crate::ui::widgets::track_row::{track_list, track_row, RowOptions};
use dz_core::{Item, SearchResults};
use iced::widget::{button, column, container, row, text, Column};
use iced::{Alignment, Color, Length};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchTab {
    #[default]
    All,
    Tracks,
    Albums,
    Artists,
    Playlists,
    Podcasts,
}

impl SearchTab {
    pub const ALL: [SearchTab; 6] = [
        SearchTab::All,
        SearchTab::Tracks,
        SearchTab::Albums,
        SearchTab::Artists,
        SearchTab::Playlists,
        SearchTab::Podcasts,
    ];

    fn label(self, cx: &Ctx<'_>) -> &'static str {
        match self {
            SearchTab::All => cx.t("search.all"),
            SearchTab::Tracks => cx.t("search.tracks"),
            SearchTab::Albums => cx.t("search.albums"),
            SearchTab::Artists => cx.t("search.artists"),
            SearchTab::Playlists => cx.t("search.playlists"),
            SearchTab::Podcasts => cx.t("search.podcasts"),
        }
    }
}

/// Genre tiles shown before typing; a click searches the genre.
const BROWSE: &[(&str, u32)] = &[
    ("Pop", 0xE13300),
    ("Rap", 0x8D67AB),
    ("Rock", 0x1E3264),
    ("Électro", 0x148A08),
    ("Jazz", 0xBC5900),
    ("Soul", 0xE8115B),
    ("Chill", 0x477D95),
    ("Classique", 0x7D4B32),
];

fn browse<'a>(cx: &Ctx<'a>) -> Element<'a> {
    let tiles = BROWSE
        .iter()
        .map(|(name, rgb)| {
            let color = Color::from_rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, *rgb as u8);
            button(
                container(text(*name).size(size::H3).font(BLACK).color(Color::WHITE))
                    .width(200)
                    .height(110)
                    .padding(space::L),
            )
            .padding(0)
            .style(move |_, status| iced::widget::button::Style {
                background: Some(iced::Background::Color(match status {
                    iced::widget::button::Status::Hovered => {
                        crate::ui::theme::mix(color, Color::WHITE, 0.1)
                    }
                    _ => color,
                })),
                text_color: Color::WHITE,
                border: iced::border::rounded(radius::L),
                ..iced::widget::button::Style::default()
            })
            .on_press(Message::SearchInput((*name).to_owned()))
            .into()
        })
        .collect::<Vec<_>>();
    column![
        text(cx.t("search.browse")).size(size::H2).font(BOLD),
        row(tiles)
            .spacing(space::M)
            .wrap()
            .vertical_spacing(space::M),
    ]
    .spacing(space::L)
    .into()
}

fn tabs<'a>(cx: &Ctx<'a>, current: SearchTab) -> Element<'a> {
    row(SearchTab::ALL.iter().map(|tab| {
        button(text(tab.label(cx)).size(size::SMALL + 0.5))
            .padding([space::XS + 2.0, space::M + 2.0])
            .style(style::chip(cx.pal, *tab == current))
            .on_press(Message::SearchTab(*tab))
            .into()
    }))
    .spacing(space::S)
    .into()
}

fn top_result<'a>(cx: &Ctx<'a>, item: &Item) -> Element<'a> {
    let (title, subtitle) = labels(cx, item);
    let picture = crate::app::item_picture(item);
    let t = target(item);
    let round = t.round;
    let kind = match item {
        Item::Artist(_) => cx.t("kind.artist"),
        Item::Album(_) => cx.t("kind.album"),
        Item::Track(_) => cx.t("kind.track"),
        Item::Playlist(_) => cx.t("kind.playlist"),
        _ => cx.t("kind.podcast"),
    };
    button(
        column![
            art(cx, picture, 104.0, if round { 52.0 } else { radius::M }),
            text(title).size(size::H1).font(BLACK),
            row![
                (subtitle != kind).then(|| text(subtitle).size(size::BODY).color(cx.pal.muted)),
                container(text(kind).size(size::SMALL).font(BOLD))
                    .padding([2.0, 10.0])
                    .style(style::filled(cx.pal.bg, radius::PILL)),
            ]
            .spacing(space::M)
            .align_y(Alignment::Center),
        ]
        .spacing(space::L),
    )
    .width(Length::Fill)
    .padding(space::XL)
    .style(style::card(cx.pal))
    .on_press_maybe(t.open)
    .into()
}

fn all<'a>(cx: &Ctx<'a>, r: &'a SearchResults) -> Element<'a> {
    let mut col = Column::new().spacing(space::XXL);
    let top: Option<Element<'a>> = r.top.as_ref().map(|item| {
        column![
            text(cx.t("search.top")).size(size::H2).font(BOLD),
            container(top_result(cx, item)).style(style::card_box(cx.pal)),
        ]
        .spacing(space::M)
        .width(Length::FillPortion(2))
        .into()
    });
    let tracks = Column::with_children(r.tracks.iter().take(4).enumerate().map(|(i, t)| {
        track_row(
            cx,
            t,
            TrackSource::Search,
            i,
            RowOptions {
                number: i + 1,
                show_album: false,
                show_cover: true,
            },
        )
    }))
    .spacing(space::XXS);
    let mut first = row![].spacing(space::XL);
    if let Some(top) = top {
        first = first.push(top);
    }
    if !r.tracks.is_empty() {
        first = first.push(
            column![
                text(cx.t("search.tracks")).size(size::H2).font(BOLD),
                tracks
            ]
            .spacing(space::M)
            .width(Length::FillPortion(3)),
        );
    }
    col = col.push(inset(first));
    let groups = [
        (
            SearchTab::Artists,
            r.artists
                .iter()
                .cloned()
                .map(Item::Artist)
                .collect::<Vec<_>>(),
        ),
        (
            SearchTab::Albums,
            r.albums.iter().cloned().map(Item::Album).collect(),
        ),
        (
            SearchTab::Playlists,
            r.playlists.iter().cloned().map(Item::Playlist).collect(),
        ),
        (
            SearchTab::Podcasts,
            r.podcasts.iter().cloned().map(Item::Podcast).collect(),
        ),
    ];
    for (tab, items) in groups {
        if !items.is_empty() {
            col = col.push(section(
                cx,
                tab.label(cx).to_owned(),
                None,
                items.iter().map(|i| item_card(cx, i)).collect(),
                Some(Message::SearchTab(tab)),
            ));
        }
    }
    col.into()
}

fn results<'a>(app: &'a App, cx: &Ctx<'a>, r: &'a SearchResults) -> Element<'a> {
    let nothing = r.tracks.is_empty()
        && r.albums.is_empty()
        && r.artists.is_empty()
        && r.playlists.is_empty()
        && r.podcasts.is_empty();
    if nothing {
        return notice(
            cx,
            Icon::SearchX,
            cx.t("search.no_results_title"),
            cx.i18n
                .tf("search.no_results", &[("query", &app.search.query)]),
        );
    }
    let cards = |items: Vec<Item>| -> Element<'a> {
        if items.is_empty() {
            notice(
                cx,
                Icon::SearchX,
                cx.t("search.no_results_title"),
                String::new(),
            )
        } else {
            grid(items.iter().map(|i| item_card(cx, i)).collect())
        }
    };
    match app.search.tab {
        SearchTab::All => all(cx, r),
        SearchTab::Tracks => track_list(cx, &r.tracks, TrackSource::Search, true, true),
        SearchTab::Albums => cards(r.albums.iter().cloned().map(Item::Album).collect()),
        SearchTab::Artists => cards(r.artists.iter().cloned().map(Item::Artist).collect()),
        SearchTab::Playlists => cards(r.playlists.iter().cloned().map(Item::Playlist).collect()),
        SearchTab::Podcasts => cards(r.podcasts.iter().cloned().map(Item::Podcast).collect()),
    }
}

pub fn view<'a>(app: &'a App, cx: &Ctx<'a>) -> Element<'a> {
    let body: Element<'a> = match &app.search.results {
        None => column![
            page_title(cx.t("nav.search")),
            row![
                icon(Icon::Keyboard, 16.0).color(cx.pal.faint),
                text(cx.t("search.hint"))
                    .size(size::BODY)
                    .color(cx.pal.muted),
            ]
            .spacing(space::S)
            .align_y(Alignment::Center),
            browse(cx),
        ]
        .spacing(space::XL)
        .into(),
        Some(Loadable::Loading) => column![inset(tabs(cx, app.search.tab)), skeleton::rows(cx, 6)]
            .spacing(space::XL)
            .into(),
        Some(Loadable::Failed(e)) => notice(cx, Icon::CircleAlert, cx.t("error.title"), e.clone()),
        Some(Loadable::Loaded(r)) => column![inset(tabs(cx, app.search.tab)), results(app, cx, r)]
            .spacing(space::XL)
            .into(),
    };
    padded(body)
}
