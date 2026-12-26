use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iced::keyboard::key::{Named, Physical};
use iced::keyboard::{self, Key, Modifiers};
use iced::mouse::ScrollDelta;
use iced::widget::scrollable::RelativeOffset;
use iced::{Size, Subscription, Task, Theme, window};
use tdlib_rs::enums::{AuthorizationState, CallState, ChatMemberStatus, ChatType, Update, UserStatus};
use tdlib_rs::types::{ChatNotificationSettings, ChatPermissions, ChatPhotoInfo, ChatPosition};

use crate::archive::{Archive, Record};
use crate::call::{self, Phase};
use crate::config::{self, Config};
use crate::clipboard::{self, Clip};
use crate::feed::{self, Stack};
use crate::emoji::{self, Picker, React};
use crate::{autostart, complete, document, export, fonts, icon, instance, notify, ntgcalls, nvim, ring, tray};
use crate::media::{self, Kind, Loaded, Shared, Store};
use crate::player::{self, Audio, Movie, SpeedKind, Speeds};
use crate::tg::{
    self, ChatKind, FileRef, Folder, ListKey, Media, Membership, Msg, Presence, ReactionKind, Scope, SendOptions, Sender, User,
};
use crate::view;
use crate::vim::{Action, History, Input, Mode, NKey, Pending, TextAction, TextPending, normalize};
use crate::voice::Recorder;

mod account;
mod apps;
mod hints;
mod person;
mod pin;
pub mod settings;
mod shared;
mod stars;

pub use hints::Target;
pub use pin::Pinning;
use hints::Hints;
pub use shared::{SharedItem, SharedPanel};
pub use stars::with_balance;
use stars::{Unpaid, bill_and_balance, paid_words, too_few};

const HISTORY_PAGE: i32 = 50;
/// Keep fetching older history until at least this many messages are loaded.
const MIN_HISTORY: usize = 40;
/// Start loading more when the cursor gets this close to the loaded edge.
const PREFETCH: usize = 8;
const CHATS_PAGE: i32 = 100;
/// Redraw rate while something animates, plays or records.
const TICK: Duration = Duration::from_millis(33);
/// How long the chat list cursor rests on a chat before it opens
/// (`open_on_select`), so holding j doesn't open every chat on the way.
const PREVIEW_DELAY: Duration = Duration::from_millis(150);
/// How long the chat filter rests before the server is searched for it.
const GLOBAL_DELAY: Duration = Duration::from_millis(350);
/// Shorter filters only match your chats.
const GLOBAL_MIN_CHARS: usize = 2;
const SEEK: f64 = 1.0;
/// A voice message or music left for something else goes on from this
/// much earlier, to pick up the thread.
const RESUME_BACK: Duration = Duration::from_secs(5);
/// Touchpad pixels per list step.
const SCROLL_PIXELS: f32 = 40.0;
/// While typing, Telegram gets the draft this often.
const DRAFT_DELAY: Duration = Duration::from_secs(1);
const STICKER_SUGGESTION_LIMIT: i32 = 12;
/// Messages kept visible above and below the cursor, like Vim's `scrolloff`.
const SCROLLOFF: usize = 2;
/// Pixels `j`/`k` scroll inside a message taller than the screen, at least.
const TALL_STEP: f32 = 90.0;
/// Pixels a notch of the mouse wheel scrolls the message list.
const WHEEL_PIXELS: f32 = 60.0;
/// The message list glides to where it was scrolled, this fast (seconds
/// for the distance left to shrink by e), unless it is moved further than
/// this many screens.
const GLIDE_TIME: f32 = 0.06;
const GLIDE_SCREENS: f32 = 2.0;
/// Older messages arriving (e.g. after being offline) don't notify.
const NOTIFY_MAX_AGE: i64 = 120;
/// Cached media unused this long is deleted, checked once this often.
const CACHE_DAYS: i32 = 7;
/// How often media of channels is checked for deletion
/// (`channel_media_days`).
const CHANNEL_CLEAN_EVERY: Duration = Duration::from_secs(6 * 3600);

pub const COMPOSE_ID: &str = "compose";
/// `OpenChat::tag` of the list of pinned messages (`gP`), not a hashtag.
pub const PINNED_TAG: &str = "📌";

const HELP: &str = "j/k move  gg/G top/bottom  ^d/^u half page  h/l ^h/^l panes  J/K gt/gT Alt-N folders  \
                    Enter open/play  go open file  gO show in folder  gu/gk unread private chat/channel  u mark unread/read  i/I/a/A insert  Esc then vim keys in the text  q record  r reply  R react  cc/e edit  f forward  v mark  V visual  dd delete  \
                    yy/Y copy  gy copy part  gh edit history  p/P paste  ge emoji  gi profile  gI author's profile  gr profile of who is replied to or forwarded  gm/:media photos, files, links (there: Enter open, gf in chat)  gA/:app Mini App  :stars  :paid  :me  Alt-e focus emoji  Alt-i show profile  Alt-o media  Alt-t time of what plays  Alt-p pause  Alt-h/l ±1s  :sidebar on/off  gv back to playing voice  gS stop it  Space play/pause  [ ] speed  = 1x  { } volume  H/L seek  t/T play from a time in the message  m mute  U leave/join  gc comments  \
                    gC/:call voice call  Alt-a/:answer answer  Alt-x/:hangup hang up  Alt-m/:mic microphone  \
                    / search chats, Telegram or messages  :posts public posts  n/N next/prev match or pinned  ga attach  gp pinned  gP all pinned  S/:pin pin or unpin  g,/:settings profile, folders, security, devices, Premium, Stars  gf original/reply  [N]gx link  ; then letters on a button (Alt-; while writing) press it  [N]gB bot button  gs/:start  g//:bot commands  gK/:keyboard  :inline @bot query  gn/gq next/close inline results  ^o/^i back/forward between chats  \
                    Alt-Enter silent  :later 21:00  :silent  :poll [-m] [-p] Q | A | B  :quiz Q | *Right | B | ? why  :vote 2 (:vote retracts)  :stoppoll  :voters  :attach  :export  :date 01.05.2024  \
                    gb/:bionic bold word starts  : then Tab/Shift-Tab completes commands, themes, folders, fonts, files  :folder  :theme  :font [size|family]  :autostart  :cleancache  :restart  :q";

#[derive(Debug, Clone)]
pub enum Message {
    Settings(settings::Event),
    /// Whether a message is pinned, when it may be pinned or unpinned.
    CanPin { chat_id: i64, msg_id: i64, can: bool },
    PinAsked { chat_id: i64, msg_id: i64, result: Result<bool, String> },
    AppOpened { id: u64, result: Result<tg::apps::AppPage, String> },
    AppEvent(u64, crate::webapp::Event),
    AppAnswer(u64, apps::AppAnswer),
    /// The bot's app of the open chat.
    OpenChatApp,
    ChatExtras(i64, tg::apps::ChatExtras),
    BillReady(Result<(tg::stars::Bill, Option<i64>), String>),
    Paid { bill: tg::stars::Bill, result: Result<(), String> },
    StarBalance { show: bool, result: Result<i64, String> },
    ShowShared,
    SharedKind(tg::shared::SharedKind),
    ClickShared(usize),
    SharedCounts { chat_id: i64, thread: i64, counts: [i32; tg::shared::SharedKind::ALL.len()] },
    SharedPage { request: u64, result: Result<tg::shared::SharedPage, String> },
    OwnChat(Result<i64, String>),
    EditProfileRow(ProfileRow),
    AvatarPicked(Option<PathBuf>),
    AccountChanged(&'static str, Result<(), String>),
    Tg(Vec<Update>),
    CallEvent(ntgcalls::Event),
    CallCreated(Result<i32, String>),
    CallAnswered(i32, Result<(), String>),
    CallDiscarded(i32, Result<(), String>),
    CallEngine(i32, Result<(), String>),
    CallSignaling(i32, Result<(), String>),
    CallMuted(i32, bool, Result<(), String>),
    CallAnswer,
    CallHangUp,
    CallMic,
    CallOpenChat(i64),
    CallChatOpened(Result<i64, String>),
    Key(keyboard::Event),
    Resized(Size),
    History {
        chat_id: i64,
        /// The hashtag the page was searched for (`OpenChat::tag`).
        tag: Option<String>,
        /// The comment thread it was loaded from (`CommentThread::root`); 0: none.
        thread: i64,
        newer: bool,
        result: Result<Vec<Msg>, String>,
    },
    /// The comments of a channel post found: where they are.
    ThreadOpened {
        channel: i64,
        post: i64,
        result: Result<tg::Thread, String>,
    },
    /// Click on "💬 N comments" under a post.
    OpenComments(i64),
    /// History around a message we jump to (search result or date).
    Window {
        chat_id: i64,
        target: i64,
        /// The cursor goes to the first message after `target`: the last
        /// one read, for `gu` / `gk`.
        after: bool,
        result: Result<Vec<Msg>, String>,
    },
    Count {
        chat_id: i64,
        tag: Option<String>,
        result: Result<i32, String>,
    },
    Found {
        chat_id: i64,
        query: String,
        result: Result<(Vec<i64>, i32), String>,
    },
    DateFound {
        chat_id: i64,
        result: Result<i64, String>,
    },
    ChatsLoaded(ListKey, Result<(), String>),
    /// The chat filter stayed the same for a moment: search the server.
    GlobalSearch(String),
    GlobalFound {
        query: String,
        result: Result<tg::Global, String>,
    },
    /// A further page of messages found in all chats.
    GlobalMore {
        query: String,
        result: Result<(Vec<Msg>, String), String>,
    },
    PostsFound {
        query: String,
        result: Result<tg::Posts, String>,
    },
    /// An inline file (avatar, photo, sticker, thumbnail) finished downloading.
    Downloaded {
        file_id: i32,
        result: Result<String, String>,
    },
    Decoded {
        file_id: i32,
        result: Result<Shared<Loaded>, String>,
    },
    /// A voice message to play finished downloading.
    PlayFile {
        file_id: i32,
        result: Result<String, String>,
    },
    VideoReady {
        file_id: i32,
        result: Result<Shared<Movie>, String>,
    },
    /// Deleted messages remembered by the archive.
    Archived {
        chat_id: i64,
        result: Result<Vec<Record>, String>,
    },
    /// The texts message `id` had, from the archive (`gh`).
    Versions {
        chat_id: i64,
        id: i64,
        result: Result<Vec<tg::Version>, String>,
    },
    /// Click on "edited": show or hide how the message was edited.
    ToggleVersions(i64),
    /// Click on option `1` (0-based) of the poll of message `0`.
    PollOption(i64, usize),
    /// Click on "Vote": give the options picked in a multiple-answer poll.
    PollVote(i64),
    /// Click on a command line completion.
    PickCompletion(usize),
    /// Show or hide who voted in the public poll of message `0` (`:voters`).
    PollWho(i64),
    /// Who voted, option by option, in the poll of message `1` in chat `0`.
    PollVoters(i64, i64, Result<Vec<Vec<Sender>>, String>),
    Pinned {
        chat_id: i64,
        result: Result<Vec<Msg>, String>,
    },
    JumpPinned,
    /// Only the pinned messages (`gP`, a click on the bar's counter).
    ListPinned,
    Picked(Vec<PathBuf>),
    Exported(Result<(PathBuf, usize), String>),
    /// A file of a message downloaded and copied to the downloads directory.
    FileSaved {
        file: i32,
        result: Result<PathBuf, String>,
    },
    DocumentOpened(Result<bool, String>),
    WindowEvent(window::Event),
    WindowOpened,
    WindowClosed(window::Id),
    CloseRequested(window::Id),
    Tray(tray::Output),
    /// vimgram was started again: show the window.
    AnotherStart,
    /// A notification of this chat was clicked.
    NotificationClicked(i64),
    Autostart(Result<String, String>),
    CacheCleaned(Result<i64, String>),
    /// Time to delete old media of channels.
    CleanChannelMedia,
    /// The channels that had media files, and the bytes freed.
    ChannelMediaCleaned(Result<(Vec<i64>, i64), String>),
    /// Heights of messages as laid out, by id.
    Measured(feed::Measured),
    /// A frame while the message list glides.
    Glide(Instant),
    Paste(Option<String>),
    Clip(Result<Clip, String>),
    /// The message after one that finished playing, for autoplay.
    NextMedia {
        chat_id: i64,
        after: i64,
        /// The finished one was music: only music follows it.
        music: bool,
        next: Option<Msg>,
    },
    /// Player bar of a voice message from another chat.
    JumpPlaying,
    /// The cursor rested on this chat (`open_on_select`).
    PreviewChat(i64),
    /// The reply quote or "Forwarded from" line of a message was clicked.
    ClickSource(i64),
    /// The ↓ button over a chat scrolled up.
    ToLatest,
    /// A link in a message was clicked (or picked with `gx`).
    OpenLink(String),
    CopyText(String),
    RevealSpoiler(i64),
    PlayTimecode(i64, usize),
    SendBotCommand(i64, String),
    StartBot,
    BotStarted(i64, String, Result<(), String>),
    ToggleBotMenu,
    BotCommands(i64, Result<Vec<tdlib_rs::types::BotCommand>, String>),
    InlineBotButton { chat_id: i64, id: i64, index: usize },
    BotCallback { chat_id: i64, id: i64, result: Result<tdlib_rs::types::CallbackQueryAnswer, String> },
    InlineResults { request: u64, result: Result<tg::InlinePage, String> },
    SendInlineResult { query_id: i64, index: usize },
    InlineResultSent { chat_id: i64, request: u64, result: Result<(), String> },
    InlineNext,
    CloseInline,
    ToggleBotKeyboard,
    BotKeyboardLoaded(i64, i64, Result<Option<tg::BotKeyboard>, String>),
    ReplyBotButton { chat_id: i64, id: i64, index: usize },
    BotKeyboardSent { chat_id: i64, id: i64, hide: bool, result: Result<(), String> },
    /// A t.me link resolved to a chat (and maybe a message in it).
    LinkResolved {
        from: Option<(i64, i64)>,
        result: Result<tg::LinkTarget, String>,
    },
    /// The chat of a forward's origin is loaded: open it (at `msg_id`).
    GoTo {
        from: (i64, i64),
        msg_id: Option<i64>,
        result: Result<i64, String>,
    },
    PauseVoice,
    StopVoice,
    /// Sidebar: focus emoji, show the profile, or pick an emoji.
    ShowEmoji,
    ShowProfile,
    /// The profile of who wrote the message, or the one it replies to.
    ShowAuthor(i64),
    ShowReplyAuthor { msg_id: i64, reply_to: i64 },
    ReplyAuthor { from: (i64, i64), result: Result<Sender, String> },
    OpenPersonChat,
    SupergroupMemberCount(i64, Option<i32>),
    SelectProfileRow(ProfileRow),
    OpenProfilePhotos,
    ProfilePhotos { request: u64, advance: bool, result: Result<tg::ProfilePhotoPage, String> },
    ProfileDetails { request: u64, result: Result<tg::ProfileDetails, String> },
    ProfileHistory { request: u64, count: Option<i32>, first: Option<i32> },
    EmojiTab(usize),
    EmojiPick(String),
    SuggestedStickers { request: u64, public: bool, result: Result<Vec<Media>, String> },
    SendSuggestedSticker { request: u64, file: i32 },
    /// Emoji that can be put as a reaction to the message (`R`).
    Reactions {
        chat_id: i64,
        msg_id: i64,
        result: Result<Vec<String>, String>,
    },
    /// A reaction under a message was clicked.
    ToggleReaction { msg_id: i64, kind: ReactionKind },
    /// Stickers of custom emoji reactions, by emoji id.
    CustomEmoji(Result<Vec<(i64, Media)>, String>),
    PostAuthor { chat_id: i64, msg_id: i64, result: Result<i64, String> },
    ClickFolder(usize),
    ClickChat(i64),
    ClickCompose,
    /// Click on the photo or video beside the chat: the keys go to it.
    FocusViewer,
    /// A message found by the chat filter was clicked.
    ClickHit(usize),
    SelectMsg(i64),
    ClickMedia { msg_id: i64, item: usize },
    /// Click on a bar of a voice message's waveform: play from there.
    SeekVoice { msg_id: i64, item: usize, fraction: f64 },
    /// Dragging a progress slider: of a music file in the chat, or of the
    /// video in the viewer (`None`). Seeks once let go.
    Scrub(Option<(i64, usize)>, f64),
    ScrubDone,
    Scroll(Pane, ScrollDelta),
    Tick(Instant),
    Done(Result<(), String>),
    /// Time to give Telegram the draft being written.
    SaveDraft,
    /// A theme made from a Neovim colorscheme (`:theme nvim`).
    Theme(Result<Theme, String>),
    Quit,
    Exit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Auth {
    Starting,
    Phone,
    Code,
    Password { hint: String },
    /// Telegram wants an email for the codes, then the code sent there.
    Email,
    EmailCode { pattern: String },
    /// Of a new account.
    Name,
    /// The link another device confirms.
    Qr(String),
    Ready,
    Info(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Folders,
    Chats,
    Messages,
}

/// Mouse wheel targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Folders,
    Chats,
    Messages,
    Emoji,
    Shared,
    Settings,
}

/// Completions offered for the command line (`complete::complete`).
pub struct CmdCompletion {
    /// Byte where the completed part of the line starts.
    pub start: usize,
    pub items: Vec<complete::Item>,
    /// The one Tab put in the line.
    pub selected: Option<usize>,
}

/// Which time of a message `t`/`T` play from.
#[derive(Debug, Clone, Copy)]
enum TimecodeStep {
    Next,
    Prev,
    /// 1-based, as typed before `t`.
    Nth(usize),
}

/// What Enter in Insert mode does with the composed text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compose {
    New,
    Reply(i64),
    Edit(i64),
}

/// Media item shown full screen: message id and index within an album.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewer {
    pub msg_id: i64,
    pub item: usize,
}

pub struct VoicePlayback {
    pub chat_id: i64,
    pub msg_id: i64,
    pub sender: Sender,
    pub file_id: i32,
    /// Voice message or music: each keeps its own speed.
    pub kind: SpeedKind,
    /// Where to start once downloaded; zero: where it was left, if anywhere.
    start: Duration,
    /// `None` while the file downloads.
    pub audio: Option<Audio>,
}

/// What speed a voice message or music file plays at.
fn audio_kind(media: &Media) -> SpeedKind {
    if matches!(media, Media::Audio { .. }) { SpeedKind::Music } else { SpeedKind::Voice }
}

pub struct VideoPlayback {
    file_id: i32,
    /// Chat and message of a round video, until it played to the end.
    round_msg: Option<(i64, i64)>,
    /// Video or round video message: each keeps its own speed.
    kind: SpeedKind,
    /// `None` until the stream has started.
    pub movie: Option<Movie>,
    /// Why it could not start, shown in place of the video.
    pub error: Option<String>,
    /// A speed change failed (e.g. mid-seek) and is retried on the next tick.
    speed_pending: bool,
    /// Where to go once it plays (a time in a message).
    start: Option<Duration>,
}

impl VideoPlayback {
    pub fn video(&self) -> Option<&iced_video_player::Video> {
        self.movie.as_ref().map(|m| &m.video)
    }

    fn movie_mut(&mut self) -> Option<&mut Movie> {
        self.movie.as_mut()
    }
}

/// Messages picked with `f`, waiting for the chat to forward them to.
pub struct Forward {
    from: i64,
    ids: Vec<i64>,
    /// "the message" or "3 messages".
    pub what: String,
    /// What the compose line held before: it is the comment's while forwarding.
    draft: Input,
}

/// Results of `/` in the message pane, or the pinned messages (`gp`).
pub struct Found {
    pub query: String,
    /// The pinned messages, not a search.
    pub pins: bool,
    /// Matching message ids, newest first.
    pub ids: Vec<i64>,
    pub total: i32,
    pub index: usize,
}

/// What the chat filter found on the server, below the chats it matches.
#[derive(Default)]
pub struct Global {
    /// The filter these are for.
    query: String,
    /// Chats beyond the filtered folder: your other chats, public ones.
    chats: Vec<i64>,
    /// Messages in all your chats, newest first.
    pub msgs: Vec<Msg>,
    /// Where the next page of `msgs` starts; empty: no more.
    offset: String,
    /// Posts of public channels, after Enter.
    pub posts: Vec<Msg>,
    pub loading: bool,
}

impl Global {
    pub fn hits(&self) -> usize {
        self.msgs.len() + self.posts.len()
    }

    pub fn hit(&self, i: usize) -> Option<&Msg> {
        self.msgs.get(i).or_else(|| self.posts.get(i.checked_sub(self.msgs.len())?))
    }
}

/// A prompt that owns the keyboard until dismissed.
#[derive(Debug, Clone)]
pub enum Confirm {
    Delete { chat_id: i64, ids: Vec<i64> },
    Leave { chat_id: i64, title: String },
    BotAlert(String),
    /// Paid media or an invoice, and the Stars there are.
    Pay { bill: tg::stars::Bill, balance: Option<i64> },
    PaidMessages(Unpaid),
    /// A Mini App from a link, which learns who opens it.
    OpenApp { source: tg::apps::AppSource, title: String, bot: String },
    /// Something of the settings; only `y` goes on.
    Settings { question: String, yes: &'static str, then: Box<settings::Act> },
    Pin { chat_id: i64, msg_id: i64, how: Pinning },
    /// Esc with nothing left to cancel.
    Quit,
}

#[derive(Debug, Clone, Copy)]
enum PasteTarget {
    /// Message (or login) input; `Some(before)` pastes at the start/end.
    Input(Option<bool>),
    Cmdline,
    /// The question or the filter of the settings.
    Settings,
}

/// Per-chat notification override.
#[derive(Debug, Clone, Copy, Default)]
struct Mute {
    use_default: bool,
    mute_for: i32,
}

impl Mute {
    fn of(settings: &ChatNotificationSettings) -> Self {
        Mute {
            use_default: settings.use_default_mute_for,
            mute_for: settings.mute_for,
        }
    }
}

pub struct Chat {
    pub id: i64,
    pub title: String,
    pub kind: ChatKind,
    pub last: Option<Msg>,
    pub unread: i32,
    /// Marked unread by hand (`u`, or on another device) until opened.
    pub marked: bool,
    /// Outgoing messages up to this id were read by the other side.
    pub read_outbox: i64,
    /// Incoming messages up to this id you have read.
    read_inbox: i64,
    mute: Mute,
    /// All of its notification settings, to change one keeping the rest.
    notify: ChatNotificationSettings,
    source: ChatType,
    writing: WritingPermissions,
    reply_markup_id: i64,
    /// Order within each chat list the chat belongs to.
    positions: HashMap<ListKey, i64>,
    pub photo: Option<tg::ProfilePhoto>,
    /// What you were writing here, on any device.
    draft: tg::Draft,
}

#[derive(Clone, Copy)]
struct WritingPermissions {
    text: bool,
    stickers: bool,
}

impl WritingPermissions {
    const ALL: Self = Self { text: true, stickers: true };
    const NONE: Self = Self { text: false, stickers: false };

    fn of(permissions: &ChatPermissions) -> Self {
        Self { text: permissions.can_send_basic_messages, stickers: permissions.can_send_other_messages }
    }
}

#[derive(Clone, Copy)]
enum GroupWriting {
    Denied,
    Admin,
    Member,
    Restricted(WritingPermissions),
}

impl GroupWriting {
    fn of(status: &ChatMemberStatus, can_write_without_joining: bool, admins_only: bool) -> Self {
        use ChatMemberStatus as S;
        match status {
            S::Creator(c) if c.is_member || can_write_without_joining => Self::Admin,
            S::Administrator(_) => Self::Admin,
            _ if admins_only => Self::Denied,
            S::Restricted(r) if r.is_member || can_write_without_joining => {
                Self::Restricted(WritingPermissions::of(&r.permissions))
            }
            S::Member(_) => Self::Member,
            S::Left if can_write_without_joining => Self::Member,
            _ => Self::Denied,
        }
    }

    fn permissions(self, defaults: WritingPermissions) -> WritingPermissions {
        match self {
            Self::Denied => WritingPermissions::NONE,
            Self::Admin => WritingPermissions::ALL,
            Self::Member => defaults,
            Self::Restricted(rights) => WritingPermissions {
                text: defaults.text && rights.text,
                stickers: defaults.stickers && rights.stickers,
            },
        }
    }
}

impl Chat {
    pub fn avatar(&self) -> Option<i32> {
        self.photo.map(|photo| photo.preview)
    }

    fn set_position(&mut self, position: &ChatPosition) {
        let key = ListKey::from_tg(&position.list);
        if position.order == 0 {
            self.positions.remove(&key);
        } else {
            self.positions.insert(key, position.order);
        }
    }

    /// Unread messages, or marked unread.
    pub fn is_unread(&self) -> bool {
        self.unread > 0 || self.marked
    }

    /// In one of your chat lists (not just found on the server).
    pub fn listed(&self) -> bool {
        !self.positions.is_empty()
    }

    fn order(&self, list: ListKey) -> Option<i64> {
        self.positions.get(&list).copied()
    }
}

fn chat_photo(photo: Option<&ChatPhotoInfo>) -> Option<tg::ProfilePhoto> {
    photo.map(|p| tg::ProfilePhoto { preview: p.small.id, full: p.big.id })
}

pub struct OpenChat {
    pub id: i64,
    /// The folder it was opened in.
    list: ListKey,
    /// Sorted by id, oldest first; album parts are merged.
    pub msgs: Vec<Msg>,
    pub cursor: usize,
    /// Last message shown at the bottom of the viewport...
    pub bottom: usize,
    /// ...with this many pixels of it below the viewport.
    pub shift: f32,
    /// While the list glides there, where it is drawn: the message at the
    /// bottom of the screen and the pixels of it below, like `bottom` and
    /// `shift`. Held by a message, not as pixels off from where it goes, so
    /// heights measured on the way move nothing on screen.
    pub drawn: Option<(usize, f32)>,
    /// Heights of messages as laid out (with what separates them from the
    /// one above), by id, at the list width `heights_width`.
    heights: HashMap<i64, f32>,
    heights_width: f32,
    pub loading: bool,
    /// No older history left.
    pub exhausted: bool,
    /// The newest message is loaded; false after jumping into the past.
    pub at_latest: bool,
    /// Total number of messages in the chat.
    pub total: Option<i32>,
    /// Pinned messages, newest first.
    pub pins: Vec<Msg>,
    /// Opened by moving through the chat list (`open_on_select`): nothing
    /// is read until the message pane gets focus.
    pub preview: bool,
    /// Only the messages with this hashtag are shown (`#tag`).
    pub tag: Option<String>,
    /// The chat is a discussion group, showing the comments of a post.
    pub thread: Option<CommentThread>,
    bot_start_parameter: Option<String>,
    pub bot_starting: bool,
    bot_started: bool,
    pub bot_menu_open: bool,
    pub inline_search: Option<InlineSearch>,
    reply_keyboard: (i64, Option<tg::BotKeyboard>),
    reply_keyboard_hidden: bool,
    reply_keyboard_sending: bool,
    /// The message under the cursor when the wheel last moved the list:
    /// while the cursor stays on it, the list stays where the wheel left it
    /// (no bringing a tall message back to its edge).
    wheeled: Option<i64>,
    /// The bot's app and the price of a message.
    pub extras: tg::apps::ChatExtras,
}

pub struct InlineSearch {
    request: u64,
    username: String,
    query: String,
    pub page: Option<tg::InlinePage>,
    pub busy: bool,
}

/// The comments of a channel post, shown in its discussion group.
pub struct CommentThread {
    pub channel: i64,
    pub post: i64,
    /// The thread's id in the group: the post's copy there.
    pub root: i64,
    /// The post's copy, shown above the comments once they are all loaded.
    roots: Vec<Msg>,
}

/// Which messages of the chat an open chat shows.
#[derive(Clone)]
struct Shown {
    tag: Option<String>,
    thread: i64,
}

impl Shown {
    fn keeps(&self, m: &Msg) -> bool {
        // The pinned ones are all there: they come from `OpenChat::pins`.
        if self.tag.as_deref() == Some(PINNED_TAG) {
            return false;
        }
        // A comment answers the post, should its thread be missing.
        let in_thread = self.thread == 0 || m.thread == self.thread || m.reply_to == Some(self.thread);
        self.tag.as_ref().is_none_or(|tag| tg::has_hashtag(&m.text, tag)) && in_thread
    }
}

impl OpenChat {
    /// The commands the bot has registered, as far as known.
    pub fn bot_commands(&self) -> &[tdlib_rs::types::BotCommand] {
        self.extras.commands.as_deref().unwrap_or_default()
    }

    fn new(id: i64) -> Self {
        OpenChat {
            id,
            list: ListKey::Main,
            msgs: Vec::new(),
            cursor: 0,
            bottom: 0,
            shift: 0.0,
            drawn: None,
            wheeled: None,
            extras: Default::default(),
            heights: HashMap::new(),
            heights_width: 0.0,
            loading: false,
            exhausted: false,
            at_latest: true,
            total: None,
            pins: Vec::new(),
            preview: false,
            tag: None,
            thread: None,
            bot_start_parameter: None,
            bot_starting: false,
            bot_started: false,
            bot_menu_open: false,
            inline_search: None,
            reply_keyboard: (0, None),
            reply_keyboard_hidden: false,
            reply_keyboard_sending: false,
        }
    }

    fn shown(&self) -> Shown {
        Shown {
            tag: self.tag.clone(),
            thread: self.thread_root(),
        }
    }

    /// Showing the list of pinned messages (`gP`).
    pub fn pins_only(&self) -> bool {
        self.tag.as_deref() == Some(PINNED_TAG)
    }

    /// The list of pinned messages, oldest first, the cursor on `at`.
    fn fill_pins(&mut self, at: Option<i64>) {
        self.retag(Some(PINNED_TAG.to_owned()));
        let pins = self.pins.clone();
        self.edit(|msgs| msgs.extend(pins.into_iter().rev()));
        self.exhausted = true;
        self.total = Some(self.pins.len() as i32);
        self.cursor = at.and_then(|id| self.position(id)).unwrap_or(self.msgs.len().saturating_sub(1));
        self.show_at_bottom(self.msgs.len().saturating_sub(1));
    }

    /// Message `i` just in full view at the bottom of the list.
    pub fn show_at_bottom(&mut self, i: usize) {
        self.bottom = i;
        self.shift = 0.0;
    }

    /// Height of message `i` in the list: as laid out, else estimated.
    pub fn item_height(&self, i: usize, width: f32, text_max_width: f32) -> f32 {
        self.known_height(i, width).unwrap_or_else(|| view::item_height(&self.msgs, i, width, text_max_width))
    }

    pub fn known_height(&self, i: usize, width: f32) -> Option<f32> {
        if self.heights_width != width {
            return None;
        }
        self.heights.get(&self.msgs.get(i)?.id).copied()
    }

    /// The wheel put the list where it is, and the cursor hasn't moved since.
    fn wheel_placed(&self) -> bool {
        self.wheeled.is_some() && self.wheeled == self.msgs.get(self.cursor).map(|m| m.id)
    }

    /// The messages placed to the pixel, under a screen `height` tall.
    pub fn stack(&self, width: f32, height: f32, text_max_width: f32) -> Stack {
        Stack::new((0..self.msgs.len()).map(|i| self.item_height(i, width, text_max_width)), height)
    }

    /// Where the bottom of the screen is in `stack`.
    pub fn scrolled(&self, stack: &Stack) -> f32 {
        stack.position(self.bottom, self.shift)
    }

    /// Where the bottom of the screen is drawn in `stack`: on the way to
    /// where it is scrolled while gliding there.
    pub fn drawn_at(&self, stack: &Stack) -> f32 {
        match self.drawn {
            Some((bottom, shift)) => stack.clamp(stack.position(bottom, shift)),
            None => stack.clamp(self.scrolled(stack)),
        }
    }

    /// Scroll so the bottom of the screen is at `y`.
    fn scroll_to(&mut self, stack: &Stack, y: f32) {
        (self.bottom, self.shift) = stack.anchor(y);
    }

    pub fn thread_root(&self) -> i64 {
        self.thread.as_ref().map_or(0, |t| t.root)
    }

    /// Show the messages with `tag` only (`None`: all), loaded afresh.
    fn retag(&mut self, tag: Option<String>) {
        self.tag = tag;
        self.msgs.clear();
        self.cursor = 0;
        self.show_at_bottom(0);
        self.loading = false;
        self.exhausted = false;
        self.at_latest = true;
        self.total = None;
    }

    fn at_end(&self) -> bool {
        self.cursor + 1 >= self.msgs.len()
    }

    /// Index of the message with this id, also when it is part of an album.
    pub fn position(&self, id: i64) -> Option<usize> {
        self.msgs.iter().rposition(|m| m.contains(id))
    }

    /// The first loaded message newer than `id`, if `id` itself is loaded
    /// or older ones are: otherwise what comes after it is not known yet.
    fn first_after(&self, id: i64) -> Option<usize> {
        let newest = |m: &Msg| m.members.iter().copied().fold(m.id, i64::max);
        if id != 0 && self.msgs.first().is_none_or(|m| m.id > id) {
            return None;
        }
        self.msgs.iter().position(|m| newest(m) > id)
    }

    pub fn current(&self) -> Option<&Msg> {
        self.msgs.get(self.cursor)
    }

    /// The pinned message the bar shows: the newest one at or above the
    /// cursor (the oldest one above them all), and its index in `pins`.
    pub fn shown_pin(&self) -> Option<(usize, &Msg)> {
        let i = match self.current() {
            Some(cur) => self
                .pins
                .iter()
                .position(|p| p.id <= cur.id || cur.contains(p.id))
                .unwrap_or(self.pins.len().saturating_sub(1)),
            None => 0,
        };
        self.pins.get(i).map(|p| (i, p))
    }

    /// Apply `f` to the message list while keeping the cursor and the
    /// viewport anchored to the same messages.
    /// Id of the newest message loaded: the last part of an album merged
    /// under the id of its first.
    fn newest_id(&self) -> i64 {
        self.msgs.last().map_or(0, |m| m.members.iter().copied().fold(m.id, i64::max))
    }

    fn edit(&mut self, f: impl FnOnce(&mut Vec<Msg>)) {
        let cursor = self.msgs.get(self.cursor).map(|m| m.id);
        let bottom = self.msgs.get(self.bottom).map(|m| m.id);
        let drawn = self.drawn.and_then(|(i, shift)| Some((self.msgs.get(i)?.id, shift)));
        f(&mut self.msgs);
        self.msgs.sort_by_key(|m| m.id);
        self.msgs.dedup_by_key(|m| m.id);
        merge_albums(&mut self.msgs);
        // A deleted anchor falls through to the next newer message.
        let last = self.msgs.len().saturating_sub(1);
        let find = |id: Option<i64>| {
            id.map_or(last, |id| {
                self.position(id)
                    .unwrap_or_else(|| self.msgs.partition_point(|m| m.id < id).min(last))
            })
        };
        let (cursor, bottom) = (find(cursor), find(bottom));
        let drawn = drawn.filter(|_| !self.msgs.is_empty()).map(|(id, shift)| (find(Some(id)), shift));
        self.cursor = cursor;
        self.bottom = bottom;
        self.drawn = drawn;
    }

    fn media(&self, viewer: Viewer) -> Option<&Media> {
        self.msgs.get(self.position(viewer.msg_id)?)?.media.get(viewer.item)
    }

    /// Next/previous photo or video in the chat, across albums.
    fn viewable_near(&self, from: Viewer, step: isize) -> Option<Viewer> {
        let all: Vec<Viewer> = self
            .msgs
            .iter()
            .flat_map(|m| {
                m.media
                    .iter()
                    .enumerate()
                    .filter(|(_, media)| media.viewable())
                    .map(|(item, _)| Viewer { msg_id: m.id, item })
            })
            .collect();
        let at = all.iter().position(|v| *v == from)?;
        all.get(at.checked_add_signed(step)?).copied()
    }
}

/// Add archived deleted messages. Live messages win, except ones already
/// known to be deleted: their archived copy has the media files.
fn restore_archived(msgs: &mut Vec<Msg>, records: Vec<Record>, shown: &Shown) {
    let archived: Vec<Msg> = records
        .into_iter()
        .map(Msg::from)
        .filter(|m| shown.keeps(m))
        .map(|m| m.in_thread(shown.thread))
        .collect();
    // A deleted album goes as a whole; `merge_albums` rebuilds it from parts.
    msgs.retain(|m| !m.deleted || !archived.iter().any(|a| m.contains(a.id)));
    msgs.extend(archived);
}

/// Telegram sends each album item as its own message; show them as one.
fn merge_albums(msgs: &mut Vec<Msg>) {
    let mut merged: Vec<Msg> = Vec::with_capacity(msgs.len());
    for msg in msgs.drain(..) {
        if let Some(prev) = merged.last_mut()
            && msg.album != 0
            && prev.album == msg.album
        {
            if !prev.contains(msg.id) {
                prev.absorb(msg);
            }
            continue;
        }
        merged.push(msg);
    }
    *msgs = merged;
}

/// A file of a message asked for with Enter (`Media::Document`).
pub enum Download {
    /// Being downloaded: how far, if its size is known.
    Saving(Option<f32>),
    Saved(PathBuf),
}

enum SavedFile {
    Saving(Vec<document::Action>),
    Saved(PathBuf),
}

/// A file on its way to or from Telegram, from TDLib's file updates.
#[derive(Debug, Clone, Copy)]
pub struct Transfer {
    pub done: i64,
    /// Bytes in all, exact or expected; 0 when unknown.
    total: i64,
    pub upload: bool,
}

/// Downloads smaller than this (avatars, thumbnails) come and go too fast
/// to be worth showing.
const SHOWN_DOWNLOAD: i64 = 256 * 1024;

/// What the status line shows while something loads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Busy {
    /// Files going up (`up`), down (`down`) or both; how far they all
    /// are, if their sizes are known.
    Files { count: usize, up: bool, down: bool, progress: Option<f32> },
    /// Chats, messages or search results being fetched.
    Loading,
}

fn files_busy<'a>(transfers: impl Iterator<Item = &'a Transfer>) -> Option<Busy> {
    let shown: Vec<&Transfer> = transfers.filter(|t| t.upload || t.total >= SHOWN_DOWNLOAD).collect();
    if shown.is_empty() {
        return None;
    }
    let known = shown.iter().all(|t| t.total > 0);
    let (done, total) = shown.iter().fold((0, 0), |(d, t), x| (d + x.done.min(x.total), t + x.total));
    Some(Busy::Files {
        count: shown.len(),
        up: shown.iter().any(|t| t.upload),
        down: shown.iter().any(|t| !t.upload),
        progress: known.then(|| done as f32 / total.max(1) as f32),
    })
}

#[derive(Default)]
struct ListLoad {
    loading: bool,
    exhausted: bool,
}

pub struct Status {
    pub text: String,
    pub error: bool,
}

pub struct StickerSuggestions {
    pub request: u64,
    emoji: &'static str,
    pub items: Vec<Media>,
    pub selected: Option<usize>,
}

pub struct ChatProfile {
    /// The open chat, and whose profile it is.
    of: (i64, Sender),
    request: u64,
    pub details: Option<Result<tg::ProfileDetails, String>>,
    pub history: Option<(Option<i32>, Option<i32>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileRow {
    Photo,
    /// "Open chat", for someone other than the open chat.
    Chat,
    Field(&'static str),
}

pub struct ProfileGallery {
    request: u64,
    pub photos: Vec<tg::ProfilePhoto>,
    pub index: usize,
    pub loading: bool,
    pub error: bool,
    pub next: Option<tg::ProfilePhotoCursor>,
}

struct OnlineObservation {
    at: i64,
    was_recently: bool,
}

#[derive(Default)]
struct RecentOnline {
    active: HashMap<i64, OnlineObservation>,
    last: HashMap<i64, i64>,
}

impl RecentOnline {
    /// Keep a sample if Telegram reports Recently before or after this online session.
    fn observe(&mut self, user_id: i64, before: Option<Presence>, status: &UserStatus, now: i64) -> Option<i64> {
        let at = match status {
            UserStatus::Online(online) if i64::from(online.expires) <= now => return None,
            UserStatus::Online(_) => {
                let observation = self.active.entry(user_id).or_insert(OnlineObservation {
                    at: now,
                    was_recently: before == Some(Presence::Recently),
                });
                observation.at = observation.at.max(now);
                observation.was_recently.then_some(observation.at)
            }
            UserStatus::Recently(_) => self.active.remove(&user_id).map(|observation| observation.at),
            _ => {
                self.active.remove(&user_id);
                None
            }
        }?;
        let last = self.last.entry(user_id).or_default();
        if at <= *last {
            return None;
        }
        *last = at;
        Some(at)
    }
}

pub struct App {
    cfg: Config,
    /// `:restart`: start again once closed.
    restart: bool,
    quitting: bool,
    pub call: Option<call::Call>,
    bot_callbacks: HashSet<(i64, i64)>,
    inline_request: u64,
    inline_sends: HashMap<i64, Option<tg::Draft>>,
    ring: Option<ring::Ring>,
    creating_call: bool,
    /// Pending updates of a call we already declined can still arrive.
    rejected_calls: HashSet<i32>,
    /// The time in a message last played from with `t`/`T`: message and
    /// which of its times.
    pub timecode: Option<(i64, usize)>,
    pub auth: Auth,
    pub mode: Mode,
    pub focus: Focus,
    pub chats: HashMap<i64, Chat>,
    pub users: HashMap<i64, User>,
    recent_online: RecentOnline,
    /// Who is typing or recording something, per chat; TDLib cancels
    /// each action itself when it times out.
    pub actions: HashMap<i64, Vec<(Sender, &'static str)>>,
    /// Your standing in each supergroup and channel, by supergroup id.
    memberships: HashMap<i64, Membership>,
    /// Whether the message under the cursor shows the key that pins it.
    pin_key: Option<pin::PinKey>,
    basic_group_writing: HashMap<i64, GroupWriting>,
    supergroup_writing: HashMap<i64, GroupWriting>,
    member_counts: HashMap<tg::ProfileTarget, i32>,
    ready_secret_chats: HashSet<i32>,
    /// Supergroups holding the comments of a channel, by supergroup id.
    discussions: HashSet<i64>,
    archive: Option<Archive>,
    /// Default mute duration per kind of chat.
    scope_mute: HashMap<Scope, i32>,
    /// The window has keyboard focus (no notifications for the open chat).
    focused: bool,
    search_history: History,
    command_history: History,
    /// The last frame of the message list gliding (`OpenChat::drawn`).
    glide_frame: Option<Instant>,
    pub folders: Vec<Folder>,
    pub folder: usize,
    /// Number of chats with unread messages, per folder.
    pub folder_unread: HashMap<ListKey, usize>,
    /// Remembered selection of folders that are not shown.
    folder_selection: HashMap<ListKey, i64>,
    list_load: HashMap<ListKey, ListLoad>,
    /// Files being downloaded or uploaded, by file id.
    transfers: HashMap<i32, Transfer>,
    /// Exact sizes learned after message metadata may already have been read.
    completed_file_sizes: HashMap<i32, i64>,
    /// Chat ids shown in the sidebar: current folder, filtered, sorted.
    pub list: Vec<i64>,
    list_dirty: bool,
    pub selected: Option<i64>,
    pub chat_top: usize,
    pub open: Option<OpenChat>,
    pub viewer: Option<Viewer>,
    /// Photos and videos open beside the chat instead of full screen.
    pub viewer_side: bool,
    /// The viewer beside the chat has the keys, not the chat.
    pub viewer_focused: bool,
    pub video: Option<VideoPlayback>,
    pub voice: Option<VoicePlayback>,
    /// A progress slider being dragged: what it seeks and where to.
    pub scrub: Option<(Option<(i64, usize)>, f64)>,
    /// Where voice messages and music were left when something else
    /// started, by file: they go on from a bit earlier.
    resume: HashMap<i32, Duration>,
    /// Playback speed per kind of media, remembered across restarts.
    speeds: Speeds,
    /// Of videos and voice messages, 0.0–1.0.
    volume: f64,
    /// Sound off (`m` in the viewer); `volume` stays for when it is back on.
    silent: bool,
    pub media: Store,
    /// Stickers of custom emoji reactions, by emoji id.
    pub custom_emoji: HashMap<i64, Media>,
    /// Custom emoji already asked for (in flight, found or not).
    custom_emoji_asked: HashSet<i64>,
    /// The admins behind channel posts, by (chat, message); `None` while
    /// asked for, or when Telegram doesn't tell.
    post_authors: HashMap<(i64, i64), Option<i64>>,
    /// Time base for animations: frame = (now - clock) / frame time.
    pub clock: Instant,
    pub now: Instant,
    /// Animated media is on screen, so redraw on every tick.
    animating: bool,
    pub recorder: Option<Recorder>,
    /// Message being composed, or the login field before authorization.
    pub input: Input,
    /// Length and cursor of `input` the compose box last scrolled to.
    compose_seen: (usize, usize),
    /// Messages whose spoilers were shown (Enter or a click).
    pub revealed: HashSet<i64>,
    /// Options picked (0-based) in polls with several answers, not voted yet, by message id.
    pub poll_picks: HashMap<i64, Vec<i32>>,
    pub compose: Compose,
    pub forward: Option<Forward>,
    /// Where `gf`, `gu` or opening another chat jumped from (chat,
    /// message), newest last; `Ctrl-o` goes back.
    jumps: Vec<(i64, i64)>,
    /// Where `Ctrl-o` went back from; `Ctrl-i` goes forward again.
    jumps_ahead: Vec<(i64, i64)>,
    /// The folder each chat left for another was open in, to go back there.
    jump_lists: HashMap<i64, ListKey>,
    /// Going along the jumps: opening the chat is no new jump.
    jumping: bool,
    /// Visual selection in the open chat: the message it started at.
    pub visual: Option<i64>,
    /// Messages of the open chat marked one by one with `v`, gaps allowed.
    pub marks: Vec<i64>,
    /// Chats marked with `v` to forward to, in the order marked.
    pub forward_marks: Vec<i64>,
    pub found: Option<Found>,
    /// `/` searches messages instead of filtering chats.
    pub search_messages: bool,
    pub confirm: Option<Confirm>,
    paste: PasteTarget,
    scroll_pixels: f32,
    pub cmdline: Input,
    /// Completions of the command line, shown while typing a `:` command.
    pub completion: Option<CmdCompletion>,
    pub filter: String,
    pub global: Global,
    /// The cursor of the chat list is on this message of `global`.
    pub hit: Option<usize>,
    pub pending: Pending,
    hints: Hints,
    pub text_pending: TextPending,
    /// Read mode: the message whose text has the cursor, and that text.
    pub reading: Option<(i64, Input)>,
    /// Bionic reading: the start of each word in messages bold (`:bionic`, `gb`).
    pub bionic: bool,
    pub status: Option<Status>,
    pub theme: Theme,
    typeface: fonts::Typeface,
    /// Advance of `0` in the message font at `view::TEXT`.
    pub message_ch: f32,
    /// Of the whole window, from the font size (`:font`).
    scale: f32,
    pub size: Size,
    /// The window, while it is open (closed to the tray otherwise).
    window: Option<window::Id>,
    /// The tray icon, once waybar (or another tray) shows it.
    tray: Option<tray::Handle>,
    /// Unread count last shown by the tray icon.
    tray_unread: i32,
    /// Media file id → (chat, message), to archive files once downloaded.
    file_owner: HashMap<i32, (i64, i64)>,
    /// Files downloaded with Enter (or on their way) → where they were saved.
    saved_files: HashMap<i32, SavedFile>,
    /// Files to send with the next message (pasted or picked).
    pub attachments: Vec<PathBuf>,
    /// A folder was picked (by the user or `folder` in the config).
    folder_chosen: bool,
    /// The emoji panel, while open.
    pub emoji: Option<Picker>,
    sidebar_enabled: bool,
    profile_open: bool,
    pub profile: Option<ChatProfile>,
    /// Whose profile is shown instead of the open chat's.
    pub person: Option<Sender>,
    profile_request: u64,
    pub profile_row: Option<ProfileRow>,
    pub profile_gallery: Option<ProfileGallery>,
    supergroup_usernames: HashMap<i64, String>,
    pub recent_emoji: Vec<String>,
    pub sticker_suggestions: Option<StickerSuggestions>,
    sticker_request: u64,
    /// (chat, message) of the messages we sent without sound.
    silent_sent: HashSet<(i64, i64)>,
    /// The chat (not comments) whose draft the compose line holds, and
    /// the draft Telegram was last given or had for it.
    draft_chat: Option<i64>,
    draft_sent: tg::Draft,
    /// A `SaveDraft` is on its way.
    draft_due: bool,
    /// Your own user id, 0 until known.
    pub me: i64,
    /// The Media tab of the sidebar.
    pub shared: Option<SharedPanel>,
    shared_request: u64,
    /// The picture picked in it, on its way.
    open_after: Option<shared::OpenAfter>,
    /// The Mini App open in its own window.
    mini_app: Option<apps::MiniApp>,
    app_request: u64,
    /// Its page, should there be no window for it.
    app_url: String,
    /// Your Stars, once known.
    pub stars: Option<i64>,
    /// Chats whose price for a message is paid without asking.
    agreed: HashMap<i64, i64>,
    /// Payments to ask about, the next one first.
    questions: VecDeque<Confirm>,
    /// When the last of them came up.
    asked_at: Instant,
    /// The settings, over the whole window.
    pub settings: Option<settings::Settings>,
    settings_request: u64,
    /// The code another device takes a picture of to let this one in.
    pub login_qr: Option<iced::widget::qr_code::Data>,
    /// Signing in was given up: start anew once TDLib is closed.
    login_again: bool,
}

fn window_settings(size: Size) -> window::Settings {
    window::Settings {
        size,
        icon: icon::window_icon(),
        exit_on_close_request: false,
        // The Wayland app id; other platforms have no such field.
        #[cfg(target_os = "linux")]
        platform_specific: window::settings::PlatformSpecific {
            application_id: "vimgram".into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub fn find_theme(name: &str) -> Option<Theme> {
    let wanted = normalize_name(name);
    Theme::ALL
        .iter()
        .find(|t| normalize_name(&t.to_string()) == wanted)
        .cloned()
}

/// `nvim` (the colorscheme Neovim starts with) or `nvim:name`: the
/// colorscheme to take a theme from, empty for the first.
fn nvim_scheme(name: &str) -> Option<&str> {
    let rest = name.trim().strip_prefix("nvim")?;
    (rest.is_empty() || rest.starts_with([':', ' '])).then(|| rest.trim_start_matches([':', ' ']).trim())
}

fn nvim_theme(scheme: &str) -> Task<Message> {
    let scheme = scheme.to_owned();
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || nvim::theme(&scheme))
                .await
                .map_err(|e| e.to_string())?
        },
        Message::Theme,
    )
}

const FONT_SIZES: std::ops::RangeInclusive<f32> = 8.0..=40.0;

fn font_scale(size: f32) -> f32 {
    size.clamp(*FONT_SIZES.start(), *FONT_SIZES.end()) / view::TEXT
}

/// Folder by name, ignoring case, spaces and punctuation ("личка" finds
/// "Личка").
pub fn find_folder(folders: &[Folder], name: &str) -> Option<usize> {
    let wanted = normalize_name(name);
    folders.iter().position(|f| normalize_name(&f.name) == wanted)
}

fn normalize_name(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase()
}

impl App {
    /// `hidden`: start in the tray (autostart) instead of opening the window.
    pub fn new(cfg: Config, hidden: bool) -> (Self, Task<Message>) {
        // Read before the window opens, so it never shows another theme.
        let theme = match nvim_scheme(&cfg.theme) {
            Some(scheme) => nvim::theme(scheme),
            None => Ok(find_theme(&cfg.theme).unwrap_or(Theme::TokyoNight)),
        };
        let viewer_side = cfg.viewer == config::ViewerMode::Side;
        let scale = font_scale(cfg.font_size);
        let (typeface, unknown_font) = fonts::Typeface::startup(cfg.font.as_deref());
        let message_ch = view::measure_ch();
        config::set_clock(cfg.clock);
        clipboard::clean_old_pastes();
        let archive = Archive::open(config::dirs().data_dir().join("archive.sqlite")).ok();
        let silent_sent = archive.as_ref().and_then(|a| a.silent().ok()).unwrap_or_default();
        let last_online = archive.as_ref().and_then(|a| a.last_online().ok()).unwrap_or_default();
        let mut app = App {
            restart: false,
            quitting: false,
            call: None,
            bot_callbacks: HashSet::new(),
            inline_request: 0,
            inline_sends: HashMap::new(),
            ring: None,
            creating_call: false,
            rejected_calls: HashSet::new(),
            timecode: None,
            cfg,
            auth: Auth::Starting,
            mode: Mode::Normal,
            focus: Focus::Chats,
            chats: HashMap::new(),
            users: HashMap::new(),
            recent_online: RecentOnline { last: last_online, ..RecentOnline::default() },
            actions: HashMap::new(),
            memberships: HashMap::new(),
            pin_key: None,
            basic_group_writing: HashMap::new(),
            supergroup_writing: HashMap::new(),
            member_counts: HashMap::new(),
            ready_secret_chats: HashSet::new(),
            discussions: HashSet::new(),
            archive,
            scope_mute: HashMap::new(),
            focused: true,
            search_history: load_history('/'),
            command_history: load_history(':'),
            glide_frame: None,
            folders: tg::folders(tdlib_rs::types::UpdateChatFolders::default()),
            folder: 0,
            folder_unread: HashMap::new(),
            folder_selection: HashMap::new(),
            list_load: HashMap::new(),
            list: Vec::new(),
            list_dirty: false,
            selected: None,
            chat_top: 0,
            open: None,
            viewer: None,
            viewer_side,
            viewer_focused: false,
            video: None,
            voice: None,
            scrub: None,
            resume: HashMap::new(),
            speeds: Speeds::load(),
            volume: player::load_volume(),
            silent: false,
            media: Store::default(),
            custom_emoji: HashMap::new(),
            custom_emoji_asked: HashSet::new(),
            post_authors: HashMap::new(),
            clock: Instant::now(),
            now: Instant::now(),
            animating: false,
            recorder: None,
            input: Input::default(),
            compose_seen: (0, 0),
            revealed: HashSet::new(),
            poll_picks: HashMap::new(),
            compose: Compose::New,
            forward: None,
            jumps: Vec::new(),
            jumps_ahead: Vec::new(),
            jump_lists: HashMap::new(),
            jumping: false,
            visual: None,
            marks: Vec::new(),
            forward_marks: Vec::new(),
            found: None,
            search_messages: false,
            confirm: None,
            paste: PasteTarget::Input(None),
            scroll_pixels: 0.0,
            cmdline: Input::default(),
            completion: None,
            filter: String::new(),
            global: Global::default(),
            transfers: HashMap::new(),
            completed_file_sizes: HashMap::new(),
            hit: None,
            pending: Pending::default(),
            hints: Hints::default(),
            text_pending: TextPending::default(),
            reading: None,
            bionic: config::load_bionic(),
            status: None,
            theme: theme.clone().unwrap_or(Theme::TokyoNight),
            typeface,
            message_ch,
            scale,
            size: Size::new(1200.0, 800.0),
            window: None,
            tray: None,
            tray_unread: 0,
            file_owner: HashMap::new(),
            saved_files: HashMap::new(),
            attachments: Vec::new(),
            folder_chosen: false,
            emoji: None,
            sidebar_enabled: config::load_sidebar(),
            profile_open: false,
            profile: None,
            person: None,
            profile_request: 0,
            profile_row: None,
            profile_gallery: None,
            supergroup_usernames: HashMap::new(),
            recent_emoji: emoji::load_recent(),
            sticker_suggestions: None,
            sticker_request: 0,
            silent_sent,
            draft_chat: None,
            draft_sent: tg::Draft::default(),
            draft_due: false,
            me: 0,
            shared: None,
            shared_request: 0,
            open_after: None,
            mini_app: None,
            app_request: 0,
            app_url: String::new(),
            stars: None,
            agreed: HashMap::new(),
            questions: VecDeque::new(),
            asked_at: Instant::now(),
            settings: None,
            settings_request: 0,
            login_qr: None,
            login_again: false,
        };
        if let Err(e) = theme {
            app.error(e);
        }
        if let Some(name) = unknown_font {
            app.error(format!("No font named {name}"));
        }
        let window = if hidden && app.cfg.tray { Task::none() } else { app.open_window() };
        (app, Task::batch([Task::perform(tg::start(), Message::Done), window]))
    }

    fn open_window(&mut self) -> Task<Message> {
        if let Some(id) = self.window {
            return window::gain_focus(id);
        }
        let (id, opened) = window::open(window_settings(self.size));
        self.window = Some(id);
        self.focused = true;
        opened.map(|_| Message::WindowOpened)
    }

    /// Close the window but keep running in the tray.
    fn hide_window(&mut self) -> Task<Message> {
        match self.window.take() {
            Some(id) => {
                self.focused = false;
                // Nothing plays to a closed window.
                self.stop_recording(false);
                self.stop_voice();
                self.video = None;
                self.viewer = None;
                window::close(id)
            }
            None => Task::none(),
        }
    }

    pub fn title(&self, _window: window::Id) -> String {
        match self.open.as_ref().and_then(|o| self.chats.get(&o.id)) {
            Some(chat) => format!("{} — vimgram", chat.title),
            None => "vimgram".into(),
        }
    }

    pub fn theme(&self, _window: window::Id) -> Theme {
        self.theme.clone()
    }

    pub fn scale_factor(&self, _window: window::Id) -> f32 {
        self.scale
    }

    /// Everything grows with the text. The window keeps its size on
    /// screen, so it holds less of the bigger layout.
    /// Keep a setting changed by a command in config.toml, and say so.
    fn remember(&mut self, key: &str, value: &str, done: String) {
        match config::save_setting(key, value) {
            Ok(()) => self.info(format!("{done}, saved to the config")),
            Err(e) => self.error(format!("{done}, not saved: {e}")),
        }
    }

    fn set_font_size(&mut self, size: f32) {
        let scale = font_scale(size);
        self.size = self.size * (self.scale / scale);
        self.scale = scale;
        self.scroll_chats();
        self.scroll_messages();
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let ticking = self.animating
            || self.busy().is_some()
            || self.recorder.is_some()
            || self.voice.is_some()
            || self.video.is_some()
            || self.call.is_some();
        let tick = if ticking {
            iced::time::every(TICK).map(Message::Tick)
        } else {
            Subscription::none()
        };
        Subscription::batch([
            Subscription::run(tg::updates).map(Message::Tg),
            Subscription::run(ntgcalls::events).map(Message::CallEvent),
            keyboard::listen().map(Message::Key),
            window::resize_events().map(|(_, size)| Message::Resized(size)),
            window::close_requests().map(Message::CloseRequested),
            window::close_events().map(Message::WindowClosed),
            window::events().map(|(_, event)| Message::WindowEvent(event)),
            Subscription::run(instance::listen).map(|()| Message::AnotherStart),
            if self.cfg.tray {
                Subscription::run(tray::run).map(Message::Tray)
            } else {
                Subscription::none()
            },
            tick,
            if self.cfg.channel_media_days > 0 && self.auth == Auth::Ready {
                iced::time::every(CHANNEL_CLEAN_EVERY).map(|_| Message::CleanChannelMedia)
            } else {
                Subscription::none()
            },
            if self.gliding() {
                window::frames().map(Message::Glide)
            } else {
                Subscription::none()
            },
        ])
    }

    /// Files on their way and their progress, else whether anything else
    /// is being fetched.
    pub fn busy(&self) -> Option<Busy> {
        if let Some(files) = files_busy(self.transfers.values()) {
            return Some(files);
        }
        let loading = self.open.as_ref().is_some_and(|o| o.loading)
            || self.list_load.get(&self.current_list()).is_some_and(|l| l.loading)
            || self.global.loading;
        loading.then_some(Busy::Loading)
    }

    pub fn file_status(&self, file: FileRef) -> (i64, Option<Transfer>) {
        let transfer = self.transfers.get(&file.id).copied();
        let size = self.completed_file_sizes.get(&file.id).copied()
            .or_else(|| transfer.map(|t| t.total).filter(|&size| size > 0))
            .unwrap_or(file.size);
        (size, transfer)
    }

    pub fn current_list(&self) -> ListKey {
        self.folders.get(self.folder).map_or(ListKey::Main, |f| f.key)
    }

    pub fn sender_name(&self, sender: Sender) -> &str {
        let name = match sender {
            Sender::User(id) => self.users.get(&id).map(|u| u.name.as_str()),
            Sender::Chat(id) => self.chats.get(&id).map(|c| c.title.as_str()),
        };
        name.unwrap_or("…")
    }

    /// Which admin wrote a message sent as the chat itself, if known.
    pub fn post_author<'a>(&'a self, m: &'a Msg) -> Option<&'a str> {
        if !m.signature.is_empty() {
            return Some(&m.signature);
        }
        let user = (*self.post_authors.get(&(m.chat_id, m.id))?)?;
        self.users.get(&user).map(|u| u.name.as_str())
    }

    /// An unsigned post of a channel you run, whose author was not asked for yet.
    fn wants_author(&self, m: &Msg) -> bool {
        m.signature.is_empty()
            && m.sender == Sender::Chat(m.chat_id)
            && !(m.sending || m.scheduled || m.deleted)
            && self.chats.get(&m.chat_id).is_some_and(|c| {
                c.kind == ChatKind::Channel && self.membership(c) == Some(Membership::Poster)
            })
            && !self.post_authors.contains_key(&(m.chat_id, m.id))
    }

    pub fn sender_avatar(&self, sender: Sender) -> Option<i32> {
        match sender {
            Sender::User(id) => self.users.get(&id)?.avatar,
            Sender::Chat(id) => self.chats.get(&id)?.avatar(),
        }
    }

    /// Online status of the other side of a private chat.
    pub fn presence(&self, chat_id: i64) -> Option<Presence> {
        self.chat_user(chat_id).map(|user| user.presence)
    }

    pub fn last_online_observation(&self, user_id: i64) -> Option<i64> {
        self.recent_online.last.get(&user_id).copied()
    }

    pub fn chat_user(&self, chat_id: i64) -> Option<&User> {
        let ChatKind::Private(user_id) = self.chats.get(&chat_id)?.kind else {
            return None;
        };
        self.users.get(&user_id)
    }

    pub fn chat_username(&self, chat_id: i64) -> Option<&str> {
        match &self.chats.get(&chat_id)?.source {
            ChatType::Supergroup(group) => self.supergroup_usernames.get(&group.supergroup_id).map(String::as_str),
            _ => self.chat_user(chat_id)?.username.as_deref(),
        }
    }

    pub fn chat_member_count(&self, chat: &Chat) -> Option<i32> {
        self.member_counts.get(&tg::ProfileTarget::from(&chat.source)).copied()
    }

    pub fn profile_visible(&self) -> bool {
        self.profile_open && self.auth == Auth::Ready && self.open.is_some() && self.emoji.is_none()
    }

    pub fn right_sidebar(&self) -> bool {
        self.emoji.is_some() || self.profile_visible()
    }

    /// The open chat's messages placed to the pixel, and where the bottom of
    /// the screen is over them.
    pub fn feed(&self) -> Option<(Stack, f32)> {
        let open = self.open.as_ref().filter(|o| !o.msgs.is_empty())?;
        let (width, height) = self.viewport();
        let stack = open.stack(width, height, view::text_max_width(self));
        let y = open.scrolled(&stack);
        Some((stack, y))
    }

    /// Messages of the open chat at least partly on screen.
    fn on_screen(&self) -> Option<std::ops::Range<usize>> {
        let (stack, y) = self.feed()?;
        Some(stack.visible(y))
    }

    pub fn membership(&self, chat: &Chat) -> Option<Membership> {
        self.memberships.get(&ChatKind::supergroup(&chat.source)?).copied()
    }

    /// A channel you can only read: only its owner and some admins post.
    pub fn read_only(&self, chat_id: i64) -> bool {
        self.chats
            .get(&chat_id)
            .is_some_and(|c| c.kind == ChatKind::Channel && self.membership(c) != Some(Membership::Poster))
    }

    fn writing_permissions(&self) -> WritingPermissions {
        let Some(chat) = self.open.as_ref().and_then(|open| self.chats.get(&open.id)) else {
            return WritingPermissions::NONE;
        };
        match &chat.source {
            ChatType::Private(p) if self.users.get(&p.user_id).is_none_or(|u| !u.deleted) => chat.writing,
            ChatType::Secret(s) if self.ready_secret_chats.contains(&s.secret_chat_id) => chat.writing,
            ChatType::Supergroup(s) if s.is_channel => {
                if self.membership(chat) == Some(Membership::Poster) {
                    WritingPermissions::ALL
                } else {
                    WritingPermissions::NONE
                }
            }
            ChatType::Supergroup(s) => self.supergroup_writing.get(&s.supergroup_id)
                .map_or(WritingPermissions::NONE, |rights| rights.permissions(chat.writing)),
            ChatType::BasicGroup(g) => self.basic_group_writing.get(&g.basic_group_id)
                .map_or(WritingPermissions::NONE, |rights| rights.permissions(chat.writing)),
            _ => WritingPermissions::NONE,
        }
    }

    pub fn can_write_message(&self) -> bool {
        self.auth == Auth::Ready && self.writing_permissions().text
    }

    pub fn can_focus_compose(&self) -> bool {
        self.can_write_message() && self.recorder.is_none() && self.confirm.is_none()
    }

    /// Writing in the open chat, or why not (shown as the error).
    fn may_post(&mut self) -> bool {
        let read_only = self.open.as_ref().is_some_and(|o| self.read_only(o.id));
        if read_only {
            self.error("Only the channel's admins post here (m mutes it, U unsubscribes)");
        }
        !read_only
    }

    /// The chat `m` and `U` act on: the one under the cursor in the list,
    /// otherwise the open one.
    fn chat_in_focus(&self) -> Option<&Chat> {
        let id = match self.focus {
            Focus::Chats | Focus::Folders => self.selected.or(self.open.as_ref().map(|o| o.id)),
            Focus::Messages => self.open.as_ref().map(|o| o.id),
        };
        self.chats.get(&id?)
    }

    fn toggle_mute(&mut self) -> Task<Message> {
        let Some(chat) = self.chat_in_focus() else {
            self.error("Select a chat first");
            return Task::none();
        };
        let (id, settings, muted) = (chat.id, chat.notify.clone(), self.muted(chat));
        self.info(format!("{} {}", if muted { "Unmuted" } else { "Muted" }, chat.title));
        Task::perform(tg::set_muted(id, settings, !muted), Message::Done)
    }

    /// `u`: mark the chat unread; one that is unread (or marked) is read.
    fn toggle_unread(&mut self) -> Task<Message> {
        let Some(chat) = self.chat_in_focus() else {
            self.error("Select a chat first");
            return Task::none();
        };
        let (id, title) = (chat.id, chat.title.clone());
        let task = if chat.marked {
            Task::perform(tg::set_marked_unread(id, false), Message::Done)
        } else if let Some(last) = chat.last.as_ref().filter(|_| chat.unread > 0) {
            // Viewing the newest message reads everything before it.
            Task::perform(tg::view_messages(id, vec![last.id]), Message::Done)
        } else {
            self.info(format!("Marked {title} unread"));
            return Task::perform(tg::set_marked_unread(id, true), Message::Done);
        };
        self.info(format!("Marked {title} read"));
        task
    }

    /// A marked unread chat opened (not just previewed) loses the mark.
    fn unmark(&self, chat_id: i64) -> Task<Message> {
        if self.chats.get(&chat_id).is_some_and(|c| c.marked) {
            Task::perform(tg::set_marked_unread(chat_id, false), Message::Done)
        } else {
            Task::none()
        }
    }

    fn leave_or_join(&mut self) -> Task<Message> {
        let Some(chat) = self.chat_in_focus() else {
            self.error("Select a chat first");
            return Task::none();
        };
        let (id, title) = (chat.id, chat.title.clone());
        if matches!(chat.kind, ChatKind::Private(_)) {
            self.error("Only groups and channels can be left");
            return Task::none();
        }
        if self.membership(chat) == Some(Membership::Left) {
            self.info(format!("Joined {title}"));
            return Task::perform(tg::join(id), Message::Done);
        }
        self.confirm = Some(Confirm::Leave { chat_id: id, title });
        Task::none()
    }

    pub fn muted(&self, chat: &Chat) -> bool {
        let mute_for = if chat.mute.use_default {
            self.scope_mute.get(&chat.kind.scope()).copied().unwrap_or(0)
        } else {
            chat.mute.mute_for
        };
        mute_for > 0
    }

    /// A desktop notification for an incoming message, unless unwanted.
    /// The comments under channel posts only notify of replies to you
    /// (`to_me`, which @mentions are too).
    fn notification(&self, msg: &Msg, to_me: bool) -> Task<Message> {
        if msg.outgoing || msg.scheduled {
            return Task::none();
        }
        let Some(chat) = self.chats.get(&msg.chat_id) else {
            return Task::none();
        };
        let looking = self.looking() && self.open.as_ref().is_some_and(|o| o.id == chat.id);
        let age = chrono::Utc::now().timestamp() - i64::from(msg.date);
        let comments = ChatKind::supergroup(&chat.source).is_some_and(|id| self.discussions.contains(&id));
        if looking || self.muted(chat) || age > NOTIFY_MAX_AGE || (comments && !to_me) {
            return Task::none();
        }
        let title = match chat.kind {
            ChatKind::Group => format!("{} · {}", self.sender_name(msg.sender), chat.title),
            _ => chat.title.clone(),
        };
        let body = notify::preview(&msg.summary());
        let (chat_id, avatar, msg_id) = (chat.id, chat.avatar(), msg.id);
        // Mark the window urgent too, so the compositor highlights its
        // workspace (waybar paints it red) until the window is focused.
        let attention = match self.window {
            Some(id) if !self.focused => {
                window::request_user_attention(id, Some(window::UserAttention::Informational))
            }
            _ => Task::none(),
        };
        let shown = Task::perform(
            async move {
                // The chat photo with the app icon in its corner.
                let image = match avatar {
                    Some(file) => match tg::download(file, 16).await {
                        Ok(path) => tokio::task::spawn_blocking(move || {
                            icon::notification_image(std::path::Path::new(&path))
                        })
                        .await
                        .ok()
                        .flatten(),
                        Err(_) => None,
                    },
                    None => None,
                };
                let app_icon = icon::png_path();
                let image = image.or_else(|| app_icon.clone());
                notify::show(title, body, image, app_icon, chat_id, msg_id).await
            },
            move |clicked| {
                if clicked {
                    Message::NotificationClicked(chat_id)
                } else {
                    Message::Done(Ok(()))
                }
            },
        );
        Task::batch([attention, shown])
    }

    /// Archive messages, and their media files as they get downloaded.
    fn archive_save(&mut self, msgs: &[Msg]) {
        let Some(archive) = &self.archive else { return };
        archive.save(msgs);
        for msg in msgs.iter().filter(|m| !m.deleted && !m.scheduled) {
            for (file_id, path) in &msg.local_files {
                archive.link(msg.chat_id, msg.id, *file_id, path.clone());
            }
            for media in &msg.media {
                for (file_id, _) in media.files() {
                    self.file_owner.insert(file_id, (msg.chat_id, msg.id));
                }
            }
        }
    }

    /// Delete media of channels not opened for `channel_media_days` (when
    /// that is not 0).
    fn clean_channel_media(&self) -> Task<Message> {
        let days = self.cfg.channel_media_days;
        if days == 0 {
            return Task::none();
        }
        Task::perform(tg::clean_channel_media(days), Message::ChannelMediaCleaned)
    }

    /// Download the media of an incoming message right away (in private
    /// chats and groups), so it is archived even if deleted unseen.
    fn prefetch(&self, msg: &Msg) -> Task<Message> {
        let channel = self.chats.get(&msg.chat_id).is_none_or(|c| c.kind == ChatKind::Channel);
        if msg.outgoing || channel || self.archive.is_none() {
            return Task::none();
        }
        let limit = i64::from(self.cfg.prefetch_mb) * 1024 * 1024;
        Task::batch(
            msg.media
                .iter()
                // Files wait for Enter: they can be any size, and most are never opened.
                .filter(|m| !matches!(m, Media::Document { .. }))
                .flat_map(Media::files)
                .filter(|&(_, size)| size <= limit)
                .map(|(file, _)| Task::perform(tg::prefetch(file), |_| Message::Done(Ok(())))),
        )
    }

    /// Bring back messages deleted in `lo..=hi` that the archive remembers.
    fn load_archived(&self, chat_id: i64, lo: i64, hi: i64) -> Task<Message> {
        let Some(archive) = self.archive.clone() else {
            return Task::none();
        };
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || archive.deleted_between(chat_id, lo, hi))
                    .await
                    .map_err(|e| e.to_string())?
            },
            move |result| Message::Archived { chat_id, result },
        )
    }

    fn load_pinned(chat_id: i64) -> Task<Message> {
        Task::perform(tg::pins(chat_id), move |result| Message::Pinned { chat_id, result })
    }

    pub fn selected_index(&self) -> Option<usize> {
        let id = self.selected?;
        self.list.iter().position(|&c| c == id)
    }

    /// Row of the chat list cursor: a chat, or a found message below them.
    pub fn cursor_row(&self) -> Option<usize> {
        match self.hit {
            Some(i) => Some(self.list.len() + i),
            None => self.selected_index(),
        }
    }

    /// Rows of the chat list: chats, then the messages found.
    pub fn rows(&self) -> usize {
        self.list.len() + self.global.hits()
    }

    fn current_hit(&self) -> Option<&Msg> {
        self.global.hit(self.hit?)
    }

    /// Size of the message list, which shrinks with the compose box.
    pub fn viewport(&self) -> (f32, f32) {
        // A channel you can't post in has a one-line bar instead.
        let read_only = self.open.as_ref().is_some_and(|o| self.read_only(o.id));
        let empty = Input::default();
        view::messages_viewport(
            self.size,
            if read_only { &empty } else { &self.input },
            !read_only && view::has_banner(self),
            self.shows_pinned_bar(),
            self.right_sidebar(),
            self.media_bars(),
            self.side_viewer(),
            self.sticker_suggestions.as_ref().is_some_and(|s| !s.items.is_empty()),
            view::bot_controls_height(self),
        )
    }

    pub fn media_bars(&self) -> usize {
        usize::from(self.playing_elsewhere().is_some()) + usize::from(self.call.is_some())
    }

    pub fn shows_pinned_bar(&self) -> bool {
        self.open.as_ref().is_some_and(|o| !o.pins.is_empty() && !o.pins_only())
    }

    /// A photo or video is open beside the chat.
    pub fn side_viewer(&self) -> bool {
        self.viewer_side && self.viewer_media().is_some()
    }

    /// Keys go to the photo or video viewer (always, when it is full screen).
    pub fn viewer_keys(&self) -> bool {
        self.viewer.is_some() && (self.viewer_focused || !self.viewer_side)
    }

    pub fn viewer_media(&self) -> Option<&Media> {
        self.open.as_ref()?.media(self.viewer?)
    }

    fn info(&mut self, text: impl Into<String>) {
        self.status = Some(Status { text: text.into(), error: false });
    }

    fn error(&mut self, text: impl Into<String>) {
        self.status = Some(Status { text: text.into(), error: true });
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.handle(message);
        self.sync_ring();
        self.sync_emoji();
        let profile = Task::batch([self.sync_profile(), self.sync_shared(), self.open_awaited()]);
        self.ask_next();
        let stickers = self.refresh_sticker_suggestions();
        let keyboard = self.sync_reply_keyboard();
        self.sync_hints();
        let read = self.end_preview();
        let follow = self.follow_compose_cursor();
        let draft = self.draft_changed();
        // Whatever changed, make sure what is on screen gets downloaded.
        Task::batch([task, profile, stickers, keyboard, read, follow, draft, self.sync_pin_key(), self.fetch_visible(), self.sync_tray()])
    }

    fn suggestion_emoji(&self) -> Option<&'static str> {
        if !matches!(self.mode, Mode::Normal | Mode::Insert | Mode::Text)
            || (self.mode == Mode::Normal && self.focus != Focus::Messages)
            || self.forward.is_some()
            || matches!(self.compose, Compose::Edit(_))
            || !self.attachments.is_empty()
            || self.emoji.as_ref().is_some_and(|p| p.react.is_some())
            || self.profile_row.is_some()
            || self.shared_focused()
            || self.viewer_keys()
            || !self.can_write_message()
            || !self.writing_permissions().stickers
        {
            return None;
        }
        emoji::single(self.input.as_str())
    }

    fn refresh_sticker_suggestions(&mut self) -> Task<Message> {
        let Some((emoji, chat_id)) = self.suggestion_emoji().zip(self.open.as_ref().map(|o| o.id)) else {
            self.sticker_suggestions = None;
            return Task::none();
        };
        if self.sticker_suggestions.as_ref().is_some_and(|s| s.emoji == emoji) {
            return Task::none();
        }
        self.sticker_request += 1;
        let request = self.sticker_request;
        self.sticker_suggestions = Some(StickerSuggestions { request, emoji, items: Vec::new(), selected: None });
        Task::perform(tg::matching_stickers(chat_id, emoji.to_owned(), STICKER_SUGGESTION_LIMIT), move |result| {
            Message::SuggestedStickers { request, public: false, result }
        })
    }

    fn suggested_stickers(&mut self, request: u64, public: bool, result: Result<Vec<Media>, String>) -> Task<Message> {
        let emoji = self.suggestion_emoji();
        let Some(suggestions) = self.sticker_suggestions.as_mut()
            .filter(|s| s.request == request && Some(s.emoji) == emoji)
        else {
            return Task::none();
        };
        for sticker in result.unwrap_or_default() {
            if !suggestions.items.iter().any(|s| s.inline_file() == sticker.inline_file()) {
                suggestions.items.push(sticker);
                if suggestions.items.len() == STICKER_SUGGESTION_LIMIT as usize {
                    break;
                }
            }
        }
        if public || suggestions.items.len() == STICKER_SUGGESTION_LIMIT as usize {
            return Task::none();
        }
        Task::perform(tg::public_stickers(suggestions.emoji.to_owned(), STICKER_SUGGESTION_LIMIT), move |result| {
            Message::SuggestedStickers { request, public: true, result }
        })
    }

    fn send_suggested_sticker(&mut self, request: u64, file_id: i32) -> Task<Message> {
        let Some(emoji) = self.suggestion_emoji() else {
            return Task::none();
        };
        let Some(Media::Sticker { file, .. }) = self.sticker_suggestions.as_ref()
            .filter(|s| s.request == request && s.emoji == emoji)
            .and_then(|s| s.items.iter().find(|item| item.inline_file() == Some(file_id)))
        else {
            return Task::none();
        };
        let Some(open) = &self.open else {
            return Task::none();
        };
        let options = SendOptions {
            thread: open.thread_root(),
            reply_to: match self.compose {
                Compose::Reply(id) => Some(id),
                _ => None,
            },
            ..SendOptions::default()
        };
        let (chat_id, file) = (open.id, *file);
        self.input.clear();
        self.compose = Compose::New;
        if self.mode == Mode::Text {
            self.mode = Mode::Normal;
        }
        Task::perform(tg::send_sticker(chat_id, file, emoji.to_owned(), self.priced(chat_id, options)), Message::Done)
    }

    /// The compose line as the chat's draft; not while it edits a message
    /// or holds a forward's comment.
    fn current_draft(&self) -> Option<tg::Draft> {
        let reply_to = match self.compose {
            _ if self.forward.is_some() => return None,
            Compose::Edit(_) => return None,
            Compose::New => None,
            Compose::Reply(id) => Some(id),
        };
        Some(tg::Draft { text: self.input.as_str().to_owned(), reply_to })
    }

    /// A changed draft goes to Telegram `DRAFT_DELAY` after the change,
    /// with whatever was written by then.
    fn draft_changed(&mut self) -> Task<Message> {
        if self.draft_due || self.draft_chat.is_none() || self.current_draft().is_none_or(|d| d == self.draft_sent) {
            return Task::none();
        }
        self.draft_due = true;
        Task::perform(tokio::time::sleep(DRAFT_DELAY), |()| Message::SaveDraft)
    }

    fn save_draft(&mut self) -> Task<Message> {
        let (Some(chat_id), Some(draft)) = (self.draft_chat, self.current_draft()) else {
            return Task::none();
        };
        if let Some(pending) = self.inline_sends.get_mut(&chat_id) {
            *pending = Some(draft.clone());
        }
        if draft == self.draft_sent {
            return Task::none();
        }
        self.draft_sent = draft.clone();
        Task::perform(tg::set_draft(chat_id, draft), Message::Done)
    }

    /// Keep the cursor line in view when the compose text is longer than
    /// its box.
    fn follow_compose_cursor(&mut self) -> Task<Message> {
        let text = self.input.as_str();
        let (before, _) = self.input.split();
        let seen = (text.len(), before.len());
        if seen == self.compose_seen {
            return Task::none();
        }
        self.compose_seen = seen;
        let width = view::compose_text_width(self.size, self.right_sidebar(), self.side_viewer());
        let total = view::compose_lines(text, width);
        let shown = total.min(view::MAX_COMPOSE_LINES);
        if total <= shown {
            return Task::none();
        }
        // The cursor's line at the bottom of the box, or as low as it gets.
        let line = view::compose_cursor_line(text, before.len(), width) + 1;
        let top = line.saturating_sub(shown).min(total - shown);
        iced::widget::operation::snap_to(COMPOSE_ID, RelativeOffset { x: 0.0, y: top as f32 / (total - shown) as f32 })
    }

    /// A previewed chat whose messages got focus is read like an opened one.
    fn end_preview(&mut self) -> Task<Message> {
        match self.open.as_mut() {
            Some(open) if open.preview && self.focus == Focus::Messages => {
                open.preview = false;
                let id = open.id;
                Task::batch([self.view_visible(), self.unmark(id)])
            }
            _ => Task::none(),
        }
    }

    /// With `open_on_select`, open the chat the cursor stopped on.
    fn schedule_preview(&self) -> Task<Message> {
        match self.selected {
            Some(id) if self.cfg.open_on_select && self.hit.is_none() && self.open.as_ref().is_none_or(|o| o.id != id) => {
                Task::perform(tokio::time::sleep(PREVIEW_DELAY), move |()| Message::PreviewChat(id))
            }
            _ => Task::none(),
        }
    }

    /// Unread chats (not muted, not archived) for the tray icon.
    fn sync_tray(&mut self) -> Task<Message> {
        let Some(tray) = &self.tray else {
            return Task::none();
        };
        let unread = self
            .chats
            .values()
            .filter(|c| c.is_unread() && c.order(ListKey::Main).is_some() && !self.muted(c))
            .count() as i32;
        if unread == self.tray_unread {
            return Task::none();
        }
        self.tray_unread = unread;
        Task::perform(tray.clone().set_unread(unread), |()| Message::Done(Ok(())))
    }

    /// The open chat and the message under the cursor, as a jump.
    fn here(&self) -> Option<(i64, i64)> {
        let open = self.open.as_ref().filter(|o| o.thread.is_none())?;
        Some((open.id, open.current()?.id))
    }

    /// A new jump from `from`: `Ctrl-o` comes back to it.
    fn remember_jump(&mut self, from: (i64, i64)) {
        if self.jumps.last() != Some(&from) {
            self.jumps.push(from);
        }
        self.jumps_ahead.clear();
    }

    /// `Ctrl-o` / `Ctrl-i`: to a chat and message of the jump list, in the
    /// folder the chat was open in.
    fn go_jump(&mut self, (chat_id, msg_id): (i64, i64)) -> Task<Message> {
        if self.open.as_ref().is_some_and(|o| o.id == chat_id && o.thread.is_none()) {
            return self.jump_to_message(msg_id);
        }
        let folder = self
            .jump_lists
            .get(&chat_id)
            .filter(|&&list| self.chats.get(&chat_id).is_some_and(|c| c.order(list).is_some()))
            .and_then(|&list| self.folders.iter().position(|f| f.key == list));
        let load = match folder {
            Some(folder) => {
                self.clear_filter();
                self.switch_folder(folder)
            }
            None => Task::none(),
        };
        if self.list.contains(&chat_id) {
            self.hit = None;
            self.selected = Some(chat_id);
            self.scroll_chats();
        }
        self.jumping = true;
        let open = self.open_chat_at(chat_id, Some(msg_id));
        self.jumping = false;
        Task::batch([load, open])
    }

    /// `gu` / `gk`: the topmost private chat (or channel) with unread
    /// messages, in the folder it is in, at its first unread message.
    fn first_unread(&mut self, channel: bool) -> Task<Message> {
        let found = self
            .chats
            .values()
            .filter(|c| c.is_unread() && matches!(c.kind, ChatKind::Channel) == channel)
            .filter(|c| channel || matches!(c.kind, ChatKind::Private(_)))
            .filter_map(|c| Some((c.order(ListKey::Main)?, c.id, c.read_inbox)))
            .max();
        let Some((_, chat_id, read)) = found else {
            self.info(if channel { "No unread channels" } else { "No unread private chats" });
            return Task::none();
        };
        // Its own folder rather than all chats; the open one if it's there.
        let chat = &self.chats[&chat_id];
        let folder = if chat.order(self.current_list()).is_some() {
            self.folder
        } else {
            self.folders
                .iter()
                .position(|f| matches!(f.key, ListKey::Folder(_)) && chat.order(f.key).is_some())
                .or_else(|| self.folders.iter().position(|f| f.key == ListKey::Main))
                .unwrap_or(self.folder)
        };
        self.clear_filter();
        let load = self.switch_folder(folder);
        self.hit = None;
        self.selected = Some(chat_id);
        self.scroll_chats();
        let open = self.open_chat_near(chat_id, Some((read, true)));
        Task::batch([load, open])
    }

    /// Select a chat in the sidebar, switching to the main list if the
    /// current folder doesn't have it.
    fn select_chat(&mut self, chat_id: i64) {
        if !self.list.contains(&chat_id) {
            self.folder = 0;
            self.clear_filter();
        }
        self.hit = None;
        self.selected = Some(chat_id);
        self.scroll_chats();
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tg(updates) => {
                let tasks: Vec<_> = updates.into_iter().map(|u| self.on_update(u)).collect();
                self.refresh_list();
                Task::batch(tasks)
            }
            Message::CallEvent(event) => self.on_call_event(event),
            Message::CallCreated(result) => self.on_call_created(result),
            Message::CallAnswered(id, result) => self.on_call_answered(id, result),
            Message::CallDiscarded(id, result) => self.on_call_discarded(id, result),
            Message::CallEngine(id, result) => self.on_call_engine(id, result),
            Message::CallSignaling(id, result) => {
                match (self.current_call(id), result) {
                    (Some(_), Err(error)) => self.hang_up_call(Some(error)),
                    _ => Task::none(),
                }
            }
            Message::CallMuted(id, muted, result) => {
                if let Some(call) = self.current_call(id) {
                    call.mute_pending = false;
                    match result {
                        Ok(()) => call.muted = muted,
                        Err(error) => self.error(error),
                    }
                }
                Task::none()
            }
            Message::CallAnswer => self.answer_call(),
            Message::CallHangUp => self.hang_up_call(None),
            Message::CallMic => self.toggle_call_mic(),
            Message::CallOpenChat(user) if !self.chats.contains_key(&user) => {
                Task::perform(tg::private_chat(user), Message::CallChatOpened)
            }
            Message::CallOpenChat(id) | Message::CallChatOpened(Ok(id)) => {
                self.handle(Message::NotificationClicked(id))
            }
            Message::CallChatOpened(Err(error)) => {
                self.error(error);
                Task::none()
            }
            Message::Key(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                text,
                ..
            }) => self.on_key(&key, physical_key, modifiers, text.as_deref()),
            Message::Key(_) => Task::none(),
            Message::Resized(size) => {
                self.size = size;
                self.scroll_chats();
                self.scroll_messages();
                Task::none()
            }
            Message::History { chat_id, tag, thread, newer, result } => {
                if self.open.as_ref().is_some_and(|o| o.tag != tag || o.thread_root() != thread) {
                    return Task::none();
                }
                self.on_history(chat_id, newer, result)
            }
            Message::ThreadOpened { channel, post, result } => match result {
                Ok(thread) if self.open.as_ref().is_some_and(|o| o.id == channel) => {
                    self.open_thread(channel, post, thread)
                }
                Ok(_) => Task::none(),
                Err(e) => {
                    self.error(format!("Can't open the comments: {e}"));
                    Task::none()
                }
            },
            Message::OpenComments(msg_id) => {
                self.select_message(msg_id);
                self.open_comments()
            }
            Message::Window { chat_id, target, after, result } => self.on_window(chat_id, target, after, result),
            Message::Count { chat_id, tag, result } => {
                if let Some(open) = self.open.as_mut().filter(|o| o.id == chat_id && o.tag == tag) {
                    open.total = result.ok();
                }
                Task::none()
            }
            Message::Found { chat_id, query, result } => {
                if self.open.as_ref().is_none_or(|o| o.id != chat_id) {
                    return Task::none();
                }
                match result {
                    Ok((ids, _)) if ids.is_empty() => {
                        self.found = None;
                        self.error(format!("Pattern not found: {query}"));
                        Task::none()
                    }
                    Ok((ids, total)) => {
                        let first = ids[0];
                        self.found = Some(Found { query, pins: false, ids, total, index: 0 });
                        self.show_match();
                        self.jump_to_message(first)
                    }
                    Err(e) => {
                        self.error(e);
                        Task::none()
                    }
                }
            }
            Message::DateFound { chat_id, result } => match result {
                Ok(id) if self.open.as_ref().is_some_and(|o| o.id == chat_id) => {
                    self.jump_to_message(id)
                }
                Ok(_) => Task::none(),
                Err(e) => {
                    self.error(e);
                    Task::none()
                }
            },
            Message::ChatsLoaded(list, result) => {
                let state = self.list_load.entry(list).or_default();
                state.loading = false;
                match result {
                    // TDLib answers 404 once the whole list is loaded.
                    Err(e) if e.ends_with("(404)") => state.exhausted = true,
                    Err(e) => self.error(e),
                    Ok(()) => {}
                }
                Task::none()
            }
            Message::Downloaded { file_id, result } => {
                let job = match result {
                    Ok(path) => self.media.downloaded(file_id, path),
                    Err(_) => {
                        self.media.failed(file_id);
                        None
                    }
                };
                match job {
                    Some(job) => Task::perform(media::decode(job), move |result| {
                        Message::Decoded { file_id, result }
                    }),
                    None => Task::none(),
                }
            }
            Message::Decoded { file_id, result } => {
                match result {
                    Ok(shared) => self.media.decoded(file_id, &shared),
                    Err(e) => self.error(e),
                }
                Task::none()
            }
            Message::PlayFile { file_id, result } => self.on_play_file(file_id, result),
            Message::VideoReady { file_id, result } => {
                if let Some(playback) = self.video.as_mut().filter(|p| p.file_id == file_id) {
                    match result {
                        Ok(shared) => {
                            playback.movie = shared.take();
                            if let Some(at) = playback.start
                                && let Some(movie) = playback.movie.as_mut()
                                && movie.seek(at).is_ok()
                            {
                                playback.start = None;
                            }
                        }
                        Err(e) => {
                            let e = format!("Cannot play video: {e}");
                            // What the media server answered, if it did not send the file.
                            let why = tg::media_trouble();
                            playback.error = Some(why.iter().fold(e.clone(), |e, why| format!("{e}\n{why}")));
                            self.error(why.iter().fold(e, |e, why| format!("{e}; {why}")));
                        }
                    }
                }
                Task::none()
            }
            Message::Archived { chat_id, result } => {
                match result {
                    Ok(records) if !records.is_empty() => {
                        if let Some(open) = self.open.as_mut().filter(|o| o.id == chat_id) {
                            let shown = open.shown();
                            open.edit(|msgs| restore_archived(msgs, records, &shown));
                            self.scroll_messages();
                        }
                    }
                    Ok(_) => {}
                    Err(e) => self.error(format!("Archive: {e}")),
                }
                Task::none()
            }
            Message::Versions { chat_id, id, result } => {
                match result {
                    Ok(versions) if versions.len() > 1 => {
                        if let Some(open) = self.open.as_mut().filter(|o| o.id == chat_id)
                            && let Some(i) = open.position(id)
                        {
                            open.msgs[i].versions = versions;
                            self.scroll_messages();
                        }
                    }
                    Ok(_) => self.error("No earlier text: the client didn't see the message before it was edited"),
                    Err(e) => self.error(format!("Archive: {e}")),
                }
                Task::none()
            }
            Message::PollOption(id, option) => return self.poll_click(id, option),
            Message::PollVote(id) => {
                let picks = self.poll_picks.get(&id).cloned().unwrap_or_default();
                return self.vote(id, picks);
            }
            Message::PollWho(id) => return self.toggle_voters(id),
            Message::PickCompletion(i) => {
                if self.mode == Mode::Command {
                    self.accept_completion(i);
                }
                Task::none()
            }
            Message::PollVoters(chat_id, id, found) => {
                match found {
                    Ok(found) => self.show_voters(chat_id, id, &found),
                    Err(e) => self.error(format!("Voters: {e}")),
                }
                Task::none()
            }
            Message::ToggleVersions(id) => {
                self.select_message(id);
                self.toggle_versions()
            }
            Message::Pinned { chat_id, result } => {
                if let Some(open) = self.open.as_mut().filter(|o| o.id == chat_id) {
                    open.pins = result.unwrap_or_default();
                    if open.pins_only() {
                        let at = open.current().map(|m| m.id);
                        open.fill_pins(at);
                    }
                    let ids: Vec<i64> = open.pins.iter().map(|p| p.id).collect();
                    // Going through them with n/N: through the new ones.
                    if let Some(found) = self.found.as_mut().filter(|f| f.pins) {
                        let at = found.ids.get(found.index).copied();
                        found.index = ids.iter().position(|&id| Some(id) == at).unwrap_or(0);
                        found.total = ids.len() as i32;
                        found.ids = ids;
                        if found.ids.is_empty() {
                            self.found = None;
                        }
                    }
                }
                self.scroll_messages();
                Task::none()
            }
            Message::JumpPinned => self.jump_pinned(),
            Message::CanPin { chat_id, msg_id, can } => {
                self.on_can_pin(chat_id, msg_id, can);
                Task::none()
            }
            Message::PinAsked { chat_id, msg_id, result } => self.on_pin_asked(chat_id, msg_id, result),
            Message::Settings(event) => self.on_settings(event),
            Message::ListPinned => self.list_pinned(),
            Message::Picked(paths) => {
                self.attach(paths);
                Task::none()
            }
            Message::FileSaved { file, result } => {
                let Some(SavedFile::Saving(actions)) = self.saved_files.remove(&file) else {
                    return Task::none();
                };
                match result {
                    Ok(path) => {
                        self.info(format!("Saved to {}", config::tilde(&path)));
                        self.saved_files.insert(file, SavedFile::Saved(path.clone()));
                        Task::batch(actions.into_iter().map(|action| Self::open_document(path.clone(), action)))
                    }
                    Err(e) => {
                        self.error(format!("Download: {e}"));
                        Task::none()
                    }
                }
            }
            Message::DocumentOpened(result) => {
                match result {
                    Ok(true) => {}
                    Ok(false) => self.info("Opened containing folder"),
                    Err(e) => self.error(format!("Open file: {e}")),
                }
                Task::none()
            }
            Message::Exported(result) => {
                match result {
                    Ok((path, count)) => {
                        self.info(format!("Exported {} messages to {}", tg::fmt_count(count), path.display()))
                    }
                    Err(e) => self.error(format!("Export failed: {e}")),
                }
                Task::none()
            }
            Message::WindowEvent(event) => {
                match event {
                    window::Event::Focused => {
                        self.focused = true;
                        return self.view_visible();
                    }
                    window::Event::Unfocused => self.focused = false,
                    _ => {}
                }
                Task::none()
            }
            Message::WindowOpened => {
                self.scroll_messages();
                Task::none()
            }
            Message::WindowClosed(id) => {
                if self.window == Some(id) {
                    self.window = None;
                    self.focused = false;
                }
                // Without a tray there is no way back: quit.
                if self.window.is_none() && self.tray.is_none() {
                    return self.handle(Message::Quit);
                }
                Task::none()
            }
            Message::CloseRequested(id) if self.window != Some(id) => window::close(id),
            Message::CloseRequested(_) => {
                if self.tray.is_some() && self.cfg.close_to_tray {
                    self.hide_window()
                } else {
                    self.handle(Message::Quit)
                }
            }
            Message::Tray(tray::Output::Ready(handle)) => {
                self.tray = Some(handle.clone());
                self.tray_unread = 0;
                self.list_dirty = true;
                self.refresh_list();
                Task::none()
            }
            Message::Tray(tray::Output::Failed(e)) => {
                eprintln!("vimgram: no tray icon: {e}");
                // Started hidden but nothing can show us: open the window.
                if self.window.is_none() { self.open_window() } else { Task::none() }
            }
            Message::Tray(tray::Output::Event(event)) => match event {
                tray::Event::Toggle if self.window.is_some() && self.focused => self.hide_window(),
                tray::Event::Toggle | tray::Event::Show => self.open_window(),
                tray::Event::Quit => self.handle(Message::Quit),
            },
            Message::AnotherStart => {
                if self.window.is_some() {
                    instance::raise();
                }
                self.open_window()
            }
            Message::NotificationClicked(chat_id) => {
                let window = self.open_window();
                if self.auth != Auth::Ready {
                    return window;
                }
                self.select_chat(chat_id);
                Task::batch([window, self.open_chat(chat_id)])
            }
            Message::CacheCleaned(result) => {
                match result {
                    Ok(freed) if freed > 0 => self.info(format!("Cache: freed {:.1} MB", freed as f64 / 1e6)),
                    Ok(_) => {}
                    Err(e) => self.error(format!("Cache cleanup: {e}")),
                }
                Task::none()
            }
            Message::CleanChannelMedia => self.clean_channel_media(),
            Message::ChannelMediaCleaned(result) => {
                match result {
                    Ok((mut channels, freed)) => {
                        // Channels whose files TDLib no longer has may still
                        // have links in the archive.
                        channels.extend(self.chats.values().filter(|c| c.kind == ChatKind::Channel).map(|c| c.id));
                        channels.sort_unstable();
                        channels.dedup();
                        if let Some(archive) = &self.archive {
                            archive.prune(channels, i64::from(self.cfg.channel_media_days));
                        }
                        if freed > 0 {
                            self.info(format!("Channel media: freed {:.1} MB", freed as f64 / 1e6));
                        }
                    }
                    Err(e) => self.error(format!("Channel media cleanup: {e}")),
                }
                Task::none()
            }
            Message::Autostart(result) => {
                match result {
                    Ok(text) => self.info(text),
                    Err(e) => self.error(format!("Autostart: {e}")),
                }
                Task::none()
            }
            Message::Clip(Ok(Clip::Text(text))) => self.on_paste(Some(text)),
            Message::Clip(Ok(Clip::Files(paths))) => {
                match self.paste {
                    PasteTarget::Cmdline => {
                        let text: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                        return self.on_paste(Some(text.join(" ")));
                    }
                    PasteTarget::Settings => return self.paste_files_in_settings(paths),
                    PasteTarget::Input(_) => self.attach(paths),
                }
                Task::none()
            }
            Message::Clip(Ok(Clip::Empty)) => {
                self.error("Clipboard is empty");
                Task::none()
            }
            // No wl-paste (or not Wayland): plain text through iced.
            Message::Clip(Err(_)) => iced::clipboard::read().map(Message::Paste),
            Message::JumpPlaying => self.act(Action::JumpPlaying),
            Message::NextMedia { chat_id, after, music, next } => self.play_next(chat_id, after, music, next),
            Message::PauseVoice => {
                if let Some(audio) = self.voice.as_mut().and_then(|v| v.audio.as_mut()) {
                    audio.toggle_pause();
                }
                Task::none()
            }
            Message::StopVoice => {
                self.stop_voice();
                self.scroll_messages();
                Task::none()
            }
            Message::ShowEmoji => self.act(Action::Emoji),
            Message::ShowProfile => self.act(Action::Profile),
            Message::ShowAuthor(msg_id) => {
                self.select_message(msg_id);
                self.show_author()
            }
            Message::ShowReplyAuthor { msg_id, reply_to } => {
                self.select_message(msg_id);
                self.show_reply_author(msg_id, reply_to)
            }
            Message::ReplyAuthor { from, result } => self.on_reply_author(from, result),
            Message::OpenPersonChat => self.open_person_chat(),
            Message::ShowShared => self.act(Action::Shared),
            Message::SharedKind(kind) => self.set_shared_kind(kind),
            Message::ClickShared(index) => self.click_shared(index),
            Message::SharedCounts { chat_id, thread, counts } => {
                self.on_shared_counts(chat_id, thread, counts);
                Task::none()
            }
            Message::SharedPage { request, result } => self.on_shared_page(request, result),
            Message::AppOpened { id, result } => self.on_app_opened(id, result),
            Message::AppEvent(id, event) => self.on_app_event(id, event),
            Message::AppAnswer(id, answer) => self.on_app_result(id, answer),
            Message::OpenChatApp => self.open_chat_app(),
            Message::ChatExtras(chat_id, extras) => {
                if let Some(open) = self.open.as_mut().filter(|open| open.id == chat_id) {
                    open.extras = extras;
                }
                Task::none()
            }
            Message::BillReady(result) => self.on_bill(result),
            Message::Paid { bill, result } => self.on_paid(&bill, result),
            Message::StarBalance { show, result } => self.on_star_balance(show, result),
            Message::OwnChat(result) => self.on_own_chat(result),
            Message::EditProfileRow(row) => {
                self.viewer_focused = false;
                self.edit_profile_row(row).unwrap_or_else(Task::none)
            }
            Message::AvatarPicked(path) => path.map_or_else(Task::none, |path| self.set_avatar(path)),
            Message::AccountChanged(what, result) => self.on_account_changed(what, result),
            Message::SupergroupMemberCount(id, count) => {
                if let Some(count) = count.filter(|count| *count > 0) {
                    self.member_counts.entry(tg::ProfileTarget::Supergroup(id)).or_insert(count);
                }
                Task::none()
            }
            Message::SelectProfileRow(row) => {
                if self.profile_visible() {
                    self.profile_row = Some(row);
                    self.viewer_focused = false;
                }
                Task::none()
            }
            Message::OpenProfilePhotos => self.open_profile_photos(),
            Message::ProfilePhotos { request, advance, result } => self.on_profile_photos(request, advance, result),
            Message::ProfileDetails { request, result } => {
                if let Some(profile) = self.profile.as_mut().filter(|profile| profile.request == request) {
                    profile.details = Some(result);
                }
                Task::none()
            }
            Message::ProfileHistory { request, count, first } => {
                if let Some(profile) = self.profile.as_mut().filter(|profile| profile.request == request) {
                    profile.history = Some((count, first));
                }
                Task::none()
            }
            Message::EmojiTab(tab) => {
                if let Some(picker) = self.emoji.as_mut() {
                    picker.set_tab(tab);
                }
                Task::none()
            }
            Message::EmojiPick(e) => self.pick_emoji(e),
            Message::SuggestedStickers { request, public, result } => self.suggested_stickers(request, public, result),
            Message::SendSuggestedSticker { request, file } => self.send_suggested_sticker(request, file),
            Message::CustomEmoji(result) => match result {
                Ok(found) => {
                    self.custom_emoji.extend(found);
                    self.fetch_visible()
                }
                Err(e) => {
                    self.error(format!("Custom emoji: {e}"));
                    Task::none()
                }
            },
            Message::PostAuthor { chat_id, msg_id, result } => {
                // Not an error to show: the post just stays unsigned.
                if let Ok(user) = result {
                    self.post_authors.insert((chat_id, msg_id), Some(user));
                }
                Task::none()
            }
            Message::Reactions { chat_id, msg_id, result } => {
                match result {
                    _ if self.open.as_ref().is_none_or(|o| o.id != chat_id) => {}
                    Ok(mut choices) => {
                        // Reactions already put stay removable even when no longer offered.
                        let msg = self.open.as_ref().and_then(|o| o.position(msg_id).map(|i| &o.msgs[i]));
                        for r in msg.into_iter().flat_map(|m| &m.reactions).filter(|r| r.chosen) {
                            if let ReactionKind::Emoji(e) = &r.kind
                                && !choices.contains(e)
                            {
                                choices.insert(0, e.clone());
                            }
                        }
                        if choices.is_empty() {
                            self.error("No reactions allowed here");
                        } else {
                            self.emoji = Some(Picker::reactions(React { chat_id, msg_id, choices }));
                            self.scroll_messages();
                        }
                    }
                    Err(e) => self.error(format!("Reactions: {e}")),
                }
                Task::none()
            }
            Message::ToggleReaction { msg_id, kind } => match kind {
                ReactionKind::Emoji(e) => self.toggle_reaction(msg_id, e),
                kind => {
                    let Some(chat_id) = self.open.as_ref().map(|o| o.id) else {
                        return Task::none();
                    };
                    let chosen = self.reaction_chosen(msg_id, &kind);
                    if chosen {
                        Task::perform(tg::remove_reaction(chat_id, msg_id, kind), Message::Done)
                    } else {
                        self.error("Only emoji reactions can be put from here");
                        Task::none()
                    }
                }
            },
            Message::Measured(heights) => {
                self.on_measured(heights);
                Task::none()
            }
            Message::Glide(now) => {
                let dt = self.glide_frame.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
                self.glide_frame = Some(now);
                self.glide_step((-dt / GLIDE_TIME).exp());
                Task::none()
            }
            Message::Paste(text) => self.on_paste(text),
            Message::ClickFolder(index) => {
                self.unfocus_sidebar();
                self.viewer_focused = false;
                self.switch_folder(index)
            }
            Message::FocusViewer => {
                self.unfocus_sidebar();
                self.viewer_focused = true;
                Task::none()
            }
            Message::ClickChat(id) => {
                self.unfocus_sidebar();
                self.viewer_focused = false;
                self.selected = Some(id);
                self.hit = None;
                self.focus = Focus::Chats;
                self.act(Action::Open)
            }
            Message::ClickCompose => self.focus_compose(),
            Message::ClickHit(i) => {
                self.unfocus_sidebar();
                self.viewer_focused = false;
                self.hit = Some(i);
                self.focus = Focus::Chats;
                self.act(Action::Open)
            }
            Message::GlobalSearch(query) => self.search_global(query),
            Message::GlobalFound { query, result } => self.on_global(query, result),
            Message::GlobalMore { query, result } => {
                self.on_more_hits(query, result);
                Task::none()
            }
            Message::PostsFound { query, result } => {
                self.on_posts(query, result);
                Task::none()
            }
            Message::SelectMsg(id) => {
                self.select_message(id);
                Task::none()
            }
            Message::SeekVoice { msg_id, item, fraction } => self.seek_media(Some((msg_id, item)), fraction),
            Message::Scrub(target, fraction) => {
                self.scrub = Some((target, fraction.clamp(0.0, 1.0)));
                Task::none()
            }
            Message::ScrubDone => match self.scrub.take() {
                Some((target, fraction)) => self.seek_media(target, fraction),
                None => Task::none(),
            },
            Message::ClickMedia { msg_id, item } => {
                self.select_message(msg_id);
                if self.reveal(msg_id) {
                    return Task::none();
                }
                self.activate_media(msg_id, item)
            }
            Message::Scroll(pane, delta) => self.on_scroll(pane, delta),
            Message::OpenLink(url) => self.open_link(url),
            Message::CopyText(text) => {
                self.info("Copied to clipboard");
                iced::clipboard::write(text)
            }
            Message::RevealSpoiler(id) => {
                self.reveal(id);
                Task::none()
            }
            Message::PlayTimecode(id, index) => self.play_timecode(id, index),
            Message::SendBotCommand(chat_id, text) => self.send_bot_command(chat_id, text),
            Message::StartBot => self.start_bot(),
            Message::BotStarted(chat_id, parameter, result) => {
                if let Some(open) = self.open.as_mut().filter(|open| open.id == chat_id) {
                    open.bot_starting = false;
                    if result.is_ok() {
                        open.bot_started = true;
                        if open.bot_start_parameter.as_ref() == Some(&parameter) {
                            open.bot_start_parameter = None;
                        }
                    }
                }
                self.handle(Message::Done(result))
            }
            Message::ToggleBotMenu => self.toggle_bot_menu(),
            Message::BotCommands(chat_id, result) => {
                match (self.open.as_mut().filter(|open| open.id == chat_id), result) {
                    (Some(open), Ok(commands)) => {
                        open.extras.commands = Some(commands);
                        if !open.bot_menu_open {
                            return self.toggle_bot_menu();
                        }
                    }
                    (Some(_), Err(e)) => self.error(e),
                    (None, _) => {}
                }
                Task::none()
            }
            Message::InlineBotButton { chat_id, id, index } => self.inline_bot_button(chat_id, id, index),
            Message::BotCallback { chat_id, id, result } => {
                self.bot_callbacks.remove(&(chat_id, id));
                if !self.open.as_ref().is_some_and(|open| open.id == chat_id) {
                    return Task::none();
                }
                match result {
                    Ok(answer) => {
                        let task = if answer.url.is_empty() { Task::none() } else { self.open_link(answer.url) };
                        if !answer.text.is_empty() {
                            if answer.show_alert && self.mode == Mode::Normal && self.confirm.is_none() {
                                self.confirm = Some(Confirm::BotAlert(answer.text));
                            } else {
                                self.info(answer.text);
                            }
                        }
                        task
                    }
                    Err(e) => self.handle(Message::Done(Err(e))),
                }
            }
            Message::InlineResults { request, result } => {
                if let Some(search) = self.open.as_mut().and_then(|open| open.inline_search.as_mut())
                    .filter(|search| search.request == request)
                {
                    search.busy = false;
                    match result {
                        Ok(page) => search.page = Some(page),
                        Err(error) => {
                            if search.page.is_none() {
                                self.open.as_mut().unwrap().inline_search = None;
                            }
                            self.error(error);
                        }
                    }
                }
                Task::none()
            }
            Message::SendInlineResult { query_id, index } => self.send_inline_result(query_id, index),
            Message::InlineResultSent { chat_id, request, result } => {
                let draft = self.inline_sends.remove(&chat_id).flatten();
                if let Some(open) = self.open.as_mut()
                    && let Some(search) = open.inline_search.as_mut().filter(|search| search.request == request)
                {
                    search.busy = false;
                    if result.is_ok() {
                        open.inline_search = None;
                    }
                }
                if result.is_ok() {
                    // TDLib clears the chat draft when sending an inline result.
                    if self.draft_chat == Some(chat_id) && self.current_draft().is_some() {
                        self.draft_sent = tg::Draft::default();
                        return self.save_draft();
                    }
                    if let Some(draft) = draft.filter(|draft| !draft.text.trim().is_empty())
                        && self.chats.get(&chat_id).is_some_and(|chat| chat.draft.text.is_empty())
                    {
                        return Task::perform(tg::set_draft(chat_id, draft), Message::Done);
                    }
                }
                self.handle(Message::Done(result))
            }
            Message::InlineNext => self.inline_next(),
            Message::CloseInline => {
                if let Some(open) = &mut self.open {
                    open.inline_search = None;
                }
                Task::none()
            }
            Message::ToggleBotKeyboard => {
                if let Some(open) = self.open.as_mut().filter(|open| open.reply_keyboard.1.is_some()) {
                    let blocked = open.inline_search.is_some() || open.bot_menu_open;
                    open.inline_search = None;
                    open.bot_menu_open = false;
                    open.reply_keyboard_hidden = !blocked && !open.reply_keyboard_hidden;
                }
                Task::none()
            }
            Message::BotKeyboardLoaded(chat_id, id, result) => {
                if let Some(open) = self.open.as_mut().filter(|open| open.id == chat_id && open.reply_keyboard.0 == id)
                    && open.reply_keyboard.1.is_none()
                {
                    open.reply_keyboard.1 = result.ok().flatten();
                }
                Task::none()
            }
            Message::ReplyBotButton { chat_id, id, index } => self.reply_bot_button(chat_id, id, index),
            Message::BotKeyboardSent { chat_id, id, hide, result } => {
                if let Some(open) = self.open.as_mut().filter(|open| open.id == chat_id && open.reply_keyboard.0 == id) {
                    open.reply_keyboard_sending = false;
                    if hide && result.is_ok() {
                        open.reply_keyboard_hidden = true;
                    }
                }
                self.handle(Message::Done(result))
            }
            Message::ToLatest => self.to_latest(),
            Message::LinkResolved { from, result } => match result {
                Ok(target) => {
                    if let Some(from) = from
                        && matches!(target, tg::LinkTarget::Chat(..) | tg::LinkTarget::Bot { .. })
                    {
                        self.remember_jump(from);
                    }
                    match target {
                        tg::LinkTarget::App { source, title, bot, ask: true } => {
                            self.status = None;
                            self.confirm = Some(Confirm::OpenApp { source, title, bot });
                            Task::none()
                        }
                        tg::LinkTarget::App { source, title, .. } => self.open_app(source, title),
                        tg::LinkTarget::Invoice(name) => self.ask_to_pay(tg::stars::Invoice::Name(name)),
                        tg::LinkTarget::Chat(chat_id, msg_id) => self.open_chat_at(chat_id, msg_id),
                        tg::LinkTarget::Bot { chat_id, user_id, parameter, autostart } => {
                            let open = self.open_chat_at(chat_id, None);
                            let start = self.open.as_mut().filter(|open| open.id == chat_id);
                            if let Some(start) = start {
                                start.bot_start_parameter = Some(parameter);
                                if autostart {
                                    return Task::batch([open, self.start_bot_as(user_id)]);
                                }
                            }
                            open
                        }
                    }
                }
                Err(e) => {
                    self.error(format!("Can't open the link: {e}"));
                    Task::none()
                }
            },
            Message::ClickSource(msg_id) => {
                self.select_message(msg_id);
                self.go_to_source()
            }
            Message::GoTo { from, msg_id, result } => match result {
                Ok(chat_id) => {
                    self.remember_jump(from);
                    self.open_chat_at(chat_id, msg_id)
                }
                Err(e) => {
                    self.error(format!("Can't open the chat: {e}"));
                    Task::none()
                }
            },
            Message::PreviewChat(id) => {
                let still_here = self.selected == Some(id) && self.hit.is_none() && self.focus == Focus::Chats;
                if !still_here || self.forward.is_some() || self.auth != Auth::Ready || self.open.as_ref().is_some_and(|o| o.id == id) {
                    return Task::none();
                }
                let task = self.open_chat_as(id, None, true);
                self.focus = Focus::Chats;
                task
            }
            Message::Tick(now) => {
                self.now = now;
                self.poll_players()
            }
            Message::Done(Ok(())) => Task::none(),
            Message::Done(Err(e)) => {
                self.error(e);
                Task::none()
            }
            Message::SaveDraft => {
                self.draft_due = false;
                self.save_draft()
            }
            Message::Theme(theme) => {
                match theme {
                    Ok(theme) => self.theme = theme,
                    Err(e) => self.error(e),
                }
                Task::none()
            }
            Message::Quit => {
                if self.quitting {
                    return Task::none();
                }
                self.quitting = true;
                let had_call = self.call.is_some();
                let hang_up = if had_call { self.hang_up_call(None) } else { Task::none() };
                // Commit what the archive has queued before TDLib closes.
                if let Some(archive) = &self.archive {
                    archive.flush();
                }
                self.stop_recording(false);
                self.voice = None;
                self.video = None;
                self.info("Closing…");
                let window = self.window.take().map_or_else(Task::none, window::close);
                // The last second of writing, before TDLib closes.
                let close = self.save_draft().chain(Task::perform(tg::close(), |()| Message::Exit));
                let close = if had_call {
                    // Give discardCall a chance to go out before closing TDLib,
                    // including when createCall has yet to return its id.
                    Task::future(async { tokio::time::sleep(Duration::from_millis(250)).await }).discard().chain(close)
                } else {
                    close
                };
                Task::batch([hang_up, window, close])
            }
            Message::Exit => {
                if self.restart
                    && let Err(e) = instance::start_again()
                {
                    eprintln!("vimgram: cannot start again: {e}");
                }
                iced::exit()
            }
        }
    }

    pub fn call_name(&self, user: i64) -> &str {
        self.users.get(&user).map(|user| user.name.as_str()).filter(|name| !name.is_empty())
            .or_else(|| self.chats.get(&user).map(|chat| chat.title.as_str()))
            .unwrap_or("Unknown caller")
    }

    fn sync_ring(&mut self) {
        let incoming = self.call.as_ref().filter(|call| call.id.is_some()).and_then(|call| match call.phase {
            Phase::Ringing => Some(true),
            Phase::Calling => Some(false),
            _ => None,
        });
        if self.ring.as_ref().map(|ring| ring.incoming) != incoming {
            self.ring = None;
            self.ring = incoming.map(ring::Ring::start);
        }
    }

    fn start_call(&mut self) -> Task<Message> {
        if self.call.is_some() || self.creating_call {
            self.error("A call is already in progress");
            return Task::none();
        }
        let peer = self.open.as_ref().filter(|open| open.thread.is_none())
            .and_then(|open| self.chats.get(&open.id))
            .and_then(|chat| if let ChatType::Private(peer) = &chat.source { Some(peer.user_id) } else { None });
        let Some(user) = peer.filter(|id| self.users.get(id).is_some_and(|user| !user.bot && !user.deleted)) else {
            self.error("Open a private chat with a person to call");
            return Task::none();
        };
        let call = call::Call::new(None, user, true);
        let create = call::create(user, call.canceled.clone());
        self.call = Some(call);
        self.creating_call = true;
        Task::perform(create, Message::CallCreated)
    }

    fn on_call_created(&mut self, result: Result<i32, String>) -> Task<Message> {
        self.creating_call = false;
        let Some(call) = self.call.as_mut().filter(|call| call.outgoing && call.id.is_none()) else {
            return Task::none();
        };
        match result {
            Ok(id) => {
                call.id = Some(id);
                if call.phase == Phase::Ending {
                    return Self::discard_call(id, call.local_error, call.duration(), None);
                }
            }
            Err(error) => {
                if call.phase != Phase::Ending {
                    self.error(error);
                }
                self.call = None;
            }
        }
        Task::none()
    }

    fn current_call(&mut self, id: i32) -> Option<&mut call::Call> {
        self.call.as_mut().filter(|call| call.id == Some(id) && call.phase != Phase::Ending)
    }

    fn answer_call(&mut self) -> Task<Message> {
        let Some(call) = &mut self.call else {
            self.error("No call");
            return Task::none();
        };
        let Some(id) = call.id.filter(|_| call.phase == Phase::Ringing) else {
            self.error("No incoming call");
            return Task::none();
        };
        call.phase = Phase::Connecting;
        Task::perform(call::answer(id, call.canceled.clone()), move |result| Message::CallAnswered(id, result))
    }

    fn on_call_answered(&mut self, id: i32, result: Result<(), String>) -> Task<Message> {
        if let Err(error) = result
            && let Some(call) = self.current_call(id).filter(|call| !call.media_started)
        {
            call.phase = Phase::Ringing;
            self.error(error);
        }
        Task::none()
    }

    fn discard_call(id: i32, disconnected: bool, duration: u64, media_user: Option<i64>) -> Task<Message> {
        Task::perform(call::discard(id, disconnected, duration, media_user), move |result| Message::CallDiscarded(id, result))
    }

    fn stop_call_media(call: &mut call::Call) -> Task<Message> {
        if let Some(id) = call.id
            && std::mem::take(&mut call.media_started)
        {
            return Task::perform(call::stop_media(id, call.user_id), |result| {
                if let Err(error) = result {
                    eprintln!("vimgram: cannot stop call media: {error}");
                }
                Message::Done(Ok(()))
            });
        }
        Task::none()
    }

    fn hang_up_call(&mut self, error: Option<String>) -> Task<Message> {
        let Some(call) = &mut self.call else {
            self.error("No call");
            return Task::none();
        };
        if call.phase == Phase::Ending {
            return Task::none();
        }
        call.end();
        call.local_error = error.is_some();
        ntgcalls::note(&format!("hang up call {:?}: {}", call.id, error.as_deref().unwrap_or("by the user")));
        let discard = call.id.map_or_else(Task::none, |id| {
            Self::discard_call(id, call.local_error, call.duration(), call.media_started.then_some(call.user_id))
        });
        if let Some(error) = error {
            self.error(error);
        }
        discard
    }

    fn on_call_discarded(&mut self, id: i32, result: Result<(), String>) -> Task<Message> {
        if let Err(error) = result
            && self.call.as_ref().is_some_and(|call| call.id == Some(id) && call.phase == Phase::Ending)
        {
            let call = self.call.take();
            self.rejected_calls.insert(id);
            if !self.quitting && call.is_some_and(|call| !call.local_error) {
                self.error(error);
            }
        }
        Task::none()
    }

    fn toggle_call_mic(&mut self) -> Task<Message> {
        let Some(call) = &mut self.call else {
            self.error("No call");
            return Task::none();
        };
        let Some(id) = call.id.filter(|_| call.can_mute()) else {
            self.error("Call audio is not ready");
            return Task::none();
        };
        if call.mute_pending {
            return Task::none();
        }
        call.mute_pending = true;
        let muted = !call.muted;
        Task::perform(call::set_muted(id, call.user_id, muted), move |result| Message::CallMuted(id, muted, result))
    }

    fn on_call_update(&mut self, update: tdlib_rs::types::Call) -> Task<Message> {
        let id = update.id;
        let terminal = matches!(update.state, CallState::Discarded(_) | CallState::Error(_));
        if self.rejected_calls.contains(&id) {
            if terminal {
                self.rejected_calls.remove(&id);
            }
            return Task::none();
        }

        // updateCall can arrive ahead of the createCall reply.
        if let Some(call) = &mut self.call
            && call.id.is_none() && call.outgoing && update.is_outgoing && call.user_id == update.user_id
        {
            call.id = Some(id);
            if call.phase == Phase::Ending && !terminal && !matches!(update.state, CallState::HangingUp) {
                return Self::discard_call(id, call.local_error, call.duration(), None);
            }
        }
        if let Some(call) = self.call.as_mut().filter(|call| call.id == Some(id)) {
            return match call.update(update.state) {
                call::Update::None => Task::none(),
                call::Update::Start(ready) => {
                    let start = call::start_media(
                        call, id, ready, self.cfg.call_microphone.clone(), self.cfg.call_speaker.clone(),
                    );
                    Task::perform(start, move |result| Message::CallEngine(id, result))
                }
                call::Update::Stop => Self::stop_call_media(call),
                call::Update::End(text) => {
                    ntgcalls::note(&format!("call {id} ended: {text}"));
                    call.end();
                    let stop = Self::stop_call_media(call);
                    if !self.quitting && !call.local_error {
                        self.info(text);
                    }
                    self.call = None;
                    stop
                }
            };
        }

        if update.is_outgoing || !matches!(update.state, CallState::Pending(_)) {
            return Task::none();
        }
        let user = update.user_id;
        // A video call rings like any other and is answered with voice only.
        if self.call.is_some() || self.quitting {
            self.rejected_calls.insert(id);
            if !self.quitting {
                let name = self.call_name(user);
                self.info(format!("Missed call from {name} (busy)"));
            }
            return Self::discard_call(id, false, 0, None);
        }
        self.call = Some(call::Call::new(Some(id), user, false));
        if self.looking() {
            return Task::none();
        }
        let name = self.call_name(user).to_owned();
        Task::perform(notify::call("Incoming call".into(), name, None), move |clicked| {
            if clicked { Message::CallOpenChat(user) } else { Message::Done(Ok(())) }
        })
    }

    fn on_call_engine(&mut self, id: i32, result: Result<(), String>) -> Task<Message> {
        let Some(call) = self.current_call(id) else { return Task::none() };
        match result {
            Ok(()) => {
                let queued = call.signaling.connected();
                if queued.is_empty() {
                    Task::none()
                } else {
                    Self::deliver_call_signaling(id, call.user_id, queued)
                }
            }
            Err(error) => self.hang_up_call(Some(error)),
        }
    }

    fn deliver_call_signaling(id: i32, user: i64, packets: Vec<Vec<u8>>) -> Task<Message> {
        Task::perform(call::receive_signaling(id, user, packets), move |result| Message::CallSignaling(id, result))
    }

    fn on_call_signaling(&mut self, update: tdlib_rs::types::UpdateNewCallSignalingData) -> Task<Message> {
        let id = update.call_id;
        let Some(call) = self.current_call(id) else { return Task::none() };
        match call::decode_signaling(&update.data) {
            Ok(data) => call.signaling.push(data).map_or_else(Task::none, |data| {
                Self::deliver_call_signaling(id, call.user_id, vec![data])
            }),
            Err(error) => self.hang_up_call(Some(error)),
        }
    }

    fn on_call_event(&mut self, event: ntgcalls::Event) -> Task<Message> {
        use ntgcalls::{ConnState, Event};
        match event {
            Event::Signaling { call_id, user_id, data }
                if self.current_call(call_id).is_some_and(|call| call.user_id == user_id) =>
            {
                Task::perform(call::send_signaling(call_id, data), move |result| Message::CallSignaling(call_id, result))
            }
            Event::Connection { call_id, user_id, state } => {
                let Some(call) = self.current_call(call_id).filter(|call| call.user_id == user_id) else {
                    return Task::none();
                };
                match state {
                    ConnState::Connecting => call.phase = Phase::Connecting,
                    ConnState::Connected => {
                        let first = call.connected_at.is_none();
                        call.connected();
                        if first {
                            ntgcalls::note(&format!("call {call_id} connected"));
                            return Task::perform(call::log_streams(call_id, user_id), |()| Message::Done(Ok(())));
                        }
                    }
                    ConnState::Failed | ConnState::Timeout => {
                        return self.hang_up_call(Some("Call failed: no connection".into()));
                    }
                    ConnState::Closed => {}
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    // ---- TDLib updates -------------------------------------------------

    fn observe_presence(&mut self, user_id: i64, before: Option<Presence>, status: &UserStatus) {
        let now = chrono::Utc::now().timestamp();
        if let Some(at) = self.recent_online.observe(user_id, before, status, now)
            && let Some(archive) = &self.archive
        {
            archive.record_online(user_id, at);
        }
    }

    fn on_update(&mut self, update: Update) -> Task<Message> {
        match update {
            Update::AuthorizationState(u) => return self.on_auth(u.authorization_state),
            Update::Call(u) => return self.on_call_update(u.call),
            Update::NewCallSignalingData(u) => return self.on_call_signaling(u),
            Update::NewChat(u) => {
                let c = u.chat;
                let last = c.last_message.map(Msg::from);
                if let Some(last) = &last {
                    self.archive_save(std::slice::from_ref(last));
                }
                let mut chat = Chat {
                    id: c.id,
                    title: c.title,
                    kind: ChatKind::of(&c.r#type),
                    last,
                    unread: c.unread_count,
                    marked: c.is_marked_as_unread,
                    read_outbox: c.last_read_outbox_message_id,
                    read_inbox: c.last_read_inbox_message_id,
                    mute: Mute::of(&c.notification_settings),
                    notify: c.notification_settings.clone(),
                    source: c.r#type,
                    writing: WritingPermissions::of(&c.permissions),
                    reply_markup_id: c.reply_markup_message_id,
                    positions: HashMap::new(),
                    photo: chat_photo(c.photo.as_ref()),
                    draft: tg::Draft::of(c.draft_message.as_ref()),
                };
                for p in &c.positions {
                    chat.set_position(p);
                }
                self.chats.insert(c.id, chat);
                self.list_dirty = true;
            }
            Update::ChatDraftMessage(u) => {
                if let Some(chat) = self.chats.get_mut(&u.chat_id) {
                    chat.draft = tg::Draft::of(u.draft_message.as_ref());
                }
            }
            Update::ChatReplyMarkup(u) => {
                if let Some(chat) = self.chats.get_mut(&u.chat_id) {
                    chat.reply_markup_id = u.reply_markup_message_id;
                }
            }
            Update::ChatPermissions(u) => {
                if let Some(chat) = self.chats.get_mut(&u.chat_id) {
                    chat.writing = WritingPermissions::of(&u.permissions);
                }
            }
            Update::ChatTitle(u) => {
                if let Some(chat) = self.chats.get_mut(&u.chat_id) {
                    chat.title = u.title;
                    self.list_dirty = true;
                }
            }
            Update::ChatPhoto(u) => {
                if let Some(chat) = self.chats.get_mut(&u.chat_id) {
                    chat.photo = chat_photo(u.photo.as_ref());
                }
            }
            Update::ChatPosition(u) => {
                if let Some(chat) = self.chats.get_mut(&u.chat_id) {
                    chat.set_position(&u.position);
                    self.list_dirty = true;
                }
            }
            Update::ChatLastMessage(u) => {
                let last = u.last_message.map(Msg::from);
                if let Some(last) = &last {
                    self.archive_save(std::slice::from_ref(last));
                }
                if let Some(chat) = self.chats.get_mut(&u.chat_id) {
                    chat.last = last;
                    for p in &u.positions {
                        chat.set_position(p);
                    }
                    self.list_dirty = true;
                }
            }
            Update::ChatReadOutbox(u) => {
                if let Some(chat) = self.chats.get_mut(&u.chat_id) {
                    chat.read_outbox = u.last_read_outbox_message_id;
                }
            }
            Update::ChatNotificationSettings(u) => {
                if let Some(chat) = self.chats.get_mut(&u.chat_id) {
                    chat.mute = Mute::of(&u.notification_settings);
                    chat.notify = u.notification_settings;
                }
            }
            Update::ScopeNotificationSettings(u) => {
                self.scope_mute.insert(Scope::of(&u.scope), u.notification_settings.mute_for);
            }
            Update::UserStatus(u) => {
                let before = self.users.get(&u.user_id).map(|user| user.presence);
                self.observe_presence(u.user_id, before, &u.status);
                if let Some(user) = self.users.get_mut(&u.user_id) {
                    user.presence = Presence::of(&u.status);
                }
            }
            Update::ChatAction(u) => {
                let sender = Sender::from(&u.sender_id);
                let acting = self.actions.entry(u.chat_id).or_default();
                acting.retain(|(s, _)| *s != sender);
                match tg::action_label(&u.action) {
                    Some(label) => acting.push((sender, label)),
                    None if acting.is_empty() => {
                        self.actions.remove(&u.chat_id);
                    }
                    None => {}
                }
            }
            Update::MessageIsPinned(u) => {
                if self.open.as_ref().is_some_and(|o| o.id == u.chat_id) {
                    return Self::load_pinned(u.chat_id);
                }
            }
            Update::ChatIsMarkedAsUnread(u) => {
                if let Some(chat) = self.chats.get_mut(&u.chat_id) {
                    chat.marked = u.is_marked_as_unread;
                    self.list_dirty = true;
                }
            }
            Update::ChatReadInbox(u) => {
                if let Some(chat) = self.chats.get_mut(&u.chat_id) {
                    chat.unread = u.unread_count;
                    chat.read_inbox = u.last_read_inbox_message_id;
                    self.list_dirty = true;
                }
                // Read here or on another device: its notifications go away.
                let up_to = u.last_read_inbox_message_id;
                return Task::perform(notify::withdraw(u.chat_id, up_to), |()| Message::Done(Ok(())));
            }
            Update::ChatFolders(u) => {
                let current = self.current_list();
                self.folders = tg::folders(u);
                self.folder = self
                    .folders
                    .iter()
                    .position(|f| f.key == current)
                    .unwrap_or(0);
                self.list_dirty = true;
                // Start in the configured folder (`folder = "…"`).
                if !self.folder_chosen
                    && let Some(i) = self.cfg.folder.as_deref().and_then(|name| find_folder(&self.folders, name))
                {
                    self.folder_chosen = true;
                    self.folder = i;
                    return self.load_more_chats();
                }
            }
            Update::User(u) => {
                let user = User::from(&u.user);
                let before = self.users.get(&u.user.id).map(|user| user.presence);
                if before != Some(user.presence) {
                    self.observe_presence(u.user.id, before, &u.user.status);
                }
                self.users.insert(u.user.id, user);
            }
            Update::Supergroup(u) => {
                if u.supergroup.member_count > 0 {
                    self.member_counts.insert(tg::ProfileTarget::Supergroup(u.supergroup.id), u.supergroup.member_count);
                }
                if let Some(username) = tg::primary_username(u.supergroup.usernames.as_ref()) {
                    self.supergroup_usernames.insert(u.supergroup.id, username);
                } else {
                    self.supergroup_usernames.remove(&u.supergroup.id);
                }
                self.memberships.insert(u.supergroup.id, Membership::of(&u.supergroup.status));
                self.supergroup_writing.insert(u.supergroup.id, GroupWriting::of(
                    &u.supergroup.status, !u.supergroup.join_to_send_messages, u.supergroup.is_broadcast_group,
                ));
                if u.supergroup.has_linked_chat && !u.supergroup.is_channel {
                    self.discussions.insert(u.supergroup.id);
                } else {
                    self.discussions.remove(&u.supergroup.id);
                }
            }
            Update::BasicGroup(u) => {
                let group = u.basic_group;
                self.member_counts.insert(tg::ProfileTarget::BasicGroup(group.id), group.member_count);
                let rights = if group.is_active {
                    GroupWriting::of(&group.status, false, false)
                } else {
                    GroupWriting::Denied
                };
                self.basic_group_writing.insert(group.id, rights);
            }
            Update::SupergroupFullInfo(u) => {
                if u.supergroup_full_info.member_count > 0 {
                    self.member_counts.insert(tg::ProfileTarget::Supergroup(u.supergroup_id), u.supergroup_full_info.member_count);
                }
            }
            Update::SecretChat(u) => {
                let secret = u.secret_chat;
                if matches!(secret.state, tdlib_rs::enums::SecretChatState::Ready) {
                    self.ready_secret_chats.insert(secret.id);
                } else {
                    self.ready_secret_chats.remove(&secret.id);
                }
            }
            Update::NewMessage(u) => {
                // Replies to your messages count as mentions too.
                let to_me = u.message.contains_unread_mention;
                let msg = Msg::from(u.message);
                self.archive_save(std::slice::from_ref(&msg));
                let notify = self.notification(&msg, to_me);
                let prefetch = self.prefetch(&msg);
                return Task::batch([notify, prefetch, self.on_new_message(msg)]);
            }
            Update::MessageSendSucceeded(u) => {
                let msg = Msg::from(u.message);
                if tg::sent_silently(msg.chat_id, u.old_message_id) {
                    self.silent_sent.insert((msg.chat_id, msg.id));
                    if let Some(archive) = &self.archive {
                        archive.mark_silent(msg.chat_id, msg.id);
                    }
                }
                self.archive_save(std::slice::from_ref(&msg));
                if let Some(open) = self.open.as_mut().filter(|o| o.id == msg.chat_id)
                    && (open.shown().keeps(&msg) || open.position(u.old_message_id).is_some())
                {
                    let msg = msg.in_thread(open.thread_root());
                    let follow = open.at_end();
                    open.edit(|msgs| {
                        msgs.retain(|m| m.id != u.old_message_id);
                        msgs.push(msg);
                    });
                    if follow {
                        open.cursor = open.msgs.len() - 1;
                        open.show_at_bottom(open.cursor);
                    }
                }
            }
            Update::MessageSendFailed(u) => self.on_send_failed(u),
            Update::OwnedStarCount(u) => self.stars = Some(u.star_amount.star_count),
            Update::Option(u) if u.name == "my_id" => {
                if let tdlib_rs::enums::OptionValue::Integer(id) = u.value {
                    self.me = id.value;
                }
            }
            Update::MessageContent(u) => {
                // Kept for every chat, open or not: Telegram keeps only the last text.
                if let Some(archive) = &self.archive
                    && tg::editable(&u.new_content)
                {
                    // `outgoing` only matters for calls.
                    archive.edited(u.chat_id, u.message_id, tg::message_text(&u.new_content, false));
                }
                if let Some(open) = self.open.as_mut().filter(|o| o.id == u.chat_id)
                    && let Some(i) = open.position(u.message_id)
                    && open.msgs[i].members.len() == 1
                {
                    let msg = &mut open.msgs[i];
                    let shown_voters = msg.poll.as_ref().map(poll_voters_shown).unwrap_or_default();
                    msg.media = tg::media(&u.new_content);
                    if tg::stars::is_paid(&u.new_content) {
                        msg.bot_buttons.retain(|row| !row.iter().any(|button| button.action == tg::BotAction::Buy));
                    }
                    msg.text = tg::message_text(&u.new_content, msg.outgoing);
                    msg.links = tg::content_links(&u.new_content, &msg.text);
                    msg.styles = tg::content_styles(&u.new_content, &msg.text);
                    msg.spoiler = tg::media_spoiler(&u.new_content);
                    msg.preview = tg::link_preview(&u.new_content);
                    // Votes arrive here too: the poll is replaced, and it is no edit
                    // (`editable` is false for it, `edited` stays as it was).
                    msg.poll = tg::poll(&u.new_content);
                    // Who voted stays shown, and is asked for again: a vote came.
                    let mut tasks = Vec::new();
                    if let Some(poll) = msg.poll.as_mut().filter(|_| !shown_voters.is_empty()) {
                        for (option, who) in poll.options.iter_mut().zip(shown_voters) {
                            option.who = who;
                        }
                        tasks.push(voters_task(u.chat_id, u.message_id, poll.options.len()));
                    }
                    let msg = msg.clone();
                    self.archive_save(std::slice::from_ref(&msg));
                    // The history shown gets the new text too.
                    if !msg.versions.is_empty() {
                        tasks.push(self.load_versions(&msg));
                    }
                    return Task::batch(tasks);
                }
            }
            // Listened on another device, or by the recipient.
            Update::MessageContentOpened(u) => {
                if let Some(open) = self.open.as_mut().filter(|o| o.id == u.chat_id)
                    && let Some(i) = open.position(u.message_id)
                {
                    open.msgs[i].media.iter_mut().for_each(Media::set_listened);
                }
            }
            Update::MessageInteractionInfo(u) => {
                if let Some(open) = self.open.as_mut().filter(|o| o.id == u.chat_id)
                    && let Some(i) = open.position(u.message_id)
                {
                    let reactions = tg::reactions(u.interaction_info.as_ref());
                    let msg = &mut open.msgs[i];
                    // Another part of an album without reactions doesn't clear them.
                    if msg.id == u.message_id || !reactions.is_empty() {
                        msg.reactions = reactions;
                    }
                    let comments = tg::comments(u.interaction_info.as_ref());
                    if msg.id == u.message_id || comments.is_some() {
                        msg.comments = comments;
                    }
                }
            }
            Update::MessageEdited(u) => {
                if let Some(open) = self.open.as_mut().filter(|o| o.id == u.chat_id) {
                    if let Some(i) = open.position(u.message_id) {
                        let msg = &mut open.msgs[i];
                        msg.edited = u.edit_date != 0;
                        if msg.id == u.message_id {
                            let buttons = tg::inline_buttons(u.reply_markup.as_ref());
                            // An invoice without buttons keeps the one we gave it.
                            let ours = msg.bot_buttons.iter().flatten().any(|button| button.action == tg::BotAction::Buy);
                            if !(ours && buttons.is_empty()) {
                                msg.bot_buttons = buttons;
                            }
                        }
                    }
                    if open.reply_keyboard.0 == u.message_id
                        && let Some(keyboard) = &open.reply_keyboard.1
                    {
                        open.reply_keyboard.1 = tg::reply_keyboard(u.reply_markup.as_ref(), keyboard.thread);
                    }
                }
            }
            // `from_cache` only drops TDLib's local copy: not a deletion.
            Update::DeleteMessages(u) if u.is_permanent && !u.from_cache => {
                if let Some(archive) = &self.archive {
                    archive.mark_deleted(u.chat_id, u.message_ids.clone());
                }
                // Keep showing deleted messages, marked as such…
                if let Some(open) = self.open.as_mut().filter(|o| o.id == u.chat_id) {
                    let mut shown = false;
                    // Albums count as deleted once all their parts are.
                    for msg in open.msgs.iter_mut().filter(|m| m.members.iter().all(|id| u.message_ids.contains(id))) {
                        msg.deleted = true;
                        shown = true;
                    }
                    // …with their media from the archive: TDLib deletes the files.
                    if shown && let Some(archive) = self.archive.clone() {
                        let lo = u.message_ids.iter().copied().min().unwrap_or(0);
                        let hi = u.message_ids.iter().copied().max().unwrap_or(0);
                        let chat_id = u.chat_id;
                        return Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    archive.flush();
                                    archive.deleted_between(chat_id, lo, hi)
                                })
                                .await
                                .map_err(|e| e.to_string())?
                            },
                            move |result| Message::Archived { chat_id, result },
                        );
                    }
                }
            }
            Update::File(u) => {
                let file = u.file;
                let total = if file.size > 0 { file.size } else { file.expected_size };
                if file.remote.is_uploading_active {
                    let done = file.remote.uploaded_size;
                    self.transfers.insert(file.id, Transfer { done, total, upload: true });
                } else if file.local.is_downloading_active {
                    let done = file.local.downloaded_size;
                    self.transfers.insert(file.id, Transfer { done, total, upload: false });
                } else {
                    self.transfers.remove(&file.id);
                }
                if file.local.is_downloading_completed || file.remote.is_uploading_completed {
                    let size = if file.size > 0 {
                        file.size
                    } else if file.local.is_downloading_completed {
                        file.local.downloaded_size
                    } else {
                        0
                    };
                    if size > 0 {
                        self.completed_file_sizes.insert(file.id, size);
                    }
                }
                if file.local.is_downloading_completed {
                    self.media.arrived(file.id);
                }
                if file.local.is_downloading_completed
                    && let Some((chat_id, msg_id)) = self.file_owner.get(&file.id).copied()
                    && let Some(archive) = &self.archive
                {
                    archive.link(chat_id, msg_id, file.id, file.local.path);
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn on_auth(&mut self, state: AuthorizationState) -> Task<Message> {
        use AuthorizationState as S;
        let prompt = |app: &mut Self, auth: Auth| {
            app.auth = auth;
            app.mode = Mode::Insert;
            app.input.clear();
        };
        match state {
            S::WaitTdlibParameters => {
                return Task::perform(tg::set_parameters(self.cfg.clone()), Message::Done);
            }
            S::WaitPhoneNumber => prompt(self, Auth::Phone),
            S::WaitCode(_) => prompt(self, Auth::Code),
            S::WaitPassword(p) => prompt(self, Auth::Password { hint: p.password_hint }),
            // Comes again with a new link every half a minute or so.
            S::WaitOtherDeviceConfirmation(x) => {
                self.login_qr = iced::widget::qr_code::Data::new(&x.link).ok();
                self.auth = Auth::Qr(x.link);
                if self.mode != Mode::Command {
                    self.mode = Mode::Normal;
                }
                self.input.clear();
                self.status = None;
            }
            S::WaitEmailAddress(_) => prompt(self, Auth::Email),
            S::WaitEmailCode(x) => prompt(self, Auth::EmailCode { pattern: x.code_info.email_address_pattern }),
            S::WaitRegistration(_) => prompt(self, Auth::Name),
            S::Ready => {
                self.auth = Auth::Ready;
                self.login_qr = None;
                self.mode = Mode::Normal;
                self.input.clear();
                self.status = None;
                return Task::batch([self.load_more_chats(), weekly_cache_clean(), self.clean_channel_media()]);
            }
            S::LoggingOut | S::Closing => {
                (self.settings, self.login_qr) = (None, None);
                self.auth = Auth::Info("Closing…".into());
            }
            S::Closed if self.login_again => {
                self.restart = true;
                return self.handle(Message::Quit);
            }
            S::Closed => self.auth = Auth::Info("Signed out. :restart to sign in again".into()),
            _ => {
                self.auth = Auth::Info(
                    "This login step is not supported yet — \
                     finish it in another client first"
                        .into(),
                );
            }
        }
        Task::none()
    }

    fn on_new_message(&mut self, msg: Msg) -> Task<Message> {
        // Scheduled messages live in their own list, not in the history.
        if msg.scheduled {
            return Task::none();
        }
        let (width, height) = self.viewport();
        let text_max_width = view::text_max_width(self);
        let Some(open) = self.open.as_mut().filter(|o| o.id == msg.chat_id) else {
            return Task::none();
        };
        if !open.shown().keeps(&msg) {
            return Task::none();
        }
        let msg = msg.in_thread(open.thread_root());
        let (chat_id, id, incoming) = (msg.chat_id, msg.id, !msg.outgoing);
        // Still pending: sent from here, not from another device.
        let sent_here = msg.sending;
        if !open.at_latest {
            // Sending from old history goes back to the newest messages, like
            // other clients; other messages load when scrolling down.
            return if sent_here { self.to_latest() } else { Task::none() };
        }
        if let Some(total) = open.total.as_mut() {
            *total += 1;
        }
        let cursor_at_end = open.msgs.is_empty() || open.at_end();
        let bottom_shown = open.bottom + 1 >= open.msgs.len() && open.shift < 1.0;
        open.edit(|msgs| msgs.push(msg));
        let last = open.msgs.len() - 1;
        if cursor_at_end || sent_here {
            open.cursor = last;
            open.show_at_bottom(last);
            self.stop_glide();
        } else if bottom_shown {
            // The newest message was on screen: keep it there, and the cursor
            // with it if it would scroll away.
            open.show_at_bottom(last);
            let stack = open.stack(width, height, text_max_width);
            open.cursor = stack.follow(open.scrolled(&stack), open.cursor);
        }
        if incoming { self.view_messages(chat_id, vec![id]) } else { Task::none() }
    }

    /// Back to the newest messages: from old history by reloading them.
    fn to_latest(&mut self) -> Task<Message> {
        let Some(open) = self.open.as_mut() else {
            return Task::none();
        };
        self.focus = Focus::Messages;
        if !open.at_latest {
            open.msgs.clear();
            open.at_latest = true;
            open.exhausted = false;
            open.loading = false;
            return self.load_history(false);
        }
        self.jump(usize::MAX)
    }

    /// The user can see the window (focused; not minimized, on another
    /// workspace or closed to the tray).
    fn looking(&self) -> bool {
        self.focused && self.window.is_some() && self.settings.is_none()
    }

    /// Mark messages read, but only while the user is looking: a chat left
    /// open in a window in the background stays unread (and notifies).
    fn view_messages(&self, chat_id: i64, ids: Vec<i64>) -> Task<Message> {
        let preview = self.open.as_ref().is_some_and(|o| o.id == chat_id && o.preview);
        if self.looking() && !preview && !ids.is_empty() {
            Task::perform(tg::view_messages(chat_id, ids), Message::Done)
        } else {
            Task::none()
        }
    }

    /// Back at the window: read what is on screen in the open chat.
    fn view_visible(&self) -> Task<Message> {
        let Some(open) = self.open.as_ref().filter(|o| !o.msgs.is_empty()) else {
            return Task::none();
        };
        let Some(shown) = self.on_screen() else {
            return Task::none();
        };
        let ids: Vec<i64> = open.msgs[shown]
            .iter()
            .filter(|m| !m.outgoing && !m.deleted)
            .flat_map(|m| m.members.iter().copied())
            .collect();
        self.view_messages(open.id, ids)
    }

    fn on_history(&mut self, chat_id: i64, newer: bool, result: Result<Vec<Msg>, String>) -> Task<Message> {
        let Some(open) = self.open.as_mut().filter(|o| o.id == chat_id) else {
            return Task::none();
        };
        open.loading = false;
        let batch = match result {
            Ok(batch) => batch,
            Err(e) => {
                self.error(e);
                return Task::none();
            }
        };
        self.archive_save(&batch);
        let Some(open) = self.open.as_mut().filter(|o| o.id == chat_id) else {
            return Task::none();
        };
        if newer {
            // The page includes the message it starts from, and older ones
            // when there are not enough newer: nothing newer is the end.
            let lo = open.newest_id();
            if batch.iter().all(|m| m.id <= lo) {
                open.at_latest = true;
            }
            let ids: Vec<i64> = batch.iter().map(|m| m.id).collect();
            let hi = if open.at_latest { i64::MAX } else { ids.iter().copied().max().unwrap_or(lo) };
            open.edit(|msgs| msgs.extend(batch));
            self.scroll_messages();
            return Task::batch([
                self.view_messages(chat_id, ids),
                self.load_archived(chat_id, lo, hi),
                self.near_edges(),
            ]);
        }
        if batch.is_empty() {
            open.exhausted = true;
            // All comments are here: the post goes on top.
            if let Some(roots) = open.thread.as_mut().map(|t| std::mem::take(&mut t.roots))
                && !roots.is_empty()
            {
                open.edit(|msgs| msgs.extend(roots));
                self.scroll_messages();
            }
            return Task::none();
        }

        let ids: Vec<i64> = batch.iter().map(|m| m.id).collect();
        let first_load = open.msgs.is_empty();
        let lo = ids.iter().copied().min().unwrap_or(0);
        let hi = match open.msgs.first() {
            Some(first) => first.id,
            None if open.at_latest => i64::MAX,
            None => ids.iter().copied().max().unwrap_or(lo),
        };
        open.edit(|msgs| msgs.extend(batch));
        if first_load {
            open.cursor = open.msgs.len() - 1;
            open.show_at_bottom(open.cursor);
        }
        let want_more = open.msgs.len() < MIN_HISTORY;
        self.scroll_messages();

        Task::batch([
            self.view_messages(chat_id, ids),
            self.load_archived(chat_id, lo, hi),
            // TDLib may answer with a few messages only: more until the
            // screen is full, and some beyond it.
            if want_more { self.load_history(true) } else { self.near_edges() },
        ])
    }

    fn refresh_list(&mut self) {
        if !self.list_dirty {
            return;
        }
        self.list_dirty = false;

        self.folder_unread.clear();
        for chat in self.chats.values().filter(|c| c.is_unread()) {
            for key in chat.positions.keys() {
                *self.folder_unread.entry(*key).or_default() += 1;
            }
        }

        let list = self.current_list();
        let filter = self.filter.to_lowercase();
        let mut chats: Vec<(i64, i64)> = self
            .chats
            .values()
            .filter(|c| filter.is_empty() || c.title.to_lowercase().contains(&filter))
            .filter_map(|c| Some((c.order(list)?, c.id)))
            .collect();
        chats.sort_unstable_by_key(|&(order, _)| std::cmp::Reverse(order));
        self.list = chats.into_iter().map(|(_, id)| id).collect();
        if !self.filter.is_empty() {
            for &id in &self.global.chats {
                if self.chats.contains_key(&id) && !self.list.contains(&id) {
                    self.list.push(id);
                }
            }
        }
        if self.hit.is_none() && self.selected_index().is_none() {
            self.selected = self.list.first().copied();
        }
        self.scroll_chats();
    }

    /// Filter the chat list; a while later the server is searched too.
    fn set_filter(&mut self, filter: String) -> Task<Message> {
        self.filter = filter;
        self.list_dirty = true;
        self.selected = None;
        self.hit = None;
        let query = self.filter.trim().to_owned();
        if self.global.query != query {
            self.global = Global::default();
        }
        self.refresh_list();
        if query.chars().count() < GLOBAL_MIN_CHARS || self.forward.is_some() || self.auth != Auth::Ready {
            return Task::none();
        }
        Task::perform(tokio::time::sleep(GLOBAL_DELAY), move |()| Message::GlobalSearch(query.clone()))
    }

    fn clear_filter(&mut self) {
        let _ = self.set_filter(String::new());
    }

    fn search_global(&mut self, query: String) -> Task<Message> {
        if self.filter.trim() != query || self.global.query == query {
            return Task::none();
        }
        self.global = Global {
            query: query.clone(),
            loading: true,
            ..Default::default()
        };
        Task::perform(tg::search_global(query.clone()), move |result| Message::GlobalFound {
            query: query.clone(),
            result,
        })
    }

    /// `:posts [query]`: posts of public channels too, below the other
    /// results. Only on request: Telegram allows a few free a day.
    fn search_posts(&mut self, arg: Option<&str>) -> Task<Message> {
        if let Some(query) = arg.filter(|q| q.trim() != self.filter.trim()) {
            let _ = self.set_filter(query.to_owned());
        }
        let query = self.filter.trim().to_owned();
        if query.chars().count() < GLOBAL_MIN_CHARS || self.forward.is_some() {
            self.error("Search public posts for what? /query, then :posts (or :posts query)");
            return Task::none();
        }
        self.focus = Focus::Chats;
        let global = self.search_global(query.clone());
        self.info(format!("Searching public posts for {query}…"));
        let posts = Task::perform(tg::search_posts(query.clone()), move |result| Message::PostsFound {
            query: query.clone(),
            result,
        });
        Task::batch([global, posts])
    }

    /// Found messages not shown yet.
    fn new_hits(&self, msgs: Vec<Msg>) -> Vec<Msg> {
        let shown = |m: &Msg| {
            let same = |x: &Msg| x.chat_id == m.chat_id && x.id == m.id;
            self.global.msgs.iter().any(same) || self.global.posts.iter().any(same)
        };
        msgs.into_iter().filter(|m| !m.scheduled && !shown(m)).collect()
    }

    fn on_global(&mut self, query: String, result: Result<tg::Global, String>) -> Task<Message> {
        if self.global.query != query {
            return Task::none();
        }
        self.global.loading = false;
        match result {
            Ok(found) => {
                self.global.chats = found.chats;
                self.global.msgs = self.new_hits(found.msgs);
                self.global.offset = found.offset;
                // The cursor on a post stays on it.
                if let Some(hit) = self.hit.as_mut() {
                    *hit += self.global.msgs.len();
                }
                self.list_dirty = true;
                self.refresh_list();
            }
            Err(e) => self.error(format!("Search failed: {e}")),
        }
        Task::none()
    }

    /// The cursor came near the last message found: the next page.
    fn more_hits(&mut self) -> Task<Message> {
        let global = &mut self.global;
        if global.loading || global.offset.is_empty() {
            return Task::none();
        }
        global.loading = true;
        let (query, offset) = (global.query.clone(), global.offset.clone());
        Task::perform(tg::search_messages(query.clone(), offset), move |result| Message::GlobalMore {
            query: query.clone(),
            result,
        })
    }

    fn on_more_hits(&mut self, query: String, result: Result<(Vec<Msg>, String), String>) {
        if self.global.query != query {
            return;
        }
        self.global.loading = false;
        match result {
            Ok((msgs, offset)) => {
                let msgs = self.new_hits(msgs);
                if let Some(hit) = self.hit.as_mut().filter(|h| **h >= self.global.msgs.len()) {
                    *hit += msgs.len();
                }
                self.global.msgs.extend(msgs);
                self.global.offset = offset;
            }
            Err(e) => {
                self.global.offset.clear();
                self.error(format!("Search failed: {e}"));
            }
        }
    }

    fn on_posts(&mut self, query: String, result: Result<tg::Posts, String>) {
        if self.filter.trim() != query {
            return;
        }
        match result {
            Ok(posts) if posts.exceeded => {
                let hours = (posts.next_in + 3599) / 3600;
                self.error(format!("No free searches of public posts left today (next in {hours} h)"));
            }
            Ok(posts) => {
                let found = self.new_hits(posts.msgs);
                self.info(match posts.left {
                    Some(left) => format!("{} public posts found; {left} free searches left today", tg::fmt_count(found.len())),
                    None => format!("{} public posts found", tg::fmt_count(found.len())),
                });
                self.global.posts.extend(found);
            }
            Err(e) => self.error(format!("Public post search failed: {e}")),
        }
    }

    fn switch_folder(&mut self, index: usize) -> Task<Message> {
        if index >= self.folders.len() || index == self.folder {
            return Task::none();
        }
        if let Some(id) = self.selected {
            self.folder_selection.insert(self.current_list(), id);
        }
        self.folder = index;
        self.folder_chosen = true;
        self.selected = self.folder_selection.get(&self.current_list()).copied();
        self.chat_top = 0;
        // Moving through the folder pane keeps it focused.
        if self.focus != Focus::Folders {
            self.focus = Focus::Chats;
        }
        self.list_dirty = true;
        self.refresh_list();
        self.load_more_chats()
    }

    fn cycle_folder(&mut self, step: isize) -> Task<Message> {
        let n = self.folders.len() as isize;
        let index = (self.folder as isize + step).rem_euclid(n) as usize;
        self.switch_folder(index)
    }

    // ---- requests ------------------------------------------------------

    fn load_more_chats(&mut self) -> Task<Message> {
        if self.auth != Auth::Ready {
            return Task::none();
        }
        let list = self.current_list();
        let state = self.list_load.entry(list).or_default();
        if state.loading || state.exhausted {
            return Task::none();
        }
        state.loading = true;
        Task::perform(tg::load_chats(list, CHATS_PAGE), move |result| {
            Message::ChatsLoaded(list, result)
        })
    }

    fn load_history(&mut self, older: bool) -> Task<Message> {
        let Some(open) = self.open.as_mut() else {
            return Task::none();
        };
        if open.loading || (older && open.exhausted) || open.pins_only() {
            return Task::none();
        }
        open.loading = true;
        let chat_id = open.id;
        let from = if older { open.msgs.first().map_or(0, |m| m.id) } else { 0 };
        if let Some(tag) = open.tag.clone() {
            return Task::perform(tg::tagged(chat_id, tag.clone(), from, HISTORY_PAGE), move |result| {
                Message::History { chat_id, tag: Some(tag.clone()), thread: 0, newer: false, result }
            });
        }
        if let Some(thread) = open.thread.as_ref().map(|t| t.root) {
            return Task::perform(tg::thread_history(chat_id, thread, from, HISTORY_PAGE), move |result| {
                Message::History { chat_id, tag: None, thread, newer: false, result }
            });
        }
        Task::perform(tg::history(chat_id, from, 0, HISTORY_PAGE), move |result| {
            Message::History { chat_id, tag: None, thread: 0, newer: false, result }
        })
    }

    /// After jumping into the past, load the messages after the newest one.
    fn load_newer(&mut self) -> Task<Message> {
        let Some(open) = self.open.as_mut() else {
            return Task::none();
        };
        if open.loading || open.at_latest {
            return Task::none();
        }
        if open.msgs.is_empty() {
            return Task::none();
        }
        let from = open.newest_id();
        open.loading = true;
        let chat_id = open.id;
        Task::perform(tg::history(chat_id, from, -(HISTORY_PAGE - 1), HISTORY_PAGE), move |result| {
            Message::History { chat_id, tag: None, thread: 0, newer: true, result }
        })
    }

    /// Put the cursor on a message, loading the history around it if needed.
    fn jump_to_message(&mut self, id: i64) -> Task<Message> {
        self.jump_to(id, false)
    }

    /// To message `id`, or with `after` to the first one after it.
    fn jump_to(&mut self, id: i64, after: bool) -> Task<Message> {
        let Some(open) = self.open.as_mut() else {
            return Task::none();
        };
        self.focus = Focus::Messages;
        let loaded = if after { open.first_after(id) } else { open.position(id) };
        if let Some(i) = loaded {
            open.cursor = i;
            open.wheeled = None;
            self.scroll_messages();
            return Task::none();
        }
        // Comments come in order only: not loaded yet means not there.
        if open.thread.is_some() {
            self.error("Not among the loaded comments (k loads older ones)");
            return Task::none();
        }
        // Not among the tagged messages: show it among all of them.
        let count = open.tag.is_some().then(|| self.untag()).unwrap_or_else(Task::none);
        let Some(open) = self.open.as_mut() else {
            return count;
        };
        let chat_id = open.id;
        open.loading = true;
        let half = HISTORY_PAGE / 2;
        // Zero means nothing has been read: request from the start of history,
        // since TDLib interprets a zero history anchor as the latest messages.
        let from = if after && id == 0 { 1 } else { id };
        let window = Task::perform(tg::history(chat_id, from, -half, HISTORY_PAGE), move |result| {
            Message::Window { chat_id, target: id, after, result }
        });
        Task::batch([count, window])
    }

    /// `#tag` clicked (or `gx`, `/#tag`): the open chat shows only the
    /// messages with it, newest at the bottom; Esc brings back the rest.
    fn show_tag(&mut self, tag: String) -> Task<Message> {
        let Some(open) = self.open.as_mut() else {
            self.error("Open a chat first (Enter)");
            return Task::none();
        };
        let chat_id = open.id;
        open.retag(Some(tag.clone()));
        self.focus = Focus::Messages;
        self.end_selection();
        self.found = None;
        self.stop_glide();
        self.info(format!("Only messages with {tag} (Esc shows all)"));
        let count = Task::perform(tg::search(chat_id, tag.clone()), move |result| Message::Count {
            chat_id,
            tag: Some(tag.clone()),
            result: result.map(|(_, total)| total),
        });
        Task::batch([count, self.load_history(false)])
    }

    /// `gP`: the open chat shows only its pinned messages, the cursor on
    /// the one the bar shows; Esc (or Enter) shows all, at the one under it.
    fn list_pinned(&mut self) -> Task<Message> {
        let Some(open) = self.open.as_mut() else {
            self.error("Open a chat first (Enter)");
            return Task::none();
        };
        if open.pins.is_empty() {
            self.error("No pinned messages");
            return Task::none();
        }
        if open.thread.is_some() {
            self.error("Not in the comments (Esc back to the post first)");
            return Task::none();
        }
        let at = open.shown_pin().map(|(_, p)| p.id);
        open.fill_pins(at);
        self.focus = Focus::Messages;
        self.end_selection();
        self.found = None;
        self.stop_glide();
        self.scroll_messages();
        self.info("Pinned messages: Enter or Esc goes to the one under the cursor in the chat");
        Task::none()
    }

    /// Back to all messages; returns the task counting them.
    fn untag(&mut self) -> Task<Message> {
        let Some(open) = self.open.as_mut() else {
            return Task::none();
        };
        let chat_id = open.id;
        open.retag(None);
        self.stop_glide();
        Task::perform(tg::message_count(chat_id), move |result| Message::Count {
            chat_id,
            tag: None,
            result,
        })
    }

    /// The message has a spoiler not shown yet.
    pub fn hides(&self, m: &Msg) -> bool {
        (m.spoiler || m.styles.iter().any(|s| s.style == tg::Style::Spoiler)) && !self.revealed.contains(&m.id)
    }

    /// Show the spoilers of a message; false if it had none hidden.
    fn reveal(&mut self, msg_id: i64) -> bool {
        let hidden = self
            .open
            .as_ref()
            .and_then(|o| o.position(msg_id).map(|i| &o.msgs[i]))
            .is_some_and(|m| self.hides(m));
        if hidden {
            self.revealed.insert(msg_id);
        }
        hidden
    }

    /// Esc in a `#tag` view: all messages, at the one under the cursor.
    fn leave_tag(&mut self) -> Task<Message> {
        let at = self.open.as_ref().and_then(OpenChat::current).map(|m| m.id);
        let count = self.untag();
        let load = match at {
            Some(id) => self.jump_to_message(id),
            None => self.load_history(false),
        };
        self.info("All messages");
        Task::batch([count, load])
    }

    fn on_window(&mut self, chat_id: i64, target: i64, after: bool, result: Result<Vec<Msg>, String>) -> Task<Message> {
        let Some(open) = self.open.as_mut().filter(|o| o.id == chat_id && o.tag.is_none()) else {
            return Task::none();
        };
        open.loading = false;
        let batch = match result {
            Ok(batch) if !batch.is_empty() => batch,
            Ok(_) => return Task::none(),
            Err(e) => {
                self.error(e);
                return Task::none();
            }
        };
        self.archive_save(&batch);
        let Some(open) = self.open.as_mut().filter(|o| o.id == chat_id) else {
            return Task::none();
        };
        let ids: Vec<i64> = batch.iter().map(|m| m.id).collect();
        let lo = ids.iter().copied().min().unwrap_or(0);
        let hi = ids.iter().copied().max().unwrap_or(0);
        // Replace what was loaded: the window is not contiguous with it.
        open.msgs.clear();
        open.exhausted = false;
        open.at_latest = false;
        open.edit(|msgs| msgs.extend(batch));
        let found = if after { open.first_after(target) } else { open.position(target) };
        // Nothing after the last one read: the newest there is.
        open.cursor = found.unwrap_or(if after { open.msgs.len().saturating_sub(1) } else { 0 });
        open.show_at_bottom(open.cursor);
        self.stop_glide();
        self.scroll_messages();
        // TDLib may answer with a few messages around it only (just the
        // unread ones, say): the rest of the screen is loaded before it
        // waits for a scroll as empty space.
        Task::batch([self.view_visible(), self.load_archived(chat_id, lo, hi), self.near_edges()])
    }

    fn show_match(&mut self) {
        if let Some(found) = self.found.as_ref().filter(|f| f.pins) {
            let n = found.ids.len();
            self.info(format!("📌 Pinned message {} of {n}   n/N older/newer", n - found.index));
        } else if let Some(found) = &self.found {
            let text = format!(
                "/{}  match {} of {}",
                found.query,
                found.index + 1,
                found.total.max(found.ids.len() as i32)
            );
            self.info(text);
        }
    }

    /// `n` goes to older matches, `N` to newer ones.
    fn next_match(&mut self, step: isize) -> Task<Message> {
        let Some(found) = self.found.as_mut() else {
            self.error("No previous search (/ in the message pane)");
            return Task::none();
        };
        let Some(index) = found.index.checked_add_signed(step).filter(|&i| i < found.ids.len()) else {
            match (found.pins, step > 0) {
                (true, true) => self.error("No older pinned messages (gp goes round to the newest)"),
                (true, false) => self.error("No newer pinned messages"),
                _ => self.error("No more matches"),
            }
            return Task::none();
        };
        found.index = index;
        let id = found.ids[index];
        self.show_match();
        self.jump_to_message(id)
    }

    /// `gp`, a click on the pinned bar: to the pinned message it shows, or
    /// when already there to the one before it (round to the newest), like
    /// Telegram; then n/N go through the pinned messages.
    fn jump_pinned(&mut self) -> Task<Message> {
        let Some(open) = self.open.as_ref() else {
            self.error("Open a chat first (Enter)");
            return Task::none();
        };
        let Some((mut index, pin)) = open.shown_pin() else {
            self.error("No pinned messages");
            return Task::none();
        };
        if open.current().is_some_and(|m| m.contains(pin.id)) {
            index = (index + 1) % open.pins.len();
        }
        let ids: Vec<i64> = open.pins.iter().map(|p| p.id).collect();
        let id = ids[index];
        let total = ids.len() as i32;
        self.found = Some(Found { query: String::new(), pins: true, ids, total, index });
        self.show_match();
        self.jump_to_message(id)
    }

    fn download(&mut self, file_id: i32, kind: Kind, size: Size, priority: i32) -> Option<Task<Message>> {
        self.media.request(file_id, kind, size).then(|| {
            Task::perform(tg::download(file_id, priority), move |result| {
                Message::Downloaded { file_id, result }
            })
        })
    }

    /// Download avatars and media that are currently on screen.
    fn fetch_visible(&mut self) -> Task<Message> {
        if self.auth != Auth::Ready {
            return Task::none();
        }
        // Folders or people may have gone, or the window shrunk.
        self.settle_settings();
        let hits = (0..self.global.hits()).filter_map(|i| self.global.hit(i)).map(|m| &m.chat_id);
        let mut wanted: Vec<(i32, Kind, Size, i32)> = self
            .list
            .iter()
            .chain(hits)
            .skip(self.chat_top)
            .take(view::chat_rows(self.size))
            .filter_map(|id| self.chats.get(id)?.avatar())
            .chain(self.settings_avatars())
            .map(|file| (file, Kind::Image, Size::ZERO, media::PRIORITY_AVATAR))
            .collect();

        let mut emoji_ids = Vec::new();
        let mut unsigned = Vec::new();
        if self.profile_visible()
            && let Some(id) = self.profile_user().and_then(User::status_emoji)
        {
            emoji_ids.push(id);
        }
        if self.profile_visible()
            && let Some(file) = self.person.and_then(|who| self.sender_avatar(who))
        {
            wanted.push((file, Kind::Image, Size::ZERO, media::PRIORITY_AVATAR));
        }
        if let Some(open) = &self.open
            && let Some(shown) = self.on_screen()
        {
            let (width, _) = self.viewport();
            // And the ones next to the screen, about to scroll onto it.
            let around = shown.start.saturating_sub(1)..(shown.end + 1).min(open.msgs.len());
            for msg in &open.msgs[around] {
                if self.wants_author(msg) {
                    unsigned.push((msg.chat_id, msg.id));
                }
                if let Some(file) = self.sender_avatar(msg.sender) {
                    wanted.push((file, Kind::Image, Size::ZERO, media::PRIORITY_AVATAR));
                }
                let sizes = view::media_sizes(&msg.media, width);
                for (media, size) in msg.media.iter().zip(sizes) {
                    if let Some(file) = media.inline_file() {
                        wanted.push((file, Kind::of(media), size, media::PRIORITY_INLINE));
                    }
                }
                if let Some(photo) = msg.preview.as_ref().and_then(|p| p.photo) {
                    wanted.push((photo.id, Kind::Image, Size::ZERO, media::PRIORITY_INLINE));
                }
                emoji_ids.extend(msg.reactions.iter().filter_map(|reaction| match reaction.kind {
                    ReactionKind::Custom(id) => Some(id),
                    _ => None,
                }));
            }
        }
        if let Some(file) = self.open.as_ref().and_then(|open| self.chats.get(&open.id)).and_then(Chat::avatar) {
            wanted.push((file, Kind::Image, Size::ZERO, media::PRIORITY_AVATAR));
        }
        emoji_ids.sort_unstable();
        emoji_ids.dedup();
        let mut unknown_emoji = Vec::new();
        for id in emoji_ids {
            match self.custom_emoji.get(&id) {
                Some(sticker) => {
                    if let Some(file) = sticker.inline_file() {
                        let side = view::REACTION_EMOJI_PX;
                        wanted.push((file, Kind::of(sticker), Size::new(side, side), media::PRIORITY_INLINE));
                    }
                }
                None if !self.custom_emoji_asked.contains(&id) => unknown_emoji.push(id),
                None => {}
            }
        }
        if let Some(Media::Photo { full, .. }) = self.viewer_media() {
            wanted.push((full.id, Kind::Image, Size::ZERO, media::PRIORITY_VIEWER));
        }
        if let Some(photo) = self.profile_gallery.as_ref().and_then(|gallery| gallery.photos.get(gallery.index)) {
            wanted.push((photo.full, Kind::Image, Size::ZERO, media::PRIORITY_VIEWER));
            wanted.push((photo.preview, Kind::Image, Size::ZERO, media::PRIORITY_AVATAR));
        }
        wanted.extend(self.shared_thumbs().into_iter().map(|file| (file, Kind::Image, Size::ZERO, media::PRIORITY_INLINE)));
        if let Some(suggestions) = &self.sticker_suggestions {
            for sticker in &suggestions.items {
                if let Some(file) = sticker.inline_file() {
                    // This decode is reused at full size if the sticker is sent.
                    let size = view::media_size(sticker, f32::INFINITY);
                    wanted.push((file, Kind::of(sticker), size, media::PRIORITY_INLINE));
                }
            }
        }

        if let Some(page) = self.open.as_ref().and_then(|open| open.inline_search.as_ref())
            .and_then(|search| search.page.as_ref())
        {
            wanted.extend(page.results.iter().filter_map(|item| item.thumbnail)
                .map(|file| (file, Kind::Image, Size::ZERO, media::PRIORITY_INLINE)));
        }

        let visible: HashSet<i32> = wanted.iter().map(|w| w.0).collect();
        self.media.retain_visible(&visible);
        self.animating = wanted.iter().any(|w| matches!(w.1, Kind::Tgs | Kind::Webm));

        let lookup = (!unknown_emoji.is_empty()).then(|| {
            self.custom_emoji_asked.extend(&unknown_emoji);
            Task::perform(tg::custom_emoji(unknown_emoji), Message::CustomEmoji)
        });
        self.post_authors.extend(unsigned.iter().map(|&post| (post, None)));
        let authors = unsigned.into_iter().map(|(chat_id, msg_id)| {
            Task::perform(tg::post_author(chat_id, msg_id), move |result| Message::PostAuthor { chat_id, msg_id, result })
        });
        Task::batch(
            wanted
                .into_iter()
                .filter_map(|(file, kind, size, priority)| self.download(file, kind, size, priority))
                .chain(lookup)
                .chain(authors),
        )
    }

    fn open_chat(&mut self, id: i64) -> Task<Message> {
        self.open_chat_at(id, None)
    }

    /// Open at the first unread message (otherwise the latest), or at `at`.
    fn open_chat_at(&mut self, id: i64, at: Option<i64>) -> Task<Message> {
        self.open_chat_near(id, at.map(|msg| (msg, false)))
    }

    /// Open a chat at its latest messages, or around message `at`, the
    /// cursor on it or (`true`) on the one after it.
    fn open_chat_near(&mut self, id: i64, at: Option<(i64, bool)>) -> Task<Message> {
        self.open_chat_as(id, at, false)
    }

    /// `open_chat_near`, or (`preview`) just glanced at under the cursor:
    /// left unread.
    fn open_chat_as(&mut self, id: i64, at: Option<(i64, bool)>, preview: bool) -> Task<Message> {
        self.settings = None;
        self.focus = Focus::Messages;
        let at = at.or_else(|| {
            self.chats.get(&id).filter(|chat| chat.unread > 0).map(|chat| (chat.read_inbox, true))
        });
        let mut tasks = Vec::new();
        if let Some(prev) = self.open.take() {
            if prev.id == id && prev.thread.is_none() {
                self.open = Some(prev);
                return at.map_or_else(Task::none, |(msg, after)| self.jump_to(msg, after));
            }
            // Only a chat really opened is worth coming back to, not one
            // glanced at while moving through the list.
            if !prev.preview && prev.thread.is_none() && !self.jumping
                && let Some(msg) = prev.current()
            {
                self.remember_jump((prev.id, msg.id));
            }
            if prev.thread.is_none() {
                self.jump_lists.insert(prev.id, prev.list);
            }
            tasks.push(Task::perform(tg::close_chat(prev.id), Message::Done));
        }
        let mut open = OpenChat::new(id);
        open.list = self.current_list();
        open.preview = preview;
        if !preview {
            tasks.push(self.unmark(id));
        }
        tasks.push(self.switch_chat(open));
        tasks.push(Task::perform(tg::message_count(id), move |result| Message::Count {
            chat_id: id,
            tag: None,
            result,
        }));
        if let Some(chat) = self.chats.get(&id)
            && self.chat_member_count(chat).is_none()
            && let Some(group) = ChatKind::supergroup(&chat.source)
        {
            tasks.push(Task::perform(tg::supergroup_full_info(group), move |result| {
                Message::SupergroupMemberCount(group, result.ok().map(|info| info.member_count))
            }));
        }
        tasks.push(Self::load_pinned(id));
        self.stop_glide();
        tasks.push(match at {
            Some((msg, after)) => self.jump_to(msg, after),
            None => self.load_history(false),
        });
        Task::batch(tasks)
    }

    /// Show `open` in place of the open chat (closed by the caller).
    fn switch_chat(&mut self, open: OpenChat) -> Task<Message> {
        let id = open.id;
        // What was written in the chat left stays its draft.
        let saved = self.save_draft();
        self.close_emoji();
        self.sticker_suggestions = None;
        self.draft_chat = open.thread.is_none().then_some(id);
        self.open = Some(open);
        self.person = None;
        self.profile_row = None;
        self.profile_gallery = None;
        self.end_selection();
        self.close_viewer();
        self.compose = Compose::New;
        self.input.clear();
        // And this one's draft comes back, from whichever device.
        self.draft_sent = tg::Draft::default();
        if let Some(draft) = self.draft_chat.and_then(|id| self.chats.get(&id)).map(|c| c.draft.clone()) {
            self.input.set(&draft.text);
            if let Some(reply_to) = draft.reply_to {
                self.compose = Compose::Reply(reply_to);
            }
            self.draft_sent = draft;
        }
        self.found = None;
        let extras = self.chats.get(&id).map(|chat| tg::ProfileTarget::from(&chat.source)).map_or_else(Task::none, |target| {
            Task::perform(tg::apps::chat_extras(target), move |result| {
                Message::ChatExtras(id, result.unwrap_or_default())
            })
        });
        Task::batch([saved, extras, Task::perform(tg::open_chat(id), Message::Done)])
    }

    /// `gc` on a channel post: find its comments.
    fn open_comments(&mut self) -> Task<Message> {
        let Some(open) = self.open.as_ref().filter(|o| o.thread.is_none()) else {
            return Task::none();
        };
        let Some(parts) = open.current().filter(|m| m.comments.is_some()).map(|m| m.members.clone()) else {
            self.error("No comments under this message");
            return Task::none();
        };
        let (channel, post) = (open.id, parts[0]);
        self.info("Loading comments…");
        Task::perform(tg::thread(channel, parts), move |result| Message::ThreadOpened { channel, post, result })
    }

    /// The comments of `post`, in the discussion group; Esc comes back.
    fn open_thread(&mut self, channel: i64, post: i64, thread: tg::Thread) -> Task<Message> {
        let mut tasks = Vec::new();
        if let Some(prev) = self.open.take() {
            tasks.push(Task::perform(tg::close_chat(prev.id), Message::Done));
        }
        self.jumps.push((channel, post));
        let mut open = OpenChat::new(thread.chat_id);
        open.total = Some(thread.count);
        open.thread = Some(CommentThread {
            channel,
            post,
            root: thread.root,
            roots: thread.roots,
        });
        self.focus = Focus::Messages;
        tasks.push(self.switch_chat(open));
        self.stop_glide();
        tasks.push(self.load_history(false));
        self.info("Comments: i writes one, r replies, Esc back to the post");
        Task::batch(tasks)
    }

    /// Esc in the comments: back to the post in the channel.
    fn leave_thread(&mut self) -> Task<Message> {
        let Some((channel, post)) = self.open.as_ref().and_then(|o| o.thread.as_ref()).map(|t| (t.channel, t.post)) else {
            return Task::none();
        };
        if self.jumps.last() == Some(&(channel, post)) {
            self.jumps.pop();
        }
        self.open_chat_at(channel, Some(post))
    }

    /// A voice message playing in a chat other than the open one.
    pub fn playing_elsewhere(&self) -> Option<&VoicePlayback> {
        self.voice.as_ref().filter(|v| self.open.as_ref().is_none_or(|o| o.id != v.chat_id))
    }

    fn send(&mut self) -> Task<Message> {
        self.send_with(SendOptions::default())
    }

    /// Send (or save the edit of) the composed message.
    fn send_with(&mut self, mut options: SendOptions) -> Task<Message> {
        if self.forward.is_some() {
            return match self.selected.or(self.forward_marks.first().copied()) {
                Some(chat) => self.forward_to(chat, options),
                None => {
                    self.error("Pick a chat to forward to (j/k)");
                    Task::none()
                }
            };
        }
        let Some(open) = &self.open else {
            return Task::none();
        };
        if !self.attachments.is_empty() && !matches!(self.compose, Compose::Edit(_)) {
            let paths = std::mem::take(&mut self.attachments);
            options.thread = open.thread_root();
            return self.send_files(paths, options);
        }
        let text = self.input.as_str().trim();
        if text.is_empty() {
            self.error("Nothing to send: write a message first (i)");
            return Task::none();
        }
        let (chat_id, text) = (open.id, text.to_owned());
        options.thread = open.thread_root();
        self.input.clear();
        let compose = std::mem::replace(&mut self.compose, Compose::New);
        match compose {
            Compose::Edit(id) => {
                self.mode = Mode::Normal;
                return Task::perform(tg::edit_text(chat_id, id, text), Message::Done);
            }
            Compose::Reply(id) => options.reply_to = Some(id),
            Compose::New => {}
        }
        if let Some(at) = options.at {
            self.info(format!("Scheduled for {}", view::fmt_datetime(at)));
        } else if options.silent {
            self.info("Sent without sound");
        }
        Task::perform(tg::send_text(chat_id, text, self.priced(chat_id, options)), Message::Done)
    }

    fn pick_files(&mut self) -> Task<Message> {
        if self.open.is_none() {
            self.error("Open a chat first (Enter)");
            return Task::none();
        }
        Task::perform(
            async {
                rfd::AsyncFileDialog::new()
                    .set_title("Attach files")
                    .pick_files()
                    .await
                    .map(|files| files.iter().map(|f| f.path().to_path_buf()).collect())
                    .unwrap_or_default()
            },
            Message::Picked,
        )
    }

    /// Stage files for the next message; Enter sends them, the composed
    /// text becomes their caption.
    fn attach(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if self.open.is_none() {
            self.error("Open a chat first (Enter)");
            return;
        }
        if let Some(missing) = paths.iter().find(|p| !p.is_file()) {
            self.error(format!("No such file: {}", missing.display()));
            return;
        }
        if matches!(self.compose, Compose::Edit(_)) {
            self.compose = Compose::New;
            self.input.clear();
        }
        self.attachments.extend(paths);
        self.focus = Focus::Messages;
        self.mode = Mode::Insert;
        self.info("Attached: Enter sends it, the text becomes its caption");
        self.scroll_messages();
    }

    /// Send files; the composed text becomes the caption of the first one.
    fn send_files(&mut self, paths: Vec<PathBuf>, mut options: SendOptions) -> Task<Message> {
        let Some(chat_id) = self.open.as_ref().map(|o| o.id) else {
            return Task::none();
        };
        if paths.is_empty() {
            return Task::none();
        }
        if let Some(missing) = paths.iter().find(|p| !p.is_file()) {
            self.error(format!("No such file: {}", missing.display()));
            return Task::none();
        }
        if let Compose::Reply(id) = self.compose {
            options.reply_to = Some(id);
        }
        let caption = match self.compose {
            Compose::Edit(_) => String::new(),
            _ => self.input.take().trim().to_owned(),
        };
        self.compose = Compose::New;
        self.mode = Mode::Normal;
        self.info(match paths.len() {
            1 => "Sending the file…".to_owned(),
            n => format!("Sending {} files…", tg::fmt_count(n)),
        });
        Task::perform(tg::send_files(chat_id, paths, caption, self.priced(chat_id, options)), Message::Done)
    }

    /// `:autostart` shows the state, `:autostart on|off` changes it.
    fn autostart(&mut self, arg: Option<&str>) -> Task<Message> {
        let on = match arg.map(str::trim) {
            None | Some("") => None,
            Some("on" | "1" | "true" | "yes") => Some(true),
            Some("off" | "0" | "false" | "no") => Some(false),
            Some(other) => {
                self.error(format!("Usage: :autostart [on|off], not {other}"));
                return Task::none();
            }
        };
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || match on {
                    None => Ok(autostart::current().map_or("Autostart is off — :autostart on", autostart::Method::status).to_owned()),
                    Some(true) => autostart::enable().map(|method| method.enabled().to_owned()),
                    Some(false) => autostart::disable().map(|()| "Autostart off".to_owned()),
                })
                .await
                .map_err(|e| e.to_string())?
            },
            Message::Autostart,
        )
    }

    fn export(&mut self, arg: Option<&str>) -> Task<Message> {
        let Some(open) = &self.open else {
            self.error("Open a chat first (Enter)");
            return Task::none();
        };
        let chat_id = open.id;
        let title = self.chats.get(&chat_id).map_or("chat".to_owned(), |c| c.title.clone());
        let path = arg.map_or_else(|| export::default_path(&title), expand_home);
        let mut names: HashMap<Sender, String> =
            self.users.iter().map(|(id, u)| (Sender::User(*id), u.name.clone())).collect();
        names.extend(self.chats.iter().map(|(id, c)| (Sender::Chat(*id), c.title.clone())));
        let archive = self.archive.clone();
        self.info(format!("Exporting {title}… (big chats take a while)"));
        Task::perform(
            async move {
                let msgs = export::collect(chat_id, archive).await?;
                let count = msgs.len();
                let html = export::html(&title, &msgs, &names);
                tokio::task::spawn_blocking(move || export::write_pdf(&html, &path).map(|()| (path, count)))
                    .await
                    .map_err(|e| e.to_string())?
            },
            Message::Exported,
        )
    }

    /// Tab while signing in: by a QR code instead, or back from it.
    fn switch_login(&mut self) -> Task<Message> {
        match self.auth {
            Auth::Phone | Auth::Code | Auth::Password { .. } | Auth::Email | Auth::EmailCode { .. } => {
                self.info("Asking for a QR code…");
                Task::perform(tg::settings::ask_qr(), Message::Done)
            }
            // TDLib can't go back from it.
            Auth::Qr(_) if !self.login_again => {
                self.login_again = true;
                Task::perform(tg::settings::forget_login(), Message::Done)
            }
            _ => Task::none(),
        }
    }

    fn submit_auth(&mut self) -> Task<Message> {
        let value = self.input.as_str().trim().to_owned();
        if value.is_empty() {
            return Task::none();
        }
        self.status = None;
        match self.auth {
            Auth::Phone => Task::perform(tg::set_phone(value), Message::Done),
            Auth::Code => Task::perform(tg::check_code(value), Message::Done),
            Auth::Password { .. } => Task::perform(tg::check_password(value), Message::Done),
            Auth::Email => Task::perform(tg::settings::set_auth_email(value), Message::Done),
            Auth::EmailCode { .. } => Task::perform(tg::settings::check_auth_email(value), Message::Done),
            Auth::Name => Task::perform(tg::settings::register(value), Message::Done),
            _ => Task::none(),
        }
    }

    // ---- media playback ------------------------------------------------

    fn play_download(file_id: i32) -> Task<Message> {
        Task::perform(tg::download(file_id, media::PRIORITY_VIEWER), move |result| {
            Message::PlayFile { file_id, result }
        })
    }

    fn on_play_file(&mut self, file_id: i32, result: Result<String, String>) -> Task<Message> {
        let path = match result {
            Ok(path) => path,
            Err(e) => {
                self.error(e);
                return Task::none();
            }
        };
        if self.voice.as_ref().is_none_or(|v| v.file_id != file_id) {
            return Task::none();
        }
        let resumed = self.resume.remove(&file_id).map_or(Duration::ZERO, |at| at.saturating_sub(RESUME_BACK));
        let chosen = self.voice.as_ref().map_or(Duration::ZERO, |v| v.start);
        let start = if chosen > Duration::ZERO { chosen } else { resumed };
        if chosen == Duration::ZERO && start > Duration::ZERO {
            self.info(format!("Going on from {}", tg::fmt_duration(start.as_secs() as i32)));
        }
        let volume = self.sound();
        if let Some(voice) = self.voice.as_mut() {
            match Audio::open(&path, self.speeds.get(voice.kind), volume, start) {
                Ok(audio) => voice.audio = Some(audio),
                Err(e) => {
                    self.voice = None;
                    self.error(e);
                }
            }
        }
        Task::none()
    }

    /// Enter / click on a media item: view photos and videos, play voice
    /// and music.
    fn activate_media(&mut self, msg_id: i64, item: usize) -> Task<Message> {
        let Some(media) = self.open.as_ref().and_then(|o| o.media(Viewer { msg_id, item })) else {
            return Task::none();
        };
        match media.audible() {
            Some(file) => {
                let kind = audio_kind(media);
                self.toggle_voice(msg_id, file, kind)
            }
            None if media.viewable() => self.open_viewer(Viewer { msg_id, item }),
            None => match media {
                Media::Document { file, name, .. } => {
                    let (file, name) = (*file, name.clone());
                    self.save_file(file, name, None)
                }
                Media::Locked { .. } => self.buy_message(msg_id),
                _ => Task::none(),
            },
        }
    }

    /// Download a file of a message and copy it to the downloads directory.
    fn save_file(&mut self, file: i32, name: String, action: Option<document::Action>) -> Task<Message> {
        match self.saved_files.get_mut(&file) {
            Some(SavedFile::Saved(path)) if path.is_file() => {
                if let Some(action) = action {
                    return Self::open_document(path.clone(), action);
                }
                let path = path.clone();
                self.info(format!("Already saved to {}", config::tilde(&path)));
                return Task::none();
            }
            Some(SavedFile::Saving(actions)) => {
                if let Some(action) = action.filter(|action| !actions.contains(action)) {
                    actions.push(action);
                }
                return Task::none();
            }
            _ => {}
        }
        self.saved_files.insert(file, SavedFile::Saving(action.into_iter().collect()));
        Task::perform(
            async move {
                let path = tg::download(file, media::PRIORITY_VIEWER).await?;
                tokio::task::spawn_blocking(move || {
                    document::save(Path::new(&path), &config::download_dir(), &name, action.is_some())
                        .map_err(|e| e.to_string())
                })
                .await
                .map_err(|e| e.to_string())?
            },
            move |result| Message::FileSaved { file, result },
        )
    }

    fn document_action(&mut self, index: usize, action: document::Action) -> Task<Message> {
        let Some(msg) = self.focused_message().filter(|_| self.focus == Focus::Messages) else {
            return Task::none();
        };
        let target = msg.media.iter().filter_map(|media| match media {
            Media::Document { file, name, .. } => Some((*file, name.clone())),
            _ => None,
        }).nth(index);
        match target {
            Some((file, name)) => self.save_file(file, name, Some(action)),
            None => {
                self.error("No such file in this message");
                Task::none()
            }
        }
    }

    fn open_document(path: PathBuf, action: document::Action) -> Task<Message> {
        Task::perform(document::open(path, action), Message::DocumentOpened)
    }

    /// How far the download of a file asked for with Enter is.
    pub fn file_download(&self, file: i32) -> Option<Download> {
        Some(match self.saved_files.get(&file)? {
            SavedFile::Saved(path) => Download::Saved(path.clone()),
            SavedFile::Saving(_) => Download::Saving(
                self.transfers.get(&file).filter(|t| t.total > 0).map(|t| t.done as f32 / t.total as f32),
            ),
        })
    }

    /// A file not downloaded with Enter yet.
    pub fn unsaved(&self, media: &Media) -> Option<i32> {
        match media {
            Media::Document { file, .. } if !self.saved_files.contains_key(file) => Some(*file),
            _ => None,
        }
    }

    fn toggle_voice(&mut self, msg_id: i64, file_id: i32, kind: SpeedKind) -> Task<Message> {
        // By file: the tracks of a music album are one message here.
        if let Some(voice) = self.voice.as_mut().filter(|v| v.file_id == file_id) {
            if let Some(audio) = voice.audio.as_mut() {
                audio.toggle_pause();
            }
            return Task::none();
        }
        let chat_id = self.open.as_ref().map_or(0, |o| o.id);
        let sender = self
            .open
            .as_ref()
            .and_then(|o| o.position(msg_id).map(|i| o.msgs[i].sender))
            .unwrap_or(Sender::Chat(chat_id));
        self.play_audio(chat_id, msg_id, sender, file_id, kind)
    }

    fn play_audio(&mut self, chat_id: i64, msg_id: i64, sender: Sender, file_id: i32, kind: SpeedKind) -> Task<Message> {
        self.stop_voice();
        self.voice = Some(VoicePlayback {
            chat_id,
            msg_id,
            sender,
            file_id,
            kind,
            start: Duration::ZERO,
            audio: None,
        });
        Self::play_download(file_id)
    }

    /// Go to `fraction` of a voice message or music file (starting it if
    /// something else plays), or of the video in the viewer (`None`).
    fn seek_media(&mut self, target: Option<(i64, usize)>, fraction: f64) -> Task<Message> {
        let fraction = fraction.clamp(0.0, 1.0);
        let Some((msg_id, item)) = target else {
            if let Some(movie) = self.video.as_mut().and_then(VideoPlayback::movie_mut) {
                let at = movie.video.duration().mul_f64(fraction);
                let _ = movie.seek(at);
            }
            return Task::none();
        };
        let Some(media) = self.open.as_ref().and_then(|o| o.media(Viewer { msg_id, item })) else {
            return Task::none();
        };
        let Some(file) = media.audible() else {
            return Task::none();
        };
        let known = match media {
            Media::Voice { duration, .. } | Media::Audio { duration, .. } => Duration::from_secs(*duration as u64),
            _ => Duration::ZERO,
        };
        let kind = audio_kind(media);
        if let Some(voice) = self.voice.as_mut().filter(|v| v.file_id == file) {
            match voice.audio.as_mut() {
                Some(audio) => {
                    let total = audio.duration().unwrap_or(known);
                    audio.seek(total.mul_f64(fraction));
                }
                None => voice.start = known.mul_f64(fraction),
            }
            return Task::none();
        }
        let task = self.toggle_voice(msg_id, file, kind);
        if let Some(voice) = self.voice.as_mut().filter(|v| v.file_id == file) {
            voice.start = known.mul_f64(fraction);
        }
        task
    }

    /// Stop the voice message or music, remembering where it was.
    fn stop_voice(&mut self) {
        let Some(voice) = self.voice.take() else { return };
        if let Some(audio) = voice.audio.as_ref().filter(|a| !a.finished()) {
            let at = audio.position();
            if at > Duration::ZERO {
                self.resume.insert(voice.file_id, at);
            }
        }
    }

    fn open_viewer(&mut self, viewer: Viewer) -> Task<Message> {
        self.viewer = Some(viewer);
        self.viewer_focused = true;
        let video_file = match self.viewer_media() {
            Some(Media::Video { video, round, .. }) => {
                Some((video.id, if *round { SpeedKind::Round } else { SpeedKind::Video }))
            }
            _ => None,
        };
        let round_msg = self
            .viewer_media()
            .filter(|m| matches!(m, Media::Video { round: true, .. }))
            .and_then(|_| Some((self.open.as_ref()?.id, viewer.msg_id)));
        if let Some(open) = self.open.as_mut()
            && let Some(i) = open.position(viewer.msg_id)
        {
            open.cursor = i;
        }
        self.scroll_messages();
        match video_file {
            Some((file_id, _)) if self.video.as_ref().is_some_and(|v| v.file_id == file_id) => Task::none(),
            Some((file_id, kind)) => {
                // A video brings its own sound; don't talk over it.
                self.stop_voice();
                self.video = Some(VideoPlayback {
                    file_id,
                    round_msg,
                    kind,
                    movie: None,
                    error: None,
                    speed_pending: false,
                    start: None,
                });
                let (speed, volume) = (self.speeds.get(kind), self.sound());
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || player::open_video(file_id, speed, volume).map(Shared::new))
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    move |result| Message::VideoReady { file_id, result },
                )
            }
            None => {
                self.video = None;
                Task::none()
            }
        }
    }

    fn close_viewer(&mut self) {
        let side = self.side_viewer();
        self.viewer = None;
        self.viewer_focused = false;
        self.video = None;
        // The messages get their width back.
        if side {
            self.scroll_messages();
        }
    }

    fn poll_players(&mut self) -> Task<Message> {
        let mut finished = Vec::new();
        if let Some(playback) = self.video.as_mut().filter(|p| p.speed_pending) {
            let speed = self.speeds.get(playback.kind);
            if let Some(movie) = playback.movie_mut() {
                playback.speed_pending = movie.set_speed(speed).is_err();
            }
        }
        if let Some(playback) = self.video.as_mut()
            && let Some(at) = playback.start
            && let Some(movie) = playback.movie.as_mut()
            && movie.seek(at).is_ok()
        {
            playback.start = None;
        }
        // A round video counts as watched once it played to the end.
        if let Some(playback) = self.video.as_mut()
            && let Some(video) = playback.video()
            && (video.eos() || video.position() + Duration::from_millis(300) >= video.duration())
            && video.duration() > Duration::ZERO
            && let Some((chat_id, msg_id)) = playback.round_msg.take()
        {
            finished.push((chat_id, msg_id, false));
        }
        if let Some(recorder) = self.recorder.as_mut()
            && let Err(e) = recorder.poll()
        {
            self.stop_recording(false);
            self.error(e);
        }
        if let Some(voice) = self.voice.as_mut()
            && let Some(audio) = voice.audio.as_mut()
        {
            match audio.poll() {
                Ok(()) if audio.finished() => {
                    finished.push((voice.chat_id, voice.msg_id, voice.kind == SpeedKind::Music));
                    self.voice = None;
                }
                Ok(()) => {}
                Err(e) => {
                    self.voice = None;
                    self.error(e);
                }
            }
        }
        let tasks: Vec<_> = finished
            .into_iter()
            .map(|(chat_id, msg_id, music)| {
                Task::batch([self.mark_listened(chat_id, msg_id), self.fetch_next(chat_id, msg_id, music)])
            })
            .collect();
        Task::batch(tasks)
    }

    /// The message right after one that finished playing: from the open
    /// chat when it is loaded there, else from Telegram. TDLib may answer
    /// with fewer messages than asked (often only `after` itself for a
    /// limit of 2), so it is asked for a few.
    fn fetch_next(&self, chat_id: i64, after: i64, music: bool) -> Task<Message> {
        if let Some(open) = self.open.as_ref().filter(|o| o.id == chat_id)
            && let Some(i) = open.position(after)
            && let Some(next) = open.msgs.get(i + 1)
        {
            return Task::done(Message::NextMedia { chat_id, after, music, next: Some(next.clone()) });
        }
        Task::perform(tg::history(chat_id, after, -5, 6), move |result| Message::NextMedia {
            chat_id,
            after,
            music,
            next: result.ok().and_then(|msgs| msgs.into_iter().filter(|m| m.id > after).min_by_key(|m| m.id)),
        })
    }

    /// Continue with the next message if it is a voice or round video
    /// message too (music after music), unless something else started in
    /// the meantime.
    fn play_next(&mut self, chat_id: i64, after: i64, music: bool, next: Option<Msg>) -> Task<Message> {
        let Some(next) = next.filter(|m| !m.scheduled) else {
            return Task::none();
        };
        let same_kind = next.media.first().is_some_and(|m| (audio_kind(m) == SpeedKind::Music) == music);
        match next.media.first() {
            Some(media @ (Media::Voice { .. } | Media::Audio { .. }))
                if same_kind && self.voice.is_none() && self.video.is_none() =>
            {
                let (file, kind) = (media.audible().unwrap_or_default(), audio_kind(media));
                // Follow along when the finished message is under the cursor.
                if let Some(open) = self.open.as_mut().filter(|o| o.id == chat_id)
                    && open.current().is_some_and(|m| m.id == after)
                    && let Some(i) = open.position(next.id)
                {
                    open.cursor = i;
                    self.scroll_messages();
                }
                self.play_audio(chat_id, next.id, next.sender, file, kind)
            }
            // Round videos play in the viewer: continue only from there.
            Some(Media::Video { round: true, .. })
                if !music
                    && self.viewer.is_some_and(|v| v.msg_id == after)
                    && self.open.as_ref().is_some_and(|o| o.id == chat_id && o.position(next.id).is_some()) =>
            {
                self.open_viewer(Viewer { msg_id: next.id, item: 0 })
            }
            // A voice message followed by a round video, in the open chat.
            Some(Media::Video { round: true, .. })
                if !music
                    && self.viewer.is_none()
                    && self.voice.is_none()
                    && self.open.as_ref().is_some_and(|o| o.id == chat_id && o.position(next.id).is_some()) =>
            {
                self.select_message(next.id);
                self.open_viewer(Viewer { msg_id: next.id, item: 0 })
            }
            // A round video that ended in the viewer, followed by a voice.
            Some(Media::Voice { file, .. })
                if self.viewer.is_some_and(|v| v.msg_id == after) && self.voice.is_none() =>
            {
                let file = *file;
                self.close_viewer();
                if let Some(open) = self.open.as_mut().filter(|o| o.id == chat_id)
                    && let Some(i) = open.position(next.id)
                {
                    open.cursor = i;
                    self.scroll_messages();
                }
                self.play_audio(chat_id, next.id, next.sender, file, SpeedKind::Voice)
            }
            _ => Task::none(),
        }
    }

    /// Played to the end: mark it listened here and, for incoming
    /// messages, tell Telegram (the sender sees it too).
    fn mark_listened(&mut self, chat_id: i64, msg_id: i64) -> Task<Message> {
        let mut report = false;
        if let Some(open) = self.open.as_mut().filter(|o| o.id == chat_id)
            && let Some(i) = open.position(msg_id)
        {
            let msg = &mut open.msgs[i];
            for media in msg.media.iter_mut().filter(|m| m.unlistened()) {
                media.set_listened();
                report = !msg.outgoing;
            }
        }
        if report {
            Task::perform(tg::open_content(chat_id, msg_id), Message::Done)
        } else {
            Task::none()
        }
    }

    fn toggle_pause(&mut self) -> Task<Message> {
        if let Some(playback) = self.video.as_mut()
            && let Some(movie) = playback.movie.as_mut()
        {
            // Played to the end: it starts over at 1x, so the speed is set again.
            playback.speed_pending |= movie.video.eos();
            movie.video.set_paused(!movie.video.paused());
        } else if let Some(audio) = self.voice.as_mut().and_then(|v| v.audio.as_mut()) {
            audio.toggle_pause();
        } else if let Some(msg) = self.open.as_ref().and_then(OpenChat::current)
            && let Some(item) = msg.media.iter().position(|m| m.audible().is_some())
        {
            return self.activate_media(msg.id, item);
        }
        Task::none()
    }

    fn seek(&mut self, delta: f64) {
        if let Some(movie) = self.video.as_mut().and_then(VideoPlayback::movie_mut) {
            let target = (movie.video.position().as_secs_f64() + delta)
                .clamp(0.0, movie.video.duration().as_secs_f64());
            let _ = movie.seek(Duration::from_secs_f64(target));
        } else if let Some(audio) = self.voice.as_mut().and_then(|v| v.audio.as_mut()) {
            audio.seek_by(delta);
        }
    }

    /// What plays now, for a timecode: chat, message (the album part) and
    /// where it is.
    pub fn playing_at(&self) -> Option<(i64, i64, Duration)> {
        if let Some(movie) = self.video.as_ref().and_then(|p| p.movie.as_ref())
            && let (Some(open), Some(viewer)) = (&self.open, self.viewer)
        {
            let msg_id = open
                .position(viewer.msg_id)
                .map(|i| &open.msgs[i])
                .filter(|m| m.members.len() == m.media.len())
                .and_then(|m| m.members.get(viewer.item).copied())
                .unwrap_or(viewer.msg_id);
            return Some((open.id, msg_id, movie.video.position()));
        }
        let voice = self.voice.as_ref()?;
        Some((voice.chat_id, voice.msg_id, voice.audio.as_ref()?.position()))
    }

    /// `Alt-t`: the time of what plays, put in the message being written
    /// as a reply to it, which Telegram turns into a link to that moment.
    fn insert_timecode(&mut self) {
        let Some((chat_id, msg_id, at)) = self.playing_at() else {
            self.error("Nothing is playing");
            return;
        };
        if self.open.is_none() {
            self.error("Open a chat first");
            return;
        }
        if !self.may_post() {
            return;
        }
        let stamp = tg::fmt_duration(i32::try_from(at.as_secs()).unwrap_or(i32::MAX));
        let here = self.open.as_ref().is_some_and(|o| o.id == chat_id && o.position(msg_id).is_some());
        match self.compose {
            Compose::New if here => {
                self.compose = Compose::Reply(msg_id);
                self.scroll_messages();
            }
            Compose::Reply(id) if here && id == msg_id => {}
            _ if !here => self.info(format!("{stamp}: it plays in another chat, so the time is no link here")),
            _ => self.info(format!("{stamp}: a link only in a reply to what plays")),
        }
        if self.mode != Mode::Insert {
            self.input.checkpoint();
        }
        let before = self.input.as_str()[..self.input.cursor()].chars().next_back();
        let space = if before.is_some_and(|c| !c.is_whitespace()) { " " } else { "" };
        self.input.insert(&format!("{space}{stamp} "));
        self.mode = Mode::Insert;
    }

    /// What the times in a message play: its own voice, music or video,
    /// else that of the message it replies to, when it is loaded.
    pub fn timecode_media<'a>(&'a self, m: &'a Msg) -> Option<(Viewer, &'a Media)> {
        let open = self.open.as_ref()?;
        let playable = |media: &Media| matches!(media, Media::Voice { .. } | Media::Audio { .. } | Media::Video { .. });
        let first = |msg: &Msg| msg.media.iter().position(playable);
        if let Some(item) = first(m) {
            return Some((Viewer { msg_id: m.id, item }, &m.media[item]));
        }
        let target = m.reply_to?;
        let replied = &open.msgs[open.position(target)?];
        // The album part replied to, else its first one that plays.
        let item = Some(replied)
            .filter(|r| r.members.len() == r.media.len())
            .and_then(|r| r.members.iter().position(|&id| id == target))
            .filter(|&i| playable(&replied.media[i]))
            .or_else(|| first(replied))?;
        Some((Viewer { msg_id: replied.id, item }, &replied.media[item]))
    }

    /// The times in a message that point into what it plays (none past its
    /// end), like those Telegram makes links.
    pub fn message_timecodes(&self, m: &Msg) -> Vec<tg::Timecode> {
        let mut codes = tg::timecodes(&m.text);
        if codes.is_empty() {
            return codes;
        }
        let Some((_, media)) = self.timecode_media(m) else {
            return Vec::new();
        };
        let length = match media {
            Media::Voice { duration, .. } | Media::Audio { duration, .. } | Media::Video { duration, .. } => *duration,
            _ => 0,
        };
        if length > 0 {
            codes.retain(|c| c.secs <= length as u32);
        }
        codes
    }

    /// `t`, `T`, `3t`: play from a time in the message under the cursor.
    fn step_timecode(&mut self, step: TimecodeStep) -> Task<Message> {
        let Some(m) = self.focused_message() else {
            self.error("Select a message first (l)");
            return Task::none();
        };
        let (id, count) = (m.id, self.message_timecodes(m).len());
        if count == 0 {
            let error = if !tg::timecodes(&m.text).is_empty() && m.reply_to.is_some() {
                "Its times point to a message that isn't loaded or doesn't play"
            } else {
                "No times like 1:23 in this message"
            };
            self.error(error);
            return Task::none();
        }
        let current = self.timecode.filter(|&(at, _)| at == id).map(|(_, i)| i);
        let i = match step {
            TimecodeStep::Nth(n) if n == 0 || n > count => {
                self.error(format!("The message has {count} times"));
                return Task::none();
            }
            TimecodeStep::Nth(n) => n - 1,
            TimecodeStep::Next => current.map_or(0, |i| (i + 1) % count),
            TimecodeStep::Prev => current.map_or(count - 1, |i| (i + count - 1) % count),
        };
        self.play_timecode(id, i)
    }

    /// Play from the `i`-th time in the message `msg_id` of the open chat.
    fn play_timecode(&mut self, msg_id: i64, i: usize) -> Task<Message> {
        let Some(m) = self.open.as_ref().and_then(|o| o.position(msg_id).map(|p| &o.msgs[p])) else {
            return Task::none();
        };
        let codes = self.message_timecodes(m);
        let (Some(code), Some((at, _))) = (codes.get(i), self.timecode_media(m)) else {
            return Task::none();
        };
        let (id, count, time) = (m.id, codes.len(), Duration::from_secs(u64::from(code.secs)));
        self.timecode = Some((id, i));
        let stamp = tg::fmt_duration(code.secs as i32);
        self.info(if count > 1 { format!("From {stamp} ({}/{count}, t/T next/previous)", i + 1) } else { format!("From {stamp}") });
        self.play_at(at, time)
    }

    /// Play a voice, music or video item of the open chat from `time`.
    fn play_at(&mut self, at: Viewer, time: Duration) -> Task<Message> {
        let Some(open) = self.open.as_ref() else {
            return Task::none();
        };
        let Some(media) = open.media(at) else {
            return Task::none();
        };
        if let Some(file) = media.audible() {
            let kind = audio_kind(media);
            if let Some(voice) = self.voice.as_mut().filter(|v| v.file_id == file) {
                match voice.audio.as_mut() {
                    Some(audio) => {
                        audio.seek(time);
                        if audio.paused() {
                            audio.toggle_pause();
                        }
                    }
                    None => voice.start = time,
                }
                return Task::none();
            }
            let chat_id = open.id;
            let sender = open.position(at.msg_id).map_or(Sender::Chat(chat_id), |i| open.msgs[i].sender);
            // From the very start, not from where it was left.
            self.resume.remove(&file);
            let task = self.play_audio(chat_id, at.msg_id, sender, file, kind);
            if let Some(voice) = self.voice.as_mut() {
                voice.start = time;
            }
            return task;
        }
        if self.viewer == Some(at)
            && let Some(playback) = self.video.as_mut()
        {
            match playback.movie.as_mut() {
                Some(movie) => {
                    playback.speed_pending |= movie.video.eos();
                    if movie.seek(time).is_err() {
                        playback.start = Some(time);
                    }
                    movie.video.set_paused(false);
                }
                None => playback.start = Some(time),
            }
            return Task::none();
        }
        let task = self.open_viewer(at);
        if let Some(playback) = self.video.as_mut() {
            playback.start = Some(time);
        }
        task
    }

    /// The kind of media whose speed `[`/`]` change: what plays now, else
    /// voice messages.
    fn speed_kind(&self) -> SpeedKind {
        match (&self.video, &self.voice) {
            (Some(video), _) => video.kind,
            (None, Some(voice)) => voice.kind,
            (None, None) => SpeedKind::Voice,
        }
    }

    /// Speed of what plays now (or of voice messages).
    pub fn speed(&self) -> f64 {
        self.speeds.get(self.speed_kind())
    }

    /// One volume for videos and voice messages, kept across restarts;
    /// changing it turns the sound back on.
    fn set_bionic(&mut self, on: bool) {
        self.bionic = on;
        config::save_bionic(on);
        self.info(if on { "Bionic reading on" } else { "Bionic reading off" });
    }

    fn set_volume(&mut self, volume: f64) {
        self.volume = volume;
        self.silent = false;
        player::save_volume(volume);
        self.apply_sound();
        self.info(format!("Volume {}", player::fmt_volume(volume)));
    }

    /// Sound off, or back on at the volume it had (`m` in the viewer).
    fn toggle_silent(&mut self) {
        self.silent = !self.silent;
        self.apply_sound();
        self.info(if self.silent {
            "Sound off (m turns it back on)".to_owned()
        } else {
            format!("Sound on, volume {}", player::fmt_volume(self.volume))
        });
    }

    /// The volume players get: none while the sound is off.
    fn sound(&self) -> f64 {
        if self.silent { 0.0 } else { self.volume }
    }

    fn apply_sound(&mut self) {
        let volume = self.sound();
        if let Some(movie) = self.video.as_mut().and_then(VideoPlayback::movie_mut) {
            movie.set_volume(volume);
        }
        if let Some(audio) = self.voice.as_ref().and_then(|v| v.audio.as_ref()) {
            audio.set_volume(volume);
        }
    }

    fn set_speed(&mut self, speed: f64) {
        self.speeds.set(self.speed_kind(), speed);
        self.speeds.save();
        if let Some(playback) = self.video.as_mut()
            && let Some(movie) = playback.movie_mut()
        {
            playback.speed_pending = movie.set_speed(speed).is_err();
        }
        if let Some(audio) = self.voice.as_mut().and_then(|v| v.audio.as_mut()) {
            audio.set_speed(speed);
        }
        self.info(format!("Speed {}", player::fmt_speed(speed)));
    }

    // ---- keyboard ------------------------------------------------------

    fn on_key(&mut self, key: &Key, physical: Physical, mods: Modifiers, text: Option<&str>) -> Task<Message> {
        if self.profile_gallery.is_some() {
            return self.key_profile_gallery(normalize(key, physical, mods));
        }
        if self.settings.is_some() && self.mode == Mode::Normal {
            return match normalize(key, physical, mods) {
                Some(key) if self.confirm.is_some() => self.key_confirm(key),
                _ if self.confirm.is_some() => Task::none(),
                _ => self.key_settings(key, physical, mods, text),
            };
        }
        if self.auth != Auth::Ready
            && matches!(self.mode, Mode::Insert | Mode::Text | Mode::Normal)
            && normalize(key, physical, mods) == Some(NKey::Tab)
        {
            return self.switch_login();
        }
        if self.hinting().is_some() {
            return self.key_hint(normalize(key, physical, mods));
        }
        if self.starts_hint(normalize(key, physical, mods)) {
            return self.start_hint();
        }
        if (mods.alt() || mods.control()) && self.auth == Auth::Ready && self.confirm.is_none()
            && matches!(self.mode, Mode::Insert | Mode::Text | Mode::Normal | Mode::Read)
        {
            match normalize(key, physical, mods) {
                Some(NKey::Alt('e') | NKey::Ctrl('.')) => return self.act(Action::Emoji),
                Some(NKey::Alt('i')) => return self.act(Action::Profile),
                Some(NKey::Alt('o')) => return self.act(Action::Shared),
                // What plays, while writing about it: pause, nudge, quote the time.
                Some(NKey::Alt('a')) => return self.answer_call(),
                Some(NKey::Alt('x')) => return self.hang_up_call(None),
                Some(NKey::Alt('m')) => return self.toggle_call_mic(),
                Some(NKey::Alt('p')) => return self.toggle_pause(),
                Some(NKey::Alt('h')) => {
                    self.seek(-SEEK);
                    return Task::none();
                }
                Some(NKey::Alt('l')) => {
                    self.seek(SEEK);
                    return Task::none();
                }
                Some(NKey::Alt('t')) => {
                    self.insert_timecode();
                    return Task::none();
                }
                _ => {}
            }
        }
        if self.profile_row.is_some() && self.profile_visible() && self.confirm.is_none() {
            return self.key_profile(normalize(key, physical, mods));
        }
        if self.shared_focused() && !matches!(self.mode, Mode::Command | Mode::Search | Mode::Record) {
            return self.key_shared(normalize(key, physical, mods));
        }
        let emoji_focused = self.emoji.as_ref().is_some_and(|picker| picker.focused);
        if self.mode == Mode::Insert && !emoji_focused && mods.is_empty()
            && let Key::Named(key) = key
            && let Some(task) = self.key_sticker_suggestions(*key)
        {
            return task;
        }
        if emoji_focused && matches!(self.mode, Mode::Insert | Mode::Text | Mode::Normal) {
            return self.key_emoji(key, physical, mods, text);
        }
        match self.mode {
            Mode::Insert => self.key_insert(key, physical, mods, text),
            Mode::Text => self.key_text(key, physical, mods),
            Mode::Read => self.key_read(key, physical, mods),
            Mode::Command | Mode::Search => self.key_cmdline(key, physical, mods, text),
            Mode::Record => match normalize(key, physical, mods) {
                Some(NKey::Char('q') | NKey::Enter) => self.finish_recording(),
                Some(NKey::Esc) => {
                    self.stop_recording(false);
                    self.info("Recording discarded");
                    Task::none()
                }
                _ => Task::none(),
            },
            Mode::Normal => {
                let Some(key) = normalize(key, physical, mods) else {
                    return Task::none();
                };
                if self.confirm.is_some() {
                    return self.key_confirm(key);
                }
                if self.viewer_keys() {
                    return self.key_viewer(key);
                }
                // Visual selection: one key acts, like Vim's `d` and `y`.
                if self.selecting() && self.focus == Focus::Messages {
                    match key {
                        NKey::Char('d' | 'x') => return self.act(Action::Delete),
                        NKey::Char('y' | 'Y') => return self.act(Action::Yank),
                        _ => {}
                    }
                }
                match self.pending.feed(key) {
                    Some(action) => self.act(action),
                    None => Task::none(),
                }
            }
        }
    }

    fn key_sticker_suggestions(&mut self, key: Named) -> Option<Task<Message>> {
        let suggestions = self.sticker_suggestions.as_mut().filter(|s| !s.items.is_empty())?;
        let selected = match (suggestions.selected, key) {
            (None, Named::ArrowUp) => 0,
            (Some(i), Named::ArrowLeft) => i.saturating_sub(1),
            (Some(i), Named::ArrowRight) => (i + 1).min(suggestions.items.len() - 1),
            (Some(i), Named::Enter) => {
                let request = suggestions.request;
                let file = suggestions.items[i].inline_file()?;
                return Some(self.send_suggested_sticker(request, file));
            }
            (Some(_), Named::ArrowDown | Named::Escape) => {
                suggestions.selected = None;
                return Some(Task::none());
            }
            _ => {
                suggestions.selected = None;
                return None;
            }
        };
        suggestions.selected = Some(selected);
        Some(iced::widget::operation::scroll_to(
            view::STICKER_SUGGESTIONS_ID,
            iced::widget::scrollable::AbsoluteOffset {
                x: Some(selected as f32 * view::STICKER_SUGGESTION_CELL),
                y: None,
            },
        ))
    }

    fn emoji_rows(&self) -> usize {
        view::emoji_rows(self)
    }

    fn unfocus_sidebar(&mut self) {
        self.profile_row = None;
        if let Some(panel) = &mut self.shared {
            panel.focused = false;
        }
        if let Some(picker) = &mut self.emoji {
            if picker.react.is_some() {
                self.close_emoji();
            } else {
                picker.focused = false;
                picker.searching = false;
            }
        }
    }

    fn focus_compose(&mut self) -> Task<Message> {
        self.unfocus_sidebar();
        if !self.can_focus_compose() {
            return Task::none();
        }
        self.viewer_focused = false;
        if self.forward.is_none() {
            self.focus = Focus::Messages;
        }
        if let Some(suggestions) = &mut self.sticker_suggestions {
            suggestions.selected = None;
        }
        if self.mode == Mode::Insert {
            return Task::none();
        }
        self.reading = None;
        self.pending.clear();
        self.text_pending = TextPending::default();
        self.act(Action::Append)
    }

    fn open_emoji(&mut self) {
        if self.open.is_none() || self.auth != Auth::Ready {
            self.error("Open a chat first (Enter)");
            return;
        }
        if !self.can_write_message() {
            self.error("You can't write in this chat");
            return;
        }
        if !self.sidebar_enabled {
            self.error("Sidebar is off. Enable it with :sidebar on");
            return;
        }
        self.reading = None;
        self.pending.clear();
        self.text_pending = TextPending::default();
        self.viewer_focused = false;
        self.focus = Focus::Messages;
        self.mode = Mode::Insert;
        self.profile_open = false;
        self.profile_row = None;
        if self.emoji.as_ref().is_some_and(|picker| picker.react.is_some()) {
            self.close_emoji();
        }
        self.sync_emoji();
        if let Some(picker) = &mut self.emoji {
            picker.focused = true;
        }
    }

    fn sync_emoji(&mut self) {
        if self.sidebar_enabled && !self.profile_open && self.can_write_message() {
            if self.emoji.is_none() {
                self.emoji = Some(Picker::new(&self.recent_emoji));
                self.scroll_messages();
            }
        } else if self.emoji.as_ref().is_some_and(|picker| picker.react.is_none()) {
            self.close_emoji();
        }
    }

    fn show_profile(&mut self) -> Task<Message> {
        if self.open.is_none() || self.auth != Auth::Ready {
            return Task::none();
        }
        if !self.sidebar_enabled {
            self.error("Sidebar is off. Enable it with :sidebar on");
            return Task::none();
        }
        if self.confirm.is_some() || !matches!(self.mode, Mode::Normal | Mode::Insert | Mode::Text | Mode::Read) {
            return Task::none();
        }
        if self.viewer.is_some() && !self.viewer_side {
            self.close_viewer();
        }
        if !self.profile_visible() {
            self.profile_open = true;
            self.pending.clear();
            self.close_emoji();
            self.scroll_messages();
        }
        self.viewer_focused = false;
        self.pending.clear();
        let row = *self.profile_row.get_or_insert(ProfileRow::Photo);
        view::reveal_profile_row(row)
    }

    fn key_profile(&mut self, key: Option<NKey>) -> Task<Message> {
        match key {
            Some(NKey::Esc | NKey::Tab) => {
                self.profile_row = None;
                self.status = None;
            }
            Some(NKey::Char('o')) => return self.open_profile_photos(),
            Some(NKey::Char('i')) if self.person.is_some() => return self.open_person_chat(),
            Some(NKey::Enter) if self.profile_row == Some(ProfileRow::Chat) => return self.open_person_chat(),
            Some(key @ (NKey::Char('c') | NKey::Enter))
                if let Some(row) = self.profile_row
                    && (key == NKey::Char('c') || row != ProfileRow::Photo)
                    && self.own_row_editable(row) =>
            {
                return self.edit_profile_row(row).unwrap_or_else(Task::none);
            }
            Some(NKey::Enter) if self.profile_row == Some(ProfileRow::Photo) => return self.open_profile_photos(),
            Some(NKey::Char('y') | NKey::Ctrl('c') | NKey::Enter) => {
                if let Some(ProfileRow::Field(selected)) = self.profile_row
                    && let Some((_, Ok(value))) = view::profile_fields(self).into_iter().find(|(label, _)| *label == selected)
                {
                    self.info("Copied to clipboard");
                    return iced::clipboard::write(value);
                }
            }
            Some(key @ (NKey::Char('j' | 'k') | NKey::Down | NKey::Up)) => {
                let rows = self.profile_cursor_rows();
                let index = rows.iter().position(|row| Some(*row) == self.profile_row).unwrap_or(0);
                let next = if matches!(key, NKey::Char('j') | NKey::Down) {
                    (index + 1).min(rows.len() - 1)
                } else {
                    index.saturating_sub(1)
                };
                self.profile_row = Some(rows[next]);
                self.status = None;
                return view::reveal_profile_row(rows[next]);
            }
            _ => {}
        }
        Task::none()
    }

    fn open_profile_photos(&mut self) -> Task<Message> {
        let Some(who) = self.profile_subject().filter(|_| self.profile_visible()) else {
            return Task::none();
        };
        // The chat with a person, if there is one, has their id.
        let (cursor, chat) = match who {
            Sender::User(id) => (tg::ProfilePhotoCursor::User { id, offset: 0 }, id),
            Sender::Chat(id) => (tg::ProfilePhotoCursor::Chat { id, from_message: 0 }, id),
        };
        let known = self.chats.get(&chat).and_then(|chat| chat.photo);
        self.profile_request = self.profile_request.wrapping_add(1);
        self.profile_row = Some(ProfileRow::Photo);
        self.status = None;
        self.profile_gallery = Some(ProfileGallery {
            request: self.profile_request,
            photos: known.into_iter().collect(),
            index: 0,
            loading: false,
            error: false,
            next: Some(cursor),
        });
        self.load_profile_photos(false)
    }

    fn load_profile_photos(&mut self, advance: bool) -> Task<Message> {
        let Some(gallery) = self.profile_gallery.as_mut().filter(|gallery| !gallery.loading) else {
            return Task::none();
        };
        let Some(cursor) = gallery.next else {
            return Task::none();
        };
        gallery.loading = true;
        gallery.error = false;
        let request = gallery.request;
        Task::perform(tg::profile_photos(cursor), move |result| Message::ProfilePhotos { request, advance, result })
    }

    fn on_profile_photos(&mut self, request: u64, advance: bool, result: Result<tg::ProfilePhotoPage, String>) -> Task<Message> {
        let Some(gallery) = self.profile_gallery.as_mut().filter(|gallery| gallery.request == request) else {
            return Task::none();
        };
        gallery.loading = false;
        let Ok(page) = result else {
            gallery.error = true;
            return Task::none();
        };
        let previous_len = gallery.photos.len();
        gallery.next = page.next;
        for photo in page.photos {
            if !gallery.photos.iter().any(|existing| existing.same_photo(photo)) {
                gallery.photos.push(photo);
            }
        }
        if advance && gallery.photos.len() > previous_len && gallery.index + 1 == previous_len {
            gallery.index += 1;
        }
        if gallery.photos.len() == previous_len && (advance || previous_len == 0) {
            return self.load_profile_photos(advance);
        }
        Task::none()
    }

    fn key_profile_gallery(&mut self, key: Option<NKey>) -> Task<Message> {
        let Some(gallery) = &mut self.profile_gallery else {
            return Task::none();
        };
        match key {
            Some(NKey::Esc | NKey::Alt('i')) => {
                self.profile_gallery = None;
                return view::reveal_profile_row(ProfileRow::Photo);
            }
            Some(NKey::Char('k' | 'h') | NKey::Up | NKey::Left) => gallery.index = gallery.index.saturating_sub(1),
            Some(NKey::Char('j' | 'l') | NKey::Down | NKey::Right) => {
                if gallery.index + 1 < gallery.photos.len() {
                    gallery.index += 1;
                } else {
                    return self.load_profile_photos(true);
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn set_sidebar(&mut self, enabled: bool) {
        if let Err(error) = config::save_sidebar(enabled) {
            self.error(format!("Could not save sidebar setting: {error}"));
            return;
        }
        self.sidebar_enabled = enabled;
        if !enabled {
            self.profile_open = false;
            self.profile_row = None;
        }
        self.sync_emoji();
        self.scroll_messages();
        self.info(if enabled { "Sidebar on" } else { "Sidebar off" });
    }

    fn sync_profile(&mut self) -> Task<Message> {
        let Some(open) = self.open.as_ref().filter(|_| self.profile_open && self.auth == Auth::Ready) else {
            self.profile = None;
            self.person = None;
            self.profile_row = None;
            self.profile_gallery = None;
            return Task::none();
        };
        let chat_id = open.id;
        let Some(who) = self.profile_subject() else {
            return Task::none();
        };
        if self.profile.as_ref().is_some_and(|profile| profile.of == (chat_id, who)) {
            return Task::none();
        }
        self.profile = None;
        let target = match who {
            Sender::User(id) => tg::ProfileTarget::User(id),
            Sender::Chat(id) => match self.chats.get(&id) {
                Some(chat) => tg::ProfileTarget::from(&chat.source),
                None => return Task::none(),
            },
        };
        self.profile_request = self.profile_request.wrapping_add(1);
        let request = self.profile_request;
        self.profile = Some(ChatProfile { of: (chat_id, who), request, details: None, history: None });
        let known_count = open.total.filter(|_| open.thread.is_none() && open.tag.is_none());
        let details = Task::batch([
            Task::perform(tg::profile(target), move |result| Message::ProfileDetails { request, result }),
            if self.profile_is_own() { self.load_stars(false) } else { Task::none() },
        ]);
        // How much was written is told of the open chat only.
        if self.person.is_some() {
            return details;
        }
        Task::batch([
            details,
            Task::perform(
                async move {
                    let (count, first) = futures::join!(
                        async {
                            match known_count {
                                Some(count) => Some(count),
                                None => tg::message_count(chat_id).await.ok(),
                            }
                        },
                        tg::first_message_date(chat_id),
                    );
                    (count, first.ok().flatten())
                },
                move |(count, first)| Message::ProfileHistory { request, count, first },
            ),
        ])
    }

    fn close_emoji(&mut self) {
        if self.emoji.take().is_some() {
            self.scroll_messages();
        }
    }

    fn insert_emoji(&mut self, e: &str) {
        self.input.insert(e);
        emoji::remember(&mut self.recent_emoji, e);
        emoji::save_recent(&self.recent_emoji);
        if matches!(self.mode, Mode::Normal | Mode::Text) {
            self.mode = Mode::Insert;
        }
    }

    /// Keys while the emoji panel has focus: h/j/k/l move, Enter inserts,
    /// Tab switches groups, `/` searches by name, Esc releases focus.
    fn key_emoji(&mut self, key: &Key, physical: Physical, mods: Modifiers, text: Option<&str>) -> Task<Message> {
        let rows = self.emoji_rows();
        let items: Vec<String> = self
            .emoji
            .as_ref()
            .map(|p| p.items(&self.recent_emoji).into_iter().map(str::to_owned).collect())
            .unwrap_or_default();
        let Some(picker) = self.emoji.as_mut() else {
            return Task::none();
        };
        let reacting = picker.react.is_some();
        if picker.searching {
            match key {
                Key::Named(Named::Escape | Named::Enter) => picker.searching = false,
                Key::Named(Named::Backspace) => {
                    picker.query.pop();
                    picker.cursor = 0;
                    picker.top = 0;
                }
                Key::Named(Named::ArrowDown) => picker.step(0, 1, items.len(), rows),
                Key::Named(Named::ArrowUp) => picker.step(0, -1, items.len(), rows),
                _ => {
                    if let Some(t) = text.filter(|t| !mods.control() && !t.chars().any(char::is_control)) {
                        picker.query.push_str(t);
                        picker.cursor = 0;
                        picker.top = 0;
                    }
                }
            }
            return Task::none();
        }
        if matches!(key, Key::Named(Named::Backspace)) {
            self.input.backspace();
            return Task::none();
        }
        if matches!(key, Key::Named(Named::Tab)) {
            if !reacting {
                picker.next_tab(if mods.shift() { -1 } else { 1 });
            }
            return Task::none();
        }
        let Some(nkey) = normalize(key, physical, mods) else {
            return Task::none();
        };
        let mut pick = None;
        match nkey {
            NKey::Esc => {
                if reacting {
                    self.close_emoji();
                } else {
                    picker.focused = false;
                }
                return Task::none();
            }
            NKey::Char('h') | NKey::Left => picker.step(-1, 0, items.len(), rows),
            NKey::Char('l') | NKey::Right => picker.step(1, 0, items.len(), rows),
            NKey::Char('j') | NKey::Down => picker.step(0, 1, items.len(), rows),
            NKey::Char('k') | NKey::Up => picker.step(0, -1, items.len(), rows),
            NKey::Ctrl('d') => picker.step(0, rows as isize / 2, items.len(), rows),
            NKey::Ctrl('u') => picker.step(0, -(rows as isize) / 2, items.len(), rows),
            NKey::Char('g') => picker.step(-(items.len() as isize), 0, items.len(), rows),
            NKey::Char('G') => picker.step(items.len() as isize, 0, items.len(), rows),
            // Reactions have no groups: digits pick the n-th one.
            NKey::Char(c @ '1'..='9') if reacting => pick = items.get(c as usize - '1' as usize).cloned(),
            NKey::Char(']') if !reacting => picker.next_tab(1),
            NKey::Char('[') if !reacting => picker.next_tab(-1),
            NKey::Char(c @ '0'..='9') if !reacting => picker.set_tab((c as usize - '0' as usize + 9) % 10),
            NKey::Char('/') => {
                picker.searching = true;
                picker.query.clear();
                picker.cursor = 0;
                picker.top = 0;
            }
            NKey::Enter | NKey::Space => pick = items.get(picker.cursor).cloned(),
            _ => {}
        }
        match pick {
            Some(e) => self.pick_emoji(e),
            None => Task::none(),
        }
    }

    /// An emoji chosen in the panel: typed, or put as the reaction.
    fn pick_emoji(&mut self, e: String) -> Task<Message> {
        let Some(picker) = &self.emoji else {
            return Task::none();
        };
        let Some(react) = picker.react.clone() else {
            if !self.can_focus_compose() {
                return Task::none();
            }
            let focus = if picker.focused { Task::none() } else { self.focus_compose() };
            self.insert_emoji(&e);
            return focus;
        };
        self.close_emoji();
        if self.open.as_ref().is_none_or(|o| o.id != react.chat_id) {
            return Task::none();
        }
        self.toggle_reaction(react.msg_id, e)
    }

    fn reaction_chosen(&self, msg_id: i64, kind: &ReactionKind) -> bool {
        self.open
            .as_ref()
            .and_then(|o| o.position(msg_id).map(|i| &o.msgs[i]))
            .is_some_and(|m| m.reactions.iter().any(|r| r.chosen && r.kind == *kind))
    }

    /// Put the reaction on the message, or take it back if it's already there.
    fn toggle_reaction(&mut self, msg_id: i64, emoji: String) -> Task<Message> {
        let Some(chat_id) = self.open.as_ref().map(|o| o.id) else {
            return Task::none();
        };
        let kind = ReactionKind::Emoji(emoji.clone());
        if self.reaction_chosen(msg_id, &kind) {
            Task::perform(tg::remove_reaction(chat_id, msg_id, kind), Message::Done)
        } else {
            emoji::remember(&mut self.recent_emoji, &emoji);
            emoji::save_recent(&self.recent_emoji);
            Task::perform(tg::add_reaction(chat_id, msg_id, emoji), Message::Done)
        }
    }

    fn key_confirm(&mut self, key: NKey) -> Task<Message> {
        let (chat_id, ids) = match self.confirm.take() {
            Some(Confirm::Delete { chat_id, ids }) => (chat_id, ids),
            Some(Confirm::Leave { chat_id, title }) if matches!(key, NKey::Char('y') | NKey::Enter) => {
                self.info(format!("Left {title}"));
                return Task::perform(tg::leave(chat_id), Message::Done);
            }
            Some(Confirm::Leave { .. }) => {
                self.info("Staying");
                return Task::none();
            }
            Some(Confirm::BotAlert(_)) => return Task::none(),
            Some(Confirm::OpenApp { source, title, .. }) if matches!(key, NKey::Char('y') | NKey::Enter) => {
                return self.open_app(source, title);
            }
            Some(Confirm::OpenApp { .. }) => {
                self.info("Not opened");
                return Task::none();
            }
            Some(Confirm::Settings { then, .. }) if key == NKey::Char('y') => return self.settings_act(*then),
            Some(Confirm::Settings { .. }) => {
                self.info("Nothing changed");
                return Task::none();
            }
            Some(Confirm::Pin { chat_id, msg_id, how }) => return self.key_pin(chat_id, msg_id, how, key),
            Some(question @ (Confirm::Pay { .. } | Confirm::PaidMessages(_))) => return self.key_pay(question, key),
            Some(Confirm::Quit) if matches!(key, NKey::Char('y') | NKey::Enter) => return self.handle(Message::Quit),
            Some(Confirm::Quit) => {
                self.info("Not quitting");
                return Task::none();
            }
            None => return Task::none(),
        };
        let revoke = match key {
            NKey::Char('y') => true,
            NKey::Char('m') => false,
            _ => {
                self.info("Cancelled");
                return Task::none();
            }
        };
        self.info(if revoke { "Deleted for everyone" } else { "Deleted for me" });
        Task::perform(tg::delete(chat_id, ids, revoke), Message::Done)
    }

    fn key_viewer(&mut self, key: NKey) -> Task<Message> {
        let (Some(open), Some(viewer)) = (&self.open, self.viewer) else {
            return Task::none();
        };
        let next = match key {
            NKey::Char('j' | 'n') => open.viewable_near(viewer, 1),
            NKey::Char('k' | 'p') => open.viewable_near(viewer, -1),
            NKey::Char('h' | 'H') | NKey::Left => {
                self.seek(-SEEK);
                None
            }
            NKey::Char('l' | 'L') | NKey::Right => {
                self.seek(SEEK);
                None
            }
            NKey::Space => return self.toggle_pause(),
            NKey::Char(']' | '+') => {
                self.set_speed(player::faster(self.speed()));
                None
            }
            NKey::Char('[' | '-') => {
                self.set_speed(player::slower(self.speed()));
                None
            }
            NKey::Char('=') => {
                self.set_speed(1.0);
                None
            }
            // Like a video on a web page: arrows up and down, `m` mutes.
            NKey::Up | NKey::Char('}') => {
                self.set_volume(player::louder(self.volume));
                None
            }
            NKey::Down | NKey::Char('{') => {
                self.set_volume(player::quieter(self.volume));
                None
            }
            NKey::Char('m') => {
                self.toggle_silent();
                None
            }
            NKey::Esc | NKey::Enter | NKey::Char('q' | 'o') => {
                self.close_viewer();
                None
            }
            // Full screen ↔ beside the chat, for the rest of the session.
            NKey::Char('s') => {
                self.viewer_side = !self.viewer_side;
                self.viewer_focused = true;
                self.scroll_messages();
                None
            }
            // Beside the chat: the keys go to the messages, it plays on.
            NKey::Tab | NKey::Ctrl('h') if self.viewer_side => {
                self.viewer_focused = false;
                self.focus = Focus::Messages;
                None
            }
            _ => None,
        };
        match next {
            Some(next) => self.open_viewer(next),
            None => Task::none(),
        }
    }

    fn key_insert(&mut self, key: &Key, physical: Physical, mods: Modifiers, text: Option<&str>) -> Task<Message> {
        if let Key::Named(arrow @ (Named::ArrowUp | Named::ArrowDown)) = key
            && self.compose_line(*arrow == Named::ArrowDown)
        {
            return Task::none();
        }
        if self.auth == Auth::Ready
            && mods.shift()
            && matches!(key, Key::Named(Named::Enter))
        {
            self.input.insert("\n");
            return Task::none();
        }
        if self.auth == Auth::Ready && mods.alt() && matches!(key, Key::Named(Named::Enter)) {
            return self.send_with(SendOptions {
                silent: true,
                ..SendOptions::default()
            });
        }
        if self.auth == Auth::Ready
            && matches!(key, Key::Named(Named::ArrowUp))
            && self.input.is_empty()
            && self.attachments.is_empty()
            && self.forward.is_none()
            && matches!(self.compose, Compose::New)
        {
            self.edit_last_own();
            return Task::none();
        }
        match edit(&mut self.input, key, physical, mods, text) {
            Edit::Submit if self.auth == Auth::Ready => self.send(),
            Edit::Submit => self.submit_auth(),
            // A message being written stays under a Vim cursor: Text mode.
            Edit::Cancel if self.auth == Auth::Ready && !self.input.is_empty() => {
                self.input.leave_insert();
                self.text_pending.clear();
                self.mode = Mode::Text;
                Task::none()
            }
            Edit::Cancel => {
                self.mode = Mode::Normal;
                Task::none()
            }
            Edit::Paste => self.read_clipboard(PasteTarget::Input(None)),
            Edit::Changed | Edit::Ignored => Task::none(),
        }
    }

    /// Text mode: Vim motions and operators in the message being written.
    fn key_text(&mut self, key: &Key, physical: Physical, mods: Modifiers) -> Task<Message> {
        let Some(key) = text_key(key, physical, mods) else {
            return Task::none();
        };
        // `j` and `k` by screen lines, as the box wraps the text; with a
        // count or after an operator, by lines of the text.
        let down = match key {
            NKey::Char('j') | NKey::Down => Some(true),
            NKey::Char('k') | NKey::Up => Some(false),
            _ => None,
        };
        if let Some(down) = down.filter(|_| self.text_pending.idle()) {
            self.compose_line(down);
            return Task::none();
        }
        match self.text_pending.feed(key, &mut self.input) {
            TextAction::None => Task::none(),
            TextAction::Emoji => {
                self.open_emoji();
                Task::none()
            }
            TextAction::Insert => {
                self.mode = Mode::Insert;
                Task::none()
            }
            TextAction::Leave => {
                self.mode = Mode::Normal;
                Task::none()
            }
            TextAction::Submit => {
                let task = self.send();
                if self.input.is_empty() {
                    self.mode = Mode::Normal;
                }
                task
            }
            TextAction::Paste => self.read_clipboard(PasteTarget::Input(None)),
            TextAction::Yank(text) => {
                self.info("Copied to clipboard");
                iced::clipboard::write(text)
            }
        }
    }

    /// The compose cursor a screen line up or down; false on the first or
    /// last line.
    fn compose_line(&mut self, down: bool) -> bool {
        let width = view::compose_text_width(self.size, self.right_sidebar(), self.side_viewer());
        match view::compose_line_move(self.input.as_str(), self.input.cursor(), width, down) {
            Some(at) => {
                self.input.set_cursor(at);
                true
            }
            None => false,
        }
    }

    /// `gy`: a cursor in the text of the message under the cursor.
    /// Show the texts the message under the cursor had, under it, or hide them.
    fn toggle_versions(&mut self) -> Task<Message> {
        let Some(m) = self.focused_message() else {
            self.error("Go to a message first (l)");
            return Task::none();
        };
        if !m.versions.is_empty() {
            let id = m.id;
            if let Some(open) = self.open.as_mut()
                && let Some(i) = open.position(id)
            {
                open.msgs[i].versions.clear();
            }
            self.scroll_messages();
            return Task::none();
        }
        if !m.edited {
            self.error("The message wasn't edited");
            return Task::none();
        }
        let m = m.clone();
        self.load_versions(&m)
    }

    fn load_versions(&self, m: &Msg) -> Task<Message> {
        let Some(archive) = self.archive.clone() else {
            return Task::none();
        };
        let (chat_id, id, members) = (m.chat_id, m.id, m.members.clone());
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    archive.flush();
                    archive.versions(chat_id, &members)
                })
                .await
                .map_err(|e| e.to_string())?
            },
            move |result| Message::Versions { chat_id, id, result },
        )
    }

    fn read_text(&mut self) {
        let Some(m) = self.focused_message() else {
            self.error("Go to a message first (l)");
            return;
        };
        if m.text.is_empty() {
            self.error("No text in this message");
            return;
        }
        let mut input = Input::default();
        input.set(&m.text);
        input.home();
        self.reading = Some((m.id, input));
        self.end_selection();
        self.text_pending = TextPending::read_only();
        self.mode = Mode::Read;
    }

    /// Read mode: moving and Visual like Text mode; copying ends it.
    fn key_read(&mut self, key: &Key, physical: Physical, mods: Modifiers) -> Task<Message> {
        let Some(key) = text_key(key, physical, mods) else {
            return Task::none();
        };
        // The message may have gone (deleted, another chat opened).
        let gone = self
            .reading
            .as_ref()
            .is_none_or(|(id, input)| self.focused_message().is_none_or(|m| m.id != *id || m.text != input.as_str()));
        if gone {
            self.leave_reading();
            return Task::none();
        }
        let Some((_, input)) = self.reading.as_mut() else {
            return Task::none();
        };
        match self.text_pending.feed(key, input) {
            TextAction::Yank(text) => {
                self.leave_reading();
                self.info("Copied to clipboard");
                iced::clipboard::write(text)
            }
            TextAction::Leave => {
                self.leave_reading();
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn leave_reading(&mut self) {
        self.reading = None;
        self.text_pending.clear();
        self.mode = Mode::Normal;
    }

    /// `↑` in an empty compose line: edit your last text message, like Telegram.
    fn edit_last_own(&mut self) {
        let Some(open) = self.open.as_mut() else {
            return;
        };
        let last = open
            .msgs
            .iter()
            .rposition(|m| m.outgoing && m.media.is_empty() && !m.sending && !m.scheduled && !m.deleted);
        let Some(i) = last else {
            self.error("No message of yours to edit here");
            return;
        };
        open.cursor = i;
        let (id, text) = (open.msgs[i].id, open.msgs[i].text.clone());
        self.focus = Focus::Messages;
        self.compose = Compose::Edit(id);
        self.input.insert(&text);
        self.scroll_messages();
    }

    fn key_cmdline(&mut self, key: &Key, physical: Physical, mods: Modifiers, text: Option<&str>) -> Task<Message> {
        let search = self.mode == Mode::Search;
        let up = match key {
            Key::Named(Named::ArrowUp) => Some(true),
            Key::Named(Named::ArrowDown) => Some(false),
            _ if mods.control() => match key.to_latin(physical) {
                Some('p') => Some(true),
                Some('n') => Some(false),
                _ => None,
            },
            _ => None,
        };
        if !search && let Key::Named(Named::Tab) = key {
            self.tab_complete(mods.shift());
            return Task::none();
        }
        // Like zsh: `/` after a folder Tab put in goes into it.
        if !search
            && text == Some("/")
            && self.cmdline.split().0.ends_with('/')
            && self.completion.as_ref().is_some_and(|c| c.selected.is_some())
        {
            self.refresh_completion();
            return Task::none();
        }
        if let Some(up) = up {
            self.completion = None;
            let history = if search { &mut self.search_history } else { &mut self.command_history };
            let current = self.cmdline.as_str().to_owned();
            let entry = if up { history.prev(&current) } else { history.next() }.map(str::to_owned);
            if let Some(entry) = entry {
                self.cmdline.set(&entry);
                if search && !self.search_messages {
                    return self.set_filter(entry);
                }
            }
            return Task::none();
        }
        let was_empty = self.cmdline.is_empty();
        let mut result = edit(&mut self.cmdline, key, physical, mods, text);
        if !matches!(result, Edit::Ignored) {
            let history = if search { &mut self.search_history } else { &mut self.command_history };
            if matches!(result, Edit::Submit) {
                history.push(self.cmdline.as_str());
                self.save_histories();
            } else {
                history.reset();
            }
        }
        // Like Vim: backspace on an empty command line leaves it.
        if was_empty && matches!(key, Key::Named(Named::Backspace)) {
            result = Edit::Cancel;
        }
        if !search {
            match result {
                Edit::Changed => self.refresh_completion(),
                Edit::Submit | Edit::Cancel => self.completion = None,
                Edit::Paste | Edit::Ignored => {}
            }
        }
        match result {
            Edit::Submit => {
                let line = self.cmdline.take();
                self.mode = Mode::Normal;
                if search && self.search_messages {
                    self.search_chat(line)
                } else if search {
                    self.focus = Focus::Chats;
                    // Typed too fast for the timer: search the server now.
                    self.search_global(self.filter.trim().to_owned())
                } else {
                    self.run_command(&line)
                }
            }
            Edit::Cancel => {
                self.cmdline.clear();
                self.mode = Mode::Normal;
                if search && !self.search_messages {
                    self.clear_filter();
                }
                Task::none()
            }
            Edit::Changed if search && !self.search_messages => self.set_filter(self.cmdline.as_str().to_owned()),
            Edit::Paste => self.read_clipboard(PasteTarget::Cmdline),
            Edit::Changed | Edit::Ignored => Task::none(),
        }
    }

    /// Completions of the command line up to the cursor, shown when there are any.
    fn refresh_completion(&mut self) {
        let poll = self
            .focused_message()
            .and_then(|m| m.poll.as_ref())
            .filter(|p| p.open())
            .map(|p| p.options.iter().map(|o| o.text.clone()).collect())
            .unwrap_or_default();
        let src = complete::Sources {
            themes: Theme::ALL.iter().map(Theme::to_string).collect(),
            folders: self.folders.iter().map(|f| f.name.clone()).collect(),
            fonts: &self.typeface.families,
            poll,
            list_dir: &complete::read_dir,
            home: directories::UserDirs::new().map(|d| d.home_dir().to_owned()),
        };
        let found = complete::complete(self.cmdline.split().0, &src);
        self.completion = (!found.items.is_empty()).then_some(CmdCompletion { start: found.start, items: found.items, selected: None });
    }

    /// Tab: the only completion goes in; with several, Tab and Shift-Tab
    /// put them in one after another.
    fn tab_complete(&mut self, back: bool) {
        if self.completion.is_none() {
            self.refresh_completion();
        }
        let Some(completion) = self.completion.as_mut() else {
            // A whole command name: on to its arguments.
            let line = self.cmdline.as_str();
            if self.cmdline.split().1.is_empty() && complete::find(line).is_some_and(|c| !c.args.is_empty()) {
                self.cmdline.insert(" ");
                self.refresh_completion();
            }
            return;
        };
        let n = completion.items.len();
        if n == 1 {
            self.accept_completion(0);
            return;
        }
        let i = match (completion.selected, back) {
            (None, false) => 0,
            (None, true) => n - 1,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        };
        completion.selected = Some(i);
        let (start, text) = (completion.start, completion.items[i].text.clone());
        self.replace_completed(start, &text);
    }

    /// Put completion `i` in for good, and offer what may follow it.
    fn accept_completion(&mut self, i: usize) {
        let Some((start, item)) = self.completion.as_ref().and_then(|c| Some((c.start, c.items.get(i)?.clone()))) else {
            return;
        };
        let mut text = item.text;
        // A command that takes arguments gets the space they follow.
        if start == 0 && complete::find(&text).is_some_and(|c| !c.args.is_empty()) {
            text.push(' ');
        }
        self.replace_completed(start, &text);
        self.refresh_completion();
    }

    fn replace_completed(&mut self, start: usize, text: &str) {
        let (line, cursor) = complete::apply(self.cmdline.as_str(), self.cmdline.cursor(), start, text);
        self.cmdline.set(&line);
        self.cmdline.set_cursor(cursor);
    }

    fn search_chat(&mut self, query: String) -> Task<Message> {
        let query = query.trim().to_owned();
        let Some(chat_id) = self.open.as_ref().map(|o| o.id) else {
            return Task::none();
        };
        if query.is_empty() {
            return self.next_match(1);
        }
        if query.len() > 1 && query.starts_with('#') && !query.contains(char::is_whitespace) {
            return self.show_tag(query);
        }
        self.info(format!("Searching for {query}…"));
        Task::perform(tg::search(chat_id, query.clone()), move |result| Message::Found {
            chat_id,
            query: query.clone(),
            result,
        })
    }

    fn jump_to_date(&mut self, arg: &str) -> Task<Message> {
        let Some(chat_id) = self.open.as_ref().map(|o| o.id) else {
            self.error("Open a chat first (Enter)");
            return Task::none();
        };
        let Some(date) = parse_date(arg) else {
            self.error(format!("Bad date: {arg} (try 01.05.2024, 2024-05-01, 01.05, yesterday)"));
            return Task::none();
        };
        // The last message of that day, so the whole day is right above it.
        let end_of_day = date
            .succ_opt()
            .and_then(|d| d.and_hms_opt(0, 0, 0))
            .and_then(|d| d.and_local_timezone(chrono::Local).earliest())
            .map_or(i32::MAX, |d| (d.timestamp() - 1).min(i64::from(i32::MAX)) as i32);
        self.info(format!("Jumping to {}", date.format("%d.%m.%Y")));
        Task::perform(tg::message_at(chat_id, end_of_day), move |result| Message::DateFound {
            chat_id,
            result,
        })
    }

    fn save_histories(&self) {
        let lines: Vec<String> = self
            .search_history
            .entries()
            .iter()
            .map(|e| format!("/{e}"))
            .chain(self.command_history.entries().iter().map(|e| format!(":{e}")))
            .collect();
        let path = history_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, lines.join("\n"));
    }

    fn read_clipboard(&mut self, target: PasteTarget) -> Task<Message> {
        self.paste = target;
        // The login form only takes text.
        if self.auth != Auth::Ready {
            return iced::clipboard::read().map(Message::Paste);
        }
        Task::perform(clipboard::read(), Message::Clip)
    }

    fn on_paste(&mut self, text: Option<String>) -> Task<Message> {
        let Some(text) = text.filter(|t| !t.is_empty()) else {
            self.error("Clipboard is empty");
            return Task::none();
        };
        let text = text.replace("\r\n", "\n");
        match self.paste {
            PasteTarget::Cmdline => {
                self.cmdline.insert(&text.replace('\n', " "));
                if self.mode == Mode::Search && !self.search_messages {
                    return self.set_filter(self.cmdline.as_str().to_owned());
                }
            }
            PasteTarget::Settings => self.paste_in_settings(&text),
            PasteTarget::Input(position) => {
                if self.auth == Auth::Ready && self.open.is_none() {
                    self.error("Open a chat first (Enter)");
                    return Task::none();
                }
                match position {
                    Some(true) => self.input.home(),
                    Some(false) => self.input.end(),
                    None => {}
                }
                self.input.insert(&text);
                if self.mode == Mode::Text {
                    // Onto the last pasted char, like Vim's `p`.
                    self.input.leave_insert();
                }
                self.scroll_messages();
            }
        }
        Task::none()
    }

    /// A click on an option: votes for a single-answer poll, picks or drops
    /// it in one with several answers.
    fn poll_click(&mut self, msg_id: i64, option: usize) -> Task<Message> {
        let Some(poll) = self.poll_of(msg_id).filter(|p| p.open() && !p.voted()) else {
            return Task::none();
        };
        let option = option as i32;
        if !poll.multiple() {
            return self.vote(msg_id, vec![option]);
        }
        let picks = self.poll_picks.entry(msg_id).or_default();
        match picks.iter().position(|&p| p == option) {
            Some(at) => {
                picks.remove(at);
            }
            None => picks.push(option),
        }
        Task::none()
    }

    fn poll_of(&self, msg_id: i64) -> Option<&tg::Poll> {
        let open = self.open.as_ref()?;
        open.msgs.get(open.position(msg_id)?)?.poll.as_ref()
    }

    /// Give these 0-based options as the answer; none takes the vote back.
    fn vote(&mut self, msg_id: i64, options: Vec<i32>) -> Task<Message> {
        let Some(chat_id) = self.open.as_ref().map(|o| o.id) else {
            return Task::none();
        };
        self.poll_picks.remove(&msg_id);
        Task::perform(tg::set_poll_answer(chat_id, msg_id, options), Message::Done)
    }

    /// `:vote 2` or `:vote 1 3` (1-based) on the poll under the cursor; no number retracts.
    fn vote_command(&mut self, numbers: &str) -> Task<Message> {
        let Some(m) = self.focused_message() else {
            self.error("No poll here");
            return Task::none();
        };
        let id = m.id;
        match m.poll.as_ref().ok_or("No poll here".to_owned()).and_then(|p| poll_answer(p, numbers)) {
            Ok(options) => self.vote(id, options),
            Err(e) => {
                self.error(e);
                Task::none()
            }
        }
    }

    /// `:voters`, or a click on a poll's vote count: show who voted for each
    /// option of a public poll, or hide them again.
    fn toggle_voters(&mut self, msg_id: i64) -> Task<Message> {
        let Some(open) = self.open.as_mut() else {
            return Task::none();
        };
        let chat_id = open.id;
        let Some(poll) = open.position(msg_id).and_then(|i| open.msgs[i].poll.as_mut()) else {
            self.error("No poll here");
            return Task::none();
        };
        if !poll_voters_shown(poll).is_empty() {
            for option in &mut poll.options {
                option.who = None;
            }
            return Task::none();
        }
        match voters_hidden(poll) {
            Some(why) => {
                self.error(why);
                Task::none()
            }
            None => voters_task(chat_id, msg_id, poll.options.len()),
        }
    }

    fn show_voters(&mut self, chat_id: i64, msg_id: i64, found: &[Vec<Sender>]) {
        let names: Vec<Vec<String>> = found
            .iter()
            .map(|senders| senders.iter().map(|&s| self.sender_name(s).to_owned()).collect())
            .collect();
        let Some(open) = self.open.as_mut().filter(|o| o.id == chat_id) else {
            return;
        };
        if let Some(poll) = open.position(msg_id).and_then(|i| open.msgs[i].poll.as_mut()) {
            for (option, names) in poll.options.iter_mut().zip(names) {
                option.who = Some(names);
            }
        }
    }

    /// `:stoppoll`: close your own poll under the cursor.
    fn stop_poll(&mut self) -> Task<Message> {
        let Some(m) = self.focused_message() else {
            self.error("No poll here");
            return Task::none();
        };
        match &m.poll {
            None => self.error("No poll here"),
            Some(p) if p.closed => self.error("This poll is closed already"),
            Some(_) if !m.outgoing => self.error("Only your own poll can be stopped"),
            Some(_) => return Task::perform(tg::stop_poll(m.chat_id, m.id), Message::Done),
        }
        Task::none()
    }

    /// `:poll` and `:quiz`: send one to the open chat, as a reply when replying.
    fn send_poll(&mut self, args: &str, quiz: bool) -> Task<Message> {
        if matches!(self.compose, Compose::Edit(_)) {
            self.error("A message cannot become a poll: Esc stops editing");
            return Task::none();
        }
        let Some(open) = &self.open else {
            self.error("Open a chat first (Enter)");
            return Task::none();
        };
        let poll = match tg::parse_poll(args, quiz) {
            Ok(poll) => poll,
            Err(e) => {
                self.error(e);
                return Task::none();
            }
        };
        let chat_id = open.id;
        let mut options = SendOptions { thread: open.thread_root(), ..SendOptions::default() };
        if let Compose::Reply(id) = self.compose {
            options.reply_to = Some(id);
            self.compose = Compose::New;
        }
        Task::perform(tg::send_poll(chat_id, poll, self.priced(chat_id, options)), Message::Done)
    }

    fn run_command(&mut self, line: &str) -> Task<Message> {
        let line = line.trim();
        let (cmd, arg) = match line.split_once(' ') {
            Some((cmd, arg)) => (cmd, Some(arg.trim())),
            None => (line, None),
        };
        // What else a command does is behind the settings.
        let stay = matches!(
            cmd,
            "" | "theme" | "colorscheme" | "colo" | "font" | "h" | "help" | "autostart" | "cleancache" | "bionic" | "settings" | "set"
                | "username" | "birthday" | "devices" | "blocked" | "security" | "premium" | "stars" | "firstname" | "lastname" | "bio"
                | "avatar" | "answer" | "hangup" | "mic"
        );
        let seen = if stay || self.settings.is_none() { Task::none() } else { self.close_settings() };
        Task::batch([seen, self.do_command(cmd, arg)])
    }

    fn do_command(&mut self, cmd: &str, arg: Option<&str>) -> Task<Message> {
        match (cmd, arg) {
            ("", _) => {}
            ("q" | "q!" | "qa" | "qa!" | "quit" | "wq" | "x", _) => return self.handle(Message::Quit),
            ("restart" | "res", _) => {
                self.restart = true;
                return self.handle(Message::Quit);
            }
            ("h" | "help", _) => self.info(HELP),
            ("noh" | "nohl" | "nohlsearch", _) => self.clear_filter(),
            ("posts", arg) => return self.search_posts(arg),
            ("start", None) => return self.start_bot(),
            ("inline", arg) => return self.inline_command(arg.unwrap_or("")),
            ("bot", None) => return self.toggle_bot_menu(),
            ("bot", Some(command)) => {
                if let Some(chat_id) = self.open_bot().and(self.open.as_ref().map(|open| open.id)) {
                    return self.send_bot_command(chat_id, format!("/{}", command.trim_start_matches('/')));
                }
                self.error("Open a chat with a bot first");
            }
            ("keyboard", None) => return self.handle(Message::ToggleBotKeyboard),
            ("keyboard", Some(index)) => {
                let button = index.parse::<usize>().ok().filter(|&n| n > 0);
                if let Some((open, (id, _))) = self.open.as_ref().zip(self.bot_keyboard())
                    && let Some(n) = button
                {
                    return self.reply_bot_button(open.id, id, n - 1);
                }
                self.error("Use :keyboard N with a bot reply keyboard");
            }
            ("app", None) => return self.open_chat_app(),
            ("paid", arg) => self.paid_command(arg),
            ("settings" | "set", tab) => return self.settings_command(tab),
            ("devices" | "blocked" | "security" | "premium" | "stars", None) => return self.settings_command(Some(cmd)),
            ("username", value) => return self.put_in_settings(settings::Ask::Username, value),
            ("birthday", value) => return self.put_in_settings(settings::Ask::Birthday, value),
            ("media", kind) => return self.media_command(kind),
            ("me", None) => return self.open_own_profile(),
            ("firstname" | "lastname" | "bio", arg) => return self.account_command(cmd, arg),
            ("avatar", None) => return self.pick_avatar(),
            ("avatar", Some(path)) => return self.set_avatar(expand_home(path)),
            ("call", None) => return self.start_call(),
            ("answer", None) => return self.answer_call(),
            ("hangup", None) => return self.hang_up_call(None),
            ("mic", None) => return self.toggle_call_mic(),
            ("theme" | "colorscheme" | "colo", None) => {
                let mut names: Vec<String> = Theme::ALL.iter().map(Theme::to_string).collect();
                names.push("nvim (its colorscheme), nvim:name".into());
                self.info(names.join(", "));
            }
            ("theme" | "colorscheme" | "colo", Some(name)) => match (nvim_scheme(name), find_theme(name)) {
                (Some(scheme), _) => return nvim_theme(scheme),
                (None, Some(theme)) => self.theme = theme,
                (None, None) => self.error(format!("Unknown theme: {name}")),
            },
            ("f" | "folder", None) => {
                let names: Vec<&str> = self.folders.iter().map(|f| f.name.as_str()).collect();
                self.info(names.join(", "));
            }
            ("f" | "folder", Some(name)) => {
                let wanted = normalize_name(name);
                let found = self
                    .folders
                    .iter()
                    .position(|f| normalize_name(&f.name).contains(&wanted));
                match found {
                    Some(index) => return self.switch_folder(index),
                    None => self.error(format!("No folder matches: {name}")),
                }
            }
            ("d" | "date", Some(value)) => return self.jump_to_date(value),
            ("a" | "attach", None) => return self.pick_files(),
            ("a" | "attach", Some(path)) => {
                self.attach(vec![expand_home(path)]);
                return Task::none();
            }
            ("autostart", arg) => return self.autostart(arg),
            ("bionic", None) => self.set_bionic(!self.bionic),
            ("bionic", Some("on" | "1" | "true" | "yes")) => self.set_bionic(true),
            ("bionic", Some("off" | "0" | "false" | "no")) => self.set_bionic(false),
            ("bionic", Some(other)) => self.error(format!("Usage: :bionic [on|off], not {other}")),
            ("cleancache", days) => {
                let days = match days.map(str::parse::<i32>) {
                    None => CACHE_DAYS,
                    Some(Ok(days)) if days >= 0 => days,
                    Some(_) => {
                        self.error("Usage: :cleancache [days unused, default 7]");
                        return Task::none();
                    }
                };
                self.info("Cleaning the cache…");
                return clean_cache(days);
            }
            ("sidebar", None) => self.info(if self.sidebar_enabled { "Sidebar on" } else { "Sidebar off" }),
            ("sidebar", Some("on")) => self.set_sidebar(true),
            ("sidebar", Some("off")) => self.set_sidebar(false),
            ("sidebar", Some(_)) => self.error("Usage: :sidebar [on|off]"),
            ("emoji", None) => {
                self.open_emoji();
                return Task::none();
            }
            ("silent", _) => {
                return self.send_with(SendOptions {
                    silent: true,
                    ..SendOptions::default()
                });
            }
            ("later" | "schedule", Some(when)) => match parse_when(when, chrono::Local::now()) {
                Some(at) => {
                    return self.send_with(SendOptions {
                        at: Some(at),
                        ..SendOptions::default()
                    });
                }
                None => self.error(format!("Bad time: {when} (try 21:00, +30m, +2h, 01.11 09:00)")),
            },
            ("vote", numbers) => return self.vote_command(numbers.unwrap_or("")),
            ("stoppoll", _) => return self.stop_poll(),
            ("voters", _) => match self.focused_message().filter(|m| m.poll.is_some()).map(|m| m.id) {
                Some(id) => return self.toggle_voters(id),
                None => self.error("No poll here"),
            },
            ("poll" | "quiz", Some(args)) => return self.send_poll(args, cmd == "quiz"),
            ("poll", None) => self.error("Usage: :poll [-m] [-p] Question | A | B | C"),
            ("quiz", None) => self.error("Usage: :quiz Question | *Right | Wrong | Wrong [| ? explanation]"),
            ("export", path) => return self.export(path),
            ("pin", None) => return self.act(Action::Pin),
            ("pinned", _) => return self.handle(Message::JumpPinned),
            ("pins", _) => return self.handle(Message::ListPinned),
            ("s" | "search", Some(query)) => {
                self.search_messages = true;
                return self.search_chat(query.to_owned());
            }
            ("speed", Some(value)) => match value.trim_end_matches('x').parse::<f64>() {
                Ok(speed) if (0.25..=5.0).contains(&speed) => self.set_speed(speed),
                _ => self.error("Speed must be between 0.25 and 5"),
            },
            ("volume", Some(value)) => match value.trim_end_matches('%').parse::<f64>() {
                Ok(percent) if (0.0..=100.0).contains(&percent) => self.set_volume(percent / 100.0),
                _ => self.error("Volume must be between 0 and 100"),
            },
            ("font", Some(value)) => match value.parse::<f32>() {
                Ok(size) if FONT_SIZES.contains(&size) => {
                    self.set_font_size(size);
                    self.remember("font_size", &size.to_string(), format!("Font size {size}"));
                }
                Ok(_) => self.error("Font size must be between 8 and 40"),
                Err(_) => match self.typeface.set(value).map(str::to_owned) {
                    Some(family) => {
                        self.message_ch = view::measure_ch();
                        // `default` stays a word: the system's font may change.
                        let saved = if matches!(value.to_lowercase().as_str(), "default" | "system") { "default" } else { &family };
                        self.remember("font", &toml::Value::String(saved.to_owned()).to_string(), format!("Font {family}"));
                    }
                    None => self.error(format!("No font named {value}")),
                },
            },
            ("font", None) => self.info(format!("Font {}, size {}", self.typeface.family, (self.scale * view::TEXT).round())),
            ("volume", None) => self.info(format!("Volume {}", player::fmt_volume(self.volume))),
            (n, None) if n.parse::<usize>().is_ok() => {
                let line = n.parse::<usize>().unwrap_or(1).max(1) - 1;
                return self.jump(line);
            }
            (other, _) => self.error(format!("Not an editor command: {other}")),
        }
        Task::none()
    }

    /// Messages an action applies to: the Visual selection and the marked
    /// ones, in chat order, or else the one under the cursor.
    fn targets(&self) -> Vec<&Msg> {
        let Some(open) = self.open.as_ref().filter(|_| self.focus == Focus::Messages) else {
            return Vec::new();
        };
        if !self.selecting() {
            return open.current().into_iter().collect();
        }
        open.msgs.iter().filter(|m| self.in_visual(m.id) || self.is_marked(m.id)).collect()
    }

    /// A Visual selection is going or messages are marked.
    pub fn selecting(&self) -> bool {
        self.visual.is_some() || !self.marks.is_empty()
    }

    /// Sent by us without sound (from this client).
    pub fn sent_silently(&self, m: &Msg) -> bool {
        self.silent_sent.contains(&(m.chat_id, m.id))
    }

    /// The message is marked with `v`.
    pub fn is_marked(&self, id: i64) -> bool {
        self.marks.contains(&id)
    }

    /// Mark the message under the cursor, or the Visual range as a whole;
    /// unmark them if they all were.
    fn toggle_marks(&mut self) {
        let ids: Vec<i64> = if self.visual.is_some() {
            self.open.iter().flat_map(|o| &o.msgs).filter(|m| self.in_visual(m.id)).map(|m| m.id).collect()
        } else {
            self.focused_message().map(|m| m.id).into_iter().collect()
        };
        self.visual = None;
        if ids.iter().all(|id| self.marks.contains(id)) {
            self.marks.retain(|id| !ids.contains(id));
        } else {
            for id in ids {
                if !self.marks.contains(&id) {
                    self.marks.push(id);
                }
            }
        }
        self.info(match self.marks.len() {
            0 => "No messages marked".to_owned(),
            n => format!("{} marked: v marks more, f forward, y copy, d delete, Esc cancel", tg::fmt_count(n)),
        });
    }

    fn end_selection(&mut self) {
        self.visual = None;
        self.marks.clear();
    }

    /// The message is in the Visual selection.
    pub fn in_visual(&self, id: i64) -> bool {
        let (Some(anchor), Some(cursor)) = (self.visual, self.open.as_ref().and_then(|o| o.current())) else {
            return false;
        };
        (anchor.min(cursor.id)..=anchor.max(cursor.id)).contains(&id)
    }

    /// Number of messages selected: in Visual and marked.
    pub fn visual_len(&self) -> usize {
        if self.selecting() { self.targets().len() } else { 0 }
    }

    /// The text Text or Read mode works in.
    pub fn text_input(&self) -> &Input {
        match &self.reading {
            Some((_, input)) if self.mode == Mode::Read => input,
            _ => &self.input,
        }
    }

    /// The message under the cursor, when the message pane has focus.
    fn focused_message(&self) -> Option<&Msg> {
        match self.focus {
            Focus::Messages => self.open.as_ref()?.current(),
            Focus::Chats | Focus::Folders => None,
        }
    }

    fn act(&mut self, action: Action) -> Task<Message> {
        self.status = None;
        match action {
            Action::Down(n) => self.step(n as isize),
            Action::Up(n) => self.step(-(n as isize)),
            Action::Top => self.jump(0),
            Action::Bottom if self.focus == Focus::Messages => self.to_latest(),
            Action::Bottom => self.jump(usize::MAX),
            Action::HalfDown => self.step(self.half_page() as isize),
            Action::HalfUp => self.step(-(self.half_page() as isize)),
            Action::NextFolder => self.cycle_folder(1),
            Action::PrevFolder => self.cycle_folder(-1),
            Action::Folder(index) => self.switch_folder(index),
            Action::FirstUnread { channel } => self.first_unread(channel),
            // h / l: one pane left / right (folders, chats, messages).
            Action::FocusChats => {
                self.focus = match self.focus {
                    Focus::Messages => Focus::Chats,
                    Focus::Chats | Focus::Folders => Focus::Folders,
                };
                Task::none()
            }
            Action::FocusMessages if self.focus == Focus::Messages && self.side_viewer() => {
                self.viewer_focused = true;
                Task::none()
            }
            Action::FocusMessages => {
                self.focus = match self.focus {
                    Focus::Folders => Focus::Chats,
                    Focus::Chats | Focus::Messages if self.open.is_some() => Focus::Messages,
                    other => other,
                };
                Task::none()
            }
            Action::ToggleFocus if self.focus == Focus::Messages && self.side_viewer() => {
                self.viewer_focused = true;
                Task::none()
            }
            Action::ToggleFocus => {
                self.focus = match self.focus {
                    Focus::Messages | Focus::Folders => Focus::Chats,
                    Focus::Chats if self.open.is_some() => Focus::Messages,
                    Focus::Chats => Focus::Chats,
                };
                Task::none()
            }
            Action::Open if self.focus == Focus::Folders => {
                self.focus = Focus::Chats;
                Task::none()
            }
            Action::Open if self.focus == Focus::Chats && self.hit.is_some() => {
                let Some((chat_id, msg_id)) = self.current_hit().map(|m| (m.chat_id, m.id)) else {
                    return Task::none();
                };
                self.open_chat_at(chat_id, Some(msg_id))
            }
            Action::Open => match (self.focus, self.selected) {
                (Focus::Chats, Some(id)) if self.forward.is_some() => self.forward_to(id, SendOptions::default()),
                (Focus::Chats, Some(id)) if self.auth == Auth::Ready => {
                    let reopen = self.open.as_ref().is_some_and(|o| o.id == id);
                    let task = self.open_chat(id);
                    // A channel opens next to the list, so j/k keep going through
                    // the chats; Enter again (or l, Tab) moves on to the posts.
                    if !reopen && self.chats.get(&id).is_some_and(|c| c.kind == ChatKind::Channel) {
                        self.focus = Focus::Chats;
                    }
                    task
                }
                (Focus::Messages, _) if self.focused_message().map(|m| m.id).is_some_and(|id| self.reveal(id)) => {
                    Task::none()
                }
                (Focus::Messages, _) if self.focused_message().and_then(|m| m.poll.as_ref()).is_some_and(tg::Poll::open) => {
                    self.cmdline.set("vote ");
                    self.mode = Mode::Command;
                    self.refresh_completion();
                    Task::none()
                }
                (Focus::Messages, _) => {
                    let target = self.focused_message().and_then(|m| {
                        // The track of an album that plays now, else the first.
                        let playing = self.voice.as_ref().map(|v| v.file_id);
                        let item = m
                            .media
                            .iter()
                            .position(|x| x.audible().is_some() && x.audible() == playing)
                            .or_else(|| m.media.iter().position(|x| x.viewable() || x.audible().is_some()))
                            .or_else(|| m.media.iter().position(|x| matches!(x, Media::Locked { .. })))
                            // Files one after another, the next one not saved yet.
                            .or_else(|| m.media.iter().position(|x| self.unsaved(x).is_some()))
                            .or_else(|| m.media.iter().position(|x| matches!(x, Media::Document { .. })))?;
                        Some((m.id, item))
                    });
                    match target {
                        Some((msg_id, item)) => self.activate_media(msg_id, item),
                        None if self.open.as_ref().is_some_and(OpenChat::pins_only) => self.leave_tag(),
                        None => Task::none(),
                    }
                }
                _ => Task::none(),
            },
            Action::Insert | Action::InsertStart | Action::Append => {
                if self.auth == Auth::Ready && self.open.is_none() {
                    self.error("Open a chat first (Enter)");
                } else if self.auth != Auth::Ready || self.may_post() {
                    self.input.checkpoint();
                    match action {
                        Action::InsertStart => self.input.home(),
                        Action::Append => self.input.end(),
                        _ => {}
                    }
                    self.mode = Mode::Insert;
                }
                Task::none()
            }
            Action::Command => {
                self.cmdline.clear();
                self.mode = Mode::Command;
                self.completion = None;
                Task::none()
            }
            Action::Search => {
                if self.auth == Auth::Ready {
                    self.cmdline.clear();
                    self.mode = Mode::Search;
                    self.search_messages = self.focus == Focus::Messages && self.open.is_some();
                }
                Task::none()
            }
            Action::Attach if !self.may_post() => Task::none(),
            Action::Attach => self.pick_files(),
            Action::Emoji => {
                self.open_emoji();
                Task::none()
            }
            Action::Document { index, action } => self.document_action(index, action),
            Action::Profile => {
                self.shared = None;
                self.person = None;
                self.show_profile()
            }
            Action::Author => self.show_author(),
            Action::SourceAuthor => self.show_source_author(),
            Action::Shared => self.show_shared(),
            Action::Settings => self.open_settings(settings::Tab::Profile),
            Action::Pin => self.ask_pin(),
            Action::App => self.open_chat_app(),
            Action::BotStart => self.start_bot(),
            Action::BotCommands => self.toggle_bot_menu(),
            Action::BotKeyboard => self.handle(Message::ToggleBotKeyboard),
            Action::InlineNext => self.inline_next(),
            Action::InlineClose => self.handle(Message::CloseInline),
            Action::StopPlaying => self.handle(Message::StopVoice),
            Action::React => match (self.open.as_ref().map(|o| o.id), self.focused_message().map(|m| m.id)) {
                (Some(chat_id), Some(msg_id)) => {
                    Task::perform(tg::available_reactions(chat_id, msg_id), move |result| Message::Reactions {
                        chat_id,
                        msg_id,
                        result,
                    })
                }
                _ => {
                    self.error("Select a message first (l)");
                    Task::none()
                }
            },
            Action::Call => self.start_call(),
            Action::JumpPlaying => match self.voice.as_ref().map(|v| (v.chat_id, v.msg_id)) {
                Some((chat_id, msg_id)) => {
                    self.select_chat(chat_id);
                    self.open_chat_at(chat_id, Some(msg_id))
                }
                None => {
                    self.error("Nothing is playing");
                    Task::none()
                }
            },
            Action::Pinned => self.handle(Message::JumpPinned),
            Action::PinnedList => self.handle(Message::ListPinned),
            Action::GoToSource => self.go_to_source(),
            Action::BotButton(index) => {
                if let Some(m) = self.focused_message() {
                    self.inline_bot_button(m.chat_id, m.id, index)
                } else {
                    self.error("Select a message first (l)");
                    Task::none()
                }
            }
            Action::OpenLink(n) => {
                let url = self.focused_message().map(|m| m.links.get(n.saturating_sub(1)).map(|l| l.url.clone()));
                match url {
                    Some(Some(url)) => self.open_link(url),
                    Some(None) if n > 1 => {
                        self.error(format!("The message has no link #{n}"));
                        Task::none()
                    }
                    Some(None) => {
                        self.error("No link in this message");
                        Task::none()
                    }
                    None => {
                        self.error("Select a message first (l)");
                        Task::none()
                    }
                }
            }
            Action::Comments => self.open_comments(),
            Action::ReadText => {
                self.read_text();
                Task::none()
            }
            Action::Versions => self.toggle_versions(),
            Action::Bionic => {
                self.set_bionic(!self.bionic);
                Task::none()
            }
            Action::JumpBack => match self.jumps.pop() {
                Some(to) => {
                    if let Some(here) = self.here() {
                        self.jumps_ahead.push(here);
                    }
                    self.go_jump(to)
                }
                None => {
                    self.error("Nowhere to go back to");
                    Task::none()
                }
            },
            Action::JumpForward => match self.jumps_ahead.pop() {
                Some(to) => {
                    if let Some(here) = self.here() {
                        self.jumps.push(here);
                    }
                    self.go_jump(to)
                }
                None => {
                    self.error("Nowhere to go forward to");
                    Task::none()
                }
            },
            Action::SearchNext => self.next_match(1),
            Action::SearchPrev => self.next_match(-1),
            Action::Delete => {
                // Deleted messages kept from the archive are gone already.
                let ids: Vec<i64> =
                    self.targets().iter().filter(|m| !m.deleted).flat_map(|m| m.members.iter().copied()).collect();
                match self.open.as_ref().map(|o| o.id) {
                    Some(chat_id) if self.read_only(chat_id) => {
                        self.error("Only the channel's admins delete its posts");
                    }
                    Some(chat_id) if !ids.is_empty() => {
                        self.end_selection();
                        self.confirm = Some(Confirm::Delete { chat_id, ids });
                    }
                    _ => self.error("Select a message first (l)"),
                }
                Task::none()
            }
            Action::Yank => self.yank(),
            Action::Paste { before } => self.read_clipboard(PasteTarget::Input(Some(before))),
            Action::Record => {
                if self.may_post() {
                    self.start_recording();
                }
                Task::none()
            }
            Action::PlayPause => self.toggle_pause(),
            Action::Faster => {
                self.set_speed(player::faster(self.speed()));
                Task::none()
            }
            Action::Slower => {
                self.set_speed(player::slower(self.speed()));
                Task::none()
            }
            Action::NormalSpeed => {
                self.set_speed(1.0);
                Task::none()
            }
            Action::Mute => self.toggle_mute(),
            Action::Leave => self.leave_or_join(),
            Action::ToggleUnread => self.toggle_unread(),
            Action::Louder => {
                self.set_volume(player::louder(self.volume));
                Task::none()
            }
            Action::Quieter => {
                self.set_volume(player::quieter(self.volume));
                Task::none()
            }
            Action::SeekBack => {
                self.seek(-SEEK);
                Task::none()
            }
            Action::NextTimecode(nth) => self.step_timecode(nth.map_or(TimecodeStep::Next, TimecodeStep::Nth)),
            Action::PrevTimecode => self.step_timecode(TimecodeStep::Prev),
            Action::SeekForward => {
                self.seek(SEEK);
                Task::none()
            }
            Action::Reply if !self.may_post() => Task::none(),
            Action::Reply => {
                match self.focused_message().map(|m| m.id) {
                    Some(id) => {
                        if matches!(self.compose, Compose::Edit(_)) {
                            self.input.clear();
                        }
                        self.compose = Compose::Reply(id);
                        self.mode = Mode::Insert;
                        self.scroll_messages();
                    }
                    None => self.error("Select a message first (l)"),
                }
                Task::none()
            }
            Action::Edit => {
                let target = self.focused_message().map(|m| (m.id, m.outgoing && m.media.is_empty(), m.text.clone()));
                match target {
                    Some((id, true, text)) => {
                        self.compose = Compose::Edit(id);
                        self.input.clear();
                        self.input.insert(&text);
                        self.mode = Mode::Insert;
                        self.scroll_messages();
                    }
                    Some(_) => self.error("Only your own text messages can be edited"),
                    None => self.error("Select a message first (l)"),
                }
                Task::none()
            }
            Action::Forward => {
                let ids: Vec<i64> = self.targets().iter().flat_map(|m| m.members.iter().copied()).collect();
                match self.open.as_ref().map(|o| o.id) {
                    Some(chat) if !ids.is_empty() => {
                        let what = match self.visual_len() {
                            0 | 1 => "the message".to_owned(),
                            n => format!("{} messages", tg::fmt_count(n)),
                        };
                        self.end_selection();
                        self.end_forward();
                        let draft = std::mem::take(&mut self.input);
                        self.info(format!(
                            "Forward {what}: Enter sends to the chat, v marks several, i adds a comment (Esc cancels)"
                        ));
                        self.forward = Some(Forward { from: chat, ids, what, draft });
                        self.focus = Focus::Chats;
                    }
                    _ => self.error("Select a message first (l)"),
                }
                Task::none()
            }
            Action::Visual => {
                if self.focus == Focus::Messages && self.open.as_ref().is_some_and(|o| !o.msgs.is_empty()) {
                    if self.visual.take().is_none() {
                        self.visual = self.focused_message().map(|m| m.id);
                        self.info("Visual: j/k select, v mark, f forward, y copy, d delete, Esc cancel");
                    }
                } else {
                    self.error("V selects messages (l to get there)");
                }
                Task::none()
            }
            Action::Mark => {
                match self.focus {
                    Focus::Chats if self.forward.is_some() => {
                        if let Some(id) = self.selected {
                            match self.forward_marks.iter().position(|&m| m == id) {
                                Some(i) => {
                                    self.forward_marks.remove(i);
                                }
                                None => self.forward_marks.push(id),
                            }
                            let n = self.forward_marks.len();
                            self.info(match n {
                                0 => "No chats marked: Enter sends to the one under the cursor".to_owned(),
                                1 => "1 chat marked: Enter sends there, v marks more".to_owned(),
                                n => format!("{} chats marked: Enter sends to all of them", tg::fmt_count(n)),
                            });
                        }
                    }
                    Focus::Messages if self.open.as_ref().is_some_and(|o| !o.msgs.is_empty()) => self.toggle_marks(),
                    _ => self.error("v marks messages (l to get there), or chats while forwarding"),
                }
                Task::none()
            }
            Action::Cancel => {
                self.pending.clear();
                if self.visual.take().is_some() {
                    return Task::none();
                }
                if !self.marks.is_empty() {
                    self.marks.clear();
                    self.info("Marks cleared");
                    return Task::none();
                }
                // Attachments go one per Esc, newest first.
                if let Some(path) = self.attachments.pop() {
                    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
                    self.info(match self.attachments.len() {
                        0 => format!("Removed {name}"),
                        left => format!("Removed {name}, {left} left (Esc removes the next)"),
                    });
                    self.scroll_messages();
                    return Task::none();
                }
                let mut cancelled = false;
                if self.end_forward().is_some() {
                    self.info("Forward cancelled");
                    cancelled = true;
                }
                if matches!(self.compose, Compose::Edit(_)) {
                    self.input.clear();
                }
                cancelled |= !matches!(self.compose, Compose::New);
                self.compose = Compose::New;
                if !self.filter.is_empty() {
                    self.clear_filter();
                    cancelled = true;
                }
                if !cancelled && self.side_viewer() {
                    self.close_viewer();
                    return Task::none();
                }
                if !cancelled && self.open.as_ref().is_some_and(|o| o.tag.is_some()) {
                    return self.leave_tag();
                }
                if !cancelled && self.open.as_ref().is_some_and(|o| o.thread.is_some()) {
                    return self.leave_thread();
                }
                if !cancelled {
                    self.confirm = Some(Confirm::Quit);
                }
                self.scroll_messages();
                Task::none()
            }
        }
    }

    pub fn open_bot(&self) -> Option<i64> {
        let open = self.open.as_ref().filter(|open| open.thread.is_none())?;
        let ChatType::Private(peer) = &self.chats.get(&open.id)?.source else {
            return None;
        };
        self.users.get(&peer.user_id).filter(|user| user.bot && !user.deleted).map(|_| peer.user_id)
    }

    pub fn shows_bot_start(&self) -> bool {
        self.open_bot().is_some() && self.open.as_ref().is_some_and(|open| {
            open.bot_start_parameter.is_some()
                || (!open.bot_started && !open.loading && self.chats.get(&open.id).is_some_and(|chat| chat.last.is_none()))
        })
    }

    fn start_bot(&mut self) -> Task<Message> {
        if let Some(user_id) = self.open_bot() {
            return self.start_bot_as(user_id);
        }
        self.error("Open a chat with a bot first");
        Task::none()
    }

    fn start_bot_as(&mut self, user_id: i64) -> Task<Message> {
        let Some(open) = self.open.as_mut().filter(|open| !open.bot_starting) else {
            return Task::none();
        };
        let chat_id = open.id;
        let parameter = open.bot_start_parameter.clone().unwrap_or_default();
        open.bot_starting = true;
        Task::perform(tg::start_bot(chat_id, user_id, parameter.clone()), move |result| {
            Message::BotStarted(chat_id, parameter.clone(), result)
        })
    }

    fn toggle_bot_menu(&mut self) -> Task<Message> {
        let Some(user_id) = self.open_bot() else {
            self.error("Open a chat with a bot first");
            return Task::none();
        };
        let open = self.open.as_mut().unwrap();
        if open.bot_menu_open {
            open.bot_menu_open = false;
            return Task::none();
        }
        // Opened only with something to show, or the panel would jump.
        match &open.extras.commands {
            Some(commands) if commands.is_empty() => self.info("This bot has no commands"),
            Some(_) => {
                open.inline_search = None;
                open.bot_menu_open = true;
            }
            None => {
                let chat_id = open.id;
                return Task::perform(tg::bot_commands(user_id), move |result| Message::BotCommands(chat_id, result));
            }
        }
        Task::none()
    }

    fn send_bot_command(&mut self, chat_id: i64, text: String) -> Task<Message> {
        let Some(open) = self.open.as_mut().filter(|open| open.id == chat_id) else {
            return Task::none();
        };
        open.bot_menu_open = false;
        let options = SendOptions { thread: open.thread_root(), ..SendOptions::default() };
        if !self.can_write_message() {
            self.error("Can't send a bot command in this chat");
            return Task::none();
        }
        Task::perform(tg::send_bot_text(chat_id, text, self.priced(chat_id, options)), Message::Done)
    }

    fn inline_bot_button(&mut self, chat_id: i64, id: i64, index: usize) -> Task<Message> {
        let button = self.open.as_ref()
            .filter(|open| open.id == chat_id)
            .and_then(|open| open.position(id).map(|i| &open.msgs[i]))
            .filter(|m| !m.deleted && !m.scheduled)
            .and_then(|m| m.bot_buttons.iter().flatten().nth(index))
            .map(|button| button.action.clone());
        match button {
            Some(tg::BotAction::Callback(data)) => {
                if !self.bot_callbacks.insert((chat_id, id)) {
                    return Task::none();
                }
                Task::perform(tg::bot_callback(chat_id, id, data), move |result| Message::BotCallback { chat_id, id, result })
            }
            Some(tg::BotAction::Url(url)) => self.open_link(url),
            Some(tg::BotAction::Copy(text)) => self.handle(Message::CopyText(text)),
            Some(tg::BotAction::User(user)) => {
                let from = (chat_id, id);
                Task::perform(tg::private_chat(user), move |result| Message::GoTo { from, msg_id: None, result })
            }
            Some(tg::BotAction::App(url)) => self.open_button_app(chat_id, id, url),
            Some(tg::BotAction::Buy) => self.buy_message(id),
            Some(_) => {
                self.error("This type of bot button isn't supported");
                Task::none()
            }
            None => {
                self.error(format!("The message has no bot button #{}", index + 1));
                Task::none()
            }
        }
    }

    fn inline_command(&mut self, arg: &str) -> Task<Message> {
        match arg {
            "next" => return self.inline_next(),
            "close" => return self.handle(Message::CloseInline),
            _ => {}
        }
        if let Some(index) = arg.parse::<usize>().ok().and_then(|n| n.checked_sub(1))
            && let Some(page) = self.open.as_ref().and_then(|open| open.inline_search.as_ref())
                .and_then(|search| search.page.as_ref())
        {
            return self.send_inline_result(page.query_id, index);
        }
        let (username, query) = arg.split_once(char::is_whitespace).unwrap_or((arg, ""));
        let Some(username) = username.strip_prefix('@').filter(|name| !name.is_empty()) else {
            self.error("Usage: :inline @bot [query], :inline N, :inline next, :inline close");
            return Task::none();
        };
        if !self.can_write_message() {
            self.error("Open a chat where you can send messages");
            return Task::none();
        }
        self.inline_request += 1;
        let request = self.inline_request;
        let open = self.open.as_mut().unwrap();
        let chat_id = open.id;
        let (username, query) = (username.to_owned(), query.trim_start().to_owned());
        open.bot_menu_open = false;
        open.inline_search = Some(InlineSearch {
            request, username: username.clone(), query: query.clone(), page: None, busy: true,
        });
        Task::perform(tg::inline_results(chat_id, username, query, String::new()), move |result| {
            Message::InlineResults { request, result }
        })
    }

    fn inline_next(&mut self) -> Task<Message> {
        let Some(open) = &mut self.open else {
            return Task::none();
        };
        let Some(search) = open.inline_search.as_mut().filter(|search| !search.busy) else {
            return Task::none();
        };
        let Some(page) = search.page.as_ref().filter(|page| !page.next_offset.is_empty()) else {
            self.info("There are no more inline results");
            return Task::none();
        };
        self.inline_request += 1;
        search.request = self.inline_request;
        search.busy = true;
        let request = search.request;
        let fetch = tg::inline_results(open.id, search.username.clone(), search.query.clone(), page.next_offset.clone());
        Task::perform(fetch, move |result| Message::InlineResults { request, result })
    }

    fn send_inline_result(&mut self, query_id: i64, index: usize) -> Task<Message> {
        if !self.can_write_message() {
            self.error("Can't send an inline result in this chat");
            return Task::none();
        }
        let draft = self.current_draft().unwrap_or_else(|| self.draft_sent.clone());
        let Some(open) = self.open.as_mut().filter(|open| !self.inline_sends.contains_key(&open.id)) else {
            return Task::none();
        };
        let Some(search) = open.inline_search.as_mut().filter(|search| !search.busy) else {
            return Task::none();
        };
        let Some(item) = search.page.as_ref().filter(|page| page.query_id == query_id)
            .and_then(|page| page.results.get(index))
        else {
            self.error(format!("There is no inline result #{}", index + 1));
            return Task::none();
        };
        search.busy = true;
        let (chat_id, request, id) = (open.id, search.request, item.id.clone());
        self.inline_sends.insert(chat_id, (self.draft_chat == Some(chat_id)).then_some(draft));
        let options = SendOptions {
            thread: open.thread_root(),
            reply_to: if let Compose::Reply(id) = self.compose { Some(id) } else { None },
            ..SendOptions::default()
        };
        Task::perform(tg::send_inline_result(chat_id, query_id, id, self.priced(chat_id, options)), move |result| {
            Message::InlineResultSent { chat_id, request, result }
        })
    }

    fn sync_reply_keyboard(&mut self) -> Task<Message> {
        let Some(open) = &mut self.open else {
            return Task::none();
        };
        let chat_id = open.id;
        let id = self.chats.get(&chat_id).map_or(0, |chat| chat.reply_markup_id);
        if open.reply_keyboard.0 == id {
            return Task::none();
        }
        open.reply_keyboard = (id, None);
        open.reply_keyboard_hidden = false;
        open.reply_keyboard_sending = false;
        if id == 0 {
            return Task::none();
        }
        Task::perform(tg::load_reply_keyboard(chat_id, id), move |result| Message::BotKeyboardLoaded(chat_id, id, result))
    }

    pub fn bot_keyboard(&self) -> Option<(i64, &tg::BotKeyboard)> {
        let open = self.open.as_ref()?;
        let (id, keyboard) = &open.reply_keyboard;
        let keyboard = keyboard.as_ref().filter(|keyboard| keyboard.thread == open.thread_root())?;
        self.can_write_message().then_some((*id, keyboard))
    }

    pub fn shows_bot_keyboard(&self) -> bool {
        self.bot_keyboard().is_some() && self.open.as_ref().is_some_and(|open| {
            !open.reply_keyboard_hidden && !open.bot_menu_open && open.inline_search.is_none()
        })
    }

    fn reply_bot_button(&mut self, chat_id: i64, id: i64, index: usize) -> Task<Message> {
        let Some((_, keyboard)) = self.bot_keyboard().filter(|(active, _)| *active == id) else {
            return Task::none();
        };
        let Some(button) = keyboard.rows.iter().flatten().nth(index) else {
            self.error(format!("The keyboard has no button #{}", index + 1));
            return Task::none();
        };
        if let tg::BotAction::App(url) = &button.action {
            let (url, label) = (url.clone(), button.label.clone());
            let Some(bot_id) = self.open_bot() else {
                self.error("Apps of a keyboard open only in the bot's own chat");
                return Task::none();
            };
            let title = self.bot_name(bot_id);
            return self.open_app(tg::apps::AppSource::Keyboard { bot_id, url, label }, title);
        }
        if !matches!(button.action, tg::BotAction::SendText) {
            self.error("This type of bot button isn't supported");
            return Task::none();
        }
        let (text, hide, thread) = (button.label.clone(), keyboard.one_time, keyboard.thread);
        let private = self.chats.get(&chat_id).is_some_and(|chat| matches!(chat.source, ChatType::Private(_)));
        let Some(open) = self.open.as_mut().filter(|open| open.id == chat_id && !open.reply_keyboard_sending) else {
            return Task::none();
        };
        open.reply_keyboard_sending = true;
        let options = SendOptions { thread, reply_to: (!private).then_some(id), ..SendOptions::default() };
        Task::perform(tg::send_bot_text(chat_id, text, self.priced(chat_id, options)), move |result| Message::BotKeyboardSent { chat_id, id, hide, result })
    }

    /// t.me links open here (at the post, `Ctrl-o` comes back); web and
    /// e-mail links in the system's browser or mail client.
    fn open_link(&mut self, url: String) -> Task<Message> {
        if url.starts_with('#') {
            return self.show_tag(url);
        }
        let parsed = url::Url::parse(&url).ok();
        let host = parsed.as_ref().and_then(|u| u.host_str()).unwrap_or("");
        if parsed.as_ref().is_some_and(|u| u.scheme() == "tg")
            || ["t.me", "telegram.me", "telegram.dog"].contains(&host.trim_start_matches("www."))
        {
            let from = self.focused_message().map(|m| (m.chat_id, m.id));
            self.info(format!("Opening {url}…"));
            let chat_id = self.open.as_ref().map_or(0, |open| open.id);
            return Task::perform(tg::resolve_link(url, chat_id), move |result| Message::LinkResolved { from, result });
        }
        match parsed.as_ref().map(url::Url::scheme) {
            Some("http" | "https" | "mailto") => match open_external(&url) {
                Ok(()) => self.info(format!("Opened {url}")),
                Err(e) => self.error(format!("Can't open {url}: {e}")),
            },
            _ => self.error(format!("Not opening {url}: only web and e-mail links")),
        }
        Task::none()
    }

    /// `gf`: the original of a forwarded message (or at least its author's
    /// chat), otherwise the message it replies to.
    fn go_to_source(&mut self) -> Task<Message> {
        let Some(m) = self.focused_message() else {
            self.error("Select a message first (l)");
            return Task::none();
        };
        let from = (m.chat_id, m.id);
        let (chat, msg_id) = match (&m.forward, m.reply_to) {
            (Some(f), _) => match (f.source, f.sender) {
                (Some((chat, id)), _) => (Sender::Chat(chat), Some(id)),
                (None, Some(sender)) => (sender, None),
                (None, None) => {
                    self.error(format!("{} hides their account", f.name));
                    return Task::none();
                }
            },
            (None, Some(reply_to)) => (Sender::Chat(m.chat_id), Some(reply_to)),
            (None, None) => {
                self.error("Neither a forward nor a reply");
                return Task::none();
            }
        };
        if let (Sender::Chat(chat_id), Some(msg_id)) = (chat, msg_id)
            && chat_id == from.0
        {
            self.remember_jump(from);
            return self.jump_to_message(msg_id);
        }
        let load = match chat {
            Sender::Chat(chat_id) => Task::perform(tg::load_chat(chat_id), move |result| Message::GoTo { from, msg_id, result }),
            Sender::User(user_id) => Task::perform(tg::private_chat(user_id), move |result| Message::GoTo { from, msg_id, result }),
        };
        self.info("Opening the original…");
        load
    }

    /// Forward to the chats marked with `v`, or to this one when none are,
    /// with the compose line as the comment.
    fn forward_to(&mut self, chat_id: i64, options: SendOptions) -> Task<Message> {
        let mut to = std::mem::take(&mut self.forward_marks);
        let Some((forward, comment)) = self.end_forward() else {
            return Task::none();
        };
        if to.is_empty() {
            to.push(chat_id);
        }
        self.mode = Mode::Normal;
        self.info(match to.as_slice() {
            [one] => format!("Forwarded to {}", self.chats.get(one).map_or("chat", |c| c.title.as_str())),
            many => format!("Forwarded to {} chats", tg::fmt_count(many.len())),
        });
        let options = SendOptions { reply_to: None, ..options };
        Task::batch(to.into_iter().map(|chat| {
            let options = self.priced(chat, options);
            let task = tg::forward(chat, forward.from, forward.ids.clone(), comment.clone(), options);
            Task::perform(task, Message::Done)
        }))
    }

    /// Stop forwarding and give the compose line back what it held before;
    /// returns the forward and the comment typed for it.
    fn end_forward(&mut self) -> Option<(Forward, String)> {
        let mut forward = self.forward.take()?;
        self.forward_marks.clear();
        let comment = std::mem::replace(&mut self.input, std::mem::take(&mut forward.draft));
        Some((forward, comment.as_str().trim().to_owned()))
    }

    fn start_recording(&mut self) {
        if self.auth != Auth::Ready || self.open.is_none() {
            self.error("Open a chat first (Enter)");
            return;
        }
        self.stop_voice();
        match Recorder::start(config::dirs().data_dir().join("voice")) {
            Ok(recorder) => {
                self.recorder = Some(recorder);
                self.mode = Mode::Record;
            }
            Err(e) => self.error(e),
        }
    }

    /// Drop the recorder; `keep` is false to discard the file.
    fn stop_recording(&mut self, keep: bool) -> Option<Recorder> {
        self.mode = Mode::Normal;
        let recorder = self.recorder.take()?;
        if keep {
            return Some(recorder);
        }
        recorder.cancel();
        None
    }

    fn finish_recording(&mut self) -> Task<Message> {
        let (Some(recorder), Some(open)) = (self.stop_recording(true), self.open.as_ref()) else {
            return Task::none();
        };
        let chat_id = open.id;
        let mut options = SendOptions { thread: open.thread_root(), ..SendOptions::default() };
        if let Compose::Reply(id) = self.compose {
            options.reply_to = Some(id);
            self.compose = Compose::New;
        }
        self.info("Sending voice message…");
        Task::perform(stop_and_send(chat_id, self.priced(chat_id, options), recorder), Message::Done)
    }

    fn yank(&mut self) -> Task<Message> {
        let text = match self.focus {
            Focus::Messages => {
                let texts: Vec<&str> = self.targets().iter().map(|m| m.text.as_str()).filter(|t| !t.is_empty()).collect();
                let text = texts.join("\n\n");
                self.end_selection();
                Some(text)
            }
            Focus::Chats => self.selected.and_then(|id| self.chats.get(&id)).map(|c| c.title.clone()),
            Focus::Folders => self.folders.get(self.folder).map(|f| f.name.clone()),
        };
        match text.filter(|t| !t.is_empty()) {
            Some(text) => {
                self.info("Copied to clipboard");
                iced::clipboard::write(text)
            }
            None => {
                self.error("Nothing to copy");
                Task::none()
            }
        }
    }

    // ---- mouse ---------------------------------------------------------

    fn select_message(&mut self, id: i64) {
        if let Some(open) = self.open.as_mut()
            && let Some(i) = open.position(id)
        {
            open.cursor = i;
            self.focus = Focus::Messages;
            self.unfocus_sidebar();
            self.viewer_focused = false;
            self.scroll_messages();
        }
    }

    fn on_scroll(&mut self, pane: Pane, delta: ScrollDelta) -> Task<Message> {
        if pane == Pane::Messages {
            return if self.open.is_some() { self.scroll_feed(delta) } else { Task::none() };
        }
        let lines = match delta {
            ScrollDelta::Lines { y, .. } => y,
            ScrollDelta::Pixels { y, .. } => {
                self.scroll_pixels += y;
                let lines = (self.scroll_pixels / SCROLL_PIXELS).trunc();
                self.scroll_pixels -= lines * SCROLL_PIXELS;
                lines
            }
        };
        // Wheel up (positive) moves towards the top of the list.
        let steps = -(lines.round() as isize);
        if steps == 0 {
            return Task::none();
        }
        match pane {
            Pane::Folders => self.cycle_folder(steps.signum()),
            Pane::Chats => {
                self.focus = Focus::Chats;
                self.step(steps * 3)
            }
            Pane::Messages => Task::none(),
            Pane::Shared => self.scroll_shared(steps),
            Pane::Settings => {
                self.scroll_settings(steps);
                Task::none()
            }
            Pane::Emoji => {
                let rows = self.emoji_rows();
                let count = self.emoji.as_ref().map_or(0, |p| p.items(&self.recent_emoji).len());
                if let Some(picker) = self.emoji.as_mut() {
                    picker.scroll(steps, count, rows);
                }
                Task::none()
            }
        }
    }

    // ---- movement ------------------------------------------------------

    fn half_page(&self) -> usize {
        match self.focus {
            Focus::Chats => (view::chat_rows(self.size) / 2).max(1),
            Focus::Messages => 5,
            Focus::Folders => 3,
        }
    }

    fn current(&self) -> usize {
        match (self.focus, &self.open) {
            (Focus::Messages, Some(open)) => open.cursor,
            (Focus::Folders, _) => self.folder,
            _ => self.cursor_row().unwrap_or(0),
        }
    }

    fn step(&mut self, delta: isize) -> Task<Message> {
        // j/k scroll through a message taller than the screen first.
        if self.focus == Focus::Messages && delta.abs() == 1 && self.scroll_within(delta > 0) {
            return self.near_edges();
        }
        let target = self.current().saturating_add_signed(delta);
        self.jump(target)
    }

    /// Scroll on through the message under the cursor where it is taller
    /// than the screen and goes on that way; false at its end.
    fn scroll_within(&mut self, down: bool) -> bool {
        let Some((stack, y)) = self.feed() else {
            return false;
        };
        let Some(open) = self.open.as_mut() else {
            return false;
        };
        let cursor = open.cursor;
        if !stack.tall(cursor) {
            return false;
        }
        let step = (stack.view / 3.0).max(TALL_STEP);
        let to = if down {
            (y + step).min(stack.end(cursor))
        } else {
            (y - step).max(stack.top(cursor) + stack.view)
        };
        if (to - y).abs() < 1.0 {
            return false;
        }
        open.scroll_to(&stack, to);
        self.glide_by(to - y, stack.view);
        true
    }

    /// The message list was just scrolled `distance` pixels: it is drawn
    /// where it was, to glide there (from where it is drawn, if gliding).
    fn glide_by(&mut self, distance: f32, view: f32) {
        let Some((stack, y)) = self.feed() else {
            return;
        };
        let Some(open) = self.open.as_mut() else {
            return;
        };
        if open.drawn.is_none() {
            open.drawn = Some(stack.anchor(y - distance));
        }
        let from = open.drawn_at(&stack);
        if (stack.clamp(y) - from).abs() < 0.5 || (y - from).abs() > view * GLIDE_SCREENS {
            self.stop_glide();
        } else if self.glide_frame.is_none() {
            self.glide_frame = Some(Instant::now());
        }
    }

    /// A frame of the glide: what is left of the way, `left` of it.
    fn glide_step(&mut self, left: f32) {
        let Some((stack, y)) = self.feed() else {
            return self.stop_glide();
        };
        let Some(open) = self.open.as_mut() else {
            return self.stop_glide();
        };
        let to = stack.clamp(y);
        let at = to + (open.drawn_at(&stack) - to) * left;
        if (at - to).abs() < 0.5 {
            self.stop_glide();
            self.keep_cursor_whole();
        } else {
            open.drawn = Some(stack.anchor(at));
        }
    }

    pub fn gliding(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.drawn.is_some())
    }

    fn stop_glide(&mut self) {
        if let Some(open) = self.open.as_mut() {
            open.drawn = None;
        }
        self.glide_frame = None;
    }

    /// Heights the message list was laid out with; the cursor stays in full
    /// view should they be other than estimated.
    fn on_measured(&mut self, heights: feed::Measured) {
        let (width, _) = self.viewport();
        let Some(open) = self.open.as_mut() else {
            return;
        };
        if open.heights_width != width {
            open.heights.clear();
            open.heights_width = width;
        }
        open.heights.extend(heights);
        if !self.gliding() {
            self.keep_cursor_whole();
        }
    }

    /// A message under the cursor that fits on screen but is partly off it
    /// (its height was misjudged) comes in full view.
    fn keep_cursor_whole(&mut self) {
        let Some((stack, y)) = self.feed() else {
            return;
        };
        let Some(open) = self.open.as_mut() else {
            return;
        };
        let cursor = open.cursor;
        if open.wheel_placed() {
            return;
        }
        if !stack.tall(cursor) && !stack.fully_visible(cursor, y) && stack.visible(y).contains(&cursor) {
            let to = stack.reveal(y, cursor, 0, false);
            open.scroll_to(&stack, to);
            self.glide_by(to - y, stack.view);
        }
    }

    /// Load more history when the cursor or the screen nears what is loaded.
    fn near_edges(&mut self) -> Task<Message> {
        let Some(open) = self.open.as_ref().filter(|o| !o.msgs.is_empty()) else {
            return Task::none();
        };
        let len = open.msgs.len();
        let shown = self.on_screen().unwrap_or(open.cursor..open.cursor + 1);
        if open.cursor.min(shown.start) < PREFETCH {
            return self.load_history(true);
        }
        if open.cursor.max(shown.end) + PREFETCH >= len {
            return self.load_newer();
        }
        Task::none()
    }

    /// The wheel or touchpad over the message list: it scrolls by pixels,
    /// the cursor following to stay on screen.
    fn scroll_feed(&mut self, delta: ScrollDelta) -> Task<Message> {
        // Wheel up (positive) moves towards the top of the list.
        let (pixels, notched) = match delta {
            ScrollDelta::Lines { y, .. } => (y * WHEEL_PIXELS, true),
            ScrollDelta::Pixels { y, .. } => (y, false),
        };
        self.focus = Focus::Messages;
        let Some((stack, y)) = self.feed() else {
            return Task::none();
        };
        let Some(open) = self.open.as_mut() else {
            return Task::none();
        };
        // From where it is gliding to, so quick notches add up.
        let to = stack.clamp(y - pixels);
        open.scroll_to(&stack, to);
        open.cursor = stack.follow(to, open.cursor);
        open.wheeled = open.msgs.get(open.cursor).map(|m| m.id);
        if notched {
            self.glide_by(to - y, stack.view);
        } else {
            self.stop_glide();
        }
        self.near_edges()
    }

    /// Move the cursor of the focused pane to `index` (clamped).
    fn jump(&mut self, index: usize) -> Task<Message> {
        if self.focus == Focus::Folders {
            return self.switch_folder(index.min(self.folders.len().saturating_sub(1)));
        }
        match (self.focus, self.open.as_mut()) {
            (Focus::Messages, Some(open)) => {
                if open.msgs.is_empty() {
                    return Task::none();
                }
                let before = open.cursor;
                open.cursor = index.min(open.msgs.len() - 1);
                open.wheeled = None;
                let (cursor, up) = (open.cursor, open.cursor < before);
                let next = cursor.abs_diff(before) == 1;
                let moved = self.reveal_cursor(up, next);
                let (_, view) = self.viewport();
                self.glide_by(moved, view);
                self.near_edges()
            }
            _ => {
                if self.rows() == 0 {
                    return Task::none();
                }
                let index = index.min(self.rows() - 1);
                if let Some(hit) = index.checked_sub(self.list.len()) {
                    // m, U and yy act on the chat of the message.
                    self.hit = Some(hit);
                    self.selected = self.current_hit().map(|m| m.chat_id);
                    self.scroll_chats();
                    if hit + PREFETCH >= self.global.msgs.len() {
                        return self.more_hits();
                    }
                    return Task::none();
                }
                self.hit = None;
                self.selected = Some(self.list[index]);
                self.scroll_chats();
                let preview = self.schedule_preview();
                if index + PREFETCH >= self.list.len() {
                    return Task::batch([preview, self.load_more_chats()]);
                }
                preview
            }
        }
    }

    fn scroll_chats(&mut self) {
        let rows = view::chat_rows(self.size);
        let index = self.cursor_row().unwrap_or(0);
        if index < self.chat_top {
            self.chat_top = index;
        } else if index >= self.chat_top + rows {
            self.chat_top = index + 1 - rows;
        }
        self.chat_top = self.chat_top.min(self.rows().saturating_sub(rows));
    }

    /// Scroll as little as needed to show the message under the cursor, with
    /// a few around it.
    fn scroll_messages(&mut self) {
        self.reveal_cursor(false, false);
    }

    /// `up`: the cursor came from below, `next`: from the message right next
    /// to it, so of a message taller than the screen the end that side shows.
    fn reveal_cursor(&mut self, up: bool, next: bool) -> f32 {
        let Some((stack, y)) = self.feed() else {
            return 0.0;
        };
        let Some(open) = self.open.as_mut() else {
            return 0.0;
        };
        let last = open.msgs.len() - 1;
        open.cursor = open.cursor.min(last);
        if open.wheel_placed() {
            return 0.0;
        }
        let to = if stack.tall(open.cursor) {
            stack.reveal(y, open.cursor, 0, up && next)
        } else {
            stack.reveal(y, open.cursor, SCROLLOFF, up)
        };
        open.scroll_to(&stack, to);
        to - y
    }
}

/// Finalizing the OGG file waits for the pipeline, so do it off the UI thread.
async fn stop_and_send(chat_id: i64, options: SendOptions, recorder: Recorder) -> Result<(), String> {
    let recording = tokio::task::spawn_blocking(move || recorder.stop())
        .await
        .map_err(|e| e.to_string())??;
    tg::send_voice(chat_id, recording, options).await
}

enum Edit {
    Submit,
    Cancel,
    Paste,
    Changed,
    Ignored,
}

/// Readline-style editing shared by Insert, Command and Search modes.
fn edit(input: &mut Input, key: &Key, physical: Physical, mods: Modifiers, text: Option<&str>) -> Edit {
    if let Key::Named(named) = key {
        match named {
            Named::Escape => return Edit::Cancel,
            Named::Enter => return Edit::Submit,
            Named::Backspace => input.backspace(),
            Named::Delete => input.delete(),
            Named::ArrowLeft => input.left(),
            Named::ArrowRight => input.right(),
            Named::Home => input.home(),
            Named::End => input.end(),
            _ => return insert_text(input, mods, text),
        }
        return Edit::Changed;
    }

    if mods.control() {
        match key.to_latin(physical) {
            Some('[') => return Edit::Cancel,
            // Ctrl-V and Ctrl-Shift-V, like a terminal.
            Some('v' | 'V') => return Edit::Paste,
            Some('w') => input.delete_word(),
            Some('u') => input.delete_to_start(),
            Some('h') => input.backspace(),
            Some('a') => input.home(),
            Some('e') => input.end(),
            _ => return Edit::Ignored,
        }
        return Edit::Changed;
    }

    insert_text(input, mods, text)
}

fn insert_text(input: &mut Input, mods: Modifiers, text: Option<&str>) -> Edit {
    match text {
        Some(t) if !mods.alt() && !mods.logo() && !t.is_empty() && !t.chars().any(char::is_control) => {
            input.insert(t);
            Edit::Changed
        }
        _ => Edit::Ignored,
    }
}

/// Dates for `:date`: 01.05.2024, 01.05.24, 01.05 (this year), 2024-05-01,
/// today, yesterday.
fn parse_date(arg: &str) -> Option<chrono::NaiveDate> {
    use chrono::{Datelike, NaiveDate};
    let arg = arg.trim();
    let today = chrono::Local::now().date_naive();
    match arg.to_lowercase().as_str() {
        "today" | "сегодня" => return Some(today),
        "yesterday" | "вчера" => return today.pred_opt(),
        _ => {}
    }
    for format in ["%d.%m.%Y", "%Y-%m-%d", "%d/%m/%Y"] {
        if let Ok(date) = NaiveDate::parse_from_str(arg, format) {
            // `%Y` also accepts "24"; treat two digits as this century.
            if date.year() < 100 {
                return date.with_year(date.year() + 2000);
            }
            return Some(date);
        }
    }
    let (day, month) = arg.split_once('.')?;
    NaiveDate::from_ymd_opt(today.year(), month.parse().ok()?, day.parse().ok()?)
}


/// A key in Text and Read mode: Normal-mode keys, and the editing keys
/// that move or delete.
fn text_key(key: &Key, physical: Physical, mods: Modifiers) -> Option<NKey> {
    match key {
        Key::Named(Named::Backspace) => Some(NKey::Left),
        Key::Named(Named::Delete) => Some(NKey::Char('x')),
        Key::Named(Named::Home) => Some(NKey::Char('0')),
        Key::Named(Named::End) => Some(NKey::Char('$')),
        _ => normalize(key, physical, mods),
    }
}

/// Hand a URL to the system (browser, mail client); doesn't wait for it.
fn open_external(url: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let mut command = std::process::Command::new("xdg-open");
    // rundll32 takes the URL as one argument; `cmd /c start` would parse its `&`s.
    #[cfg(windows)]
    let mut command = {
        let mut c = std::process::Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    command.arg(url);
    document::launch(command)
}

fn clean_cache(days: i32) -> Task<Message> {
    icon::clean_cache(days.max(0) as u64);
    Task::perform(tg::clean_cache(days), Message::CacheCleaned)
}

/// Clean the media cache when the last cleanup is a week old.
fn weekly_cache_clean() -> Task<Message> {
    let stamp = config::dirs().data_dir().join("last_cache_clean");
    let now = chrono::Utc::now().timestamp();
    let last = std::fs::read_to_string(&stamp)
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    if now - last < i64::from(CACHE_DAYS) * 86_400 {
        return Task::none();
    }
    let _ = std::fs::write(&stamp, now.to_string());
    clean_cache(CACHE_DAYS)
}

fn history_path() -> PathBuf {
    config::dirs().data_dir().join("cmdline_history")
}

/// Load the saved `/` or `:` history.
fn load_history(prefix: char) -> History {
    let mut history = History::default();
    if let Ok(text) = std::fs::read_to_string(history_path()) {
        for line in text.lines() {
            if let Some(entry) = line.strip_prefix(prefix) {
                history.push(entry);
            }
        }
    }
    history
}

fn expand_home(path: &str) -> PathBuf {
    let path = path.trim();
    match (path.strip_prefix("~/"), directories::UserDirs::new()) {
        (Some(rest), Some(dirs)) => dirs.home_dir().join(rest),
        _ => PathBuf::from(path),
    }
}

/// When to send a scheduled message: `21:00` (today, or tomorrow if past),
/// `+30m` / `+2h` / `+1d`, `01.11 09:00`, `01.11.2026 09:00`.
fn parse_when(arg: &str, now: chrono::DateTime<chrono::Local>) -> Option<i32> {
    use chrono::{Datelike, Duration as Span, NaiveDate, NaiveTime};
    let arg = arg.trim();
    if let Some(rel) = arg.strip_prefix('+') {
        let (num, unit) = rel.split_at(rel.find(|c: char| !c.is_ascii_digit())?);
        let n: i64 = num.parse().ok()?;
        let span = match unit {
            "m" | "min" => Span::minutes(n),
            "h" => Span::hours(n),
            "d" => Span::days(n),
            _ => return None,
        };
        return i32::try_from((now + span).timestamp()).ok();
    }
    let (date, time) = match arg.split_once(' ') {
        Some((date, time)) => (Some(date), time),
        None => (None, arg),
    };
    let time = NaiveTime::parse_from_str(time, "%H:%M").ok()?;
    let date = match date {
        Some(d) => NaiveDate::parse_from_str(d, "%d.%m.%Y")
            .ok()
            .or_else(|| NaiveDate::parse_from_str(&format!("{d}.{}", now.year()), "%d.%m.%Y").ok())?,
        None => now.date_naive(),
    };
    let mut at = date.and_time(time).and_local_timezone(chrono::Local).earliest()?;
    if at <= now && arg.split_once(' ').is_none() {
        at += Span::days(1);
    }
    (at > now).then(|| i32::try_from(at.timestamp()).ok()).flatten()
}

/// The 0-based options `:vote` asks for (1-based numbers), or why not.
/// Asks who voted for each of `options` options of a poll.
fn voters_task(chat_id: i64, msg_id: i64, options: usize) -> Task<Message> {
    Task::perform(tg::poll_voters(chat_id, msg_id, options), move |found| Message::PollVoters(chat_id, msg_id, found))
}

/// Who voted, as shown, option by option; empty: not shown.
fn poll_voters_shown(poll: &tg::Poll) -> Vec<Option<Vec<String>>> {
    if poll.options.iter().all(|o| o.who.is_none()) {
        return Vec::new();
    }
    poll.options.iter().map(|o| o.who.clone()).collect()
}

/// Why who voted cannot be seen in `poll`; `None`: it can.
fn voters_hidden(poll: &tg::Poll) -> Option<&'static str> {
    if poll.anonymous {
        Some("This poll is anonymous")
    } else if !poll.show_results() {
        Some("Vote first to see who voted")
    } else if poll.total_voters == 0 {
        Some("No votes yet")
    } else {
        None
    }
}

fn poll_answer(poll: &tg::Poll, numbers: &str) -> Result<Vec<i32>, String> {
    if poll.closed {
        return Err("This poll is closed".into());
    }
    if !poll.open() {
        return Err("A quiz can be answered once".into());
    }
    let mut options = Vec::new();
    for word in numbers.split_whitespace() {
        let n: usize = word.parse().map_err(|_| format!("Not an option number: {word}"))?;
        if n == 0 || n > poll.options.len() {
            return Err(format!("No option {n}"));
        }
        if !options.contains(&(n as i32 - 1)) {
            options.push(n as i32 - 1);
        }
    }
    if options.is_empty() && !poll.voted() {
        return Err("You haven't voted: give an option number".into());
    }
    if options.len() > 1 && !poll.multiple() {
        return Err("Only one answer in this poll".into());
    }
    Ok(options)
}

#[cfg(test)]
mod tests {
    fn poll(multiple: bool, chosen: &[usize]) -> tg::Poll {
        let option = |i: usize| tg::PollOption {
            text: format!("o{i}"),
            voters: 0,
            percent: 0,
            chosen: chosen.contains(&i),
            pending: false,
            who: None,
        };
        tg::Poll {
            id: 1,
            question: "q".into(),
            options: (0..3).map(option).collect(),
            total_voters: 0,
            anonymous: true,
            closed: false,
            close_date: 0,
            kind: tg::PollKind::Regular { multiple },
            recent_voters: Vec::new(),
        }
    }

    #[test]
    fn who_voted_is_shown_only_where_it_can_be() {
        assert_eq!(voters_hidden(&poll(false, &[0])), Some("This poll is anonymous"));
        let public = |chosen: &[usize], voters| tg::Poll { anonymous: false, total_voters: voters, ..poll(false, chosen) };
        assert_eq!(voters_hidden(&public(&[], 3)), Some("Vote first to see who voted"));
        assert_eq!(voters_hidden(&public(&[1], 0)), Some("No votes yet"));
        assert_eq!(voters_hidden(&public(&[1], 3)), None);
        let closed = tg::Poll { closed: true, ..public(&[], 3) };
        assert_eq!(voters_hidden(&closed), None);
        let mut shown = public(&[1], 3);
        assert!(poll_voters_shown(&shown).is_empty());
        shown.options[1].who = Some(vec!["Ann".into()]);
        assert_eq!(poll_voters_shown(&shown), vec![None, Some(vec!["Ann".to_owned()]), None]);
    }

    #[test]
    fn votes_are_checked_before_they_are_sent() {
        let single = poll(false, &[]);
        assert_eq!(poll_answer(&single, "2"), Ok(vec![1]));
        assert_eq!(poll_answer(&single, "1 3"), Err("Only one answer in this poll".into()));
        assert_eq!(poll_answer(&single, "7"), Err("No option 7".into()));
        assert_eq!(poll_answer(&single, "0"), Err("No option 0".into()));
        assert!(poll_answer(&single, "x").is_err());
        assert!(poll_answer(&single, "").is_err());
        assert_eq!(poll_answer(&poll(true, &[]), "1 3 3"), Ok(vec![0, 2]));
        // No number takes a vote back.
        assert_eq!(poll_answer(&poll(false, &[1]), ""), Ok(vec![]));
        let closed = tg::Poll { closed: true, ..poll(false, &[]) };
        assert_eq!(poll_answer(&closed, "1"), Err("This poll is closed".into()));
    }

    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn records_online_samples_for_recently_seen_users() {
        use tdlib_rs::types::{UserStatusOffline, UserStatusOnline, UserStatusRecently};

        let mut history = RecentOnline::default();
        let online = UserStatus::Online(UserStatusOnline { expires: 130 });
        let recently = UserStatus::Recently(UserStatusRecently::default());
        let offline = UserStatus::Offline(UserStatusOffline { was_online: 127 });

        assert_eq!(history.observe(1, None, &recently, 90), None);
        assert_eq!(history.observe(1, Some(Presence::Recently), &online, 100), Some(100));
        assert_eq!(history.observe(1, Some(Presence::Online), &online, 120), Some(120));
        assert_eq!(history.observe(1, Some(Presence::Online), &online, 130), None);
        assert_eq!(history.observe(1, Some(Presence::Online), &recently, 132), None);
        assert_eq!(history.last.get(&1), Some(&120));

        // The first user snapshot after startup can already be Online.
        assert_eq!(history.observe(2, None, &online, 105), None);
        assert_eq!(history.observe(2, Some(Presence::Online), &recently, 133), Some(105));

        assert_eq!(history.observe(3, None, &online, 110), None);
        assert_eq!(history.observe(3, Some(Presence::Online), &offline, 134), None);
        assert_eq!(history.observe(3, Some(Presence::Offline(127)), &recently, 135), None);
        assert_eq!(history.last.get(&3), None);
    }

    #[test]
    fn emoji_and_sticker_permissions_follow_group_restrictions() {
        let public = GroupWriting::of(&ChatMemberStatus::Left, true, false);
        assert!(public.permissions(WritingPermissions::ALL).text);

        let private = GroupWriting::of(&ChatMemberStatus::Left, false, false);
        assert!(!private.permissions(WritingPermissions::ALL).text);

        let text_only = WritingPermissions { text: true, stickers: false };
        let restricted = GroupWriting::Restricted(text_only);
        assert!(restricted.permissions(WritingPermissions::ALL).text);
        assert!(!restricted.permissions(WritingPermissions::ALL).stickers);
        assert!(!restricted.permissions(WritingPermissions::NONE).text);
    }

    #[test]
    fn saved_files_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("vimgram-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src = std::env::temp_dir().join(format!("vimgram-save-src-{}", std::process::id()));
        std::fs::write(&src, b"pdf").unwrap();
        let first = document::save(&src, &dir, "report.pdf", false).unwrap();
        let second = document::save(&src, &dir, "report.pdf", false).unwrap();
        let sneaky = document::save(&src, &dir, "../../etc/notes", false).unwrap();
        assert_eq!(first, dir.join("report.pdf"));
        assert_eq!(second, dir.join("report (1).pdf"));
        assert_eq!(sneaky, dir.join("notes"));
        assert_eq!(std::fs::read(&second).unwrap(), b"pdf");
        std::fs::write(&first, b"PDF").unwrap();
        assert_eq!(document::save(&src, &dir, "report.pdf", true).unwrap(), second);
        assert_eq!(std::fs::read(&first).unwrap(), b"PDF");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&src);
    }

    #[test]
    fn busy_files_sum_progress_and_skip_small_downloads() {
        let t = |done, total, upload| Transfer { done, total, upload };
        assert_eq!(files_busy([t(10, 1000, false)].iter()), None);
        let mb = 1 << 20;
        assert_eq!(
            files_busy([t(mb, 4 * mb, false), t(0, 1000, false)].iter()),
            Some(Busy::Files { count: 1, up: false, down: true, progress: Some(0.25) })
        );
        assert_eq!(
            files_busy([t(mb, 2 * mb, false), t(500, 1000, true)].iter()),
            Some(Busy::Files { count: 2, up: true, down: true, progress: Some((mb + 500) as f32 / (2 * mb + 1000) as f32) })
        );
        assert_eq!(
            files_busy([t(5, 0, true)].iter()),
            Some(Busy::Files { count: 1, up: true, down: false, progress: None })
        );
    }

    #[test]
    fn schedule_times() {
        use chrono::TimeZone;
        let now = chrono::Local.with_ymd_and_hms(2026, 10, 16, 20, 0, 0).unwrap();
        let at = |s: &str| parse_when(s, now).map(|t| chrono::Local.timestamp_opt(i64::from(t), 0).unwrap());
        assert_eq!(at("21:30"), chrono::Local.with_ymd_and_hms(2026, 10, 16, 21, 30, 0).single());
        // Already past today: tomorrow.
        assert_eq!(at("09:00"), chrono::Local.with_ymd_and_hms(2026, 10, 17, 9, 0, 0).single());
        assert_eq!(at("+30m"), Some(now + chrono::Duration::minutes(30)));
        assert_eq!(at("+2h"), Some(now + chrono::Duration::hours(2)));
        assert_eq!(at("01.11 09:15"), chrono::Local.with_ymd_and_hms(2026, 11, 1, 9, 15, 0).single());
        assert_eq!(at("01.01.2020 10:00"), None);
        assert_eq!(at("soon"), None);
    }

    fn msg(id: i64, album: i64) -> Msg {
        Msg {
            id,
            chat_id: 1,
            sender: Sender::User(1),
            outgoing: false,
            date: 0,
            edited: false,
            text: format!("m{id}"),
            media: Vec::new(),
            album,
            members: vec![id],
            reply_to: None,
            sending: false,
            scheduled: false,
            deleted: false,
            local_files: Vec::new(),
            reactions: Vec::new(),
            forward: None,
            links: Vec::new(),
            styles: Vec::new(),
            spoiler: false,
            preview: None,
            comments: None,
            thread: 0,
            versions: Vec::new(),
            bot_buttons: Vec::new(),
            poll: None,
            signature: String::new(),
        }
    }

    #[test]
    fn first_message_after_the_last_read() {
        let mut open = OpenChat::new(1);
        open.msgs = vec![msg(10, 0), msg(12, 0), Msg { members: vec![13, 14], ..msg(13, 5) }, msg(20, 0)];
        assert_eq!(open.first_after(0), Some(0));
        assert_eq!(open.first_after(10), Some(1));
        assert_eq!(open.first_after(11), Some(1));
        assert_eq!(open.first_after(13), Some(2));
        assert_eq!(open.first_after(14), Some(3));
        assert_eq!(open.first_after(20), None);
        // Older than what is loaded: what follows it may not be loaded.
        assert_eq!(open.first_after(5), None);
        open.msgs.clear();
        assert_eq!(open.first_after(0), None);
    }

    #[test]
    fn comments_of_a_thread_only() {
        let shown = Shown { tag: None, thread: 10 };
        let comment = |id, thread, reply_to| Msg { thread, reply_to, ..msg(id, 0) };
        assert!(shown.keeps(&comment(11, 10, Some(10))));
        assert!(shown.keeps(&comment(12, 10, Some(11))));
        // No thread known, but it answers the post.
        assert!(shown.keeps(&comment(13, 0, Some(10))));
        assert!(!shown.keeps(&comment(14, 20, Some(20))));
        assert!(!shown.keeps(&comment(15, 0, None)));
        assert!(Shown { tag: None, thread: 0 }.keeps(&comment(15, 0, None)));
        // Answering the post is not quoted; answering a comment is.
        assert_eq!(comment(11, 10, Some(10)).in_thread(10).reply_to, None);
        assert_eq!(comment(12, 10, Some(11)).in_thread(10).reply_to, Some(11));
        assert_eq!(comment(16, 0, Some(10)).in_thread(0).reply_to, Some(10));
    }

    #[test]
    fn album_comments_come_from_any_part() {
        let mut chat = OpenChat::new(1);
        let part = |id, comments| Msg { comments, ..msg(id, 7) };
        chat.edit(|m| m.extend([part(1, None), part(2, Some(4))]));
        assert_eq!(chat.msgs[0].comments, Some(4));
    }

    #[test]
    fn pinned_bar_follows_the_cursor() {
        let mut chat = OpenChat::new(1);
        assert!(chat.shown_pin().is_none());
        chat.pins = vec![msg(8, 0), msg(5, 0), msg(2, 0)];
        chat.edit(|m| m.extend((1..=10).map(|id| msg(id, 0))));
        let mut shown = |cursor_id: i64| {
            chat.cursor = chat.position(cursor_id).unwrap();
            chat.shown_pin().map(|(i, p)| (i, p.id))
        };
        assert_eq!(shown(10), Some((0, 8)));
        assert_eq!(shown(8), Some((0, 8)));
        assert_eq!(shown(7), Some((1, 5)));
        assert_eq!(shown(2), Some((2, 2)));
        // Above all of them: the oldest.
        assert_eq!(shown(1), Some((2, 2)));

        chat.fill_pins(Some(5));
        assert!(chat.pins_only());
        assert_eq!(chat.msgs.iter().map(|m| m.id).collect::<Vec<_>>(), [2, 5, 8]);
        assert_eq!(chat.cursor, 1);
        assert!(!chat.shown().keeps(&msg(11, 0)));
    }

    #[test]
    fn albums_merge_in_any_order() {
        let mut chat = OpenChat::new(1);
        chat.edit(|m| m.extend([msg(1, 0), msg(3, 7), msg(4, 7)]));
        assert_eq!(chat.msgs.len(), 2);
        // An older part of the album arrives later (previous history page).
        chat.edit(|m| m.push(msg(2, 7)));
        assert_eq!(chat.msgs.len(), 2);
        assert_eq!(chat.msgs[1].members, vec![2, 3, 4]);
        assert_eq!(chat.position(4), Some(1));
        // Seeing a part again does not duplicate it.
        chat.edit(|m| m.push(msg(3, 7)));
        assert_eq!(chat.msgs[1].members, vec![2, 3, 4]);
    }

    #[test]
    fn edits_keep_the_cursor_on_its_message() {
        let mut chat = OpenChat::new(1);
        chat.edit(|m| m.extend((10..20).map(|id| msg(id, 0))));
        chat.cursor = chat.position(15).unwrap();
        chat.edit(|m| m.extend((0..10).map(|id| msg(id, 0))));
        assert_eq!(chat.msgs[chat.cursor].id, 15);
        // Deleting the cursor's message moves it to the next one.
        chat.edit(|m| m.retain(|x| x.id != 15));
        assert_eq!(chat.msgs[chat.cursor].id, 16);
    }

    #[test]
    fn deleted_messages_from_the_archive_never_replace_live_ones() {
        let mut chat = OpenChat::new(1);
        chat.edit(|m| m.extend([msg(1, 0), msg(2, 0)]));
        let mut ghost = msg(2, 0);
        ghost.deleted = true;
        ghost.text = "old".into();
        let mut gone = msg(3, 0);
        gone.deleted = true;
        chat.edit(|m| m.extend([ghost, gone]));
        assert_eq!(chat.msgs.len(), 3);
        assert!(!chat.msgs[1].deleted);
        assert!(chat.msgs[2].deleted);
    }

    #[test]
    fn viewer_walks_photos_across_albums() {
        use crate::tg::FileRef;
        let photo = || Media::Photo {
            preview: FileRef { id: 1, width: 10, height: 10, size: 0 },
            full: FileRef { id: 2, width: 10, height: 10, size: 0 },
        };
        let mut chat = OpenChat::new(1);
        let mut a = msg(1, 0);
        a.media = vec![photo(), photo()];
        let b = msg(2, 0);
        let mut c = msg(3, 0);
        c.media = vec![photo()];
        chat.edit(|m| m.extend([a, b, c]));
        let start = Viewer { msg_id: 1, item: 1 };
        assert_eq!(chat.viewable_near(start, 1), Some(Viewer { msg_id: 3, item: 0 }));
        assert_eq!(chat.viewable_near(start, -1), Some(Viewer { msg_id: 1, item: 0 }));
        assert_eq!(chat.viewable_near(Viewer { msg_id: 3, item: 0 }, 1), None);
    }

    #[test]
    fn themes_by_loose_name() {
        assert_eq!(find_theme("tokyo night"), Some(Theme::TokyoNight));
        assert_eq!(find_theme("Catppuccin-Mocha"), Some(Theme::CatppuccinMocha));
        assert_eq!(find_theme("nope"), None);
        assert_eq!(nvim_scheme("nvim"), Some(""));
        assert_eq!(nvim_scheme("nvim:solarized-osaka"), Some("solarized-osaka"));
        assert_eq!(nvim_scheme("nvim catppuccin"), Some("catppuccin"));
        assert_eq!(nvim_scheme("nvimx"), None);
    }

    #[test]
    fn dates() {
        assert_eq!(parse_date("01.05.2024"), NaiveDate::from_ymd_opt(2024, 5, 1));
        assert_eq!(parse_date("2024-05-01"), NaiveDate::from_ymd_opt(2024, 5, 1));
        assert_eq!(parse_date("01.05.24"), NaiveDate::from_ymd_opt(2024, 5, 1));
        assert!(parse_date("01.05").is_some());
        assert!(parse_date("yesterday").is_some());
        assert_eq!(parse_date("nonsense"), None);
    }

    #[test]
    fn folders_by_loose_name() {
        let mut folders = tg::folders(tdlib_rs::types::UpdateChatFolders::default());
        folders.push(Folder { name: "Личка".into(), ..folders[0].clone() });
        assert_eq!(find_folder(&folders, "личка"), Some(folders.len() - 1));
        assert_eq!(find_folder(&folders, " ЛИЧКА "), Some(folders.len() - 1));
        assert_eq!(find_folder(&folders, "work"), None);
    }

    #[test]
    fn found_messages_then_posts() {
        let global = Global {
            msgs: vec![msg(1, 0), msg(2, 0)],
            posts: vec![msg(7, 0)],
            ..Default::default()
        };
        assert_eq!(global.hits(), 3);
        let ids: Vec<i64> = (0..4).filter_map(|i| global.hit(i)).map(|m| m.id).collect();
        assert_eq!(ids, [1, 2, 7]);
    }
}
