//! The two drawings of the « Mes stats » page, on an iced canvas: the listening time as bars
//! (per day or per month) and the hours of the week as a heatmap. Hovering a bar or a cell
//! tells its value.
use crate::app::Message;
use crate::ui::theme::{alpha, Pal, FONT, SEMIBOLD};
use iced::alignment::Vertical;
use iced::mouse::{self, Cursor};
use iced::widget::canvas::{self, Action, Event, Frame, Geometry, Path, Program, Stroke};
use iced::widget::text::Alignment as TextAlign;
use iced::{border, Color, Pixels, Point, Rectangle, Renderer, Size, Theme};

/// "42 min", "3 h 05", "0 min".
pub fn duration(seconds: u64) -> String {
    let minutes = seconds / 60;
    if minutes < 60 {
        format!("{minutes} min")
    } else if minutes.is_multiple_of(60) {
        format!("{} h", minutes / 60)
    } else {
        format!("{} h {:02}", minutes / 60, minutes % 60)
    }
}

/// One bar of [`Bars`].
#[derive(Debug, Clone)]
pub struct BarData {
    pub seconds: u64,
    /// Under the bar; `None` leaves it out (too many bars to name them all).
    pub label: Option<String>,
    /// Over the bar while hovered.
    pub tip: String,
}

/// What is under the mouse.
#[derive(Debug, Default)]
pub struct Hover {
    index: Option<usize>,
}

/// The listening-time chart.
pub struct Bars {
    pub bars: Vec<BarData>,
    pub pal: Pal,
}

/// Room for the axis labels and the tip.
const LEFT: f32 = 52.0;
const BOTTOM: f32 = 26.0;
const TOP: f32 = 34.0;
const LABEL: f32 = 11.0;

/// A round step for the value axis: about three lines up to `max` minutes.
fn step_minutes(max_minutes: f32) -> f32 {
    const STEPS: [f32; 12] = [
        1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1200.0, 3000.0,
    ];
    let wanted = max_minutes / 3.0;
    STEPS
        .into_iter()
        .find(|s| *s >= wanted)
        .unwrap_or_else(|| (wanted / 3000.0).ceil() * 3000.0)
}

fn label(content: String, position: Point, color: Color, align: TextAlign) -> canvas::Text {
    canvas::Text {
        content,
        position,
        color,
        size: Pixels(LABEL),
        font: FONT,
        align_x: align,
        align_y: Vertical::Center,
        ..canvas::Text::default()
    }
}

/// A small rounded box with `tip` in it, above `anchor`, kept inside `width`.
fn tip(frame: &mut Frame, pal: Pal, tip: &str, anchor: Point, width: f32) {
    let text_width = tip.chars().count() as f32 * 6.6;
    let size = Size::new(text_width + 20.0, 24.0);
    let x = (anchor.x - size.width / 2.0).clamp(0.0, (width - size.width).max(0.0));
    let y = (anchor.y - size.height - 6.0).max(0.0);
    let path = Path::rounded_rectangle(Point::new(x, y), size, border::Radius::from(6.0));
    frame.fill(&path, pal.elevated);
    frame.stroke(
        &path,
        Stroke::default().with_color(pal.border).with_width(1.0),
    );
    frame.fill_text(canvas::Text {
        font: SEMIBOLD,
        ..label(
            tip.to_owned(),
            Point::new(x + size.width / 2.0, y + size.height / 2.0),
            pal.text,
            TextAlign::Center,
        )
    });
}

impl Bars {
    /// The plot area within `size`.
    fn plot(size: Size) -> Rectangle {
        Rectangle {
            x: LEFT,
            y: TOP,
            width: (size.width - LEFT).max(1.0),
            height: (size.height - TOP - BOTTOM).max(1.0),
        }
    }

    fn slot(&self, plot: Rectangle) -> f32 {
        plot.width / self.bars.len().max(1) as f32
    }

    fn bar_at(&self, point: Point, size: Size) -> Option<usize> {
        let plot = Self::plot(size);
        if point.x < plot.x || point.y > plot.y + plot.height {
            return None;
        }
        let index = ((point.x - plot.x) / self.slot(plot)) as usize;
        (index < self.bars.len()).then_some(index)
    }
}

impl Program<Message> for Bars {
    type State = Hover;

    fn update(
        &self,
        state: &mut Hover,
        event: &Event,
        bounds: Rectangle,
        cursor: Cursor,
    ) -> Option<Action<Message>> {
        let Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) = event
        else {
            return None;
        };
        let index = cursor
            .position_in(bounds)
            .and_then(|p| self.bar_at(p, bounds.size()));
        (index != state.index).then(|| {
            state.index = index;
            Action::request_redraw()
        })
    }

    fn draw(
        &self,
        state: &Hover,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: Cursor,
    ) -> Vec<Geometry> {
        let pal = self.pal;
        let mut frame = Frame::new(renderer, bounds.size());
        let plot = Self::plot(bounds.size());
        let max = self.bars.iter().map(|b| b.seconds).max().unwrap_or(0) as f32 / 60.0;
        let step = step_minutes(max.max(1.0));
        let lines = (max / step).ceil().max(1.0);
        let top = lines * step;
        let y_of = |minutes: f32| plot.y + plot.height * (1.0 - minutes / top);

        // The value axis: a line per step, labelled on the left.
        for i in 0..=(lines as usize) {
            let minutes = i as f32 * step;
            let y = y_of(minutes);
            let line = Path::line(Point::new(plot.x, y), Point::new(plot.x + plot.width, y));
            let color = if i == 0 {
                pal.border
            } else {
                alpha(pal.border, 0.5)
            };
            frame.stroke(&line, Stroke::default().with_color(color).with_width(1.0));
            frame.fill_text(label(
                duration((minutes * 60.0) as u64),
                Point::new(plot.x - 10.0, y),
                pal.faint,
                TextAlign::Right,
            ));
        }

        let slot = self.slot(plot);
        let width = (slot * 0.62).clamp(2.0, 44.0);
        let mut hovered = None;
        for (i, bar) in self.bars.iter().enumerate() {
            let center = plot.x + slot * (i as f32 + 0.5);
            let minutes = bar.seconds as f32 / 60.0;
            let height = (plot.height * minutes / top).max(if bar.seconds > 0 { 3.0 } else { 0.0 });
            let is_hovered = state.index == Some(i);
            if height > 0.0 {
                let color = match state.index {
                    Some(_) if is_hovered => pal.accent_hover,
                    Some(_) => alpha(pal.accent, 0.55),
                    None => pal.accent,
                };
                let r = (width / 2.0).min(6.0);
                let path = Path::rounded_rectangle(
                    Point::new(center - width / 2.0, plot.y + plot.height - height),
                    Size::new(width, height),
                    border::Radius::from(0.0).top(r),
                );
                frame.fill(&path, color);
            } else if is_hovered {
                let path = Path::rounded_rectangle(
                    Point::new(center - width / 2.0, plot.y + plot.height - 3.0),
                    Size::new(width, 3.0),
                    border::Radius::from(1.5),
                );
                frame.fill(&path, pal.hover);
            }
            if let Some(text) = &bar.label {
                let color = if is_hovered { pal.text } else { pal.faint };
                frame.fill_text(label(
                    text.clone(),
                    Point::new(center, plot.y + plot.height + BOTTOM / 2.0 + 2.0),
                    color,
                    TextAlign::Center,
                ));
            }
            if is_hovered {
                hovered = Some((bar, Point::new(center, plot.y + plot.height - height)));
            }
        }
        if let Some((bar, anchor)) = hovered {
            tip(&mut frame, pal, &bar.tip, anchor, bounds.width);
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Hover,
        _bounds: Rectangle,
        _cursor: Cursor,
    ) -> mouse::Interaction {
        if state.index.is_some() {
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::default()
        }
    }
}

/// The hours of the week, darker the more was listened then.
pub struct Heatmap {
    /// Seconds per weekday (Monday first) and hour.
    pub hours: [[u64; 24]; 7],
    /// Short weekday names, Monday first.
    pub days: [String; 7],
    pub pal: Pal,
}

const DAY_LABELS: f32 = 44.0;
const HOUR_LABELS: f32 = 22.0;
const GAP: f32 = 3.0;

impl Heatmap {
    /// The size of a cell (as wide as the card allows, at most square) and where the grid
    /// starts, for `size`.
    fn grid(size: Size) -> (Size, Point) {
        let width = ((size.width - DAY_LABELS) / 24.0).max(4.0);
        let height = ((size.height - HOUR_LABELS - TOP) / 7.0).clamp(4.0, width);
        (Size::new(width, height), Point::new(DAY_LABELS, TOP))
    }

    fn cell_at(point: Point, size: Size) -> Option<usize> {
        let (cell, origin) = Self::grid(size);
        let (x, y) = (point.x - origin.x, point.y - origin.y);
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let (hour, day) = ((x / cell.width) as usize, (y / cell.height) as usize);
        (hour < 24 && day < 7).then_some(day * 24 + hour)
    }
}

impl Program<Message> for Heatmap {
    type State = Hover;

    fn update(
        &self,
        state: &mut Hover,
        event: &Event,
        bounds: Rectangle,
        cursor: Cursor,
    ) -> Option<Action<Message>> {
        let Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) = event
        else {
            return None;
        };
        let index = cursor
            .position_in(bounds)
            .and_then(|p| Self::cell_at(p, bounds.size()));
        (index != state.index).then(|| {
            state.index = index;
            Action::request_redraw()
        })
    }

    fn draw(
        &self,
        state: &Hover,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: Cursor,
    ) -> Vec<Geometry> {
        let pal = self.pal;
        let mut frame = Frame::new(renderer, bounds.size());
        let (cell, origin) = Self::grid(bounds.size());
        let max = self
            .hours
            .iter()
            .flatten()
            .copied()
            .max()
            .unwrap_or(0)
            .max(1) as f32;
        let mut hovered = None;
        for (day, hours) in self.hours.iter().enumerate() {
            let y = origin.y + day as f32 * cell.height;
            frame.fill_text(label(
                self.days[day].clone(),
                Point::new(0.0, y + cell.height / 2.0),
                pal.faint,
                TextAlign::Left,
            ));
            for (hour, seconds) in hours.iter().enumerate() {
                let x = origin.x + hour as f32 * cell.width;
                let color = if *seconds == 0 {
                    alpha(pal.text, 0.05)
                } else {
                    let t = (*seconds as f32 / max).sqrt();
                    alpha(pal.accent, 0.18 + 0.82 * t)
                };
                let square = Path::rounded_rectangle(
                    Point::new(x + GAP / 2.0, y + GAP / 2.0),
                    Size::new(cell.width - GAP, cell.height - GAP),
                    border::Radius::from(((cell.height - GAP) * 0.22).min(5.0)),
                );
                frame.fill(&square, color);
                if state.index == Some(day * 24 + hour) {
                    frame.stroke(
                        &square,
                        Stroke::default().with_color(pal.text).with_width(1.5),
                    );
                    hovered = Some((day, hour, *seconds, Point::new(x + cell.width / 2.0, y)));
                }
            }
        }
        for hour in [0usize, 6, 12, 18] {
            frame.fill_text(label(
                format!("{hour} h"),
                Point::new(
                    origin.x + hour as f32 * cell.width + GAP,
                    origin.y + 7.0 * cell.height + HOUR_LABELS / 2.0,
                ),
                pal.faint,
                TextAlign::Left,
            ));
        }
        if let Some((day, hour, seconds, anchor)) = hovered {
            let text = format!(
                "{} · {hour} h – {} h · {}",
                self.days[day],
                hour + 1,
                duration(seconds)
            );
            tip(&mut frame, pal, &text, anchor, bounds.width);
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_and_steps_read_well() {
        assert_eq!(duration(0), "0 min");
        assert_eq!(duration(59 * 60 + 59), "59 min");
        assert_eq!(duration(3 * 3600 + 5 * 60), "3 h 05");
        assert_eq!(duration(4 * 3600 + 30), "4 h");
        assert_eq!(step_minutes(1.0), 1.0);
        assert_eq!(step_minutes(40.0), 15.0);
        assert_eq!(step_minutes(300.0), 120.0);
    }
}
