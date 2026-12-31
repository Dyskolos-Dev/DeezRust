//! The queue put in another order with the mouse, in its panel and in the full-screen player.
use super::*;
use iced::{mouse, Point, Rectangle};

fn english() -> Settings {
    Settings {
        language: Language::English,
        ..Settings::default()
    }
}

/// The queue panel open, on a queue of `count` tracks of which the second plays.
async fn with_panel(count: usize) -> App {
    let mut app = logged_in(english()).await;
    let tracks = numbered(count);
    let play = PlayerCommand::Play {
        tracks,
        start: 1,
        mix: None,
    };
    send(&mut app, Message::Player(play)).await;
    sync(&mut app).await;
    send(&mut app, Message::TogglePanel(Panel::Queue)).await;
    app
}

/// Tracks whose titles are found nowhere else on the window.
fn numbered(count: usize) -> Vec<Track> {
    (0..count)
        .map(|i| Track {
            duration_secs: 200,
            readable: true,
            ..titled(900 + i as Id, &format!("Queued {i}"))
        })
        .collect()
}

fn order(app: &App) -> Vec<Id> {
    app.playback.queue.iter().map(|t| t.id - 900).collect()
}

fn frame() -> iced::Event {
    iced::Event::Window(window::Event::RedrawRequested(Instant::now()))
}

fn row(ui: &mut Simulator<'_, Message>, title: &str) -> Rectangle {
    ui.find(title).expect(title).visible_bounds().expect(title)
}

fn go(ui: &mut Simulator<'_, Message>, position: Point) {
    ui.point_at(position);
    ui.simulate([
        iced::Event::Mouse(mouse::Event::CursorMoved { position }),
        frame(),
    ]);
}

fn button(ui: &mut Simulator<'_, Message>, down: bool) {
    let [press, release] = press(mouse::Button::Left);
    ui.simulate([if down { press } else { release }]);
}

/// The queue commands and plays sent, without what the mouse and the pictures bring.
fn sent(ui: Simulator<'_, Message>) -> Vec<Message> {
    ui.into_messages()
        .filter(|m| matches!(m, Message::Player(_) | Message::PlayFrom(..)))
        .collect()
}

/// Drags the row `from` to `dy` pixels below (above) the middle of the row `onto`.
fn drag(app: &App, from: &str, onto: &str, dy: f32) -> Vec<Message> {
    let mut ui = simulate(app);
    let (start, end) = (row(&mut ui, from).center(), row(&mut ui, onto).center());
    go(&mut ui, start);
    button(&mut ui, true);
    go(&mut ui, start + iced::Vector::new(3.0, 8.0));
    go(&mut ui, Point::new(start.x, end.y + dy));
    button(&mut ui, false);
    sent(ui)
}

#[tokio::test]
async fn rows_are_dragged_to_their_new_place() {
    let mut app = with_panel(7).await;
    for (from, onto, dy, expected) in [
        ("Queued 2", "Queued 5", 20.0, Some((2, 5))),
        ("Queued 6", "Queued 3", -20.0, Some((6, 3))),
        // Over the track playing: right after it.
        ("Queued 6", "Queued 1", 0.0, Some((6, 2))),
        // Hardly out of its place: nothing.
        ("Queued 3", "Queued 3", 20.0, None),
    ] {
        let messages = drag(&app, from, onto, dy);
        match expected {
            Some(wanted) => assert!(
                matches!(&messages[..], [Message::Player(PlayerCommand::MoveInQueue { from, to })]
                    if (*from, *to) == wanted),
                "{from} onto {onto}: {messages:?}"
            ),
            None => assert!(messages.is_empty(), "{messages:?}"),
        }
    }
    for message in drag(&app, "Queued 2", "Queued 5", 20.0) {
        send(&mut app, message).await;
    }
    sync(&mut app).await;
    assert_eq!(order(&app), [0, 1, 3, 4, 5, 2, 6]);
    assert_eq!(app.playback.index, Some(1));
}

#[tokio::test]
async fn a_click_that_trembles_plays_and_a_drag_does_not() {
    let app = with_panel(7).await;
    let mut ui = simulate(&app);
    let at = row(&mut ui, "Queued 4").center();
    go(&mut ui, at);
    button(&mut ui, true);
    go(&mut ui, at + iced::Vector::new(2.0, 3.0));
    go(&mut ui, at + iced::Vector::new(-1.0, -2.0));
    button(&mut ui, false);
    let messages = sent(ui);
    assert!(
        matches!(&messages[..], [Message::PlayFrom(TrackSource::Queue, 4)]),
        "{messages:?}"
    );

    // Dragged away and back: no click, no move. The next click is one again.
    let mut ui = simulate(&app);
    go(&mut ui, at);
    button(&mut ui, true);
    go(&mut ui, at + iced::Vector::new(0.0, 90.0));
    go(&mut ui, at);
    button(&mut ui, false);
    go(&mut ui, at + iced::Vector::new(0.0, 1.0));
    button(&mut ui, false);
    assert!(sent(ui).is_empty());

    // Escape gives up, and closes nothing else; so does dropping far beside the panel.
    let mut ui = simulate(&app);
    go(&mut ui, at);
    button(&mut ui, true);
    go(&mut ui, at + iced::Vector::new(0.0, 90.0));
    let escape = keyboard::Key::Named(keyboard::key::Named::Escape);
    let status = ui.simulate([iced_test::simulator::press_key(escape, None)]);
    assert_eq!(status, [iced::event::Status::Captured]);
    button(&mut ui, false);
    go(&mut ui, at);
    button(&mut ui, true);
    go(&mut ui, at + iced::Vector::new(-600.0, 90.0));
    button(&mut ui, false);
    assert!(sent(ui).is_empty());
}

#[tokio::test]
async fn a_row_plays_next_or_goes_without_dragging() {
    let mut app = with_panel(6).await;
    // The buttons, at the end of the row under the mouse: remove, then play next before it.
    let press_at = |app: &App, title: &str, from_right: f32| {
        let mut ui = simulate(app);
        let y = row(&mut ui, title).center_y();
        let right = main_window_settings().size.width - 2.0 * theme::space::S;
        go(&mut ui, Point::new(right - from_right, y));
        button(&mut ui, true);
        button(&mut ui, false);
        sent(ui)
    };
    for message in press_at(&app, "Queued 4", 45.0) {
        send(&mut app, message).await;
    }
    sync(&mut app).await;
    assert_eq!(order(&app), [0, 1, 4, 2, 3, 5], "moved, not copied");
    for message in press_at(&app, "Queued 3", 15.0) {
        send(&mut app, message).await;
    }
    sync(&mut app).await;
    assert_eq!(order(&app), [0, 1, 4, 2, 5]);
    // The next one has no "play next": a click there plays it, as on the rest of the row.
    let messages = press_at(&app, "Queued 4", 45.0);
    assert!(
        matches!(&messages[..], [Message::PlayFrom(TrackSource::Queue, 2)]),
        "{messages:?}"
    );

    let mut ui = simulate(&app);
    ui.click("Clear").unwrap();
    for message in sent(ui) {
        send(&mut app, message).await;
    }
    sync(&mut app).await;
    assert_eq!(order(&app), [0, 1]);
    assert_eq!(app.playback.index, Some(1));
    assert!(app.playback.playing);
    let mut ui = simulate(&app);
    assert!(ui.find("Clear").is_err(), "nothing left to clear");
}

#[tokio::test]
async fn the_list_scrolls_under_a_row_held_at_its_edge() {
    let app = with_panel(60).await;
    let mut ui = simulate(&app);
    let start = row(&mut ui, "Queued 3").center();
    go(&mut ui, start);
    button(&mut ui, true);
    // Below the list: as if at its very bottom.
    let bottom = Point::new(start.x, main_window_settings().size.height - 4.0);
    go(&mut ui, bottom);
    let begun = Instant::now();
    for i in 0..400 {
        let now = begun + Duration::from_millis(16 * i);
        ui.simulate([iced::Event::Window(window::Event::RedrawRequested(now))]);
    }
    button(&mut ui, false);
    let messages = sent(ui);
    assert!(
        matches!(
            &messages[..],
            [Message::Player(PlayerCommand::MoveInQueue {
                from: 3,
                to: 59
            })]
        ),
        "{messages:?}"
    );
}

#[tokio::test]
async fn the_full_screen_player_edits_the_queue_too() {
    let mut app = with_panel(7).await;
    send(&mut app, Message::FullScreen(FsMsg::Open(false))).await;
    let opened = app.full_screen.as_ref().unwrap().opened;
    send(&mut app, Message::Tick(opened + Duration::from_secs(1))).await;
    show_up_next(&mut app, true).await;
    let messages = drag(&app, "Queued 2", "Queued 5", 20.0);
    assert!(
        matches!(
            &messages[..],
            [Message::Player(PlayerCommand::MoveInQueue {
                from: 2,
                to: 5
            })]
        ),
        "{messages:?}"
    );
    let mut ui = simulate(&app);
    ui.click("Clear").unwrap();
    let messages = sent(ui);
    assert!(matches!(
        &messages[..],
        [Message::Player(PlayerCommand::ClearUpcoming)]
    ));
}

/// The track held starts, or goes, while the mouse holds it: the drag ends there. Tracks added
/// at the end change nothing to it.
#[tokio::test]
async fn a_drag_ends_when_its_track_goes() {
    for (change, survives) in [
        (PlayerCommand::Enqueue(numbered(1)), true),
        (PlayerCommand::Next, true),
        (PlayerCommand::JumpTo(4), false),
        (PlayerCommand::RemoveFromQueue(4), false),
        (PlayerCommand::ClearUpcoming, false),
    ] {
        let mut app = with_panel(7).await;
        let size = main_window_settings().size;
        let mut renderer = <iced::Renderer as Headless>::new(theme::FONT, 16.into(), None)
            .await
            .unwrap();
        let (start, end) = {
            let mut ui = simulate(&app);
            let end = row(&mut ui, "Queued 6");
            let end = Point::new(end.center_x(), end.y + end.height + 14.0);
            (row(&mut ui, "Queued 4").center(), end)
        };
        let mut act = |app: &App, cache, position, event| {
            let window = app.main_window.unwrap();
            let mut ui = UserInterface::build(app.view(window), size, cache, &mut renderer);
            let mut messages = Vec::new();
            let _ = ui.update(
                &[iced::Event::Mouse(event)],
                mouse::Cursor::Available(position),
                &mut renderer,
                &mut iced::advanced::clipboard::Null,
                &mut messages,
            );
            (ui.into_cache(), messages)
        };
        let [down, up] = [
            mouse::Event::ButtonPressed(mouse::Button::Left),
            mouse::Event::ButtonReleased(mouse::Button::Left),
        ];
        let cache = user_interface::Cache::default();
        let (cache, _) = act(&app, cache, start, down);
        let (cache, _) = act(
            &app,
            cache,
            end,
            mouse::Event::CursorMoved { position: end },
        );
        send(&mut app, Message::Player(change.clone())).await;
        sync(&mut app).await;
        let (_, messages) = act(&app, cache, end, up);
        let moved = messages.iter().any(|m| {
            matches!(
                m,
                Message::Player(PlayerCommand::MoveInQueue { from: 4, .. })
            )
        });
        assert_eq!(moved, survives, "{change:?}: {messages:?}");
    }
}

/// The list changes between the press and the release: what comes under the mouse is not played.
#[tokio::test]
async fn a_click_is_not_for_the_track_that_took_the_place() {
    for (change, plays) in [
        (PlayerCommand::Enqueue(numbered(1)), true),
        (PlayerCommand::Next, false),
        (PlayerCommand::RemoveFromQueue(2), false),
        (PlayerCommand::RemoveFromQueue(4), false),
        (PlayerCommand::MoveInQueue { from: 6, to: 2 }, false),
    ] {
        let mut app = with_panel(8).await;
        let size = main_window_settings().size;
        let mut renderer = <iced::Renderer as Headless>::new(theme::FONT, 16.into(), None)
            .await
            .unwrap();
        let at = row(&mut simulate(&app), "Queued 4").center();
        let mut act = |app: &App, cache, event| {
            let window = app.main_window.unwrap();
            let mut ui = UserInterface::build(app.view(window), size, cache, &mut renderer);
            let mut messages = Vec::new();
            let _ = ui.update(
                &[iced::Event::Mouse(event)],
                mouse::Cursor::Available(at),
                &mut renderer,
                &mut iced::advanced::clipboard::Null,
                &mut messages,
            );
            (ui.into_cache(), messages)
        };
        let [down, up] = [
            mouse::Event::ButtonPressed(mouse::Button::Left),
            mouse::Event::ButtonReleased(mouse::Button::Left),
        ];
        let (cache, _) = act(&app, user_interface::Cache::default(), down);
        send(&mut app, Message::Player(change.clone())).await;
        sync(&mut app).await;
        let (cache, messages) = act(&app, cache, up);
        let played = |messages: &[Message]| {
            let play = |m: &Message| matches!(m, Message::PlayFrom(..));
            messages.iter().any(play)
        };
        assert_eq!(played(&messages), plays, "{change:?}: {messages:?}");
        // The next click is a click.
        let (cache, _) = act(&app, cache, down);
        assert!(played(&act(&app, cache, up).1), "{change:?}");
    }
}
