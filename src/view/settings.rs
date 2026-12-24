//! The settings screen: tabs on the left, the rows of one on the right.

use iced::widget::column;

use super::*;
use crate::app::settings::{Act, ChatPicker, Event, Prompt, Row as Line, RowKey, Settings, Tab, key_name};

const TABS_W: f32 = 190.0;
const TAB_H: f32 = 40.0;
const ROW_H: f32 = 48.0;
const FILTER_H: f32 = 48.0;
const PAD: f32 = 12.0;
/// Longer lines are hard to read.
const CONTENT_W: f32 = 820.0;
/// Narrower rows leave their buttons to the status line.
const BUTTONS_W: f32 = 560.0;
const PHOTO: f32 = 34.0;

fn content_width(app: &App) -> f32 {
    (app.size.width - TABS_W - 1.0 - 2.0 * PAD).clamp(1.0, CONTENT_W)
}

/// How many rows fit.
pub fn settings_fit(app: &App) -> usize {
    let picking = app.settings.as_ref().is_some_and(|s| s.picker.is_some());
    let call = if app.call.is_some() { PLAYER_H + 1.0 } else { 0.0 };
    let height = app.size.height - STATUS_H - HEADER_H - call - PAD - if picking { FILTER_H } else { 0.0 };
    (height / ROW_H).floor().max(1.0) as usize
}

fn send(event: Event) -> Message {
    Message::Settings(event)
}

fn danger(theme: &Theme) -> text::Style {
    text::Style { color: Some(theme.palette().danger) }
}

fn key_button<'a>(key: String, verb: &'a str, message: Message) -> Element<'a, Message> {
    let content = row![text(verb).size(12).wrapping(Wrapping::None), key_label(key)].spacing(4).align_y(Alignment::End);
    button(content)
        .padding([4, 8])
        .style(|t: &Theme, status| {
            let p = t.extended_palette();
            let lift = if matches!(status, button::Status::Hovered | button::Status::Pressed) { 0.35 } else { 0.15 };
            button::Style {
                background: Some(p.primary.base.color.scale_alpha(lift).into()),
                text_color: t.palette().text,
                border: iced::border::rounded(4),
                ..Default::default()
            }
        })
        .on_press(message)
        .into()
}

fn act_buttons<'a>(keys: Vec<RowKey>) -> Element<'a, Message> {
    let buttons = keys.into_iter().map(|(key, verb, act): (char, &'static str, Act)| key_button(key_name(key), verb, send(Event::Act(act))));
    row(buttons).spacing(6).into()
}

fn tab_strip<'a>(app: &'a App, s: &Settings) -> Element<'a, Message> {
    let tabs = Tab::ALL.into_iter().enumerate().map(|(i, tab)| {
        let active = tab == s.tab;
        let label = cornered(text(tab.title()).size(15), Some(key_label((i + 1).to_string())));
        mouse_area(
            container(label)
                .width(Length::Fill)
                .height(TAB_H)
                .padding([0, 10])
                .align_y(Alignment::Center)
                .style(move |t| selection_style(t, active, false)),
        )
        .on_press(send(Event::Open(tab)))
        .interaction(Interaction::Pointer)
        .into()
    });
    let close = key_button("Esc".into(), "close", send(Event::Close));
    container(column![
        container(text("Settings").size(17)).height(HEADER_H - PAD).padding([0, 10]).align_y(Alignment::Center),
        Column::with_children(tabs).spacing(2),
        space::vertical(),
        row![close, container(keys_text(app, &[("h/l", "tab")]).size(12)).padding([5, 0])].spacing(10),
    ])
    .width(TABS_W)
    .height(Length::Fill)
    .padding(PAD)
    .style(|t: &Theme| container::Style {
        background: Some(t.extended_palette().background.weak.color.scale_alpha(0.35).into()),
        ..Default::default()
    })
    .into()
}

fn photo<'a>(app: &'a App, who: Sender) -> Element<'a, Message> {
    let id = match who {
        Sender::User(id) | Sender::Chat(id) => id,
    };
    avatar_image(app, app.sender_avatar(who), id, app.sender_name(who), PHOTO)
}

fn line_view<'a>(app: &'a App, index: usize, line: Line, selected: bool) -> Element<'a, Message> {
    if line.header {
        return container(text(line.title).size(13).style(primary_text))
            .height(ROW_H)
            .padding(iced::Padding { left: 10.0, bottom: 8.0, ..Default::default() })
            .align_y(Alignment::End)
            .into();
    }
    let warn = line.warn;
    let bold = Font { weight: font::Weight::Bold, ..Font::DEFAULT };
    let mut words = column![emoji_text(&line.title).size(14).font(bold).wrapping(Wrapping::None)].spacing(2);
    if !line.value.is_empty() {
        let value = emoji_text(&line.value.replace('\n', " ")).size(12).wrapping(Wrapping::None);
        words = words.push(value.style(if warn { danger } else { muted_text }));
    }
    let mut content = row![].spacing(10).align_y(Alignment::Center);
    if let Some(who) = line.avatar {
        content = content.push(photo(app, who));
    }
    content = content.push(container(words).width(Length::Fill).clip(true));
    if selected && content_width(app) >= BUTTONS_W {
        content = content.push(act_buttons(line.keys));
    }
    mouse_area(
        container(content)
            .width(Length::Fill)
            .height(ROW_H)
            .padding([0, 10])
            .align_y(Alignment::Center)
            .clip(true)
            .style(move |t| selection_style(t, selected, true)),
    )
    .on_press(send(Event::Row(index)))
    .interaction(Interaction::Pointer)
    .into()
}

/// A one-line field with its cursor.
fn field<'a>(input: &Input, mask: bool, width: f32) -> Element<'a, Message> {
    container(input_text(input, Caret::Bar, mask, "", width - 24.0, None))
        .padding([8, 12])
        .width(width)
        .clip(true)
        .style(|t: &Theme| {
            let mut style = container::bordered_box(t);
            style.border.color = t.palette().primary;
            style
        })
        .into()
}

fn picker_view<'a>(app: &'a App, picker: &ChatPicker) -> Element<'a, Message> {
    let chats = app.picker_chats();
    let many = picker.many();
    let filter: Element<_> = if picker.filter.as_str().is_empty() {
        stack![
            field(&picker.filter, false, content_width(app)),
            container(text("Type a name to find a chat").size(13).style(muted_text)).padding([10, 16]),
        ]
        .into()
    } else {
        field(&picker.filter, false, content_width(app))
    };
    let mut list = column![container(filter).height(FILTER_H)];
    for (index, &id) in chats.iter().enumerate().skip(picker.top).take(settings_fit(app)) {
        let who = Sender::Chat(id);
        let selected = index == picker.cursor;
        let marked = picker.marked.contains(&id);
        let mut content = row![].spacing(10).align_y(Alignment::Center);
        if many {
            content = content.push(text(if marked { "✓" } else { "" }).size(15).width(16).style(primary_text));
        }
        content = content.push(photo(app, who));
        content = content.push(
            container(emoji_text(app.sender_name(who)).size(14).wrapping(Wrapping::None)).width(Length::Fill).clip(true),
        );
        if selected {
            content = content.push(key_label(if many { "Tab" } else { "Enter" }));
        }
        let content = container(content)
            .width(Length::Fill)
            .height(ROW_H)
            .padding([0, 10])
            .align_y(Alignment::Center)
            .style(move |t| selection_style(t, selected, true));
        list = list.push(mouse_area(content).on_press(send(Event::PickRow(index))).interaction(Interaction::Pointer));
    }
    if chats.is_empty() {
        list = list.push(container(text("No such chat").size(13).style(muted_text)).padding([10, 10]));
    }
    list.into()
}

/// The question in the middle, over the rows.
fn prompt_view<'a>(app: &'a App, prompt: &'a Prompt) -> Element<'a, Message> {
    let width = (app.size.width - 80.0).clamp(1.0, 460.0);
    let note: Element<_> = match &prompt.error {
        Some(error) => text(error).size(13).style(danger).into(),
        None if prompt.busy => text("Asking Telegram…").size(13).style(primary_text).into(),
        None => text("").size(13).into(),
    };
    let card = column![
        text(prompt.ask.title()).size(18),
        text(prompt.ask.about()).size(13).style(muted_text),
        field(&prompt.input, prompt.ask.masked(), width),
        note,
        row![
            key_button("Enter".into(), "go on", send(Event::Submit)),
            keys_text(app, &[("Ctrl-V", "paste"), ("Esc", "cancel")]).size(12),
        ]
        .spacing(14)
        .align_y(Alignment::Center),
    ]
    .spacing(10)
    .width(width);
    let card = container(card).padding(20).style(|t: &Theme| {
        let p = t.palette();
        container::Style {
            background: Some(p.background.into()),
            border: iced::border::rounded(8.0).color(p.primary).width(1.0),
            shadow: iced::Shadow { color: Color::BLACK.scale_alpha(0.5), offset: Vector::new(0.0, 4.0), blur_radius: 24.0 },
            ..Default::default()
        }
    });
    // A click beside it doesn't reach the rows.
    iced::widget::opaque(center(card).style(|t: &Theme| container::Style {
        background: Some(t.palette().background.scale_alpha(0.7).into()),
        ..Default::default()
    }))
}

pub fn settings_view<'a>(app: &'a App, s: &'a Settings) -> Element<'a, Message> {
    let title = s.picker.as_ref().map_or_else(|| app.settings_title().to_owned(), ChatPicker::title);
    let mut header = row![emoji_text(&title).size(17).wrapping(Wrapping::None)].spacing(12).align_y(Alignment::Center);
    if s.loading {
        header = header.push(text("Loading…").size(12).style(muted_text));
    }
    header = header.push(space::horizontal());
    header = match &s.picker {
        Some(picker) if picker.many() => {
            let marked = text(format!("{} marked", fmt_count(picker.marked.len()))).size(13).style(muted_text);
            header.push(marked).push(key_button("Enter".into(), "save", Message::Settings(Event::Save)))
        }
        Some(_) => header,
        None => header.push(act_buttons(app.settings_keys())),
    };

    let body: Element<_> = match &s.picker {
        Some(picker) => picker_view(app, picker),
        None => Column::with_children(
            app.settings_rows()
                .into_iter()
                .enumerate()
                .skip(s.top)
                .take(settings_fit(app))
                .map(|(index, line)| line_view(app, index, line, index == s.cursor)),
        )
        .into(),
    };
    let content = column![
        container(header).width(content_width(app)).height(HEADER_H).align_y(Alignment::Center).clip(true),
        mouse_area(container(body).width(content_width(app)).height(Length::Fill).clip(true))
            .on_scroll(|delta| Message::Scroll(Pane::Settings, delta)),
    ];
    let screen = row![
        tab_strip(app, s),
        rule::vertical(1),
        container(content).width(Length::Fill).height(Length::Fill).padding(iced::Padding { bottom: PAD, ..PAD.into() }.top(0)),
    ]
    .height(Length::Fill);
    match &s.prompt {
        Some(prompt) => stack![screen, prompt_view(app, prompt)].into(),
        None => screen.into(),
    }
}
