//! The Media tab of the sidebar.

use iced::widget::column;

use super::*;
use crate::app::{SharedItem, SharedPanel};
use crate::tg::shared::SharedKind;

const COLS: usize = 3;
/// Height of a file, link…, with the gap.
const ROW_H: f32 = 52.0;
const KINDS_H: f32 = 52.0;
const GAP: f32 = 2.0;

fn panel_width(app: &App) -> f32 {
    (emoji_width(app.size, app.side_viewer()) - 1.0 - 2.0 * EMOJI_PAD).max(COLS as f32)
}

/// Side of a picture in the grid, with the gap.
fn cell(app: &App) -> f32 {
    (panel_width(app) / COLS as f32).floor().max(1.0)
}

/// Columns and rows of the panel that fit.
pub fn shared_grid(app: &App) -> (usize, usize) {
    let grid = app.shared.as_ref().is_some_and(|panel| panel.kind.grid());
    let height = chat_body_height(app.size, app.shows_pinned_bar(), app.media_bars())
        - SIDEBAR_TABS_H
        - 1.0
        - KINDS_H
        - 2.0 * EMOJI_LINE_H
        - 2.0 * EMOJI_PAD;
    let (cols, row) = if grid { (COLS, cell(app)) } else { (1, ROW_H) };
    (cols, ((height / row).floor().max(1.0)) as usize)
}

/// The small still picture of an item.
pub fn shared_thumb(kind: SharedKind, item: &SharedItem) -> Option<i32> {
    match item.media() {
        Some(Media::Photo { preview, .. }) => Some(preview.id),
        Some(Media::Video { thumb, .. } | Media::Animation { thumb, .. }) => *thumb,
        _ if kind == SharedKind::Links => item.msg.preview.as_ref().and_then(|p| p.photo).map(|photo| photo.id),
        _ => None,
    }
}

fn picture<'a>(app: &'a App, item: &'a SharedItem, side: f32) -> Element<'a, Message> {
    let size = Size::new(side, side);
    let mini = match item.media() {
        Some(Media::Video { mini, .. } | Media::Locked { mini, .. }) => mini.as_ref(),
        _ => None,
    };
    let still = shared_thumb(SharedKind::Media, item).and_then(|file| app.media.image(file)).or(mini);
    let hidden = item.msg.spoiler;
    let base: Element<_> = match still.filter(|_| !hidden) {
        Some(handle) => image(handle.clone())
            .width(side)
            .height(side)
            .content_fit(ContentFit::Cover)
            .border_radius(4)
            .into(),
        None => placeholder(size, if hidden { "Spoiler" } else { "" }, 11.0, 4.0),
    };
    let label = match item.media() {
        Some(Media::Video { duration, .. }) => format!("▶ {}", fmt_duration(*duration)),
        Some(Media::Animation { .. }) => "GIF".to_owned(),
        Some(Media::Locked { stars, .. }) => format!("★ {stars}"),
        _ => return base,
    };
    stack![base, container(container(text(label).size(10)).padding([1, 5]).style(pill_style)).width(side).height(side).padding(3).align_y(Alignment::End)].into()
}

/// The two lines a row shows: what it is, and more about it.
fn lines(kind: SharedKind, item: &SharedItem) -> (String, String) {
    let date = fmt_time(item.msg.date, true);
    match item.media() {
        _ if kind == SharedKind::Links => {
            let url = item.msg.links.get(item.part).map(|link| link.url.clone()).unwrap_or_default();
            let title = item.msg.preview.as_ref().filter(|p| p.url == url).map(|p| p.title.clone()).filter(|t| !t.is_empty());
            match title {
                Some(title) => (title, url),
                None => (url, date),
            }
        }
        Some(Media::Document { name, size, .. }) => (name.clone(), format!("{}  {date}", fmt_size(*size))),
        Some(media @ Media::Audio { duration, .. }) => {
            (media.track_name().unwrap_or_else(|| "Music".into()), format!("{}  {date}", fmt_duration(*duration)))
        }
        Some(Media::Voice { duration, .. }) => ("Voice message".into(), format!("{}  {date}", fmt_duration(*duration))),
        Some(Media::Video { duration, .. }) => ("Video message".into(), format!("{}  {date}", fmt_duration(*duration))),
        _ => (item.msg.summary(), date),
    }
}

/// What Enter does with an item, like `open_shared`.
fn enter_verb(app: &App, kind: SharedKind, item: &SharedItem) -> &'static str {
    match item.media() {
        _ if kind == SharedKind::Links => "open link",
        Some(media) if let Some(file) = media.audible() => {
            if app.playing_file() == Some(file) { "pause" } else { "play" }
        }
        Some(Media::Document { file, .. }) => match app.file_download(*file) {
            Some(Download::Saved(_)) => "open",
            _ => "save",
        },
        _ => "open",
    }
}

fn item_row<'a>(app: &'a App, panel: &'a SharedPanel, item: &'a SharedItem, selected: bool) -> Element<'a, Message> {
    let (title, more) = lines(panel.kind, item);
    // Who said it: of a voice message that is what matters.
    let title = match (panel.kind, item.msg.sender) {
        (SharedKind::Voice, Sender::User(_)) => app.sender_name(item.msg.sender).to_owned(),
        _ => title,
    };
    let playing = item.media().and_then(Media::audible).is_some_and(|file| app.playing_file() == Some(file));
    let saved = match item.media() {
        Some(Media::Document { file, .. }) => match app.file_download(*file) {
            Some(Download::Saved(_)) => "✓ ",
            Some(Download::Saving(_)) => "↓ ",
            None => "",
        },
        _ if playing => "▶ ",
        _ => "",
    };
    column![
        emoji_text(&title.replace('\n', " ")).size(13).wrapping(Wrapping::None),
        cornered(
            text(format!("{saved}{more}")).size(11).style(muted_text).wrapping(Wrapping::None),
            selected.then(|| key_label("Enter  gf")),
        ),
    ]
    .spacing(3)
    .into()
}

pub fn panel_view<'a>(app: &'a App, panel: &'a SharedPanel) -> Element<'a, Message> {
    let width = panel_width(app);
    let focused = panel.focused;
    let kinds = Column::with_children(SharedKind::ALL.chunks(COLS).enumerate().map(|(line, kinds)| {
        Row::with_children(kinds.iter().enumerate().map(|(i, &kind)| {
            let label = match panel.counts[line * COLS + i] {
                n if n >= 0 => format!("{} {}", kind.title(), fmt_count(n)),
                _ => kind.title().to_owned(),
            };
            let active = kind == panel.kind;
            let label = text(label).size(12).wrapping(Wrapping::None);
            let digit = focused.then(|| text(line * COLS + i + 1).size(9).style(primary_text));
            mouse_area(
                container(row![label].push(digit).spacing(3).align_y(Alignment::End))
                    .center_x(Length::Fill)
                    .center_y(KINDS_H / 2.0 - 2.0)
                    .clip(true)
                    .style(move |theme| sidebar_selection_style(theme, active, focused)),
            )
            .on_press(Message::SharedKind(kind))
            .interaction(Interaction::Pointer)
            .into()
        }))
        .into()
    }));

    let hint = if focused {
        keys_text(app, &[("Tab", "kind"), ("h/j/k/l", "move"), ("y", "copy")])
    } else {
        keys_text(app, &[])
    };

    let (cols, rows) = shared_grid(app);
    let shown = panel.items.iter().enumerate().skip(panel.top * cols).take(rows * cols);
    let press = |index: usize, content: Element<'a, Message>| {
        let selected = focused && index == panel.cursor;
        mouse_area(content_box(content, selected)).on_press(Message::ClickShared(index)).interaction(Interaction::Pointer)
    };
    let list: Element<_> = if panel.items.is_empty() {
        let note = if panel.loading {
            "Loading…"
        } else if panel.failed {
            "Could not load"
        } else {
            "Nothing here"
        };
        text(note).size(13).style(muted_text).into()
    } else if panel.kind.grid() {
        let side = cell(app);
        let cells: Vec<_> = shown.collect();
        Column::with_children(cells.chunks(cols).map(|line| {
            Row::with_children(line.iter().map(|&(index, item)| {
                let picture = picture(app, item, side - 2.0 * GAP);
                let picture = if focused && index == panel.cursor {
                    over(picture, container(container(key_label("Enter  gf")).style(key_pill)).padding(3).into())
                } else {
                    picture
                };
                container(press(index, picture)).width(side).height(side).into()
            }))
            .into()
        }))
        .into()
    } else {
        Column::with_children(shown.map(|(index, item)| {
            let content = container(item_row(app, panel, item, focused && index == panel.cursor)).width(width - 2.0 * GAP).height(ROW_H - 2.0 * GAP).padding([7, 6]).clip(true);
            press(index, content.into()).into()
        }))
        .into()
    };

    let foot = if panel.items.is_empty() {
        String::new()
    } else {
        let more = if panel.done { "" } else { "+" };
        let date = panel.items.get(panel.cursor).filter(|_| focused).map(|item| fmt_datetime(item.msg.date)).unwrap_or_default();
        format!("{}/{}{more}  {date}", fmt_count(panel.cursor + 1), fmt_count(panel.items.len()))
    };
    // In the corner, whatever the kind.
    let keys = match panel.items.get(panel.cursor) {
        _ if !focused => keys_text(app, &[("Alt-o", "choose")]),
        Some(item) => keys_text(app, &[("Enter", enter_verb(app, panel.kind, item)), ("gf", "in chat")]),
        None => keys_text(app, &[]),
    };
    let foot = row![
        container(text(foot).size(12).style(muted_text).wrapping(Wrapping::None)).width(Length::Fill).clip(true),
        keys.size(12).wrapping(Wrapping::None),
    ]
    .spacing(8);
    let line = |content: Element<'a, Message>| container(content).height(EMOJI_LINE_H).align_y(Alignment::Center).clip(true);
    mouse_area(
        container(column![
            container(kinds).height(KINDS_H),
            line(hint.size(12).wrapping(Wrapping::None).into()),
            container(list).height(Length::Fill).clip(true),
            line(foot.into()),
        ])
        .width(width + 2.0 * EMOJI_PAD)
        .height(Length::Fill)
        .padding(EMOJI_PAD)
        .clip(true),
    )
    .on_scroll(|delta| Message::Scroll(Pane::Shared, delta))
    .into()
}

fn content_box(content: Element<'_, Message>, selected: bool) -> Element<'_, Message> {
    container(content).padding(GAP).style(move |t: &Theme| selection_style(t, selected, true)).into()
}

pub fn key_pill(t: &Theme) -> container::Style {
    container::Style {
        background: Some(t.palette().background.scale_alpha(0.85).into()),
        border: iced::border::rounded(3),
        ..Default::default()
    }
}
