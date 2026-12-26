//! Bridge between TDLib and the UI.
//!
//! `tdlib_rs::receive()` must be polled continuously: it delivers both updates
//! and the responses that resolve pending `functions::*` futures. It runs on a
//! dedicated thread and its updates are exposed as an iced subscription stream.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use iced::futures::channel::mpsc;
use iced::futures::{Stream, StreamExt};
use iced::widget::image::Handle;
use serde::{Deserialize, Serialize};
use tdlib_rs::enums::{
    self, ChatList, InputMessageContent, MessageContent, MessageSender, StickerFormat,
    ThumbnailFormat, Update,
};
use tdlib_rs::{functions, types};

use crate::archive::Record;
use crate::config::{self, Config};
use crate::voice::Recording;

pub mod account;
pub mod apps;
pub mod settings;
pub mod shared;
pub mod stars;

static CLIENT: OnceLock<i32> = OnceLock::new();

pub fn client() -> i32 {
    *CLIENT.get_or_init(tdlib_rs::create_client)
}

/// Stream of TDLib updates, delivered in batches so a burst at startup
/// (thousands of chats/users) costs one UI update per batch.
pub fn updates() -> impl Stream<Item = Vec<Update>> {
    let (tx, rx) = mpsc::unbounded();
    std::thread::Builder::new()
        .name("tdlib-receive".into())
        .spawn(move || {
            while !tx.is_closed() {
                if let Some((update, _)) = tdlib_rs::receive() {
                    let _ = tx.unbounded_send(update);
                }
            }
        })
        .expect("failed to spawn TDLib receive thread");
    rx.ready_chunks(512)
}

type Res<T> = Result<T, String>;

fn err(e: types::Error) -> String {
    format!("{} ({})", e.message, e.code)
}

/// Any request starts update delivery for the client. TDLib's log goes to
/// `tdlib.log` in the data directory: warnings and errors (verbosity 2), or
/// as much as `VIMGRAM_TDLIB_LOG` says (3 shows why a download stalls).
pub async fn start() -> Res<()> {
    let path = config::dirs().data_dir().join("tdlib.log");
    let stream = types::LogStreamFile {
        path: path.to_string_lossy().into_owned(),
        // Rotated to tdlib.log.old when full.
        max_file_size: 10 << 20,
        redirect_stderr: false,
    };
    let _ = functions::set_log_stream(enums::LogStream::File(stream), client()).await;
    // Warnings come to `on_log` too: it picks out a media server that does not answer.
    // SAFETY: `on_log` is a plain function that calls no TDLib methods.
    unsafe { td_set_log_message_callback(2, Some(on_log)) };
    let level = std::env::var("VIMGRAM_TDLIB_LOG").ok().and_then(|v| v.parse().ok()).unwrap_or(2);
    functions::set_log_verbosity_level(level, client()).await.map_err(err)
}

unsafe extern "C" {
    fn td_set_log_message_callback(
        max_verbosity_level: i32,
        callback: Option<unsafe extern "C" fn(verbosity_level: i32, message: *const std::ffi::c_char)>,
    );
}

/// A download server of Telegram that answered with an error, from TDLib's log.
struct MediaTrouble {
    at: Instant,
    dc: String,
    /// "-503 Timeout".
    error: String,
    /// TDLib asks again after this long; `None`: it gave up on the file.
    retry: Option<Duration>,
}

static MEDIA_TROUBLE: Mutex<Option<MediaTrouble>> = Mutex::new(None);

/// How long a media server error is shown after TDLib last saw it: longer
/// than its longest pause between retries (32 s).
const MEDIA_TROUBLE_SHOWN: Duration = Duration::from_secs(45);

unsafe extern "C" fn on_log(_level: i32, message: *const std::ffi::c_char) {
    if message.is_null() {
        return;
    }
    // SAFETY: TDLib passes a null-terminated string that lives for the call.
    let line = unsafe { std::ffi::CStr::from_ptr(message) }.to_string_lossy();
    if let Some(trouble) = parse_media_trouble(&line)
        && let Ok(mut slot) = MEDIA_TROUBLE.lock()
    {
        *slot = Some(trouble);
    }
}

/// A download that TDLib puts off (`Delay:`) or gives up (`Failed:`) because
/// a media server answered with an error:
/// `Delay: [Query:…] [timeout:8][total_timeout:15] because of [Error : -503 : Timeout] from Session:2:download#0::… to MEDIA DcId{2} …`
fn parse_media_trouble(line: &str) -> Option<MediaTrouble> {
    let between = |from: &str, to: &str| -> Option<&str> {
        let start = line.find(from)? + from.len();
        let len = line[start..].find(to)?;
        Some(&line[start..start + len])
    };
    let delayed = line.contains("NetQueryDelayer") && line.contains("\tDelay: ");
    let failed = line.contains("NetQueryDelayer") && line.contains("\tFailed: ");
    if !(delayed || failed) || !line.contains(":download") {
        return None;
    }
    let error = between("because of [Error : ", "]")?.replace(" : ", " ");
    let dc = between("DcId{", "}")?.to_owned();
    let retry = if delayed { Some(Duration::from_secs(between("[timeout:", "]")?.parse().ok()?)) } else { None };
    Some(MediaTrouble { at: Instant::now(), dc, error, retry })
}

/// What a Telegram media server last answered instead of a file, while it
/// is recent: why a download stands still.
pub fn media_trouble() -> Option<String> {
    let slot = MEDIA_TROUBLE.lock().ok()?;
    let trouble = slot.as_ref().filter(|t| t.at.elapsed() < MEDIA_TROUBLE_SHOWN)?;
    let then = match trouble.retry {
        Some(retry) => match retry.saturating_sub(trouble.at.elapsed()).as_secs() {
            0 => "asking again".to_owned(),
            left => format!("asking again in {left} s"),
        },
        None => "TDLib gave up on a file".to_owned(),
    };
    Some(format!("Telegram media server DC{}: {}, {then}", trouble.dc, trouble.error))
}

pub async fn set_parameters(cfg: Config) -> Res<()> {
    let dirs = config::dirs();
    let data = dirs.data_dir();
    functions::set_tdlib_parameters(
        false,
        data.join("db").to_string_lossy().into_owned(),
        data.join("files").to_string_lossy().into_owned(),
        String::new(),
        true,
        true,
        true,
        false,
        cfg.api_id,
        cfg.api_hash,
        "en".into(),
        "Desktop".into(),
        std::env::consts::OS.into(),
        // 1.51, without Cargo's trailing .0.
        concat!(env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR")).into(),
        client(),
    )
    .await
    .map_err(err)
}

pub async fn set_phone(phone: String) -> Res<()> {
    functions::set_authentication_phone_number(phone, None, client())
        .await
        .map_err(err)
}

pub async fn check_code(code: String) -> Res<()> {
    functions::check_authentication_code(code, client()).await.map_err(err)
}

pub async fn check_password(password: String) -> Res<()> {
    functions::check_authentication_password(password, client())
        .await
        .map_err(err)
}

pub async fn load_chats(list: ListKey, limit: i32) -> Res<()> {
    functions::load_chats(Some(list.to_tg()), limit, client())
        .await
        .map_err(err)
}

/// Download a file completely and return its local path. Already downloaded
/// files return immediately.
/// Files kept by the archive after Telegram deleted them. They get
/// negative ids, which never clash with TDLib's.
#[derive(Default)]
struct LocalFiles {
    paths: HashMap<i32, String>,
    ids: HashMap<String, i32>,
}

static LOCAL: OnceLock<Mutex<LocalFiles>> = OnceLock::new();
static NEXT_LOCAL: AtomicI32 = AtomicI32::new(-1);

fn local_files() -> std::sync::MutexGuard<'static, LocalFiles> {
    LOCAL.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// A file id for a local file (the same path always gets the same id).
pub fn local_file_id(path: &str) -> i32 {
    let mut files = local_files();
    if let Some(&id) = files.ids.get(path) {
        return id;
    }
    let id = NEXT_LOCAL.fetch_sub(1, Ordering::Relaxed);
    files.paths.insert(id, path.to_owned());
    files.ids.insert(path.to_owned(), id);
    id
}

/// A file id that refers to nothing (media the archive does not have).
pub fn missing_file_id() -> i32 {
    NEXT_LOCAL.fetch_sub(1, Ordering::Relaxed)
}

pub async fn download(file_id: i32, priority: i32) -> Res<String> {
    if file_id < 0 {
        return local_files()
            .paths
            .get(&file_id)
            .cloned()
            .ok_or_else(|| "the archive has no copy of this file".to_string());
    }
    let enums::File::File(file) = functions::download_file(file_id, priority, 0, 0, true, client())
        .await
        .map_err(err)?;
    if file.local.is_downloading_completed {
        Ok(file.local.path)
    } else {
        Err(format!("download of file {file_id} did not complete"))
    }
}

/// Where a file can be read from.
pub enum FileSource {
    /// Complete on disk: read it directly. Files TDLib didn't download
    /// itself (videos you sent) live outside its cache, and `read_file_part`
    /// refuses them.
    Local(String),
    /// Being downloaded: its size in bytes, exact or expected; 0 when unknown.
    Remote(u64),
}

pub async fn file_source(file_id: i32) -> Res<FileSource> {
    if file_id < 0 {
        return download(file_id, 0).await.map(FileSource::Local);
    }
    let enums::File::File(file) = functions::get_file(file_id, client()).await.map_err(err)?;
    if file.local.is_downloading_completed && std::path::Path::new(&file.local.path).is_file() {
        return Ok(FileSource::Local(file.local.path));
    }
    Ok(FileSource::Remote(file.size.max(file.expected_size).max(0) as u64))
}

/// Bytes already downloaded starting at `offset`.
pub async fn downloaded_prefix(file_id: i32, offset: i64) -> Res<i64> {
    let enums::FileDownloadedPrefixSize::FileDownloadedPrefixSize(prefix) =
        functions::get_file_downloaded_prefix_size(file_id, offset, client())
            .await
            .map_err(err)?;
    Ok(prefix.size)
}

/// Move the download of a file to `offset` and keep going from there.
pub async fn start_download(file_id: i32, offset: i64) -> Res<()> {
    functions::download_file(file_id, 32, offset, 0, false, client())
        .await
        .map(|_| ())
        .map_err(err)
}

/// Mark a voice or round video message as listened (for the sender too).
pub async fn open_content(chat_id: i64, message_id: i64) -> Res<()> {
    functions::open_message_content(chat_id, message_id, client()).await.map_err(err)
}

/// Delete cached files (photos, videos, voice, …) not opened for `days`
/// days; profile photos stay. Returns the bytes freed.
pub async fn clean_cache(days: i32) -> Res<i64> {
    let enums::StorageStatistics::StorageStatistics(deleted) = functions::optimize_storage(
        1 << 50, // no size limit, only age
        days.max(0) * 86_400,
        i32::MAX,
        if days == 0 { 0 } else { -1 },
        Vec::new(),
        Vec::new(),
        Vec::new(),
        true,
        0,
        client(),
    )
    .await
    .map_err(err)?;
    Ok(deleted.size)
}

/// Delete cached media of channels not opened for `days` days; private
/// chats and groups are left alone. Returns the channels that had files
/// and the bytes freed.
pub async fn clean_channel_media(days: u32) -> Res<(Vec<i64>, i64)> {
    let enums::StorageStatistics::StorageStatistics(stats) =
        functions::get_storage_statistics(100_000, client()).await.map_err(err)?;
    let mut channels = Vec::new();
    for chat_id in stats.by_chat.iter().map(|c| c.chat_id).filter(|&id| id != 0) {
        if let Ok(enums::Chat::Chat(chat)) = functions::get_chat(chat_id, client()).await
            && ChatKind::of(&chat.r#type) == ChatKind::Channel
        {
            channels.push(chat_id);
        }
    }
    if channels.is_empty() {
        return Ok((channels, 0));
    }
    let enums::StorageStatistics::StorageStatistics(deleted) = functions::optimize_storage(
        1 << 50, // no size limit, only age
        (days as i32).saturating_mul(86_400),
        i32::MAX,
        0,
        Vec::new(),
        channels.clone(),
        Vec::new(),
        true,
        0,
        client(),
    )
    .await
    .map_err(err)?;
    Ok((channels, deleted.size))
}

/// Download in the background at low priority, so the message's media
/// survives if it gets deleted.
pub async fn prefetch(file_id: i32) -> Res<()> {
    functions::download_file(file_id, 1, 0, 0, false, client())
        .await
        .map(|_| ())
        .map_err(err)
}

pub async fn read_part(file_id: i32, offset: i64, count: i64) -> Res<Vec<u8>> {
    use base64::Engine;
    let enums::Data::Data(data) = functions::read_file_part(file_id, offset, count, client())
        .await
        .map_err(err)?;
    base64::engine::general_purpose::STANDARD
        .decode(data.data)
        .map_err(|e| e.to_string())
}

pub async fn open_chat(chat_id: i64) -> Res<()> {
    functions::open_chat(chat_id, client()).await.map_err(err)
}

pub async fn close_chat(chat_id: i64) -> Res<()> {
    functions::close_chat(chat_id, client()).await.map_err(err)
}

pub async fn view_messages(chat_id: i64, ids: Vec<i64>) -> Res<()> {
    functions::view_messages(chat_id, ids, None, true, client())
        .await
        .map_err(err)
}

/// A page of history around `from_id` (the newest messages when it is 0),
/// returned oldest-first. A negative `offset` includes that many messages
/// newer than `from_id`.
pub async fn history(chat_id: i64, from_id: i64, offset: i32, limit: i32) -> Res<Vec<Msg>> {
    let enums::Messages::Messages(page) =
        functions::get_chat_history(chat_id, from_id, offset, limit, false, client())
            .await
            .map_err(err)?;
    let mut msgs: Vec<Msg> = page.messages.into_iter().flatten().map(Msg::from).collect();
    msgs.reverse();
    Ok(msgs)
}

/// The comments of a channel post: a thread in the channel's discussion
/// group.
#[derive(Debug, Clone)]
pub struct Thread {
    /// The discussion group.
    pub chat_id: i64,
    /// The thread's id there: the post's copy in the group.
    pub root: i64,
    /// The post's copy (or copies, for an album), oldest first.
    pub roots: Vec<Msg>,
    pub count: i32,
}

/// The thread of a post: of the first of `posts` that has one (the parts
/// of an album).
pub async fn thread(chat_id: i64, posts: Vec<i64>) -> Res<Thread> {
    let mut error = String::from("no comments");
    for post in posts {
        match functions::get_message_thread(chat_id, post, client()).await {
            Ok(enums::MessageThreadInfo::MessageThreadInfo(info)) => return Ok(thread_of(info)),
            Err(e) => error = err(e),
        }
    }
    Err(error)
}

fn thread_of(info: types::MessageThreadInfo) -> Thread {
    let mut roots: Vec<Msg> = info.messages.into_iter().map(Msg::from).collect();
    roots.sort_by_key(|m| m.id);
    // These are the comments.
    roots.iter_mut().for_each(|m| m.comments = None);
    Thread {
        chat_id: info.chat_id,
        root: info.message_thread_id,
        roots,
        count: info.reply_info.map_or(0, |r| r.reply_count),
    }
}

/// Comments in a thread older than `from_id` (0: the newest ones), oldest
/// first.
pub async fn thread_history(chat_id: i64, root: i64, from_id: i64, limit: i32) -> Res<Vec<Msg>> {
    let enums::Messages::Messages(page) =
        functions::get_message_thread_history(chat_id, root, from_id, 0, limit, client())
            .await
            .map_err(err)?;
    let mut msgs: Vec<Msg> = page.messages.into_iter().flatten().map(|m| Msg::from(m).in_thread(root)).collect();
    msgs.reverse();
    Ok(msgs)
}

/// Ids of messages matching `query`, newest first, and the total count.
pub async fn search(chat_id: i64, query: String) -> Res<(Vec<i64>, i32)> {
    let enums::FoundChatMessages::FoundChatMessages(found) =
        functions::search_chat_messages(chat_id, None, query, None, 0, 0, 100, None, client())
            .await
            .map_err(err)?;
    Ok((found.messages.iter().map(|m| m.id).collect(), found.total_count))
}

/// What the chat filter finds beyond the loaded lists.
#[derive(Debug, Clone, Default)]
pub struct Global {
    /// Your chats matching by title or username (also ones not loaded
    /// yet), then public chats, channels and users.
    pub chats: Vec<i64>,
    /// Messages in all your chats, newest first.
    pub msgs: Vec<Msg>,
    /// Where the next page of `msgs` starts; empty: no more.
    pub offset: String,
}

/// Chats and messages matching `query` everywhere. A part that fails
/// (e.g. the server refuses a short query) is just left out.
pub async fn search_global(query: String) -> Res<Global> {
    let ids = |chats: Result<enums::Chats, types::Error>| match chats {
        Ok(enums::Chats::Chats(c)) => c.chat_ids,
        Err(_) => Vec::new(),
    };
    let (known, server, public, msgs) = futures::join!(
        functions::search_chats(query.clone(), 50, client()),
        functions::search_chats_on_server(query.clone(), 50, client()),
        functions::search_public_chats(query.clone(), client()),
        search_messages(query.clone(), String::new()),
    );
    let mut chats = Vec::new();
    for id in [ids(known), ids(server), ids(public)].into_iter().flatten() {
        if !chats.contains(&id) {
            chats.push(id);
        }
    }
    let (msgs, offset) = msgs.unwrap_or_default();
    Ok(Global { chats, msgs, offset })
}

/// A page of messages matching `query` in all chats, newest first, and
/// where the next page starts (empty: none).
pub async fn search_messages(query: String, offset: String) -> Res<(Vec<Msg>, String)> {
    let enums::FoundMessages::FoundMessages(found) =
        functions::search_messages(None, query, offset, 50, None, None, 0, 0, client())
            .await
            .map_err(err)?;
    Ok((found.messages.into_iter().map(Msg::from).collect(), found.next_offset))
}

/// Posts of public channels matching `query`. Telegram allows a few such
/// searches a day for free; this one never pays.
#[derive(Debug, Clone)]
pub struct Posts {
    pub msgs: Vec<Msg>,
    /// The free searches of today are used up.
    pub exceeded: bool,
    /// Free searches left today, when Telegram says.
    pub left: Option<i32>,
    /// Seconds until the next free search, when there is none left.
    pub next_in: i32,
}

pub async fn search_posts(query: String) -> Res<Posts> {
    let enums::FoundPublicPosts::FoundPublicPosts(found) =
        functions::search_public_posts(query, String::new(), 50, 0, client())
            .await
            .map_err(err)?;
    let limits = found.search_limits;
    Ok(Posts {
        msgs: found.messages.into_iter().map(Msg::from).collect(),
        exceeded: found.are_limits_exceeded,
        left: limits.as_ref().map(|l| l.remaining_free_query_count),
        next_in: limits.as_ref().map_or(0, |l| l.next_free_query_in),
    })
}

/// Messages with hashtag `tag` older than `from_id` (0: the newest ones),
/// oldest first.
pub async fn tagged(chat_id: i64, tag: String, from_id: i64, limit: i32) -> Res<Vec<Msg>> {
    let enums::FoundChatMessages::FoundChatMessages(found) =
        functions::search_chat_messages(chat_id, None, tag, None, from_id, 0, limit, None, client())
            .await
            .map_err(err)?;
    let mut msgs: Vec<Msg> = found.messages.into_iter().filter(|m| m.id != from_id).map(Msg::from).collect();
    msgs.reverse();
    Ok(msgs)
}

/// `text` has hashtag `tag` (with its `#`), in any case, not as the start
/// of a longer one.
pub fn has_hashtag(text: &str, tag: &str) -> bool {
    let (text, tag) = (text.to_lowercase(), tag.to_lowercase());
    text.match_indices(&tag)
        .any(|(i, _)| text[i + tag.len()..].chars().next().is_none_or(|c| !(c.is_alphanumeric() || c == '_')))
}

/// Mute a chat for good, or unmute it, keeping its other settings.
pub async fn set_muted(chat_id: i64, mut settings: types::ChatNotificationSettings, muted: bool) -> Res<()> {
    settings.use_default_mute_for = false;
    // TDLib takes anything over a year as "forever".
    settings.mute_for = if muted { i32::MAX } else { 0 };
    functions::set_chat_notification_settings(chat_id, settings, client()).await.map_err(err)
}

/// Mark a chat unread by hand (like Telegram's "Mark as unread"), or clear that.
pub async fn set_marked_unread(chat_id: i64, marked: bool) -> Res<()> {
    functions::toggle_chat_is_marked_as_unread(chat_id, marked, client()).await.map_err(err)
}

pub async fn leave(chat_id: i64) -> Res<()> {
    functions::leave_chat(chat_id, client()).await.map_err(err)
}

pub async fn join(chat_id: i64) -> Res<()> {
    functions::join_chat(chat_id, client()).await.map_err(err)
}

/// Total number of messages in a chat (an empty search counts everything).
pub async fn message_count(chat_id: i64) -> Res<i32> {
    search(chat_id, String::new()).await.map(|(_, total)| total)
}

/// Date of the oldest message available from Telegram. TDLib message IDs
/// start at 1, before the first server message. A negative offset looks
/// for a message newer than that starting point.
/// See https://github.com/tdlib/td/issues/195.
pub async fn first_message_date(chat_id: i64) -> Res<Option<i32>> {
    let enums::Messages::Messages(page) =
        functions::get_chat_history(chat_id, 1, -1, 1, false, client()).await.map_err(err)?;
    Ok(page.messages.into_iter().flatten().map(|message| message.date).min())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProfileTarget {
    User(i64),
    BasicGroup(i64),
    Supergroup(i64),
}

impl From<&enums::ChatType> for ProfileTarget {
    fn from(chat: &enums::ChatType) -> Self {
        match chat {
            enums::ChatType::Private(chat) => Self::User(chat.user_id),
            enums::ChatType::Secret(chat) => Self::User(chat.user_id),
            enums::ChatType::BasicGroup(chat) => Self::BasicGroup(chat.basic_group_id),
            enums::ChatType::Supergroup(chat) => Self::Supergroup(chat.supergroup_id),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProfileDetails {
    pub description: String,
    pub hours: Option<types::BusinessOpeningHours>,
}

pub async fn supergroup_full_info(id: i64) -> Res<types::SupergroupFullInfo> {
    let enums::SupergroupFullInfo::SupergroupFullInfo(info) =
        functions::get_supergroup_full_info(id, client()).await.map_err(err)?;
    Ok(info)
}

pub async fn profile(target: ProfileTarget) -> Res<ProfileDetails> {
    let description = match target {
        ProfileTarget::User(id) => {
            let enums::UserFullInfo::UserFullInfo(info) = functions::get_user_full_info(id, client()).await.map_err(err)?;
            let description = info.bio.map(|bio| bio.text)
                .filter(|bio| !bio.is_empty())
                .or_else(|| info.bot_info.map(|bot| {
                    if bot.description.is_empty() { bot.short_description } else { bot.description }
                }))
                .unwrap_or_default();
            return Ok(ProfileDetails { description, hours: info.business_info.and_then(|info| info.opening_hours) });
        }
        ProfileTarget::BasicGroup(id) => {
            let enums::BasicGroupFullInfo::BasicGroupFullInfo(info) =
                functions::get_basic_group_full_info(id, client()).await.map_err(err)?;
            info.description
        }
        ProfileTarget::Supergroup(id) => supergroup_full_info(id).await?.description,
    };
    Ok(ProfileDetails { description, hours: None })
}

#[derive(Debug, Clone, Copy)]
pub struct ProfilePhoto {
    pub preview: i32,
    pub full: i32,
}

impl ProfilePhoto {
    fn of(photo: &types::ChatPhoto) -> Option<Self> {
        let side = |size: &types::PhotoSize| size.width.max(size.height);
        let preview = photo.sizes.iter().min_by_key(|size| side(size))?.photo.id;
        let full = photo.sizes.iter().max_by_key(|size| side(size))?.photo.id;
        Some(Self { preview, full })
    }

    pub fn same_photo(self, other: Self) -> bool {
        [self.preview, self.full].contains(&other.preview) || [self.preview, self.full].contains(&other.full)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfilePhotoCursor {
    User { id: i64, offset: i32 },
    Chat { id: i64, from_message: i64 },
}

#[derive(Debug, Clone)]
pub struct ProfilePhotoPage {
    pub photos: Vec<ProfilePhoto>,
    pub next: Option<ProfilePhotoCursor>,
}

pub async fn profile_photos(cursor: ProfilePhotoCursor) -> Res<ProfilePhotoPage> {
    const LIMIT: i32 = 50;
    let (photos, next) = match cursor {
        ProfilePhotoCursor::User { id, offset } => {
            let enums::ChatPhotos::ChatPhotos(page) =
                functions::get_user_profile_photos(id, offset, LIMIT, client()).await.map_err(err)?;
            let end = offset.saturating_add(page.photos.len() as i32);
            let next = (end > offset && end < page.total_count).then_some(ProfilePhotoCursor::User { id, offset: end });
            let photos = page.photos.iter().filter_map(ProfilePhoto::of).collect();
            (photos, next)
        }
        ProfilePhotoCursor::Chat { id, from_message } => {
            let enums::FoundChatMessages::FoundChatMessages(page) = functions::search_chat_messages(
                id, None, String::new(), None, from_message, 0, LIMIT, Some(enums::SearchMessagesFilter::ChatPhoto), client(),
            ).await.map_err(err)?;
            let next = (page.next_from_message_id > 0 && page.next_from_message_id != from_message)
                .then_some(ProfilePhotoCursor::Chat { id, from_message: page.next_from_message_id });
            let photos = page.messages.iter().filter_map(|message| match &message.content {
                MessageContent::MessageChatChangePhoto(change) => ProfilePhoto::of(&change.photo),
                _ => None,
            }).collect();
            (photos, next)
        }
    };
    Ok(ProfilePhotoPage { photos, next })
}

/// Last message sent no later than `date` (unix time).
pub async fn message_at(chat_id: i64, date: i32) -> Res<i64> {
    let enums::Message::Message(msg) = functions::get_chat_message_by_date(chat_id, date, client())
        .await
        .map_err(err)?;
    Ok(msg.id)
}

/// Whether `S` would do anything on a message: your rights here, and what it is.
pub async fn can_pin(chat_id: i64, msg_id: i64) -> bool {
    functions::get_message_properties(chat_id, msg_id, client())
        .await
        .is_ok_and(|enums::MessageProperties::MessageProperties(can)| can.can_be_pinned)
}

/// Whether a message is pinned; an error when you may not change that.
pub async fn pin_state(chat_id: i64, msg_id: i64) -> Res<bool> {
    let enums::MessageProperties::MessageProperties(can) =
        functions::get_message_properties(chat_id, msg_id, client()).await.map_err(err)?;
    let enums::Message::Message(msg) = functions::get_message(chat_id, msg_id, client()).await.map_err(err)?;
    if can.can_be_pinned { Ok(msg.is_pinned) } else { Err("You can't pin messages here".into()) }
}

/// `only_me` is for private chats; `quiet`: nobody is notified.
pub async fn pin(chat_id: i64, msg_id: i64, quiet: bool, only_me: bool) -> Res<()> {
    functions::pin_chat_message(chat_id, msg_id, quiet, only_me, client()).await.map_err(err)
}

pub async fn unpin(chat_id: i64, msg_id: i64) -> Res<()> {
    functions::unpin_chat_message(chat_id, msg_id, client()).await.map_err(err)
}

pub async fn delete(chat_id: i64, ids: Vec<i64>, revoke: bool) -> Res<()> {
    functions::delete_messages(chat_id, ids, revoke, client())
        .await
        .map_err(err)
}

fn text_content(text: String, clear_draft: bool) -> InputMessageContent {
    InputMessageContent::InputMessageText(types::InputMessageText {
        text: types::FormattedText {
            text,
            entities: Vec::new(),
        },
        link_preview_options: None,
        clear_draft,
    })
}

/// What Telegram keeps of a message being written in a chat, for all of
/// your devices.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    pub text: String,
    pub reply_to: Option<i64>,
}

impl Draft {
    pub fn of(draft: Option<&types::DraftMessage>) -> Self {
        let Some(draft) = draft else {
            return Self::default();
        };
        let text = match &draft.input_message_text {
            InputMessageContent::InputMessageText(t) => t.text.text.clone(),
            _ => String::new(),
        };
        let reply_to = match &draft.reply_to {
            Some(enums::InputMessageReplyTo::Message(r)) => Some(r.message_id),
            _ => None,
        };
        Draft { text, reply_to }
    }
}

/// A draft with no text clears the chat's.
pub async fn set_draft(chat_id: i64, draft: Draft) -> Res<()> {
    let options = SendOptions { reply_to: draft.reply_to, ..SendOptions::default() };
    let draft_message = (!draft.text.trim().is_empty()).then(|| types::DraftMessage {
        reply_to: options.reply_to(),
        date: 0,
        input_message_text: InputMessageContent::InputMessageText(types::InputMessageText {
            text: types::FormattedText { text: draft.text, entities: Vec::new() },
            link_preview_options: None,
            clear_draft: false,
        }),
        effect_id: 0,
        suggested_post_info: None,
    });
    functions::set_chat_draft_message(chat_id, None, draft_message, client()).await.map_err(err)
}

/// How a message is sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SendOptions {
    pub reply_to: Option<i64>,
    /// Deliver without a notification sound.
    pub silent: bool,
    /// Unix time to send at (scheduled message).
    pub at: Option<i32>,
    /// A comment in this thread (`Thread::root`); 0: none.
    pub thread: i64,
    /// Stars the user agreed to pay for each message.
    pub stars: i64,
}

impl SendOptions {
    fn reply_to(self) -> Option<enums::InputMessageReplyTo> {
        self.reply_to.map(|message_id| {
            enums::InputMessageReplyTo::Message(types::InputMessageReplyToMessage {
                message_id,
                quote: None,
                checklist_task_id: 0,
            })
        })
    }

    fn topic(self) -> Option<enums::MessageTopic> {
        (self.thread != 0).then_some(enums::MessageTopic::Thread(types::MessageTopicThread {
            message_thread_id: self.thread,
        }))
    }

    fn options(self) -> Option<types::MessageSendOptions> {
        self.options_for(1)
    }

    /// For `count` messages sent by one request: Telegram wants the price of all.
    fn options_for(self, count: usize) -> Option<types::MessageSendOptions> {
        (self.silent || self.at.is_some() || self.stars > 0).then(|| types::MessageSendOptions {
            disable_notification: self.silent,
            paid_message_star_count: self.stars * count as i64,
            scheduling_state: self.at.map(|send_date| {
                enums::MessageSchedulingState::SendAtDate(types::MessageSchedulingStateSendAtDate {
                    send_date,
                    repeat_period: 0,
                })
            }),
            ..Default::default()
        })
    }
}

/// Messages on their way without sound, by temporary id, until Telegram
/// gives them their own (`UpdateMessageSendSucceeded`). Nothing in a
/// message says it went silently, so the client keeps track itself.
static SENDING_SILENT: Mutex<Vec<(i64, i64)>> = Mutex::new(Vec::new());

fn sending(options: SendOptions, chat_id: i64, ids: impl IntoIterator<Item = i64>) {
    // A scheduled message gets another id once it goes out: not followed.
    if options.silent && options.at.is_none() {
        SENDING_SILENT.lock().unwrap().extend(ids.into_iter().map(|id| (chat_id, id)));
    }
}

/// The message sent as `old_id` went without sound; asked once, when it
/// is sent or fails.
pub fn sent_silently(chat_id: i64, old_id: i64) -> bool {
    let mut sending = SENDING_SILENT.lock().unwrap();
    let found = sending.iter().position(|&m| m == (chat_id, old_id));
    found.map(|i| sending.swap_remove(i)).is_some()
}

async fn send(chat_id: i64, content: InputMessageContent, options: SendOptions) -> Res<()> {
    let enums::Message::Message(msg) =
        functions::send_message(chat_id, options.topic(), options.reply_to(), options.options(), content, client())
            .await
            .map_err(err)?;
    sending(options, chat_id, [msg.id]);
    Ok(())
}

pub async fn send_text(chat_id: i64, text: String, options: SendOptions) -> Res<()> {
    send(chat_id, text_content(text, true), options).await
}

/// A button or command sends independently of the text in the compose box.
pub async fn send_bot_text(chat_id: i64, text: String, options: SendOptions) -> Res<()> {
    send(chat_id, text_content(text, false), options).await
}

pub async fn start_bot(chat_id: i64, user_id: i64, parameter: String) -> Res<()> {
    functions::send_bot_start_message(user_id, chat_id, parameter, client()).await.map(|_| ()).map_err(err)
}

pub async fn bot_commands(user_id: i64) -> Res<Vec<types::BotCommand>> {
    let enums::UserFullInfo::UserFullInfo(info) = functions::get_user_full_info(user_id, client()).await.map_err(err)?;
    Ok(info.bot_info.map_or_else(Vec::new, |bot| bot.commands))
}

pub async fn bot_callback(chat_id: i64, message_id: i64, data: String) -> Res<types::CallbackQueryAnswer> {
    let payload = enums::CallbackQueryPayload::Data(types::CallbackQueryPayloadData { data });
    let enums::CallbackQueryAnswer::CallbackQueryAnswer(answer) =
        functions::get_callback_query_answer(chat_id, message_id, payload, client()).await.map_err(err)?;
    Ok(answer)
}

#[derive(Debug, Clone, PartialEq)]
pub enum BotAction {
    Callback(String),
    Url(String),
    Copy(String),
    User(i64),
    SendText,
    /// Opens a Mini App by the address the button has.
    App(String),
    /// Pays the invoice it is under.
    Buy,
    Unsupported,
}

#[derive(Debug, Clone)]
pub struct BotButton {
    pub label: String,
    pub action: BotAction,
}

pub type BotButtons = Vec<Vec<BotButton>>;

pub fn inline_buttons(markup: Option<&enums::ReplyMarkup>) -> BotButtons {
    use enums::InlineKeyboardButtonType as T;
    let Some(enums::ReplyMarkup::InlineKeyboard(markup)) = markup else {
        return Vec::new();
    };
    markup.rows.iter().filter(|row| !row.is_empty()).map(|row| {
        row.iter().map(|button| BotButton {
            label: button.text.clone(),
            action: match &button.r#type {
                T::Callback(b) => BotAction::Callback(b.data.clone()),
                T::Url(b) => BotAction::Url(b.url.clone()),
                T::CopyText(b) => BotAction::Copy(b.text.clone()),
                T::User(b) => BotAction::User(b.user_id),
                T::WebApp(b) => BotAction::App(b.url.clone()),
                T::Buy => BotAction::Buy,
                _ => BotAction::Unsupported,
            },
        }).collect()
    }).collect()
}

#[derive(Debug, Clone)]
pub struct BotKeyboard {
    pub rows: BotButtons,
    pub one_time: bool,
    pub thread: i64,
}

pub fn reply_keyboard(markup: Option<&enums::ReplyMarkup>, thread: i64) -> Option<BotKeyboard> {
    let Some(enums::ReplyMarkup::ShowKeyboard(markup)) = markup else {
        return None;
    };
    let rows: BotButtons = markup.rows.iter().filter(|row| !row.is_empty()).map(|row| {
        row.iter().map(|button| BotButton {
            label: button.text.clone(),
            action: match &button.r#type {
                enums::KeyboardButtonType::Text => BotAction::SendText,
                enums::KeyboardButtonType::WebApp(b) => BotAction::App(b.url.clone()),
                _ => BotAction::Unsupported,
            },
        }).collect()
    }).collect();
    (!rows.is_empty()).then_some(BotKeyboard { rows, one_time: markup.one_time, thread })
}

pub async fn load_reply_keyboard(chat_id: i64, id: i64) -> Res<Option<BotKeyboard>> {
    let enums::Message::Message(message) = functions::get_message(chat_id, id, client()).await.map_err(err)?;
    Ok(reply_keyboard(message.reply_markup.as_ref(), message_thread(message.topic_id.as_ref())))
}

#[derive(Debug, Clone)]
pub struct InlineResult {
    pub id: String,
    pub label: String,
    pub thumbnail: Option<i32>,
}

#[derive(Debug, Clone)]
pub struct InlinePage {
    pub query_id: i64,
    pub results: Vec<InlineResult>,
    pub next_offset: String,
}

pub async fn inline_results(chat_id: i64, username: String, query: String, offset: String) -> Res<InlinePage> {
    let enums::Chat::Chat(chat) = functions::search_public_chat(username, client()).await.map_err(err)?;
    let enums::ChatType::Private(peer) = chat.r#type else {
        return Err("Choose an inline bot".into());
    };
    let enums::User::User(user) = functions::get_user(peer.user_id, client()).await.map_err(err)?;
    if !matches!(user.r#type, enums::UserType::Bot(bot) if bot.is_inline) {
        return Err("This account doesn't support inline queries".into());
    }
    let enums::InlineQueryResults::InlineQueryResults(page) =
        functions::get_inline_query_results(peer.user_id, chat_id, None, query, offset, client()).await.map_err(err)?;
    let results = page.results.into_iter().map(InlineResult::from).collect();
    Ok(InlinePage { query_id: page.inline_query_id, results, next_offset: page.next_offset })
}

impl From<enums::InlineQueryResult> for InlineResult {
    fn from(result: enums::InlineQueryResult) -> Self {
        use enums::InlineQueryResult as R;
        let thumb = |thumbnail: Option<types::Thumbnail>| thumbnail.map(|thumb| thumb.file.id);
        let (id, name, fallback, thumbnail) = match result {
            R::Article(r) => (r.id, r.title, "Article", thumb(r.thumbnail)),
            R::Contact(r) => (r.id, format!("{} {}", r.contact.first_name, r.contact.last_name), "Contact", thumb(r.thumbnail)),
            R::Location(r) => (r.id, r.title, "Location", thumb(r.thumbnail)),
            R::Venue(r) => (r.id, r.venue.title, "Venue", thumb(r.thumbnail)),
            R::Game(r) => (r.id, r.game.title, "Game", None),
            R::Animation(r) => (r.id, r.title, "GIF", thumb(r.animation.thumbnail)),
            R::Audio(r) => (r.id, r.audio.title, "Audio", thumb(r.audio.album_cover_thumbnail)),
            R::Document(r) => (r.id, r.title, "Document", thumb(r.document.thumbnail)),
            R::Photo(r) => (r.id, r.title, "Photo", r.photo.sizes.first().map(|size| size.photo.id)),
            R::Sticker(r) => (r.id, r.sticker.emoji, "Sticker", thumb(r.sticker.thumbnail)),
            R::Video(r) => (r.id, r.title, "Video", thumb(r.video.thumbnail)),
            R::VoiceNote(r) => (r.id, r.title, "Voice message", None),
        };
        let label = if name.trim().is_empty() { fallback.to_owned() } else { name };
        InlineResult { id, label, thumbnail }
    }
}

pub async fn send_inline_result(chat_id: i64, query_id: i64, result_id: String, options: SendOptions) -> Res<()> {
    functions::send_inline_query_result_message(
        chat_id, options.topic(), options.reply_to(), options.options(), query_id, result_id, false, client(),
    ).await.map(|_| ()).map_err(err)
}

/// A poll to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPoll {
    pub question: String,
    pub options: Vec<String>,
    pub anonymous: bool,
    pub multiple: bool,
    /// Quiz: 0-based index of the right option and the note shown after answering.
    pub quiz: Option<(usize, String)>,
}

/// Most options a poll takes when TDLib's `poll_answer_count_max` is unknown.
pub const POLL_OPTIONS_MAX: usize = 10;

/// Most options a poll may have now: TDLib's `poll_answer_count_max`.
async fn poll_options_max() -> usize {
    match functions::get_option("poll_answer_count_max".into(), client()).await {
        Ok(enums::OptionValue::Integer(v)) if v.value > 1 => v.value as usize,
        _ => POLL_OPTIONS_MAX,
    }
}

/// The arguments of `:poll` and `:quiz`: `[-m] [-p] Question | A | B | …`.
/// A quiz marks the right option with a leading `*` and may end with
/// `? explanation`.
pub fn parse_poll(args: &str, quiz: bool) -> Result<NewPoll, String> {
    let mut rest = args.trim();
    let (mut multiple, mut anonymous) = (false, true);
    loop {
        let (word, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        match word {
            "-m" if !quiz => multiple = true,
            "-p" => anonymous = false,
            _ => break,
        }
        rest = tail.trim_start();
    }
    let mut parts: Vec<String> = rest.split('|').map(|p| p.trim().to_string()).collect();
    let mut explanation = String::new();
    if quiz
        && let Some(note) = parts.last().and_then(|l| l.strip_prefix('?')).map(|n| n.trim().to_string())
    {
        explanation = note;
        parts.pop();
    }
    let question = parts.remove(0);
    if question.is_empty() {
        return Err("The poll needs a question".into());
    }
    if question.chars().count() > 255 {
        return Err("The question is over 255 characters".into());
    }
    if parts.len() < 2 {
        return Err("A poll needs at least 2 options".into());
    }
    let mut right = None;
    for (i, option) in parts.iter_mut().enumerate() {
        if quiz && let Some(text) = option.strip_prefix('*') {
            if right.is_some() {
                return Err("Mark only one option with *".into());
            }
            right = Some(i);
            *option = text.trim().to_string();
        }
        if option.is_empty() {
            return Err("An option is empty".into());
        }
        if option.chars().count() > 100 {
            return Err("An option is over 100 characters".into());
        }
    }
    let quiz = match (quiz, right) {
        (true, None) => return Err("Mark the right option with *".into()),
        (true, Some(i)) => Some((i, explanation)),
        _ => None,
    };
    Ok(NewPoll { question, options: parts, anonymous, multiple, quiz })
}

pub async fn send_poll(chat_id: i64, poll: NewPoll, options: SendOptions) -> Res<()> {
    let max = poll_options_max().await;
    if poll.options.len() > max {
        return Err(format!("A poll takes at most {max} options"));
    }
    let text = |t: String| types::FormattedText { text: t, entities: Vec::new() };
    let r#type = match poll.quiz {
        Some((correct, explanation)) => enums::PollType::Quiz(types::PollTypeQuiz {
            correct_option_id: correct as i32,
            explanation: text(explanation),
        }),
        None => enums::PollType::Regular(types::PollTypeRegular { allow_multiple_answers: poll.multiple }),
    };
    let content = InputMessageContent::InputMessagePoll(types::InputMessagePoll {
        question: text(poll.question),
        options: poll.options.into_iter().map(text).collect(),
        is_anonymous: poll.anonymous,
        r#type,
    });
    send(chat_id, content, options).await
}

/// Vote for these 0-based options; none takes the vote back.
pub async fn set_poll_answer(chat_id: i64, message_id: i64, option_ids: Vec<i32>) -> Res<()> {
    functions::set_poll_answer(chat_id, message_id, option_ids, client()).await.map_err(err)
}

/// Who voted for each option of a public poll: the first ones TDLib gives
/// (up to 50 an option), option by option.
pub async fn poll_voters(chat_id: i64, message_id: i64, options: usize) -> Res<Vec<Vec<Sender>>> {
    let mut out = Vec::with_capacity(options);
    for option in 0..options {
        let enums::MessageSenders::MessageSenders(found) =
            functions::get_poll_voters(chat_id, message_id, option as i32, 0, 50, client()).await.map_err(err)?;
        out.push(found.senders.iter().map(Sender::from).collect());
    }
    Ok(out)
}

pub async fn stop_poll(chat_id: i64, message_id: i64) -> Res<()> {
    functions::stop_poll(chat_id, message_id, client()).await.map(|_| ()).map_err(err)
}

pub async fn send_sticker(chat_id: i64, file: FileRef, emoji: String, options: SendOptions) -> Res<()> {
    let sticker = InputMessageContent::InputMessageSticker(types::InputMessageSticker {
        sticker: enums::InputFile::Id(types::InputFileId { id: file.id }),
        thumbnail: None,
        width: file.width as i32,
        height: file.height as i32,
        emoji,
    });
    send(chat_id, sticker, options).await
}

/// What a file is sent as, by its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Photo,
    Video,
    /// Music: plays in the message like a voice message.
    Audio,
    Document,
}

impl FileKind {
    pub fn of(path: &std::path::Path) -> Self {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_lowercase)
            .unwrap_or_default();
        match ext.as_str() {
            "jpg" | "jpeg" | "png" | "webp" | "heic" => FileKind::Photo,
            "mp4" | "mov" | "mkv" | "webm" | "m4v" => FileKind::Video,
            "mp3" | "m4a" | "aac" | "flac" | "ogg" | "opus" | "wav" => FileKind::Audio,
            _ => FileKind::Document,
        }
    }
}

/// A local file as a photo, video, music or document, with an optional
/// caption.
fn file_content(
    path: &std::path::Path,
    caption: String,
    video: Option<crate::player::VideoInfo>,
    preview: Option<crate::player::Thumbnail>,
    audio: Option<crate::player::AudioInfo>,
) -> InputMessageContent {
    let file = enums::InputFile::Local(types::InputFileLocal {
        path: path.to_string_lossy().into_owned(),
    });
    let caption = (!caption.is_empty()).then(|| types::FormattedText {
        text: caption,
        entities: Vec::new(),
    });
    match FileKind::of(path) {
        FileKind::Photo => InputMessageContent::InputMessagePhoto(types::InputMessagePhoto {
            photo: file,
            thumbnail: None,
            added_sticker_file_ids: Vec::new(),
            width: 0,
            height: 0,
            caption,
            show_caption_above_media: false,
            self_destruct_type: None,
            has_spoiler: false,
        }),
        // TDLib sends duration and size as given; they come from the file.
        FileKind::Video => InputMessageContent::InputMessageVideo(types::InputMessageVideo {
            video: file,
            thumbnail: preview.map(|t| types::InputThumbnail {
                thumbnail: enums::InputFile::Local(types::InputFileLocal {
                    path: t.path.to_string_lossy().into_owned(),
                }),
                width: t.width,
                height: t.height,
            }),
            cover: None,
            start_timestamp: 0,
            added_sticker_file_ids: Vec::new(),
            duration: video.map_or(0, |v| v.duration),
            width: video.map_or(0, |v| v.width),
            height: video.map_or(0, |v| v.height),
            supports_streaming: true,
            caption,
            show_caption_above_media: false,
            self_destruct_type: None,
            has_spoiler: false,
        }),
        FileKind::Audio => {
            let audio = audio.unwrap_or_default();
            InputMessageContent::InputMessageAudio(types::InputMessageAudio {
                audio: file,
                album_cover_thumbnail: None,
                duration: audio.duration,
                title: audio.title,
                performer: audio.performer,
                caption,
            })
        }
        FileKind::Document => InputMessageContent::InputMessageDocument(types::InputMessageDocument {
            document: file,
            thumbnail: None,
            disable_content_type_detection: false,
            caption,
        }),
    }
}

/// Send local files; the caption goes with the first one. Two to ten
/// photos and videos, or two to ten music files, go as an album.
pub async fn send_files(chat_id: i64, paths: Vec<std::path::PathBuf>, caption: String, options: SendOptions) -> Res<()> {
    let kinds: Vec<FileKind> = paths.iter().map(|p| FileKind::of(p)).collect();
    let album = (2..=10).contains(&paths.len())
        && (kinds.iter().all(|k| matches!(k, FileKind::Photo | FileKind::Video))
            || kinds.iter().all(|k| *k == FileKind::Audio));
    // Videos: read length and size from the file and make a preview first.
    let probe_paths = paths.clone();
    let infos: Vec<_> = tokio::task::spawn_blocking(move || {
        probe_paths
            .iter()
            .map(|p| {
                let info = (FileKind::of(p) == FileKind::Video).then(|| crate::player::probe_video(p)).flatten();
                let preview = info.and_then(|info| crate::player::video_thumbnail(p, info).ok());
                let audio = (FileKind::of(p) == FileKind::Audio).then(|| crate::player::probe_audio(p)).flatten();
                (info, preview, audio)
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())?;
    let mut caption = Some(caption);
    let contents: Vec<InputMessageContent> = paths
        .iter()
        .zip(infos)
        .map(|(path, (info, preview, audio))| {
            file_content(path, caption.take().unwrap_or_default(), info, preview, audio)
        })
        .collect();
    if album {
        let enums::Messages::Messages(sent) =
            functions::send_message_album(chat_id, options.topic(), options.reply_to(), options.options_for(contents.len()), contents, client())
                .await
                .map_err(err)?;
        sending(options, chat_id, sent.messages.into_iter().flatten().map(|m| m.id));
        return Ok(());
    }
    for content in contents {
        send(chat_id, content, options).await?;
    }
    Ok(())
}

/// Most pinned messages of a chat that are loaded.
const PINS_MAX: usize = 1000;

/// The pinned messages of a chat, newest first.
pub async fn pins(chat_id: i64) -> Res<Vec<Msg>> {
    let mut pins: Vec<Msg> = Vec::new();
    let mut from = 0;
    while pins.len() < PINS_MAX {
        let filter = Some(enums::SearchMessagesFilter::Pinned);
        let found = functions::search_chat_messages(chat_id, None, String::new(), None, from, 0, 100, filter, client()).await;
        let page = match found {
            Ok(enums::FoundChatMessages::FoundChatMessages(page)) => page,
            // No search here (e.g. a secret chat): the newest one at least.
            Err(_) if pins.is_empty() => return pinned(chat_id).await.map(|m| m.into_iter().collect()),
            Err(e) => return Err(err(e)),
        };
        pins.extend(page.messages.into_iter().map(Msg::from));
        if page.next_from_message_id == 0 {
            break;
        }
        from = page.next_from_message_id;
    }
    Ok(pins)
}

/// The pinned message of a chat, if there is one.
async fn pinned(chat_id: i64) -> Res<Option<Msg>> {
    match functions::get_chat_pinned_message(chat_id, client()).await {
        Ok(enums::Message::Message(msg)) => Ok(Some(Msg::from(msg))),
        Err(e) if e.code == 404 => Ok(None),
        Err(e) => Err(err(e)),
    }
}

pub async fn edit_text(chat_id: i64, message_id: i64, text: String) -> Res<()> {
    functions::edit_message_text(chat_id, message_id, text_content(text, true), client())
        .await
        .map(|_| ())
        .map_err(err)
}

/// Emoji the user can react with to a message, most used first. Premium-only
/// and custom emoji reactions are left out.
pub async fn available_reactions(chat_id: i64, message_id: i64) -> Res<Vec<String>> {
    let enums::AvailableReactions::AvailableReactions(available) =
        functions::get_message_available_reactions(chat_id, message_id, 8, client()).await.map_err(err)?;
    let mut emoji: Vec<String> = Vec::new();
    let all = available.top_reactions.iter().chain(&available.recent_reactions).chain(&available.popular_reactions);
    for reaction in all.filter(|r| !r.needs_premium) {
        if let enums::ReactionType::Emoji(e) = &reaction.r#type
            && !emoji.contains(&e.emoji)
        {
            emoji.push(e.emoji.clone());
        }
    }
    Ok(emoji)
}

pub async fn add_reaction(chat_id: i64, message_id: i64, emoji: String) -> Res<()> {
    let kind = enums::ReactionType::Emoji(types::ReactionTypeEmoji { emoji });
    functions::add_message_reaction(chat_id, message_id, kind, false, true, client())
        .await
        .map_err(err)
}

pub async fn remove_reaction(chat_id: i64, message_id: i64, kind: ReactionKind) -> Res<()> {
    let Some(kind) = kind.to_tg() else {
        return Err("Paid reactions can't be taken back".into());
    };
    functions::remove_message_reaction(chat_id, message_id, kind, client())
        .await
        .map_err(err)
}

#[derive(Debug, Clone)]
pub enum LinkTarget {
    Chat(i64, Option<i64>),
    Bot { chat_id: i64, user_id: i64, parameter: String, autostart: bool },
    /// A Mini App; `ask` before it opens: it learns who you are.
    App { source: apps::AppSource, title: String, bot: String, ask: bool },
    /// An invoice, by name.
    Invoice(String),
}

/// Where a Telegram link opened in chat `from` points: a chat, a message,
/// a bot to start, a Mini App or an invoice.
pub async fn resolve_link(url: String, from: i64) -> Res<LinkTarget> {
    if let Some(target) = apps::link(&url, from).await? {
        return Ok(target);
    }
    if let Ok(enums::MessageLinkInfo::MessageLinkInfo(info)) = functions::get_message_link_info(url.clone(), client()).await
        && info.chat_id != 0
    {
        return Ok(LinkTarget::Chat(info.chat_id, info.message.map(|m| m.id)));
    }
    // Not a message link: t.me/username opens the chat.
    let parsed = url::Url::parse(&url).map_err(|e| e.to_string())?;
    let username = parsed
        .path_segments()
        .and_then(|mut s| s.next())
        .filter(|u| !u.is_empty() && !u.starts_with('+') && !["c", "joinchat", "addstickers", "share"].contains(u))
        .ok_or_else(|| format!("can't open {url} here"))?;
    let enums::Chat::Chat(chat) = functions::search_public_chat(username.to_owned(), client()).await.map_err(err)?;
    Ok(LinkTarget::Chat(chat.id, None))
}

/// Load a chat TDLib may not know yet (the origin of a forward); fails
/// when it can't be opened, e.g. a private channel you are not in.
pub async fn load_chat(chat_id: i64) -> Res<i64> {
    functions::get_chat(chat_id, client()).await.map(|_| chat_id).map_err(err)
}

/// The admin who wrote a channel post, signed or not: their user id. Only
/// the channel's admins are told.
pub async fn post_author(chat_id: i64, message_id: i64) -> Res<i64> {
    let enums::User::User(user) = functions::get_message_author(chat_id, message_id, client()).await.map_err(err)?;
    Ok(user.id)
}

pub async fn message_sender(chat_id: i64, msg_id: i64) -> Res<Sender> {
    let enums::Message::Message(message) = functions::get_message(chat_id, msg_id, client()).await.map_err(err)?;
    Ok(Sender::from(&message.sender_id))
}

/// The private chat with a user, created if needed.
pub async fn private_chat(user_id: i64) -> Res<i64> {
    let enums::Chat::Chat(chat) = functions::create_private_chat(user_id, false, client()).await.map_err(err)?;
    Ok(chat.id)
}

/// Forward `ids`; a non-empty `comment` goes first as a message of its own,
/// like Telegram's "add a comment".
pub async fn forward(to_chat: i64, from_chat: i64, ids: Vec<i64>, comment: String, options: SendOptions) -> Res<()> {
    if !comment.is_empty() {
        send_text(to_chat, comment, options).await?;
    }
    let paid = options.options_for(ids.len());
    let enums::Messages::Messages(sent) =
        functions::forward_messages(to_chat, None, from_chat, ids, paid, false, false, client())
            .await
            .map_err(err)?;
    sending(options, to_chat, sent.messages.into_iter().flatten().map(|m| m.id));
    Ok(())
}

pub async fn send_voice(chat_id: i64, recording: Recording, options: SendOptions) -> Res<()> {
    use base64::Engine;
    let content = InputMessageContent::InputMessageVoiceNote(types::InputMessageVoiceNote {
        voice_note: enums::InputFile::Local(types::InputFileLocal {
            path: recording.path.to_string_lossy().into_owned(),
        }),
        duration: recording.duration,
        // TDLib's JSON interface takes `bytes` as base64.
        waveform: base64::engine::general_purpose::STANDARD.encode(&recording.waveform),
        caption: None,
        self_destruct_type: None,
    });
    send(chat_id, content, options).await
}

/// Gracefully close TDLib so its database is flushed, but never hang on exit.
pub async fn close() {
    let _ = tokio::time::timeout(Duration::from_secs(3), functions::close(client())).await;
}

/// A chat list: the main one, the archive or a user folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListKey {
    Main,
    Archive,
    Folder(i32),
}

impl ListKey {
    pub fn from_tg(list: &ChatList) -> Self {
        match list {
            ChatList::Main => ListKey::Main,
            ChatList::Archive => ListKey::Archive,
            ChatList::Folder(f) => ListKey::Folder(f.chat_folder_id),
        }
    }

    fn to_tg(self) -> ChatList {
        match self {
            ListKey::Main => ChatList::Main,
            ListKey::Archive => ChatList::Archive,
            ListKey::Folder(id) => ChatList::Folder(types::ChatListFolder { chat_folder_id: id }),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Folder {
    pub key: ListKey,
    pub name: String,
    pub icon: &'static str,
}

/// Folders in the order Telegram shows them, with the archive last.
pub fn folders(update: types::UpdateChatFolders) -> Vec<Folder> {
    let mut folders: Vec<Folder> = update
        .chat_folders
        .into_iter()
        .map(|f| Folder {
            key: ListKey::Folder(f.id),
            name: f.name.text.text,
            icon: folder_icon(&f.icon.name),
        })
        .collect();
    let main = Folder {
        key: ListKey::Main,
        name: "All chats".into(),
        icon: "💬",
    };
    let at = usize::try_from(update.main_chat_list_position).unwrap_or(0).min(folders.len());
    folders.insert(at, main);
    folders.push(Folder {
        key: ListKey::Archive,
        name: "Archive".into(),
        icon: "🗄",
    });
    folders
}

fn folder_icon(name: &str) -> &'static str {
    match name {
        "All" => "💬",
        "Unread" => "🔵",
        "Unmuted" => "🔔",
        "Bots" => "🤖",
        "Channels" => "📢",
        "Groups" => "👥",
        "Private" => "👤",
        "Cat" => "🐱",
        "Crown" => "👑",
        "Favorite" => "⭐",
        "Flower" => "🌹",
        "Game" => "🎮",
        "Home" => "🏠",
        "Love" => "❤",
        "Mask" => "🎭",
        "Party" => "🎉",
        "Sport" => "⚽",
        "Study" => "🎓",
        "Trade" => "📈",
        "Travel" | "Airplane" => "✈",
        "Work" => "💼",
        "Book" => "📖",
        "Light" => "💡",
        "Like" => "👍",
        "Money" => "💰",
        "Note" => "📝",
        "Palette" => "🎨",
        _ => "📁",
    }
}

/// What kind of chat it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatKind {
    /// One-to-one chat (or secret chat) with this user.
    Private(i64),
    Group,
    Channel,
}

impl ChatKind {
    pub fn of(kind: &enums::ChatType) -> Self {
        match kind {
            enums::ChatType::Private(p) => ChatKind::Private(p.user_id),
            enums::ChatType::Secret(s) => ChatKind::Private(s.user_id),
            enums::ChatType::BasicGroup(_) => ChatKind::Group,
            enums::ChatType::Supergroup(s) if s.is_channel => ChatKind::Channel,
            enums::ChatType::Supergroup(_) => ChatKind::Group,
        }
    }

    /// The supergroup (or channel) behind a chat of this type.
    pub fn supergroup(kind: &enums::ChatType) -> Option<i64> {
        match kind {
            enums::ChatType::Supergroup(s) => Some(s.supergroup_id),
            _ => None,
        }
    }

    /// The notification settings scope chats of this kind default to.
    pub fn scope(self) -> Scope {
        match self {
            ChatKind::Private(_) => Scope::Private,
            ChatKind::Group => Scope::Group,
            ChatKind::Channel => Scope::Channel,
        }
    }
}

/// Where you stand in a supergroup or channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Membership {
    /// May post: the owner, or an admin allowed to.
    Poster,
    Member,
    /// Not (or no longer) in it.
    Left,
}

impl Membership {
    pub fn of(status: &enums::ChatMemberStatus) -> Self {
        use enums::ChatMemberStatus as S;
        match status {
            S::Creator(_) => Membership::Poster,
            S::Administrator(a) if a.rights.can_post_messages => Membership::Poster,
            S::Left | S::Banned(_) => Membership::Left,
            _ => Membership::Member,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    Private,
    Group,
    Channel,
}

impl Scope {
    pub fn of(scope: &enums::NotificationSettingsScope) -> Self {
        match scope {
            enums::NotificationSettingsScope::PrivateChats => Scope::Private,
            enums::NotificationSettingsScope::GroupChats => Scope::Group,
            enums::NotificationSettingsScope::ChannelChats => Scope::Channel,
        }
    }
}

/// When a user was last online.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Online,
    /// Unix time.
    Offline(i32),
    Recently,
    LastWeek,
    LastMonth,
    Unknown,
}

impl Presence {
    pub fn of(status: &enums::UserStatus) -> Self {
        match status {
            enums::UserStatus::Online(_) => Presence::Online,
            enums::UserStatus::Offline(o) => Presence::Offline(o.was_online),
            enums::UserStatus::Recently(_) => Presence::Recently,
            enums::UserStatus::LastWeek(_) => Presence::LastWeek,
            enums::UserStatus::LastMonth(_) => Presence::LastMonth,
            enums::UserStatus::Empty => Presence::Unknown,
        }
    }
}

/// What someone is doing in a chat, as in "typing"; `None` when it ends.
pub fn action_label(action: &enums::ChatAction) -> Option<&'static str> {
    use enums::ChatAction as A;
    Some(match action {
        A::Typing => "typing",
        A::RecordingVoiceNote => "recording a voice message",
        A::RecordingVideoNote => "recording a video message",
        A::RecordingVideo => "recording a video",
        A::UploadingVoiceNote(_) => "sending a voice message",
        A::UploadingVideoNote(_) => "sending a video message",
        A::UploadingVideo(_) => "sending a video",
        A::UploadingPhoto(_) => "sending a photo",
        A::UploadingDocument(_) => "sending a file",
        A::ChoosingSticker => "choosing a sticker",
        A::ChoosingLocation => "choosing a location",
        A::ChoosingContact => "choosing a contact",
        A::StartPlayingGame => "playing a game",
        A::WatchingAnimations(_) | A::Cancel => return None,
    })
}

#[derive(Debug, Clone)]
pub struct User {
    pub name: String,
    pub first_name: String,
    pub last_name: String,
    pub username: Option<String>,
    pub phone: String,
    pub bot: bool,
    /// A bot with a Mini App of its own.
    pub main_app: bool,
    pub premium: bool,
    emoji_status: Option<(i64, i32)>,
    pub presence: Presence,
    pub deleted: bool,
    /// File id of the small profile photo.
    pub avatar: Option<i32>,
}

impl From<&types::User> for User {
    fn from(user: &types::User) -> Self {
        let emoji_status = user.emoji_status.as_ref().map(|status| {
            let id = match &status.r#type {
                enums::EmojiStatusType::CustomEmoji(emoji) => emoji.custom_emoji_id,
                enums::EmojiStatusType::UpgradedGift(gift) => gift.model_custom_emoji_id,
            };
            (id, status.expiration_date)
        });
        User {
            name: format!("{} {}", user.first_name, user.last_name).trim().to_owned(),
            first_name: user.first_name.clone(),
            last_name: user.last_name.clone(),
            username: primary_username(user.usernames.as_ref()),
            phone: user.phone_number.clone(),
            premium: user.is_premium,
            bot: matches!(user.r#type, enums::UserType::Bot(_)),
            main_app: matches!(&user.r#type, enums::UserType::Bot(bot) if bot.has_main_web_app),
            emoji_status,
            presence: Presence::of(&user.status),
            deleted: matches!(user.r#type, enums::UserType::Deleted),
            avatar: user.profile_photo.as_ref().map(|p| p.small.id),
        }
    }
}

impl User {
    pub fn status_emoji(&self) -> Option<i64> {
        let (id, expires) = self.emoji_status?;
        (expires == 0 || i64::from(expires) > chrono::Utc::now().timestamp()).then_some(id)
    }
}

pub fn primary_username(usernames: Option<&types::Usernames>) -> Option<String> {
    usernames?.active_usernames.first().cloned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Sender {
    User(i64),
    Chat(i64),
}

impl From<&MessageSender> for Sender {
    fn from(sender: &MessageSender) -> Self {
        match sender {
            MessageSender::User(u) => Sender::User(u.user_id),
            MessageSender::Chat(c) => Sender::Chat(c.chat_id),
        }
    }
}

/// A remote file with the pixel size it will have once downloaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRef {
    pub id: i32,
    pub width: u32,
    pub height: u32,
    /// Bytes, exact or expected; 0 when unknown.
    #[serde(default)]
    pub size: i64,
}

impl FileRef {
    fn new(file: &types::File, width: i32, height: i32) -> Self {
        FileRef {
            id: file.id,
            width: width.max(1) as u32,
            height: height.max(1) as u32,
            size: if file.size > 0 { file.size } else { file.expected_size },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StickerKind {
    /// Static WebP image.
    Webp,
    /// Lottie animation (gzipped JSON).
    Tgs,
    /// VP9 video with alpha channel.
    Webm,
}

/// Media the UI can render inline.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Media {
    Photo {
        /// Size used in the message list.
        preview: FileRef,
        /// Largest size, for the full-screen viewer.
        full: FileRef,
    },
    Sticker {
        file: FileRef,
        kind: StickerKind,
        emoji: String,
    },
    /// What Telegram calls a GIF: usually a silent looping MP4.
    Animation {
        file: FileRef,
        /// Still preview image, for the list of all GIFs.
        #[serde(default)]
        thumb: Option<i32>,
    },
    /// A video, or a round video message when `round`.
    Video {
        /// The video file; its size is the natural size of the video.
        video: FileRef,
        /// Still preview image, if Telegram has one in a decodable format.
        thumb: Option<i32>,
        /// Tiny blurred preview embedded in the message.
        #[serde(skip)]
        mini: Option<Handle>,
        duration: i32,
        round: bool,
        /// Round video messages: watched to the end (by the recipient, for
        /// outgoing ones). Always true for other videos.
        #[serde(default = "yes")]
        listened: bool,
    },
    Voice {
        file: i32,
        duration: i32,
        /// Bar heights, 0..=31.
        waveform: Vec<u8>,
        /// Played to the end (by the recipient, for outgoing ones).
        #[serde(default = "yes")]
        listened: bool,
    },
    /// A music file: plays like a voice message.
    Audio {
        file: i32,
        /// Bytes, exact or expected; 0 when unknown.
        size: i64,
        /// Seconds; 0 when unknown (audio sent as a file).
        duration: i32,
        title: String,
        performer: String,
    },
    /// Any other file: its name and size shown, downloaded only on Enter.
    Document {
        file: i32,
        /// Bytes, exact or expected; 0 when unknown.
        size: i64,
        name: String,
    },
    /// A photo or video sold for Stars and not bought yet: a blurred preview.
    Locked {
        width: u32,
        height: u32,
        /// Seconds; 0 for a photo.
        duration: i32,
        #[serde(skip)]
        mini: Option<Handle>,
        /// Price of the whole message.
        stars: i64,
    },
}

impl Media {
    /// The image file shown in the message list, if any.
    pub fn inline_file(&self) -> Option<i32> {
        match self {
            Media::Photo { preview, .. } => Some(preview.id),
            Media::Sticker { file, .. } | Media::Animation { file, .. } => Some(file.id),
            Media::Video { thumb, .. } => *thumb,
            Media::Voice { .. } | Media::Audio { .. } | Media::Document { .. } | Media::Locked { .. } => None,
        }
    }

    /// A voice or round video message nobody has played yet.
    pub fn unlistened(&self) -> bool {
        matches!(self, Media::Voice { listened: false, .. } | Media::Video { listened: false, .. })
    }

    pub fn set_listened(&mut self) {
        if let Media::Voice { listened, .. } | Media::Video { listened, .. } = self {
            *listened = true;
        }
    }

    /// Every file the media consists of, with its size (0 when unknown).
    pub fn files(&self) -> Vec<(i32, i64)> {
        match self {
            Media::Photo { preview, full } => vec![(preview.id, preview.size), (full.id, full.size)],
            Media::Sticker { file, .. } => vec![(file.id, file.size)],
            Media::Animation { file, thumb } => {
                let mut files = vec![(file.id, file.size)];
                files.extend(thumb.map(|t| (t, 0)));
                files
            }
            Media::Video { video, thumb, .. } => {
                let mut files = vec![(video.id, video.size)];
                files.extend(thumb.map(|t| (t, 0)));
                files
            }
            Media::Voice { file, .. } => vec![(*file, 0)],
            Media::Audio { file, size, .. } | Media::Document { file, size, .. } => vec![(*file, *size)],
            Media::Locked { .. } => Vec::new(),
        }
    }

    /// Replace file ids, e.g. with the archive's local copies.
    pub fn remap_files(&mut self, mut f: impl FnMut(i32) -> i32) {
        match self {
            Media::Photo { preview, full } => {
                let same = preview.id == full.id;
                preview.id = f(preview.id);
                full.id = if same { preview.id } else { f(full.id) };
            }
            Media::Sticker { file, .. } => file.id = f(file.id),
            Media::Animation { file, thumb } => {
                file.id = f(file.id);
                *thumb = thumb.map(&mut f);
            }
            Media::Video { video, thumb, .. } => {
                video.id = f(video.id);
                *thumb = thumb.map(&mut f);
            }
            Media::Voice { file, .. } | Media::Audio { file, .. } | Media::Document { file, .. } => *file = f(*file),
            Media::Locked { .. } => {}
        }
    }

    /// Natural pixel size, for layout. Voice messages, music and files have none.
    pub fn dims(&self) -> Option<(u32, u32)> {
        let file = match self {
            Media::Photo { preview, .. } => preview,
            Media::Sticker { file, .. } | Media::Animation { file, .. } => file,
            Media::Video { video, .. } => video,
            Media::Locked { width, height, .. } => return Some((*width, *height)),
            Media::Voice { .. } | Media::Audio { .. } | Media::Document { .. } => return None,
        };
        Some((file.width, file.height))
    }

    /// Voice messages and music: played in place by Enter.
    pub fn audible(&self) -> Option<i32> {
        match self {
            Media::Voice { file, .. } | Media::Audio { file, .. } => Some(*file),
            _ => None,
        }
    }

    /// "Performer — Title", or whichever of them there is.
    pub fn track_name(&self) -> Option<String> {
        let Media::Audio { title, performer, .. } = self else {
            return None;
        };
        Some(match (performer.is_empty(), title.is_empty()) {
            (false, false) => format!("{performer} — {title}"),
            (true, false) => title.clone(),
            (false, true) => performer.clone(),
            (true, true) => "Unknown track".into(),
        })
    }

    /// Photos and videos open in the full-screen viewer.
    pub fn viewable(&self) -> bool {
        matches!(self, Media::Photo { .. } | Media::Video { .. })
    }

    fn label(&self) -> String {
        match self {
            Media::Photo { .. } => "🖼 Photo".into(),
            Media::Animation { .. } => "GIF".into(),
            Media::Sticker { emoji, .. } => format!("{emoji} Sticker"),
            Media::Video { round: false, .. } => "📹 Video".into(),
            Media::Video { round: true, .. } => "📹 Video message".into(),
            Media::Voice { duration, .. } => format!("🎤 Voice message {}", fmt_duration(*duration)),
            Media::Audio { .. } => format!("🎵 {}", self.track_name().unwrap_or_default()),
            Media::Document { name, .. } => format!("📄 {name}"),
            Media::Locked { stars, .. } => format!("🔒 Paid media ({})", stars::fmt_stars(*stars)),
        }
    }
}

/// "340 KB", "1.2 MB": bytes for people.
pub fn fmt_size(bytes: i64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut size = bytes as f64 / 1000.0;
    let mut unit = 0;
    while size >= 1000.0 && unit < UNITS.len() - 1 {
        size /= 1000.0;
        unit += 1;
    }
    if size < 10.0 && unit > 0 {
        format!("{size:.1} {}", UNITS[unit])
    } else {
        format!("{size:.0} {}", UNITS[unit])
    }
}

/// A number with its thousands apart: 1234567 → "1_234_567".
pub fn fmt_count(n: impl std::fmt::Display) -> String {
    let text = n.to_string();
    let (sign, digits) = text.strip_prefix('-').map_or(("", text.as_str()), |d| ("-", d));
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return text;
    }
    let mut out = String::from(sign);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('_');
        }
        out.push(c);
    }
    out
}

/// A time in a message's text that Telegram makes a link to that moment
/// of the voice, music or video it replies to (or carries): byte range
/// in the text and the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timecode {
    pub start: usize,
    pub end: usize,
    pub secs: u32,
}

/// The times in `text` like Telegram finds them: `m:ss` or `h:mm:ss`,
/// standing alone (not inside a word, a longer number or a date).
pub fn timecodes(text: &str) -> Vec<Timecode> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let mut end = i;
        while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b':') {
            end += 1;
        }
        let run = end;
        while end > i && bytes[end - 1] == b':' {
            end -= 1;
        }
        let glued = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || matches!(c, '.' | ',' | '/' | '_' | ':'));
        let before = text[..i].chars().next_back();
        // "1:23.5", "12:30-13:00": a dot or a dash right after is fine
        // when no digit follows it.
        let mut after = text[end..].chars();
        let next = after.next();
        let glued_after = next.is_some_and(char::is_alphanumeric)
            || (matches!(next, Some('.' | ',' | '/' | '_')) && after.next().is_some_and(|c| c.is_ascii_digit()));
        if !glued(before) && !glued_after
            && let Some(secs) = parse_timecode(&text[i..end])
        {
            found.push(Timecode { start: i, end, secs });
        }
        i = run;
    }
    found
}

fn parse_timecode(s: &str) -> Option<u32> {
    let parts: Vec<&str> = s.split(':').collect();
    let num = |p: &str, max_len: usize| (!p.is_empty() && p.len() <= max_len).then(|| p.parse::<u32>().ok()).flatten();
    let two = |p: &str| num(p, 2).filter(|&n| p.len() == 2 && n < 60);
    match parts.as_slice() {
        [m, s] => Some(num(m, 2)? * 60 + two(s)?),
        [h, m, s] => Some(num(h, 2)? * 3600 + two(m)? * 60 + two(s)?),
        _ => None,
    }
}

pub fn fmt_duration(secs: i32) -> String {
    let secs = secs.max(0);
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

/// The parts of a TDLib message the UI cares about.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Msg {
    pub id: i64,
    pub chat_id: i64,
    pub sender: Sender,
    pub outgoing: bool,
    pub date: i32,
    pub edited: bool,
    /// Text, or the caption of rendered media.
    pub text: String,
    /// Several items when messages of an album are merged into one.
    pub media: Vec<Media>,
    /// Non-zero for messages that belong to an album.
    pub album: i64,
    /// Ids of all messages merged into this one (album parts), including `id`.
    pub members: Vec<i64>,
    /// Message in the same chat this one replies to.
    pub reply_to: Option<i64>,
    /// Not yet delivered to the server.
    pub sending: bool,
    /// Scheduled for later; not part of the chat history.
    pub scheduled: bool,
    /// Deleted, but kept from the local archive.
    pub deleted: bool,
    /// Media files already downloaded when the message arrived: (id, path).
    #[serde(skip)]
    pub local_files: Vec<(i32, String)>,
    #[serde(default)]
    pub reactions: Vec<Reaction>,
    #[serde(default)]
    pub forward: Option<Forward>,
    #[serde(default)]
    pub links: Vec<Link>,
    /// Bold, italic, spoilers… in `text`.
    #[serde(default)]
    pub styles: Vec<Styled>,
    /// The photo or video is hidden under a spoiler until shown.
    #[serde(default)]
    pub spoiler: bool,
    /// What the first link in the text points to.
    #[serde(default)]
    pub preview: Option<Preview>,
    /// Channel posts open for comments: how many there are.
    #[serde(default)]
    pub comments: Option<i32>,
    /// The comment thread this message is in (`Thread::root`); 0: none.
    #[serde(default)]
    pub thread: i64,
    /// The poll or quiz the message carries.
    #[serde(default)]
    pub poll: Option<Poll>,
    /// Who wrote a post sent as the channel (or an anonymous admin's title),
    /// when Telegram signs it; often empty.
    #[serde(default)]
    pub signature: String,
    /// Live actions on this message. Archived messages have no active buttons.
    #[serde(skip)]
    pub bot_buttons: BotButtons,
    /// Every text it had, oldest first, while its history is shown (`gh`).
    #[serde(skip)]
    pub versions: Vec<Version>,
}

/// A poll as shown: the options, who voted for them, and what kind it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Poll {
    pub id: i64,
    pub question: String,
    pub options: Vec<PollOption>,
    pub total_voters: i32,
    pub anonymous: bool,
    pub closed: bool,
    /// Unix time it closes by itself; 0: never.
    pub close_date: i32,
    pub kind: PollKind,
    /// The last few who voted, in a public poll.
    #[serde(default)]
    pub recent_voters: Vec<Sender>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollOption {
    pub text: String,
    pub voters: i32,
    pub percent: i32,
    pub chosen: bool,
    /// The vote is on its way to the server.
    pub pending: bool,
    /// Who voted for it, once asked for (`:voters`): names, the first 50 at most.
    #[serde(skip)]
    pub who: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PollKind {
    Regular { multiple: bool },
    /// 0-based index of the right option; the note shown once answered.
    Quiz { correct: i32, explanation: String },
}

impl Poll {
    /// Voted on already (a vote still on its way counts).
    pub fn voted(&self) -> bool {
        self.options.iter().any(|o| o.chosen || o.pending)
    }

    /// Votes can be given: not closed, and for a quiz not answered yet.
    pub fn open(&self) -> bool {
        !self.closed && !(matches!(self.kind, PollKind::Quiz { .. }) && self.voted())
    }

    /// Several options can be chosen.
    pub fn multiple(&self) -> bool {
        matches!(self.kind, PollKind::Regular { multiple: true })
    }

    /// Results are shown instead of a list to choose from.
    pub fn show_results(&self) -> bool {
        self.closed || self.voted()
    }
}

/// The poll of a message.
pub fn poll(content: &MessageContent) -> Option<Poll> {
    let MessageContent::MessagePoll(p) = content else {
        return None;
    };
    let p = &p.poll;
    Some(Poll {
        id: p.id,
        question: p.question.text.clone(),
        options: p
            .options
            .iter()
            .map(|o| PollOption {
                text: o.text.text.clone(),
                voters: o.voter_count,
                percent: o.vote_percentage,
                chosen: o.is_chosen,
                pending: o.is_being_chosen,
                who: None,
            })
            .collect(),
        total_voters: p.total_voter_count,
        anonymous: p.is_anonymous,
        closed: p.is_closed,
        close_date: p.close_date,
        kind: match &p.r#type {
            enums::PollType::Regular(r) => PollKind::Regular { multiple: r.allow_multiple_answers },
            enums::PollType::Quiz(q) => PollKind::Quiz { correct: q.correct_option_id, explanation: q.explanation.text.clone() },
        },
        recent_voters: p.recent_voter_ids.iter().map(Sender::from).collect(),
    })
}

/// A text a message had, from the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// When it was written: sent, or the edit seen.
    pub at: i64,
    pub text: String,
}

/// A link preview: the page's site, title, description and picture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preview {
    pub url: String,
    pub site: String,
    pub title: String,
    pub description: String,
    pub photo: Option<FileRef>,
}

/// How a byte range of `Msg::text` is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Styled {
    pub start: usize,
    pub end: usize,
    pub style: Style,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Style {
    Bold,
    Italic,
    Underline,
    Strike,
    /// Inline code and code blocks.
    Code,
    /// Hidden until shown.
    Spoiler,
    BotCommand,
}

/// A link in a message's text: the byte range of `Msg::text` it covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub start: usize,
    pub end: usize,
    pub url: String,
}

/// Byte offset in `text` of an offset in UTF-16 code units (TDLib's).
fn byte_offset(text: &str, units: i32) -> usize {
    let mut seen = 0;
    for (i, c) in text.char_indices() {
        if seen >= units {
            return i;
        }
        seen += c.len_utf16() as i32;
    }
    text.len()
}

/// Links of formatted text: URLs, links behind words, e-mail addresses
/// and @mentions (as t.me links).
pub fn links(text: &types::FormattedText) -> Vec<Link> {
    use enums::TextEntityType as T;
    let mut links: Vec<Link> = text
        .entities
        .iter()
        .filter_map(|e| {
            let start = byte_offset(&text.text, e.offset);
            let end = byte_offset(&text.text, e.offset + e.length);
            let shown = text.text.get(start..end).filter(|s| !s.is_empty())?;
            let url = match &e.r#type {
                T::Url if shown.contains("://") => shown.to_owned(),
                T::Url => format!("https://{shown}"),
                T::TextUrl(t) => t.url.clone(),
                T::EmailAddress => format!("mailto:{shown}"),
                T::Mention => format!("https://t.me/{}", shown.trim_start_matches('@')),
                // Not a URL: opening it shows the chat's messages with it.
                T::Hashtag => shown.to_owned(),
                _ => return None,
            };
            Some(Link { start, end, url })
        })
        .collect();
    links.sort_by_key(|l| l.start);
    links
}

pub fn styles(text: &types::FormattedText) -> Vec<Styled> {
    use enums::TextEntityType as T;
    text.entities
        .iter()
        .filter_map(|e| {
            let style = match &e.r#type {
                T::Bold => Style::Bold,
                // Quotes have no frame here; slanted, they still stand out.
                T::Italic | T::BlockQuote | T::ExpandableBlockQuote => Style::Italic,
                T::Underline => Style::Underline,
                T::Strikethrough => Style::Strike,
                T::Code | T::Pre | T::PreCode(_) => Style::Code,
                T::Spoiler => Style::Spoiler,
                T::BotCommand => Style::BotCommand,
                _ => return None,
            };
            let start = byte_offset(&text.text, e.offset);
            let end = byte_offset(&text.text, e.offset + e.length);
            (start < end).then_some(Styled { start, end, style })
        })
        .collect()
}

/// The formatted text a message shows as its text, if it is shown as is
/// (no "[photo] " label), so that entity offsets fit it.
fn shown_formatted<'a>(content: &'a MessageContent, shown: &str) -> Option<&'a types::FormattedText> {
    let formatted = match content {
        MessageContent::MessageText(t) => &t.text,
        MessageContent::MessagePhoto(p) => &p.caption,
        MessageContent::MessageAnimation(a) => &a.caption,
        MessageContent::MessageVideo(v) => &v.caption,
        MessageContent::MessageVoiceNote(v) => &v.caption,
        MessageContent::MessageAudio(a) => &a.caption,
        MessageContent::MessageDocument(d) => &d.caption,
        MessageContent::MessagePaidMedia(p) => &p.caption,
        _ => return None,
    };
    (formatted.text == shown).then_some(formatted)
}

/// The links of the text a message shows.
pub fn content_links(content: &MessageContent, shown: &str) -> Vec<Link> {
    shown_formatted(content, shown).map(links).unwrap_or_default()
}

/// The styles of the text a message shows.
pub fn content_styles(content: &MessageContent, shown: &str) -> Vec<Styled> {
    shown_formatted(content, shown).map(styles).unwrap_or_default()
}

/// Preview pictures are small: the smallest size at least this large.
const PREVIEW_PHOTO_SIDE: i32 = 160;

pub fn link_preview(content: &MessageContent) -> Option<Preview> {
    use enums::LinkPreviewType as T;
    let MessageContent::MessageText(t) = content else {
        return None;
    };
    let p = t.link_preview.as_ref()?;
    let photo = match &p.r#type {
        T::Photo(t) => Some(&t.photo),
        T::Article(t) => t.photo.as_ref(),
        T::Video(t) => t.cover.as_ref(),
        _ => None,
    };
    let photo = photo.and_then(|photo| {
        let mut sizes: Vec<&types::PhotoSize> = photo.sizes.iter().collect();
        sizes.sort_by_key(|s| s.width.max(s.height));
        let size = sizes.iter().find(|s| s.width.max(s.height) >= PREVIEW_PHOTO_SIDE).or(sizes.last())?;
        Some(FileRef::new(&size.photo, size.width, size.height))
    });
    let preview = Preview {
        url: p.url.clone(),
        site: p.site_name.clone(),
        title: p.title.clone(),
        description: p.description.text.clone(),
        photo,
    };
    (!preview.site.is_empty() || !preview.title.is_empty() || !preview.description.is_empty() || preview.photo.is_some())
        .then_some(preview)
}

/// A photo, video or GIF sent under a spoiler.
pub fn media_spoiler(content: &MessageContent) -> bool {
    match content {
        MessageContent::MessagePhoto(p) => p.has_spoiler,
        MessageContent::MessageVideo(v) => v.has_spoiler,
        MessageContent::MessageAnimation(a) => a.has_spoiler,
        _ => false,
    }
}


/// Where a forwarded message comes from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forward {
    /// The original author; `None` when they hide their account.
    pub sender: Option<Sender>,
    /// Their name when hidden, or a channel post's signature.
    pub name: String,
    /// The original message (chat, message), when Telegram says where it is:
    /// channel posts, and messages saved to Saved Messages.
    pub source: Option<(i64, i64)>,
}

fn forward_origin(info: Option<&types::MessageForwardInfo>) -> Option<Forward> {
    let info = info?;
    let saved = info.source.as_ref().map(|s| (s.chat_id, s.message_id)).filter(|&(chat, msg)| chat != 0 && msg != 0);
    Some(match &info.origin {
        enums::MessageOrigin::User(u) => Forward { sender: Some(Sender::User(u.sender_user_id)), name: String::new(), source: saved },
        enums::MessageOrigin::HiddenUser(h) => Forward { sender: None, name: h.sender_name.clone(), source: saved },
        enums::MessageOrigin::Chat(c) => Forward {
            sender: Some(Sender::Chat(c.sender_chat_id)),
            name: c.author_signature.clone(),
            source: saved,
        },
        enums::MessageOrigin::Channel(c) => Forward {
            sender: Some(Sender::Chat(c.chat_id)),
            name: c.author_signature.clone(),
            source: Some((c.chat_id, c.message_id)),
        },
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReactionKind {
    Emoji(String),
    /// Custom emoji: its sticker once loaded, a generic sparkle until then.
    Custom(i64),
    /// Telegram Stars.
    Paid,
}

impl ReactionKind {
    fn of(kind: &enums::ReactionType) -> Self {
        match kind {
            enums::ReactionType::Emoji(e) => ReactionKind::Emoji(e.emoji.clone()),
            enums::ReactionType::CustomEmoji(c) => ReactionKind::Custom(c.custom_emoji_id),
            enums::ReactionType::Paid => ReactionKind::Paid,
        }
    }

    fn to_tg(&self) -> Option<enums::ReactionType> {
        match self {
            ReactionKind::Emoji(emoji) => Some(enums::ReactionType::Emoji(types::ReactionTypeEmoji { emoji: emoji.clone() })),
            ReactionKind::Custom(id) => Some(enums::ReactionType::CustomEmoji(types::ReactionTypeCustomEmoji {
                custom_emoji_id: *id,
            })),
            ReactionKind::Paid => None,
        }
    }

    pub fn label(&self) -> &str {
        match self {
            ReactionKind::Emoji(emoji) => emoji,
            ReactionKind::Custom(_) => "✨",
            ReactionKind::Paid => "⭐",
        }
    }
}

fn sticker_media(s: &types::Sticker) -> Media {
    let kind = match s.format {
        StickerFormat::Webp => StickerKind::Webp,
        StickerFormat::Tgs => StickerKind::Tgs,
        StickerFormat::Webm => StickerKind::Webm,
    };
    Media::Sticker {
        file: FileRef::new(&s.sticker, s.width, s.height),
        kind,
        emoji: s.emoji.clone(),
    }
}

pub async fn matching_stickers(chat_id: i64, emoji: String, limit: i32) -> Res<Vec<Media>> {
    let enums::Stickers::Stickers(found) =
        functions::get_stickers(enums::StickerType::Regular, emoji, limit, chat_id, client())
            .await
            .map_err(err)?;
    Ok(found.stickers.iter().map(sticker_media).collect())
}

pub async fn public_stickers(emoji: String, limit: i32) -> Res<Vec<Media>> {
    let enums::Stickers::Stickers(found) = functions::search_stickers(
        enums::StickerType::Regular,
        emoji,
        String::new(),
        Vec::new(),
        0,
        limit,
        client(),
    )
    .await
    .map_err(err)?;
    Ok(found.stickers.iter().map(sticker_media).collect())
}

/// The stickers behind custom emoji, by emoji id (a `Media::Sticker` each).
pub async fn custom_emoji(ids: Vec<i64>) -> Res<Vec<(i64, Media)>> {
    let enums::Stickers::Stickers(found) = functions::get_custom_emoji_stickers(ids, client()).await.map_err(err)?;
    Ok(found
        .stickers
        .iter()
        .filter_map(|s| match &s.full_type {
            enums::StickerFullType::CustomEmoji(c) => Some((c.custom_emoji_id, sticker_media(s))),
            _ => None,
        })
        .collect())
}

/// One reaction under a message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reaction {
    pub kind: ReactionKind,
    pub count: i32,
    /// Put by the user.
    pub chosen: bool,
}

/// Comments under a channel post; `None` when it can't have any.
pub fn comments(info: Option<&types::MessageInteractionInfo>) -> Option<i32> {
    info?.reply_info.as_ref().map(|r| r.reply_count)
}

pub fn reactions(info: Option<&types::MessageInteractionInfo>) -> Vec<Reaction> {
    let Some(reactions) = info.and_then(|i| i.reactions.as_ref()) else {
        return Vec::new();
    };
    reactions
        .reactions
        .iter()
        .map(|r| Reaction {
            kind: ReactionKind::of(&r.r#type),
            count: r.total_count,
            chosen: r.is_chosen,
        })
        .collect()
}

fn message_thread(topic: Option<&enums::MessageTopic>) -> i64 {
    match topic {
        Some(enums::MessageTopic::Thread(t)) => t.message_thread_id,
        _ => 0,
    }
}

impl From<types::Message> for Msg {
    fn from(m: types::Message) -> Self {
        let text = message_text(&m.content, m.is_outgoing);
        let local_files = content_files(&m.content)
            .into_iter()
            .filter(|f| f.local.is_downloading_completed && !f.local.path.is_empty())
            .map(|f| (f.id, f.local.path.clone()))
            .collect();
        let reply_to = match &m.reply_to {
            Some(enums::MessageReplyTo::Message(r)) if r.chat_id == m.chat_id => Some(r.message_id),
            _ => None,
        };
        Msg {
            id: m.id,
            chat_id: m.chat_id,
            sender: Sender::from(&m.sender_id),
            outgoing: m.is_outgoing,
            date: m.date,
            edited: m.edit_date != 0,
            media: media(&m.content),
            album: m.media_album_id,
            members: vec![m.id],
            reply_to,
            sending: matches!(m.sending_state, Some(enums::MessageSendingState::Pending(_))),
            scheduled: m.scheduling_state.is_some(),
            deleted: false,
            local_files,
            reactions: reactions(m.interaction_info.as_ref()),
            forward: forward_origin(m.forward_info.as_ref()),
            links: content_links(&m.content, &text),
            styles: content_styles(&m.content, &text),
            spoiler: media_spoiler(&m.content),
            preview: link_preview(&m.content),
            comments: comments(m.interaction_info.as_ref()),
            thread: message_thread(m.topic_id.as_ref()),
            bot_buttons: stars::invoice_buttons(&m.content, inline_buttons(m.reply_markup.as_ref())),
            text,
            versions: Vec::new(),
            poll: poll(&m.content),
            signature: m.author_signature,
        }
    }
}

impl From<Record> for Msg {
    /// A deleted message, as remembered by the archive.
    fn from(r: Record) -> Self {
        // Newer records keep the whole message; media points at the
        // archive's copies of the files.
        if let Some(mut msg) = r.data.as_deref().and_then(|d| serde_json::from_str::<Msg>(d).ok()) {
            let saved: HashMap<i32, &str> = r.files.iter().map(|(id, path)| (*id, path.as_str())).collect();
            for media in &mut msg.media {
                if let Media::Video { video, .. } = media
                    && let Some(path) = saved.get(&video.id)
                    && let Ok(metadata) = std::fs::metadata(path)
                    && let Ok(size) = i64::try_from(metadata.len())
                {
                    video.size = size;
                }
                media.remap_files(|id| match saved.get(&id) {
                    Some(path) => local_file_id(path),
                    None => missing_file_id(),
                });
            }
            msg.deleted = true;
            msg.sending = false;
            return msg;
        }
        Msg {
            id: r.id,
            chat_id: r.chat_id,
            sender: r.sender,
            outgoing: r.outgoing,
            date: r.date,
            edited: false,
            text: r.text,
            media: Vec::new(),
            album: 0,
            members: vec![r.id],
            reply_to: None,
            sending: false,
            scheduled: false,
            deleted: true,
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
}

impl Msg {
    /// Shown among the comments of thread `root`: answering the post itself
    /// is what a comment is, so it is not quoted.
    pub fn in_thread(mut self, root: i64) -> Self {
        if root != 0 && self.reply_to == Some(root) {
            self.reply_to = None;
        }
        self
    }

    /// The text with its spoilers blanked out, for previews.
    pub fn masked_text(&self) -> String {
        let mut text = self.text.clone();
        let mut spoilers: Vec<&Styled> = self.styles.iter().filter(|s| s.style == Style::Spoiler).collect();
        // From the end, so earlier offsets stay valid.
        spoilers.sort_by_key(|s| std::cmp::Reverse(s.start));
        for s in spoilers {
            if let Some(hidden) = text.get(s.start..s.end) {
                let blank: String = hidden.chars().map(|c| if c == '\n' { c } else { '▒' }).collect();
                text.replace_range(s.start..s.end, &blank);
            }
        }
        text
    }

    /// One-line description for chat previews.
    pub fn summary(&self) -> String {
        self.describe(self.masked_text())
    }

    /// Like `summary`, spoilers included: for the archive and exports.
    pub fn full_summary(&self) -> String {
        self.describe(self.text.clone())
    }

    fn describe(&self, text: String) -> String {
        let Some(first) = self.media.first() else {
            return text;
        };
        let label = if self.media.len() > 1 {
            format!("🖼 Album ({})", self.media.len())
        } else {
            first.label()
        };
        if text.is_empty() {
            label
        } else {
            format!("{label}, {text}")
        }
    }

    pub fn contains(&self, id: i64) -> bool {
        self.id == id || self.members.contains(&id)
    }

    /// Merge another part of the same album into this message.
    pub fn absorb(&mut self, other: Msg) {
        self.members.extend(other.members);
        self.media.extend(other.media);
        self.edited |= other.edited;
        // The other part's text is appended after a newline, its links too.
        let shift = if self.text.is_empty() { 0 } else { self.text.len() + 1 };
        self.links.extend(other.links.into_iter().map(|l| Link { start: l.start + shift, end: l.end + shift, ..l }));
        self.styles.extend(other.styles.into_iter().map(|s| Styled { start: s.start + shift, end: s.end + shift, ..s }));
        self.spoiler |= other.spoiler;
        // Reactions to an album are put on one of its parts, comments too.
        if self.reactions.is_empty() {
            self.reactions = other.reactions;
        }
        self.comments = self.comments.max(other.comments);
        if self.text.is_empty() {
            self.text = other.text;
        } else if !other.text.is_empty() {
            self.text = format!("{}\n{}", self.text, other.text);
        }
    }
}

/// Smallest photo size at least this large is shown inline.
const PREVIEW_MIN_SIDE: i32 = 640;

/// `Msg::text`: the caption of rendered media, otherwise the text.
pub fn message_text(content: &MessageContent, outgoing: bool) -> String {
    if !media(content).is_empty() {
        caption(content)
    } else {
        content_text(content, outgoing)
    }
}

/// Its text can be edited, so a new one is an edit (a dice's value or a
/// call's end change otherwise).
pub fn editable(content: &MessageContent) -> bool {
    matches!(content, MessageContent::MessageText(_))
        || (!matches!(content, MessageContent::MessageInvoice(_)) && !media(content).is_empty())
}

fn caption(content: &MessageContent) -> String {
    match content {
        MessageContent::MessagePhoto(p) => p.caption.text.clone(),
        MessageContent::MessageAnimation(a) => a.caption.text.clone(),
        MessageContent::MessageVideo(v) => v.caption.text.clone(),
        MessageContent::MessageVoiceNote(v) => v.caption.text.clone(),
        MessageContent::MessageAudio(a) => a.caption.text.clone(),
        MessageContent::MessageDocument(d) => d.caption.text.clone(),
        MessageContent::MessagePaidMedia(p) => p.caption.text.clone(),
        MessageContent::MessageInvoice(i) => stars::invoice_text(i),
        _ => String::new(),
    }
}

fn decode_base64(data: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(data).ok()
}

fn minithumbnail(mini: Option<&types::Minithumbnail>) -> Option<Handle> {
    Some(Handle::from_bytes(decode_base64(&mini?.data)?))
}

/// Only still image thumbnails; animated ones (MPEG4, GIF) are skipped.
fn still_thumbnail(thumb: Option<&types::Thumbnail>) -> Option<i32> {
    let thumb = thumb?;
    matches!(
        thumb.format,
        ThumbnailFormat::Jpeg | ThumbnailFormat::Png | ThumbnailFormat::Webp
    )
    .then_some(thumb.file.id)
}

/// Unpack Telegram's little-endian 5-bit waveform.
fn unpack_waveform(data: &str) -> Vec<u8> {
    let Some(bytes) = decode_base64(data) else {
        return Vec::new();
    };
    (0..bytes.len() * 8 / 5)
        .map(|i| {
            let bit = i * 5;
            let lo = u16::from(bytes[bit / 8]);
            let hi = u16::from(bytes.get(bit / 8 + 1).copied().unwrap_or(0));
            (((hi << 8 | lo) >> (bit % 8)) & 0x1f) as u8
        })
        .collect()
}

fn photo_media(photo: &types::Photo) -> Option<Media> {
    let mut sizes: Vec<&types::PhotoSize> = photo.sizes.iter().collect();
    sizes.sort_by_key(|s| s.width.max(s.height));
    let full = *sizes.last()?;
    let preview = sizes
        .iter()
        .find(|s| s.width.max(s.height) >= PREVIEW_MIN_SIDE)
        .unwrap_or(&full);
    Some(Media::Photo {
        preview: FileRef::new(&preview.photo, preview.width, preview.height),
        full: FileRef::new(&full.photo, full.width, full.height),
    })
}

fn video_media(v: &types::Video) -> Media {
    Media::Video {
        video: FileRef::new(&v.video, v.width, v.height),
        thumb: still_thumbnail(v.thumbnail.as_ref()),
        mini: minithumbnail(v.minithumbnail.as_ref()),
        duration: v.duration,
        round: false,
        listened: true,
    }
}

/// What a message carries besides text: one item, or several sold for Stars.
pub fn media(content: &MessageContent) -> Vec<Media> {
    match content {
        MessageContent::MessagePaidMedia(paid) => stars::paid_media(paid),
        _ => single_media(content).into_iter().collect(),
    }
}

fn single_media(content: &MessageContent) -> Option<Media> {
    match content {
        MessageContent::MessagePhoto(p) => photo_media(&p.photo),
        MessageContent::MessageInvoice(i) => i.product_info.photo.as_ref().and_then(photo_media),
        MessageContent::MessageSticker(s) => Some(sticker_media(&s.sticker)),
        MessageContent::MessageAnimation(a) => {
            let a = &a.animation;
            Some(Media::Animation {
                file: FileRef::new(&a.animation, a.width, a.height),
                thumb: still_thumbnail(a.thumbnail.as_ref()),
            })
        }
        MessageContent::MessageVideo(v) => Some(video_media(&v.video)),
        MessageContent::MessageVideoNote(note) => {
            let v = &note.video_note;
            Some(Media::Video {
                video: FileRef::new(&v.video, v.length, v.length),
                thumb: still_thumbnail(v.thumbnail.as_ref()),
                mini: minithumbnail(v.minithumbnail.as_ref()),
                duration: v.duration,
                round: true,
                listened: note.is_viewed,
            })
        }
        MessageContent::MessageVoiceNote(note) => {
            let v = &note.voice_note;
            Some(Media::Voice {
                file: v.voice.id,
                duration: v.duration,
                waveform: unpack_waveform(&v.waveform),
                listened: note.is_listened,
            })
        }
        MessageContent::MessageAudio(a) => {
            let audio = &a.audio;
            Some(Media::Audio {
                file: audio.audio.id,
                size: audio.audio.size.max(audio.audio.expected_size),
                duration: audio.duration,
                title: if audio.title.is_empty() { audio.file_name.clone() } else { audio.title.clone() },
                performer: audio.performer.clone(),
            })
        }
        // Music sent as a plain file (FLAC, WAV, …).
        MessageContent::MessageDocument(d) if d.document.mime_type.starts_with("audio/") => {
            let doc = &d.document;
            Some(Media::Audio {
                file: doc.document.id,
                size: doc.document.size.max(doc.document.expected_size),
                duration: 0,
                title: doc.file_name.clone(),
                performer: String::new(),
            })
        }
        MessageContent::MessageDocument(d) => {
            let doc = &d.document;
            Some(Media::Document {
                file: doc.document.id,
                size: doc.document.size.max(doc.document.expected_size),
                name: if doc.file_name.is_empty() { "file".into() } else { doc.file_name.clone() },
            })
        }
        _ => None,
    }
}

fn photo_files(photo: &types::Photo) -> Vec<&types::File> {
    photo.sizes.iter().map(|s| &s.photo).collect()
}

fn video_files(video: &types::Video) -> Vec<&types::File> {
    std::iter::once(&video.video).chain(video.thumbnail.as_ref().map(|t| &t.file)).collect()
}

/// Every file attached to a message (all photo sizes, thumbnails, …).
fn content_files(content: &MessageContent) -> Vec<&types::File> {
    match content {
        MessageContent::MessagePhoto(p) => photo_files(&p.photo),
        MessageContent::MessageInvoice(i) => i.product_info.photo.as_ref().map(photo_files).unwrap_or_default(),
        MessageContent::MessagePaidMedia(paid) => stars::paid_files(paid),
        MessageContent::MessageSticker(s) => vec![&s.sticker.sticker],
        MessageContent::MessageAnimation(a) => {
            let a = &a.animation;
            std::iter::once(&a.animation).chain(a.thumbnail.as_ref().map(|t| &t.file)).collect()
        }
        MessageContent::MessageVideo(v) => video_files(&v.video),
        MessageContent::MessageVideoNote(v) => {
            let mut files = vec![&v.video_note.video];
            files.extend(v.video_note.thumbnail.as_ref().map(|t| &t.file));
            files
        }
        MessageContent::MessageVoiceNote(v) => vec![&v.voice_note.voice],
        MessageContent::MessageDocument(d) => vec![&d.document.document],
        MessageContent::MessageAudio(a) => vec![&a.audio.audio],
        _ => Vec::new(),
    }
}

fn call_text(call: &types::MessageCall, outgoing: bool) -> String {
    use enums::CallDiscardReason as Reason;
    let icon = if call.is_video { "📹" } else { "📞" };
    let kind = if call.is_video { "video call" } else { "call" };
    let direction = if outgoing { "Outgoing" } else { "Incoming" };
    match call.discard_reason {
        Reason::Missed if outgoing => format!("{icon} Cancelled {kind}"),
        Reason::Missed => format!("{icon} Missed {kind}"),
        Reason::Declined => format!("{icon} Declined {kind}"),
        _ if call.duration > 0 => format!("{icon} {direction} {kind} ({})", fmt_duration(call.duration)),
        _ => format!("{icon} {direction} {kind}"),
    }
}

/// "MessageGiftedPremium" → "gifted premium": better than nothing for
/// service messages without their own text.
fn variant_name(content: &MessageContent) -> String {
    let debug = format!("{content:?}");
    let name = debug.split(['(', ' ', '{']).next().unwrap_or_default();
    let name = name.strip_prefix("Message").unwrap_or(name);
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push(' ');
        }
        out.extend(c.to_lowercase());
    }
    out
}

pub fn content_text(content: &MessageContent, outgoing: bool) -> String {
    let with_caption = |label: &str, caption: &types::FormattedText| {
        if caption.text.is_empty() {
            format!("[{label}]")
        } else {
            format!("[{label}] {}", caption.text)
        }
    };
    match content {
        MessageContent::MessageText(t) => t.text.text.clone(),
        MessageContent::MessagePhoto(p) => with_caption("photo", &p.caption),
        MessageContent::MessageVideo(v) => with_caption("video", &v.caption),
        MessageContent::MessageAnimation(a) => with_caption("gif", &a.caption),
        MessageContent::MessageDocument(d) => with_caption("file", &d.caption),
        MessageContent::MessageAudio(a) => with_caption("audio", &a.caption),
        MessageContent::MessageSticker(s) => format!("[sticker {}]", s.sticker.emoji),
        MessageContent::MessageVoiceNote(_) => "[voice message]".into(),
        MessageContent::MessageVideoNote(_) => "[video message]".into(),
        MessageContent::MessageLocation(_) => "[location]".into(),
        MessageContent::MessageContact(c) => {
            let name = format!("{} {}", c.contact.first_name, c.contact.last_name);
            format!("👤 {} {}", name.trim(), c.contact.phone_number)
        }
        MessageContent::MessagePoll(p) => format!("📊 Poll: {}", p.poll.question.text),
        MessageContent::MessageCall(call) => call_text(call, outgoing),
        MessageContent::MessageGroupCall(call) => {
            let kind = if call.is_video { "group video call" } else { "group call" };
            match () {
                _ if call.is_active => format!("📞 Ongoing {kind}"),
                _ if call.was_missed => format!("📞 Missed {kind}"),
                _ if call.duration > 0 => format!("📞 {} ({})", capitalize(kind), fmt_duration(call.duration)),
                _ => format!("📞 {}", capitalize(kind)),
            }
        }
        MessageContent::MessageVideoChatStarted(_) => "🎙 Video chat started".into(),
        MessageContent::MessageVideoChatScheduled(_) => "🎙 Video chat scheduled".into(),
        MessageContent::MessageVideoChatEnded(v) => format!("🎙 Video chat ended ({})", fmt_duration(v.duration)),
        MessageContent::MessageInviteVideoChatParticipants(_) => "🎙 Invited to the video chat".into(),
        MessageContent::MessageVenue(v) => format!("📍 {}", v.venue.title),
        MessageContent::MessageAnimatedEmoji(e) => e.emoji.clone(),
        MessageContent::MessageDice(d) => format!("{} {}", d.emoji, d.value),
        MessageContent::MessageStory(_) => "[story]".into(),
        MessageContent::MessageChatChangeTitle(t) => format!("changed the title to «{}»", t.title),
        MessageContent::MessageChatChangePhoto(_) => "changed the chat photo".into(),
        MessageContent::MessageChatDeletePhoto => "removed the chat photo".into(),
        MessageContent::MessageChatAddMembers(_) => "added members".into(),
        MessageContent::MessageChatJoinByLink => "joined by link".into(),
        MessageContent::MessageChatJoinByRequest => "joined the chat".into(),
        MessageContent::MessageChatDeleteMember(_) => "removed a member".into(),
        MessageContent::MessageBasicGroupChatCreate(_) | MessageContent::MessageSupergroupChatCreate(_) => {
            "created the group".into()
        }
        MessageContent::MessagePinMessage(_) => "📌 pinned a message".into(),
        MessageContent::MessageScreenshotTaken => "took a screenshot".into(),
        MessageContent::MessageContactRegistered => "joined Telegram".into(),
        MessageContent::MessageExpiredPhoto => "[photo has expired]".into(),
        MessageContent::MessageExpiredVideo => "[video has expired]".into(),
        MessageContent::MessageExpiredVideoNote => "[video message has expired]".into(),
        MessageContent::MessageExpiredVoiceNote => "[voice message has expired]".into(),
        MessageContent::MessageGift(_) => "🎁 Gift".into(),
        MessageContent::MessagePaidMedia(p) => with_caption("paid media", &p.caption),
        MessageContent::MessageInvoice(i) => stars::invoice_text(i),
        MessageContent::MessagePaymentSuccessful(p) => {
            format!("💳 Paid {}", stars::fmt_price(&p.currency, p.total_amount))
        }
        MessageContent::MessagePaymentRefunded(p) => {
            format!("💳 Refunded {}", stars::fmt_price(&p.currency, p.total_amount))
        }
        MessageContent::MessagePaidMessagesRefunded(p) => {
            format!("⭐ Refunded {} for messages", stars::fmt_stars(p.star_count))
        }
        MessageContent::MessagePaidMessagePriceChanged(p) if p.paid_message_star_count == 0 => {
            "⭐ Messages are free now".into()
        }
        MessageContent::MessagePaidMessagePriceChanged(p) => {
            format!("⭐ A message costs {} now", stars::fmt_stars(p.paid_message_star_count))
        }
        MessageContent::MessageWebAppDataSent(d) => format!("Data from «{}» sent to the bot", d.button_text),
        MessageContent::MessageBotWriteAccessAllowed(_) => "allowed the bot to write".into(),
        MessageContent::MessageUnsupported => "[not supported by TDLib yet]".into(),
        other => format!("[{}]", variant_name(other)),
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn yes() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_timecodes_like_telegram() {
        let secs = |t: &str| timecodes(t).iter().map(|c| c.secs).collect::<Vec<_>>();
        assert_eq!(secs("тут 1:23 и 0:05, потом 1:02:03."), vec![83, 5, 3723]);
        assert_eq!(secs("в 10:30 встречаемся"), vec![630]);
        let t = "see 12:07!";
        let c = timecodes(t)[0];
        assert_eq!(&t[c.start..c.end], "12:07");
        // Not times: seconds past 59, one digit of seconds, glued to words,
        // dates, longer runs, ratios.
        assert!(secs("1:75 1:5 a1:23 1:23b 12.03.2024 1:2:3:4 1:23:45:67 3/1:20 1:20.5").is_empty());
        assert_eq!(secs("12:30-13:00"), vec![750, 780]);
        assert_eq!(secs("до 5:00."), vec![300]);
    }

    #[test]
    fn sizes_for_people() {
        assert_eq!(fmt_size(512), "512 B");
        assert_eq!(fmt_size(340_000), "340 KB");
        assert_eq!(fmt_size(1_234_567), "1.2 MB");
        assert_eq!(fmt_size(25_000_000), "25 MB");
        assert_eq!(fmt_size(2_100_000_000), "2.1 GB");
    }

    #[test]
    fn drafts_from_telegram() {
        assert_eq!(Draft::of(None), Draft::default());
        let draft = types::DraftMessage {
            reply_to: SendOptions { reply_to: Some(42), ..SendOptions::default() }.reply_to(),
            date: 1,
            input_message_text: text_content("half a thought".into(), true),
            effect_id: 0,
            suggested_post_info: None,
        };
        assert_eq!(Draft::of(Some(&draft)), Draft { text: "half a thought".into(), reply_to: Some(42) });
    }

    #[test]
    fn silent_sends_until_sent() {
        let silent = SendOptions { silent: true, ..SendOptions::default() };
        let at = SendOptions { silent: true, at: Some(1), ..SendOptions::default() };
        sending(silent, -5, [1, 2]);
        sending(SendOptions::default(), -5, [3]);
        sending(at, -5, [4]);
        assert!(sent_silently(-5, 2));
        assert!(!sent_silently(-5, 2), "asked once");
        assert!(sent_silently(-5, 1));
        assert!(!sent_silently(-5, 3));
        assert!(!sent_silently(-5, 4), "scheduled ones aren't followed");
        assert!(!sent_silently(-6, 1));
    }

    fn call(reason: enums::CallDiscardReason, duration: i32, is_video: bool) -> types::MessageCall {
        types::MessageCall { is_video, discard_reason: reason, duration }
    }

    #[test]
    fn calls_are_described() {
        use enums::CallDiscardReason as R;
        assert_eq!(call_text(&call(R::HungUp, 83, false), true), "📞 Outgoing call (1:23)");
        assert_eq!(call_text(&call(R::HungUp, 5, true), false), "📹 Incoming video call (0:05)");
        assert_eq!(call_text(&call(R::Missed, 0, false), false), "📞 Missed call");
        assert_eq!(call_text(&call(R::Missed, 0, false), true), "📞 Cancelled call");
        assert_eq!(call_text(&call(R::Declined, 0, false), false), "📞 Declined call");
        let content = MessageContent::MessageCall(call(R::Disconnected, 0, false));
        assert_eq!(content_text(&content, false), "📞 Incoming call");
    }

    #[test]
    fn unknown_service_messages_get_a_readable_name() {
        assert_eq!(content_text(&MessageContent::MessageScreenshotTaken, false), "took a screenshot");
        let other = MessageContent::MessageChatSetMessageAutoDeleteTime(Default::default());
        assert_eq!(content_text(&other, false), "[chat set message auto delete time]");
    }

    #[test]
    fn counts_group_thousands() {
        assert_eq!(fmt_count(7), "7");
        assert_eq!(fmt_count(999), "999");
        assert_eq!(fmt_count(1000), "1_000");
        assert_eq!(fmt_count(100000), "100_000");
        assert_eq!(fmt_count(1234567usize), "1_234_567");
        assert_eq!(fmt_count(-12345), "-12_345");
    }

    #[test]
    fn music_tracks() {
        let track = |title: &str, performer: &str| Media::Audio {
            file: 3,
            size: 9,
            duration: 200,
            title: title.into(),
            performer: performer.into(),
        };
        assert_eq!(track("Song", "Band").track_name().unwrap(), "Band — Song");
        assert_eq!(track("song.flac", "").track_name().unwrap(), "song.flac");
        assert_eq!(track("", "").track_name().unwrap(), "Unknown track");
        assert_eq!(track("Song", "Band").audible(), Some(3));
        assert_eq!(track("Song", "Band").files(), vec![(3, 9)]);
        assert_eq!(track("Song", "Band").dims(), None);
        assert_eq!(FileKind::of(std::path::Path::new("a/Song.FLAC")), FileKind::Audio);
    }

    #[test]
    fn media_files_can_be_remapped() {
        let mut photo = Media::Photo {
            preview: FileRef { id: 5, width: 1, height: 1, size: 10 },
            full: FileRef { id: 5, width: 1, height: 1, size: 10 },
        };
        assert_eq!(photo.files(), vec![(5, 10), (5, 10)]);
        let mut calls = 0;
        photo.remap_files(|id| {
            calls += 1;
            -id
        });
        assert_eq!(calls, 1, "a shared file is remapped once");
        assert_eq!(photo.files(), vec![(-5, 10), (-5, 10)]);
        assert!(local_file_id("/a") < 0);
        assert_eq!(local_file_id("/a"), local_file_id("/a"));
    }

    #[test]
    fn listened_state() {
        let mut voice = Media::Voice { file: 1, duration: 2, waveform: Vec::new(), listened: false };
        assert!(voice.unlistened());
        voice.set_listened();
        assert!(!voice.unlistened());
        // Archived before the field existed: no unlistened dot.
        let old: Media = serde_json::from_str(r#"{"Voice":{"file":1,"duration":2,"waveform":[]}}"#).unwrap();
        assert!(!old.unlistened());
        let photo = Media::Photo {
            preview: FileRef { id: 1, width: 1, height: 1, size: 0 },
            full: FileRef { id: 1, width: 1, height: 1, size: 0 },
        };
        assert!(!photo.unlistened());
    }

    #[test]
    fn links_in_text() {
        let entity = |offset, length, r#type| types::TextEntity { offset, length, r#type };
        // 😁 is two UTF-16 units and four bytes.
        let text = types::FormattedText {
            text: "😁 see example.com, @durov or this".into(),
            entities: vec![
                entity(30, 4, enums::TextEntityType::TextUrl(types::TextEntityTypeTextUrl { url: "https://a.b/c".into() })),
                entity(7, 11, enums::TextEntityType::Url),
                entity(20, 6, enums::TextEntityType::Mention),
                entity(0, 2, enums::TextEntityType::Bold),
            ],
        };
        let found = links(&text);
        let found: Vec<(&str, &str)> = found.iter().map(|l| (&text.text[l.start..l.end], l.url.as_str())).collect();
        assert_eq!(
            found,
            [
                ("example.com", "https://example.com"),
                ("@durov", "https://t.me/durov"),
                ("this", "https://a.b/c"),
            ]
        );
    }

    #[test]
    fn code_and_bot_command_ranges_use_utf16_offsets() {
        let code = "  printf(🙂)\n  :";
        let text = types::FormattedText {
            text: format!("🙂 /start\n{code}"),
            entities: vec![
                types::TextEntity { offset: 3, length: 6, r#type: enums::TextEntityType::BotCommand },
                types::TextEntity {
                    offset: 10,
                    length: code.encode_utf16().count() as i32,
                    r#type: enums::TextEntityType::PreCode(types::TextEntityTypePreCode { language: "sh".into() }),
                },
            ],
        };
        let styled: Vec<_> = styles(&text).into_iter()
            .map(|s| (s.style, &text.text[s.start..s.end]))
            .collect();
        assert_eq!(styled, [(Style::BotCommand, "/start"), (Style::Code, code)]);
        assert!(links(&text).is_empty());
    }

    #[test]
    fn bot_keyboards_preserve_rows_and_callback_payloads() {
        let markup: enums::ReplyMarkup = serde_json::from_str(r#"{
            "@type": "replyMarkupInlineKeyboard",
            "rows": [
                [{"text":"Choose","icon_custom_emoji_id":"0","style":{"@type":"buttonStyleDefault"},"type":{"@type":"inlineKeyboardButtonTypeCallback","data":"AAH/"}}],
                [{"text":"Copy","icon_custom_emoji_id":"0","style":{"@type":"buttonStyleDefault"},"type":{"@type":"inlineKeyboardButtonTypeCopyText","text":"  exact  "}}]
            ]
        }"#).unwrap();
        let rows = inline_buttons(Some(&markup));
        assert_eq!(rows.len(), 2);
        assert!(matches!(&rows[0][0].action, BotAction::Callback(data) if data == "AAH/"));
        assert!(matches!(&rows[1][0].action, BotAction::Copy(text) if text == "  exact  "));
        assert!(reply_keyboard(Some(&markup), 0).is_none());
    }

    #[test]
    fn styles_and_spoilers() {
        let entity = |offset, length, r#type| types::TextEntity { offset, length, r#type };
        let text = types::FormattedText {
            text: "жирный и тайна".into(),
            entities: vec![
                entity(0, 6, enums::TextEntityType::Bold),
                entity(9, 5, enums::TextEntityType::Spoiler),
                entity(0, 14, enums::TextEntityType::Url),
            ],
        };
        let found = styles(&text);
        let found: Vec<(&str, Style)> = found.iter().map(|s| (&text.text[s.start..s.end], s.style)).collect();
        assert_eq!(found, [("жирный", Style::Bold), ("тайна", Style::Spoiler)]);

        let mut msg = Msg::from(Record {
            chat_id: 1,
            id: 1,
            sender: Sender::User(1),
            outgoing: false,
            date: 0,
            text: text.text.clone(),
            deleted_at: None,
            data: None,
            files: Vec::new(),
            edited_text: None,
        });
        msg.styles = styles(&text);
        assert_eq!(msg.masked_text(), "жирный и ▒▒▒▒▒");
        assert_eq!(msg.summary(), "жирный и ▒▒▒▒▒");
    }

    #[test]
    fn hashtags() {
        let text = types::FormattedText {
            text: "идея #вимграм на завтра".into(),
            entities: vec![types::TextEntity { offset: 5, length: 8, r#type: enums::TextEntityType::Hashtag }],
        };
        let found = links(&text);
        assert_eq!(found.len(), 1);
        assert_eq!(&text.text[found[0].start..found[0].end], "#вимграм");
        assert_eq!(found[0].url, "#вимграм");

        assert!(has_hashtag("идея #Вимграм!", "#вимграм"));
        assert!(has_hashtag("#todo", "#TODO"));
        assert!(has_hashtag("a #todo_x and #todo", "#todo"));
        assert!(!has_hashtag("#todolist", "#todo"));
        assert!(!has_hashtag("#todo_x", "#todo"));
        assert!(!has_hashtag("todo", "#todo"));
    }
}

#[cfg(test)]
mod media_trouble_tests {
    use super::*;

    #[test]
    fn a_delayed_download_names_the_server_its_error_and_the_wait() {
        let line = "[ 2][t 4][1795777606.170713186][NetQueryDelayer.cpp:111][#1][!NetQueryDelayer]\tDelay: [Query:[id:1638401][tl:0xbe5335be]] [timeout:8][total_timeout:15] because of [Error : -503 : Timeout] from Session:2:download#0::Connect::TCP::[149.154.167.151:443] to MEDIA DcId{2} from [192.168.1.10:36268]";
        let t = parse_media_trouble(line).unwrap();
        assert_eq!((t.dc.as_str(), t.error.as_str(), t.retry), ("2", "-503 Timeout", Some(Duration::from_secs(8))));
    }

    #[test]
    fn a_given_up_download_has_no_retry() {
        let line = "[ 2][t 4][1795777644.443366050][NetQueryDelayer.cpp:102][#1][!NetQueryDelayer]\tFailed: [Query:[id:1966081][tl:0xbe5335be]] [timeout:32][total_timeout:63] because of [Error : -503 : Timeout] from Session:2:download#1::Connect::TCP::[149.154.167.151:443] to MEDIA DcId{2} from [192.168.1.10:56028]";
        assert_eq!(parse_media_trouble(line).unwrap().retry, None);
    }

    #[test]
    fn other_log_lines_are_not_media_trouble() {
        let session = "[ 2][t 3][1795777594.286834955][Session.cpp:982][#1][!Session:2:download#1]\tReceive MTProto error -503 : Timeout in session 1176622658365228";
        let main = "[ 2][t 4][1][NetQueryDelayer.cpp:111][#1][!NetQueryDelayer]\tDelay: [Query:[id:1][tl:0x1]] [timeout:2][total_timeout:3] because of [Error : -503 : Timeout] from Session:2:main::Connect to DcId{2}";
        assert!(parse_media_trouble(session).is_none());
        assert!(parse_media_trouble(main).is_none());
    }
}

#[cfg(test)]
mod poll_tests {
    use super::*;

    fn text(t: &str) -> types::FormattedText {
        types::FormattedText { text: t.into(), entities: Vec::new() }
    }

    fn content(quiz: bool) -> MessageContent {
        let option = |t: &str, chosen| types::PollOption {
            text: text(t),
            voter_count: 1,
            vote_percentage: 50,
            is_chosen: chosen,
            is_being_chosen: false,
        };
        MessageContent::MessagePoll(types::MessagePoll {
            poll: types::Poll {
                id: 7,
                question: text("Tea?"),
                options: vec![option("Yes", true), option("No", false)],
                total_voter_count: 2,
                recent_voter_ids: Vec::new(),
                is_anonymous: true,
                r#type: if quiz {
                    enums::PollType::Quiz(types::PollTypeQuiz { correct_option_id: 1, explanation: text("Because") })
                } else {
                    enums::PollType::Regular(types::PollTypeRegular { allow_multiple_answers: false })
                },
                open_period: 0,
                close_date: 0,
                is_closed: false,
            },
        })
    }

    #[test]
    fn a_poll_is_read_and_its_votes_are_not_edits() {
        let poll = poll(&content(true)).unwrap();
        assert_eq!((poll.id, poll.question.as_str(), poll.total_voters), (7, "Tea?", 2));
        assert!(poll.options[0].chosen && !poll.options[1].chosen);
        assert_eq!(poll.kind, PollKind::Quiz { correct: 1, explanation: "Because".into() });
        // The sidebar text is as before, and a vote does not count as an edit.
        assert_eq!(message_text(&content(false), false), "📊 Poll: Tea?");
        assert!(!editable(&content(false)));
    }

    #[test]
    fn a_quiz_can_be_answered_once_and_a_closed_poll_not_at_all() {
        let mut quiz = poll(&content(true)).unwrap();
        assert!(quiz.voted() && !quiz.open());
        quiz.options[0].chosen = false;
        assert!(quiz.open());
        let mut regular = poll(&content(false)).unwrap();
        assert!(regular.open() && regular.show_results());
        regular.closed = true;
        assert!(!regular.open());
    }

    #[test]
    fn messages_saved_before_polls_still_load() {
        let msg = Msg::from(Record {
            chat_id: 1,
            id: 2,
            sender: Sender::User(3),
            outgoing: false,
            date: 0,
            text: "x".into(),
            deleted_at: None,
            data: None,
            files: Vec::new(),
            edited_text: None,
        });
        let mut json: serde_json::Value = serde_json::to_value(&msg).unwrap();
        json.as_object_mut().unwrap().remove("poll");
        let old: Msg = serde_json::from_value(json).unwrap();
        assert!(old.poll.is_none());
    }

    #[test]
    fn a_poll_command_is_parsed() {
        let p = parse_poll("-m -p Lunch? | Pizza | Sushi | Soup", false).unwrap();
        assert_eq!(p.question, "Lunch?");
        assert_eq!(p.options, ["Pizza", "Sushi", "Soup"]);
        assert!(p.multiple && !p.anonymous && p.quiz.is_none());
        let plain = parse_poll("Q | a | b", false).unwrap();
        assert!(plain.anonymous && !plain.multiple);
        assert!(parse_poll("Q | only", false).is_err());
        assert!(parse_poll(" | a | b", false).is_err());
        assert!(parse_poll("Q | a | ", false).is_err());
        let many = format!("Q | {}", (0..11).map(|i| i.to_string()).collect::<Vec<_>>().join(" | "));
        // How many options fit is the server's to say; `send_poll` asks it.
        assert_eq!(parse_poll(&many, false).unwrap().options.len(), 11);
        assert!(parse_poll(&format!("Q | {} | b", "x".repeat(101)), false).is_err());
    }

    #[test]
    fn a_quiz_command_marks_the_right_answer_and_may_explain() {
        let q = parse_poll("2+2? | 3 | *4 | 5 | ? Count again", true).unwrap();
        assert_eq!(q.options, ["3", "4", "5"]);
        assert_eq!(q.quiz, Some((1, "Count again".into())));
        assert_eq!(parse_poll("Q | *a | b", true).unwrap().quiz, Some((0, String::new())));
        assert!(parse_poll("Q | a | b", true).is_err());
        assert!(parse_poll("Q | *a | *b", true).is_err());
        // A star in a plain poll is just text.
        assert_eq!(parse_poll("Q | *a | b", false).unwrap().options[0], "*a");
    }
}
