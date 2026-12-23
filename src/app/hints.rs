//! Codes of the buttons on screen: `;` and the letters in a button's corner
//! press it.

use super::*;
use crate::view::codes;

/// Letters that are a code of their own, the easiest to reach first.
const SINGLE: &str = "asdfjklqweruioptyghm";
/// The first of two letters, and of three.
const DOUBLE: &str = "zxcvb";
const TRIPLE: &str = "n";
const LETTERS: &str = "asdfjklqweruioptyghmzxcvbn";

/// A button that has no key of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Under a message, and on the keyboard above the compose field.
    Inline { msg_id: i64, index: usize },
    Reply { id: i64, index: usize },
    /// In the panel of a bot: an inline result, a command.
    Found { query_id: i64, index: usize },
    Command(usize),
    PollOption { msg_id: i64, index: usize },
    PollVote(i64),
    PollWho(i64),
    Comments(i64),
    /// These show their codes only after `;`.
    Media { msg_id: i64, item: usize },
    Reaction { msg_id: i64, kind: ReactionKind },
    Sticker { request: u64, file: i32 },
}

#[derive(Default)]
pub struct Hints {
    chat_id: i64,
    codes: Vec<(Target, String)>,
    /// Letters typed after `;`.
    typed: Option<String>,
    /// The bot panel shows more rows, to choose from.
    grown: bool,
}

/// All codes, short ones first; none begins with another one.
fn all_codes() -> impl Iterator<Item = String> {
    let double = DOUBLE.chars().flat_map(|a| LETTERS.chars().map(move |b| format!("{a}{b}")));
    let triple = TRIPLE.chars().flat_map(|a| {
        LETTERS.chars().flat_map(move |b| LETTERS.chars().map(move |c| format!("{a}{b}{c}")))
    });
    SINGLE.chars().map(String::from).chain(double).chain(triple)
}

impl Hints {
    /// A button keeps its code for as long as it is on screen.
    fn assign(&mut self, targets: Vec<Target>) {
        self.codes.retain(|(target, _)| targets.contains(target));
        let fresh: Vec<Target> = targets.into_iter().filter(|target| self.code(target).is_none()).collect();
        if fresh.is_empty() {
            return;
        }
        let used: HashSet<String> = self.codes.iter().map(|(_, code)| code.clone()).collect();
        self.codes.extend(fresh.into_iter().zip(all_codes().filter(|code| !used.contains(code))));
    }

    fn code(&self, target: &Target) -> Option<&str> {
        self.codes.iter().find(|(known, _)| known == target).map(|(_, code)| code.as_str())
    }
}

impl App {
    pub fn code(&self, target: &Target) -> Option<&str> {
        self.hints.code(target)
    }

    /// What was typed after `;`, while a code is being typed.
    pub fn hinting(&self) -> Option<&str> {
        self.hints.typed.as_deref()
    }

    /// The arrows asked for more of the bot's buttons.
    pub fn panel_grown(&self) -> bool {
        self.hints.grown
    }

    /// Give codes to the buttons that came on screen. Not while one is being
    /// typed: the letters seen then must press what they were seen on.
    pub(super) fn sync_hints(&mut self) {
        let chat_id = self.open.as_ref().map_or(0, |open| open.id);
        if self.hints.chat_id != chat_id {
            self.hints = Hints { chat_id, ..Hints::default() };
        }
        if self.confirm.is_some() || self.viewer.is_some() && !self.viewer_side {
            self.end_hint();
        }
        if self.hints.typed.is_none() {
            let targets = self.button_targets(false);
            self.hints.assign(targets);
        }
    }

    fn button_targets(&self, all: bool) -> Vec<Target> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        let mut targets = codes::panel_targets(self, open);
        if all && let Some(suggestions) = &self.sticker_suggestions {
            let request = suggestions.request;
            let files = suggestions.items.iter().filter_map(Media::inline_file);
            targets.extend(files.map(|file| Target::Sticker { request, file }));
        }
        for m in self.on_screen().and_then(|shown| open.msgs.get(shown)).unwrap_or_default() {
            targets.extend(codes::message_targets(self, m, all));
        }
        targets
    }

    /// `;`, or Alt-; where `;` is a sign to type.
    pub(super) fn starts_hint(&self, key: Option<NKey>) -> bool {
        let covered = self.viewer.is_some() && !self.viewer_side;
        if self.auth != Auth::Ready || self.confirm.is_some() || self.open.is_none() || covered {
            return false;
        }
        match key {
            Some(NKey::Alt(';')) => matches!(self.mode, Mode::Normal | Mode::Insert | Mode::Text | Mode::Read),
            Some(NKey::Char(';')) => {
                self.mode == Mode::Normal && !self.emoji.as_ref().is_some_and(|picker| picker.focused && picker.searching)
            }
            _ => false,
        }
    }

    pub(super) fn start_hint(&mut self) -> Task<Message> {
        self.pending.clear();
        let targets = self.button_targets(true);
        if targets.is_empty() {
            self.info("No buttons with a code on screen");
            return Task::none();
        }
        self.hints.assign(targets);
        self.hints.typed = Some(String::new());
        self.status = None;
        Task::none()
    }

    pub(super) fn end_hint(&mut self) {
        self.hints.typed = None;
        self.hints.grown = false;
    }

    pub(super) fn key_hint(&mut self, key: Option<NKey>) -> Task<Message> {
        let letter = match key {
            // Shift, Alt… on their own.
            None => return Task::none(),
            Some(NKey::Up | NKey::Down) if !self.hints.grown => {
                self.hints.grown = true;
                self.scroll_messages();
                return Task::none();
            }
            Some(key @ (NKey::Up | NKey::Down)) => {
                let y = if key == NKey::Down { codes::PANEL_STEP } else { -codes::PANEL_STEP };
                return iced::widget::operation::scroll_by(codes::PANEL_ID, iced::widget::scrollable::AbsoluteOffset { x: 0.0, y });
            }
            Some(NKey::Char(c) | NKey::Alt(c)) if c.is_ascii_alphabetic() => c.to_ascii_lowercase(),
            Some(_) => {
                self.end_hint();
                return Task::none();
            }
        };
        let typed = format!("{}{letter}", self.hinting().unwrap_or_default());
        if let Some(target) = self.hints.codes.iter().find(|(_, code)| *code == typed).map(|(target, _)| target.clone()) {
            self.end_hint();
            return self.press(target);
        }
        if self.hints.codes.iter().any(|(_, code)| code.starts_with(&typed)) {
            self.hints.typed = Some(typed);
        } else {
            self.end_hint();
            self.error(format!("No button ;{typed}"));
        }
        Task::none()
    }

    /// The same as a click on it.
    fn press(&mut self, target: Target) -> Task<Message> {
        let Some(chat_id) = self.open.as_ref().map(|open| open.id) else {
            return Task::none();
        };
        let message = match target {
            Target::Inline { msg_id, index } => Message::InlineBotButton { chat_id, id: msg_id, index },
            Target::Reply { id, index } => Message::ReplyBotButton { chat_id, id, index },
            Target::Found { query_id, index } => Message::SendInlineResult { query_id, index },
            Target::Command(index) => {
                let open = self.open.as_ref().filter(|open| open.bot_menu_open);
                match open.and_then(|open| open.bot_commands().get(index)) {
                    Some(command) => Message::SendBotCommand(chat_id, format!("/{}", command.command)),
                    None => return Task::none(),
                }
            }
            Target::PollOption { msg_id, index } => Message::PollOption(msg_id, index),
            Target::PollVote(msg_id) => Message::PollVote(msg_id),
            Target::PollWho(msg_id) => Message::PollWho(msg_id),
            Target::Comments(msg_id) => Message::OpenComments(msg_id),
            Target::Media { msg_id, item } => Message::ClickMedia { msg_id, item },
            Target::Reaction { msg_id, kind } => Message::ToggleReaction { msg_id, kind },
            Target::Sticker { request, file } => Message::SendSuggestedSticker { request, file },
        };
        self.handle(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buttons(msg_id: i64, count: usize) -> Vec<Target> {
        (0..count).map(|index| Target::Inline { msg_id, index }).collect()
    }

    #[test]
    fn no_code_begins_with_another() {
        let codes: Vec<String> = all_codes().collect();
        assert_eq!(codes.len(), 20 + 5 * 26 + 26 * 26);
        assert!(codes[..20].iter().all(|code| code.len() == 1));
        for (i, a) in codes.iter().enumerate() {
            assert!(codes.iter().enumerate().all(|(j, b)| i == j || !b.starts_with(a.as_str())), "{a}");
        }
    }

    #[test]
    fn buttons_keep_their_codes_while_shown() {
        let mut hints = Hints::default();
        hints.assign([buttons(1, 2), buttons(2, 2)].concat());
        let kept = hints.code(&Target::Inline { msg_id: 2, index: 1 }).unwrap().to_owned();
        // The first message scrolled away, another came.
        hints.assign([buttons(2, 2), buttons(3, 30)].concat());
        assert_eq!(hints.code(&Target::Inline { msg_id: 2, index: 1 }), Some(kept.as_str()));
        assert_eq!(hints.code(&Target::Inline { msg_id: 1, index: 0 }), None);
        let codes: HashSet<&str> = hints.codes.iter().map(|(_, code)| code.as_str()).collect();
        assert_eq!((hints.codes.len(), codes.len()), (32, 32));
    }
}
