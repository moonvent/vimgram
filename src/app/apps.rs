//! Mini Apps: opened from buttons, links and `:app`, one at a time, in a
//! window of their own (`webapp`), and what their page asks for.

use serde_json::{Value, json};

use super::*;
use crate::tg::apps::{self, AppPage, AppSource};
use crate::tg::stars::{self, Bill, Invoice};
use crate::webapp::{self, Colors, Command, Event};

pub struct MiniApp {
    id: u64,
    source: AppSource,
    title: String,
    launch_id: i64,
    host: Option<webapp::Host>,
    /// Questions shown in its window, by number.
    asks: HashMap<u64, Ask>,
    next_ask: u64,
}

enum Ask {
    Pay { slug: String, bill: Box<Bill> },
    Write,
    Phone,
    /// Only something to read.
    Note,
}

/// What an app asked Telegram for.
#[derive(Debug, Clone)]
pub enum AppAnswer {
    MayWrite(bool),
    Bill { slug: String, result: Result<(Bill, Option<i64>), String> },
    Paid { slug: String, bill: Box<Bill>, result: Result<(), String> },
    DataSent(Result<(), String>),
    /// An event for the page, and what went wrong.
    Post { name: &'static str, data: Value, error: Option<String> },
}

fn rgb(color: iced::Color) -> u32 {
    let [r, g, b, _] = color.into_rgba8();
    u32::from_be_bytes([0, r, g, b])
}

impl App {
    fn app_colors(&self) -> Colors {
        let p = self.theme.extended_palette();
        Colors {
            background: rgb(p.background.base.color),
            secondary: rgb(p.background.weak.color),
            text: rgb(p.background.base.text),
            hint: rgb(view::muted(&self.theme)),
            link: rgb(p.primary.base.color),
            button: rgb(p.primary.base.color),
            button_text: rgb(p.primary.base.text),
            danger: rgb(p.danger.base.color),
        }
    }

    pub(super) fn open_app(&mut self, source: AppSource, title: String) -> Task<Message> {
        let closed = self.close_app();
        self.app_request = self.app_request.wrapping_add(1);
        let id = self.app_request;
        self.info(format!("Opening {title}…"));
        self.mini_app = Some(MiniApp {
            id,
            source: source.clone(),
            title,
            launch_id: 0,
            host: None,
            asks: HashMap::new(),
            next_ask: 0,
        });
        let opened = Task::perform(apps::open_app(source, self.app_colors()), move |result| Message::AppOpened { id, result });
        Task::batch([closed, opened])
    }

    /// Close the open app's window, if any.
    fn close_app(&mut self) -> Task<Message> {
        match self.mini_app.take() {
            Some(app) if app.launch_id != 0 => Task::future(apps::close_app(app.launch_id)).discard(),
            _ => Task::none(),
        }
    }

    /// The bot's app offered in the open chat: of its menu button, else
    /// its main one.
    pub fn chat_app(&self) -> Option<(AppSource, String)> {
        let bot_id = self.open_bot()?;
        let open = self.open.as_ref()?;
        let chat_id = open.id;
        if let Some((label, url)) = &open.extras.menu {
            let source = AppSource::Button { chat_id, bot_id, url: url.clone(), thread: 0 };
            return Some((source, label.clone()));
        }
        let user = self.users.get(&bot_id).filter(|user| user.main_app)?;
        Some((AppSource::Main { chat_id, bot_id, parameter: String::new() }, user.name.clone()))
    }

    /// `:app`
    pub(super) fn open_chat_app(&mut self) -> Task<Message> {
        match self.chat_app() {
            Some((source, title)) => self.open_app(source, title),
            None => {
                self.error("No Mini App here: open a chat with a bot that has one");
                Task::none()
            }
        }
    }

    /// The app of a button under message `id`.
    pub(super) fn open_button_app(&mut self, chat_id: i64, id: i64, url: String) -> Task<Message> {
        let Some(open) = self.open.as_ref().filter(|open| open.id == chat_id) else {
            return Task::none();
        };
        let sender = open.position(id).map(|i| open.msgs[i].sender);
        let bot = match sender {
            Some(Sender::User(user)) if self.users.get(&user).is_some_and(|user| user.bot) => Some(user),
            _ => self.open_bot(),
        };
        let thread = open.thread_root();
        match bot {
            Some(bot_id) => {
                let title = self.bot_name(bot_id);
                self.open_app(AppSource::Button { chat_id, bot_id, url, thread }, title)
            }
            None => {
                self.error("Can't tell which bot this app belongs to");
                Task::none()
            }
        }
    }

    pub(super) fn bot_name(&self, bot_id: i64) -> String {
        self.users.get(&bot_id).map(|user| user.name.clone()).filter(|name| !name.is_empty()).unwrap_or_else(|| "Mini App".into())
    }

    pub(super) fn on_app_opened(&mut self, id: u64, result: Result<AppPage, String>) -> Task<Message> {
        let Some(app) = self.mini_app.as_mut().filter(|app| app.id == id) else {
            // Another one was opened meanwhile.
            return match result {
                Ok(page) if page.launch_id != 0 => Task::future(apps::close_app(page.launch_id)).discard(),
                _ => Task::none(),
            };
        };
        let page = match result {
            Ok(page) => page,
            Err(e) => {
                self.mini_app = None;
                self.error(format!("Can't open the app: {e}"));
                return Task::none();
            }
        };
        app.launch_id = page.launch_id;
        let title = app.title.clone();
        let dirs = config::dirs();
        let start = webapp::Start {
            url: page.url.clone(),
            title: title.clone(),
            colors: self.app_colors(),
            data: dirs.data_dir().join("webapps"),
            cache: dirs.cache_dir().join("webapps"),
            fullscreen: page.fullscreen,
        };
        match webapp::open(&start) {
            Ok((host, events)) => {
                if let Some(app) = &mut self.mini_app {
                    app.host = Some(host);
                }
                self.app_url = page.url;
                self.info(format!("{title} is open in its own window"));
                Task::run(events, move |event| Message::AppEvent(id, event))
            }
            Err(e) => self.app_in_browser(page.url, &e),
        }
    }

    /// No window for it: most apps also work in the browser, without what
    /// they ask Telegram for.
    fn app_in_browser(&mut self, url: String, why: &str) -> Task<Message> {
        self.mini_app = None;
        match open_external(&url) {
            Ok(()) => self.info(format!("Opened the app in the browser: {why}")),
            Err(e) => self.error(format!("Can't open the app: {why}; {e}")),
        }
        Task::none()
    }

    fn app_post(&mut self, name: &str, data: Value) {
        if let Some(host) = self.mini_app.as_mut().and_then(|app| app.host.as_mut()) {
            host.post(name, data);
        }
    }

    fn app_ask(&mut self, ask: Ask, text: String, yes: &str) {
        let Some(app) = &mut self.mini_app else { return };
        app.next_ask += 1;
        let id = app.next_ask;
        app.asks.insert(id, ask);
        if let Some(host) = &mut app.host {
            host.send(&Command::Ask { id, text, yes: yes.to_owned() });
        }
    }

    pub(super) fn on_app_event(&mut self, id: u64, event: Event) -> Task<Message> {
        let Some(app) = self.mini_app.as_mut().filter(|app| app.id == id) else {
            return Task::none();
        };
        let bot_id = app.source.bot_id();
        match event {
            Event::Page { name, data } => self.on_app_page(id, bot_id, &name, &data),
            Event::Open(url) => self.open_link(url),
            Event::Answer { id: ask, yes } => match app.asks.remove(&ask) {
                Some(ask) => self.on_app_answer(id, bot_id, ask, yes),
                None => Task::none(),
            },
            Event::Unavailable(why) => {
                let url = std::mem::take(&mut self.app_url);
                self.app_in_browser(url, &why)
            }
            Event::Closed => {
                self.status = None;
                self.close_app()
            }
        }
    }

    fn on_app_page(&mut self, id: u64, bot_id: i64, name: &str, data: &Value) -> Task<Message> {
        let field = |key: &str| data[key].as_str().unwrap_or_default().to_owned();
        let bot = self.bot_name(bot_id);
        let answer = move |answer| Message::AppAnswer(id, answer);
        match name {
            "web_app_open_invoice" => {
                let slug = field("slug");
                let me = self.me;
                Task::perform(bill_and_balance(Invoice::Name(slug.clone()), me), move |result| {
                    answer(AppAnswer::Bill { slug: slug.clone(), result })
                })
            }
            "web_app_data_send" => match self.mini_app.as_ref().map(|app| &app.source) {
                // Only an app opened from the bot's keyboard may do this.
                Some(AppSource::Keyboard { label, .. }) => {
                    let sent = apps::send_app_data(bot_id, label.clone(), field("data"));
                    Task::perform(sent, move |result| answer(AppAnswer::DataSent(result)))
                }
                _ => Task::none(),
            },
            "web_app_request_write_access" => {
                Task::perform(apps::bot_may_write(bot_id), move |may| answer(AppAnswer::MayWrite(may)))
            }
            "web_app_request_phone" => {
                self.app_ask(Ask::Phone, format!("Share your phone number with {bot}?"), "Share");
                Task::none()
            }
            "web_app_invoke_custom_method" => {
                let req_id = data["req_id"].clone();
                let params = match &data["params"] {
                    Value::String(text) => text.clone(),
                    params => params.to_string(),
                };
                Task::perform(apps::app_request(bot_id, field("method"), params), move |result| {
                    let data = match result {
                        // JSON, which the page gets as such.
                        Ok(text) => {
                            let result = serde_json::from_str(&text).unwrap_or(Value::String(text));
                            json!({ "req_id": req_id, "result": result })
                        }
                        Err(error) => json!({ "req_id": req_id, "error": error }),
                    };
                    answer(AppAnswer::Post { name: "custom_method_invoked", data, error: None })
                })
            }
            "web_app_switch_inline_query" => {
                let username = self.users.get(&bot_id).map(|user| user.username.clone()).unwrap_or_default().unwrap_or_default();
                let closed = self.close_app();
                if username.is_empty() || !self.can_write_message() {
                    self.error(format!("{bot} wants to be used in a chat: open one, then :inline"));
                    return closed;
                }
                self.cmdline.set(&format!("inline @{username} {}", field("query")));
                self.unfocus_sidebar();
                self.mode = Mode::Command;
                self.refresh_completion();
                closed
            }
            "web_app_request_file_download" => {
                let opened = url::Url::parse(&field("url")).is_ok_and(|url| url.scheme() == "https")
                    && open_external(&field("url")).is_ok();
                let status = if opened { "downloading" } else { "cancelled" };
                self.app_post("file_download_requested", json!({ "status": status }));
                Task::none()
            }
            _ => Task::none(),
        }
    }

    /// The person answered a question in the app's window.
    fn on_app_answer(&mut self, id: u64, bot_id: i64, ask: Ask, yes: bool) -> Task<Message> {
        let answer = move |answer| Message::AppAnswer(id, answer);
        match ask {
            Ask::Pay { slug, bill } if yes => Task::perform(stars::pay((*bill).clone()), move |result| {
                answer(AppAnswer::Paid { slug: slug.clone(), bill: bill.clone(), result })
            }),
            Ask::Pay { slug, .. } => {
                self.app_post("invoice_closed", json!({ "slug": slug, "status": "cancelled" }));
                Task::none()
            }
            Ask::Write if yes => Task::perform(apps::let_bot_write(bot_id), move |result| {
                let status = if result.is_ok() { "allowed" } else { "cancelled" };
                answer(AppAnswer::Post { name: "write_access_requested", data: json!({ "status": status }), error: result.err() })
            }),
            Ask::Write => {
                self.app_post("write_access_requested", json!({ "status": "cancelled" }));
                Task::none()
            }
            Ask::Phone if yes => Task::perform(apps::share_phone(bot_id), move |result| {
                let status = if result.is_ok() { "sent" } else { "cancelled" };
                answer(AppAnswer::Post { name: "phone_requested", data: json!({ "status": status }), error: result.err() })
            }),
            Ask::Phone => {
                self.app_post("phone_requested", json!({ "status": "cancelled" }));
                Task::none()
            }
            Ask::Note => Task::none(),
        }
    }

    /// Telegram answered something the app asked for.
    pub(super) fn on_app_result(&mut self, id: u64, answer: AppAnswer) -> Task<Message> {
        if let AppAnswer::Paid { bill, result, .. } = &answer {
            // Said here too: the app may be closed by now.
            match result {
                Ok(()) => self.info(paid_words(bill)),
                Err(e) => self.error(format!("Not paid: {e}")),
            }
        }
        let Some(bot_id) = self.mini_app.as_ref().filter(|app| app.id == id).map(|app| app.source.bot_id()) else {
            return Task::none();
        };
        match answer {
            AppAnswer::MayWrite(true) => self.app_post("write_access_requested", json!({ "status": "allowed" })),
            AppAnswer::MayWrite(false) => {
                let text = format!("Let {} write to you?", self.bot_name(bot_id));
                self.app_ask(Ask::Write, text, "Allow");
            }
            AppAnswer::Bill { slug, result: Ok((bill, balance)) } => {
                self.stars = balance.or(self.stars);
                if let Some(short) = too_few(&bill, balance) {
                    self.app_ask(Ask::Note, short, "OK");
                    self.app_post("invoice_closed", json!({ "slug": slug, "status": "failed" }));
                } else {
                    let yes = format!("Pay {}", bill.stars);
                    let text = with_balance(bill.question(), balance);
                    self.app_ask(Ask::Pay { slug, bill: Box::new(bill) }, text, &yes);
                }
            }
            AppAnswer::Bill { slug, result: Err(e) } => {
                self.app_ask(Ask::Note, e, "OK");
                self.app_post("invoice_closed", json!({ "slug": slug, "status": "failed" }));
            }
            AppAnswer::Paid { slug, result, .. } => {
                let status = if result.is_ok() { "paid" } else { "failed" };
                if let Err(e) = result {
                    self.app_ask(Ask::Note, format!("Not paid: {e}"), "OK");
                }
                self.app_post("invoice_closed", json!({ "slug": slug, "status": status }));
            }
            AppAnswer::DataSent(Ok(())) => return self.close_app(),
            AppAnswer::DataSent(Err(e)) => self.app_ask(Ask::Note, format!("The bot didn't get it: {e}"), "OK"),
            AppAnswer::Post { name, data, error } => {
                if let Some(error) = error {
                    self.error(error);
                }
                self.app_post(name, data);
            }
        }
        Task::none()
    }
}
