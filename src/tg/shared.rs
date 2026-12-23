//! What a chat holds besides text: its photos, files, links, music, …

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SharedKind {
    Media,
    Files,
    Links,
    Music,
    Voice,
    Gifs,
}

impl SharedKind {
    pub const ALL: [SharedKind; 6] =
        [SharedKind::Media, SharedKind::Files, SharedKind::Links, SharedKind::Music, SharedKind::Voice, SharedKind::Gifs];

    pub fn title(self) -> &'static str {
        match self {
            SharedKind::Media => "Media",
            SharedKind::Files => "Files",
            SharedKind::Links => "Links",
            SharedKind::Music => "Music",
            SharedKind::Voice => "Voice",
            SharedKind::Gifs => "GIFs",
        }
    }

    /// Shown as pictures side by side, not as rows.
    pub fn grid(self) -> bool {
        matches!(self, SharedKind::Media | SharedKind::Gifs)
    }

    fn filter(self) -> enums::SearchMessagesFilter {
        use enums::SearchMessagesFilter as F;
        match self {
            SharedKind::Media => F::PhotoAndVideo,
            SharedKind::Files => F::Document,
            SharedKind::Links => F::Url,
            SharedKind::Music => F::Audio,
            SharedKind::Voice => F::VoiceAndVideoNote,
            SharedKind::Gifs => F::Animation,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SharedPage {
    /// Newest first.
    pub msgs: Vec<Msg>,
    /// Where the next page starts; 0: this was the last one.
    pub next: i64,
}

pub async fn shared(chat_id: i64, thread: i64, kind: SharedKind, from: i64) -> Res<SharedPage> {
    const LIMIT: i32 = 60;
    let topic = SendOptions { thread, ..SendOptions::default() }.topic();
    let enums::FoundChatMessages::FoundChatMessages(page) = functions::search_chat_messages(
        chat_id, topic, String::new(), None, from, 0, LIMIT, Some(kind.filter()), client(),
    ).await.map_err(err)?;
    let next = if page.next_from_message_id == from { 0 } else { page.next_from_message_id };
    Ok(SharedPage { msgs: page.messages.into_iter().map(Msg::from).collect(), next })
}

/// How many of each kind the chat has; -1 where Telegram won't say.
pub async fn shared_counts(chat_id: i64, thread: i64) -> [i32; SharedKind::ALL.len()] {
    let mut counts = [-1; SharedKind::ALL.len()];
    for (count, kind) in counts.iter_mut().zip(SharedKind::ALL) {
        let topic = SendOptions { thread, ..SendOptions::default() }.topic();
        if let Ok(enums::Count::Count(found)) =
            functions::get_chat_message_count(chat_id, topic, kind.filter(), false, client()).await
        {
            *count = found.count;
        }
    }
    counts
}
