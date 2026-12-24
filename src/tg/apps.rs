//! Mini Apps: the address a page is opened at, and what a page asks of
//! Telegram.

use super::*;
use crate::webapp::{self, Colors};

/// Where a Mini App is launched from; each has its own way to an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppSource {
    /// A button of a message, or the bot's menu button.
    Button { chat_id: i64, bot_id: i64, url: String, thread: i64 },
    /// A button of the keyboard under the compose box: the page may answer
    /// with a message (`send_app_data`), known to the bot by the label.
    Keyboard { bot_id: i64, url: String, label: String },
    /// The bot's main app.
    Main { chat_id: i64, bot_id: i64, parameter: String },
    /// `t.me/bot/name`.
    Link { chat_id: i64, bot_id: i64, name: String, parameter: String },
}

impl AppSource {
    pub fn bot_id(&self) -> i64 {
        match self {
            AppSource::Button { bot_id, .. }
            | AppSource::Keyboard { bot_id, .. }
            | AppSource::Main { bot_id, .. }
            | AppSource::Link { bot_id, .. } => *bot_id,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppPage {
    pub url: String,
    /// To be told once the page closes; 0: none.
    pub launch_id: i64,
    pub fullscreen: bool,
}

fn parameters(colors: &Colors) -> types::WebAppOpenParameters {
    let color = |c: u32| c as i32;
    types::WebAppOpenParameters {
        theme: Some(types::ThemeParameters {
            background_color: color(colors.background),
            secondary_background_color: color(colors.secondary),
            header_background_color: color(colors.background),
            bottom_bar_background_color: color(colors.background),
            section_background_color: color(colors.background),
            section_separator_color: color(colors.secondary),
            text_color: color(colors.text),
            accent_text_color: color(colors.link),
            section_header_text_color: color(colors.link),
            subtitle_text_color: color(colors.hint),
            destructive_text_color: color(colors.danger),
            hint_color: color(colors.hint),
            link_color: color(colors.link),
            button_color: color(colors.button),
            button_text_color: color(colors.button_text),
        }),
        application_name: webapp::PLATFORM.into(),
        mode: Some(enums::WebAppOpenMode::FullSize),
    }
}

pub async fn open_app(source: AppSource, colors: Colors) -> Res<AppPage> {
    let params = parameters(&colors);
    let page = |url| AppPage { url, launch_id: 0, fullscreen: false };
    match source {
        AppSource::Button { chat_id, bot_id, url, thread } => {
            let topic = SendOptions { thread, ..SendOptions::default() }.topic();
            let enums::WebAppInfo::WebAppInfo(info) =
                functions::open_web_app(chat_id, bot_id, url, topic, None, params, client()).await.map_err(err)?;
            Ok(AppPage { launch_id: info.launch_id, ..page(info.url) })
        }
        AppSource::Keyboard { bot_id, url, .. } => {
            let enums::HttpUrl::HttpUrl(found) =
                functions::get_web_app_url(bot_id, url, params, client()).await.map_err(err)?;
            Ok(page(found.url))
        }
        AppSource::Main { chat_id, bot_id, parameter } => {
            let enums::MainWebApp::MainWebApp(app) =
                functions::get_main_web_app(chat_id, bot_id, parameter, params, client()).await.map_err(err)?;
            Ok(AppPage { fullscreen: matches!(app.mode, enums::WebAppOpenMode::FullScreen), ..page(app.url) })
        }
        AppSource::Link { chat_id, bot_id, name, parameter } => {
            // Writing to you is not allowed here: a page that needs it asks.
            let enums::HttpUrl::HttpUrl(found) =
                functions::get_web_app_link_url(chat_id, bot_id, name, parameter, false, params, client())
                    .await
                    .map_err(err)?;
            Ok(page(found.url))
        }
    }
}

pub async fn close_app(launch_id: i64) {
    let _ = functions::close_web_app(launch_id, client()).await;
}

/// The page's answer to its keyboard button, sent as a message.
pub async fn send_app_data(bot_id: i64, label: String, data: String) -> Res<()> {
    functions::send_web_app_data(bot_id, label, data, client()).await.map_err(err)
}

pub async fn app_request(bot_id: i64, method: String, params: String) -> Res<String> {
    let enums::CustomRequestResult::CustomRequestResult(answer) =
        functions::send_web_app_custom_request(bot_id, method, params, client()).await.map_err(err)?;
    Ok(answer.result)
}

pub async fn bot_may_write(bot_id: i64) -> bool {
    functions::can_bot_send_messages(bot_id, client()).await.is_ok()
}

pub async fn let_bot_write(bot_id: i64) -> Res<()> {
    functions::allow_bot_to_send_messages(bot_id, client()).await.map_err(err)
}

pub async fn share_phone(user_id: i64) -> Res<()> {
    functions::share_phone_number(user_id, client()).await.map_err(err)
}

/// The bot of this public name: its chat, its id and its name.
async fn bot(username: String) -> Res<(i64, types::User)> {
    let enums::Chat::Chat(chat) = functions::search_public_chat(username, client()).await.map_err(err)?;
    let enums::ChatType::Private(peer) = chat.r#type else {
        return Err("The link doesn't point to a bot".into());
    };
    let enums::User::User(user) = functions::get_user(peer.user_id, client()).await.map_err(err)?;
    if !matches!(user.r#type, enums::UserType::Bot(_)) {
        return Err("The link doesn't point to a bot".into());
    }
    Ok((chat.id, user))
}

/// A bot to start, a Mini App or an invoice behind a link; `None`: it
/// points to something else. `chat_id` is where the link was opened.
pub(super) async fn link(url: &str, chat_id: i64) -> Res<Option<LinkTarget>> {
    match functions::get_internal_link_type(url.to_owned(), client()).await {
        Ok(kind) => target(kind, chat_id).await,
        Err(_) => Ok(None),
    }
}

/// The same for a link TDLib gives as such.
pub(super) async fn target(kind: enums::InternalLinkType, chat_id: i64) -> Res<Option<LinkTarget>> {
    use enums::InternalLinkType as L;
    Ok(Some(match kind {
        L::BotStart(link) => {
            let (chat_id, user) = bot(link.bot_username).await?;
            LinkTarget::Bot { chat_id, user_id: user.id, parameter: link.start_parameter, autostart: link.autostart }
        }
        L::WebApp(link) => {
            let (_, user) = bot(link.bot_username).await?;
            let enums::FoundWebApp::FoundWebApp(found) =
                functions::search_web_app(user.id, link.web_app_short_name.clone(), client()).await.map_err(err)?;
            LinkTarget::App {
                source: AppSource::Link {
                    chat_id,
                    bot_id: user.id,
                    name: link.web_app_short_name,
                    parameter: link.start_parameter,
                },
                title: found.web_app.title,
                bot: User::from(&user).name,
                ask: !found.skip_confirmation,
            }
        }
        L::MainWebApp(link) => {
            let (_, user) = bot(link.bot_username).await?;
            if !matches!(&user.r#type, enums::UserType::Bot(bot) if bot.has_main_web_app) {
                return Err("The bot has no app".into());
            }
            let name = User::from(&user).name;
            LinkTarget::App {
                source: AppSource::Main { chat_id, bot_id: user.id, parameter: link.start_parameter },
                title: name.clone(),
                bot: name,
                ask: true,
            }
        }
        L::Invoice(link) => LinkTarget::Invoice(link.invoice_name),
        _ => return Ok(None),
    }))
}

/// What a chat needs before anything is sent or opened in it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChatExtras {
    /// The bot's menu button, when it opens an app: its label and address.
    pub menu: Option<(String, String)>,
    /// The commands the bot has registered; `None`: not known.
    pub commands: Option<Vec<types::BotCommand>>,
    /// Stars each message you send costs.
    pub message_price: i64,
}

pub async fn chat_extras(target: ProfileTarget) -> Res<ChatExtras> {
    Ok(match target {
        ProfileTarget::User(id) => {
            let enums::UserFullInfo::UserFullInfo(info) =
                functions::get_user_full_info(id, client()).await.map_err(err)?;
            let (menu, commands) = info.bot_info.map_or_else(Default::default, |bot| (bot.menu_button, bot.commands));
            ChatExtras {
                commands: Some(commands),
                menu: menu.filter(|m| !m.url.is_empty()).map(|m| (m.text, m.url)),
                message_price: info.outgoing_paid_message_star_count,
            }
        }
        ProfileTarget::Supergroup(id) => ChatExtras {
            message_price: supergroup_full_info(id).await?.outgoing_paid_message_star_count,
            ..Default::default()
        },
        ProfileTarget::BasicGroup(_) => ChatExtras::default(),
    })
}
