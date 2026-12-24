//! Pinning a message and unpinning it (`S`, `:pin`).

use super::*;

/// What is asked before a message is pinned or unpinned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pinning {
    /// It is pinned: take it off.
    Off,
    /// Nobody to notify, no one else to pin it for: a channel, Saved Messages.
    Plain,
    /// Members of a group are notified, or not.
    Group,
    /// For both, or only for you.
    Private,
}

impl Pinning {
    pub fn question(self) -> &'static str {
        if self == Self::Off { "Unpin this message?" } else { "Pin this message?" }
    }

    pub fn keys(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Off => &[("y", "unpin"), ("n/Esc", "cancel")],
            Self::Plain => &[("y", "pin"), ("n/Esc", "cancel")],
            Self::Group => &[("y", "pin and notify"), ("s", "pin silently"), ("n/Esc", "cancel")],
            Self::Private => &[("y", "for both"), ("m", "only for me"), ("n/Esc", "cancel")],
        }
    }

    /// Whether a key pins quietly and only for you; none: it cancels.
    fn answer(self, key: NKey) -> Option<(bool, bool)> {
        match (self, key) {
            (Self::Group, NKey::Char('y')) => Some((false, false)),
            (Self::Group, NKey::Char('s')) | (_, NKey::Char('y')) => Some((true, false)),
            (Self::Private, NKey::Char('m')) => Some((true, true)),
            _ => None,
        }
    }
}

/// Whether the message under the cursor can be pinned, for the key on it.
#[derive(Debug, Clone, Copy)]
pub struct PinKey {
    chat_id: i64,
    msg_id: i64,
    can: bool,
}

impl PinKey {
    /// For another message, until Telegram answers: the same as for the last
    /// one of the chat, so the keys don't jump while the cursor moves.
    fn next(last: Option<Self>, chat_id: i64, msg_id: i64) -> Self {
        Self { chat_id, msg_id, can: last.is_some_and(|last| last.chat_id == chat_id && last.can) }
    }
}

impl App {
    /// Ask about the message under the cursor once it is another one.
    pub(super) fn sync_pin_key(&mut self) -> Task<Message> {
        let current = self.open.as_ref().and_then(OpenChat::current).filter(|m| !m.deleted);
        let Some((chat_id, msg_id)) = current.map(|m| (m.chat_id, m.id)) else {
            return Task::none();
        };
        if self.pin_key.is_some_and(|key| (key.chat_id, key.msg_id) == (chat_id, msg_id)) {
            return Task::none();
        }
        self.pin_key = Some(PinKey::next(self.pin_key, chat_id, msg_id));
        Task::perform(tg::can_pin(chat_id, msg_id), move |can| Message::CanPin { chat_id, msg_id, can })
    }

    pub(super) fn on_can_pin(&mut self, chat_id: i64, msg_id: i64, can: bool) {
        // The cursor may have moved on.
        if let Some(key) = self.pin_key.as_mut().filter(|key| (key.chat_id, key.msg_id) == (chat_id, msg_id)) {
            key.can = can;
        }
    }

    /// What `S` does to the message under the cursor; none: nothing.
    pub fn pin_word(&self, m: &Msg) -> Option<&'static str> {
        self.pin_key.filter(|key| key.can && key.chat_id == m.chat_id && key.msg_id == m.id)?;
        let pinned = self.open.as_ref().is_some_and(|open| open.pins.iter().any(|pin| m.contains(pin.id)));
        Some(if pinned { "unpin" } else { "pin" })
    }

    pub(super) fn ask_pin(&mut self) -> Task<Message> {
        let current = self.open.as_ref().filter(|_| self.focus == Focus::Messages).and_then(OpenChat::current);
        let Some(m) = current.filter(|m| !m.deleted) else {
            self.error("Select a message first (l)");
            return Task::none();
        };
        // One of an album is pinned for all of it, not always the first.
        let pinned = self.open.as_ref().and_then(|open| open.pins.iter().find(|pin| m.contains(pin.id)));
        let (chat_id, msg_id) = (m.chat_id, pinned.map_or(m.id, |pin| pin.id));
        Task::perform(tg::pin_state(chat_id, msg_id), move |result| Message::PinAsked { chat_id, msg_id, result })
    }

    pub(super) fn on_pin_asked(&mut self, chat_id: i64, msg_id: i64, result: Result<bool, String>) -> Task<Message> {
        // Gone elsewhere meanwhile: a question would come out of nowhere.
        let here = self.open.as_ref().is_some_and(|open| open.current().is_some_and(|m| m.chat_id == chat_id && m.contains(msg_id)));
        if !here || self.confirm.is_some() || self.settings.is_some() || self.mode != Mode::Normal {
            return Task::none();
        }
        let how = match (result, self.chats.get(&chat_id).map(|chat| chat.kind)) {
            (Err(e), _) => {
                self.error(e);
                return Task::none();
            }
            (Ok(true), _) => Pinning::Off,
            (_, Some(ChatKind::Channel)) => Pinning::Plain,
            (_, Some(ChatKind::Private(user))) if user == self.me => Pinning::Plain,
            (_, Some(ChatKind::Private(_))) => Pinning::Private,
            _ => Pinning::Group,
        };
        self.status = None;
        self.confirm = Some(Confirm::Pin { chat_id, msg_id, how });
        Task::none()
    }

    pub(super) fn key_pin(&mut self, chat_id: i64, msg_id: i64, how: Pinning, key: NKey) -> Task<Message> {
        let Some((quiet, only_me)) = how.answer(key) else {
            self.info("Cancelled");
            return Task::none();
        };
        // The list of the pinned follows by itself, `Update::MessageIsPinned`.
        if how == Pinning::Off {
            self.info("Unpinned");
            return Task::perform(tg::unpin(chat_id, msg_id), Message::Done);
        }
        self.info(if only_me { "Pinned for you" } else { "Pinned" });
        Task::perform(tg::pin(chat_id, msg_id, quiet, only_me), Message::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_stays_while_the_cursor_moves_in_a_chat() {
        let last = Some(PinKey { chat_id: 1, msg_id: 5, can: true });
        assert!(PinKey::next(last, 1, 6).can);
        assert!(!PinKey::next(last, 2, 6).can);
        assert!(!PinKey::next(None, 1, 6).can);
    }

    #[test]
    fn only_its_own_keys_pin() {
        let y = NKey::Char('y');
        assert_eq!(Pinning::Group.answer(y), Some((false, false)));
        assert_eq!(Pinning::Group.answer(NKey::Char('s')), Some((true, false)));
        assert_eq!(Pinning::Group.answer(NKey::Char('m')), None);
        assert_eq!(Pinning::Private.answer(NKey::Char('m')), Some((true, true)));
        for how in [Pinning::Off, Pinning::Plain, Pinning::Group, Pinning::Private] {
            assert!(how.answer(y).is_some());
            assert_eq!((how.answer(NKey::Enter), how.answer(NKey::Esc)), (None, None));
        }
    }
}
