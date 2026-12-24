//! Paying with Telegram Stars: for media, for invoices and for messages
//! to those who take Stars for them. Nothing is paid without a `y`.

use super::*;
use crate::tg::stars::{self, Bill, Invoice, fmt_stars};

/// A `y` this soon after the question came up was meant for something else
/// (`yy`), not for paying.
const TOO_SOON: Duration = Duration::from_millis(500);

/// Messages not sent, as each costs Stars.
#[derive(Debug, Clone)]
pub struct Unpaid {
    pub chat_id: i64,
    pub to: String,
    ids: Vec<i64>,
    /// For each.
    pub stars: i64,
    /// Put back in the compose line when not paid.
    text: String,
}

impl Unpaid {
    pub fn question(&self) -> String {
        let (n, each) = (self.ids.len() as i64, fmt_stars(self.stars));
        if n == 1 {
            return format!("{} takes {each} for a message. Pay and send it?", self.to);
        }
        format!("{} takes {each} for each message. Pay {} and send {n}?", self.to, fmt_stars(self.stars * n))
    }
}

/// The bill, and the Stars there are to pay it with.
pub(super) async fn bill_and_balance(invoice: Invoice, me: i64) -> Result<(Bill, Option<i64>), String> {
    let (bill, balance) = futures::join!(stars::bill(invoice), stars::star_balance(me));
    Ok((bill?, balance.ok()))
}

pub(super) fn too_few(bill: &Bill, balance: Option<i64>) -> Option<String> {
    let have = balance.filter(|&have| have < bill.stars)?;
    Some(format!(
        "This costs {} and you have {}. Stars are bought in Telegram's own apps.",
        fmt_stars(bill.stars),
        fmt_stars(have)
    ))
}

pub fn with_balance(question: String, balance: Option<i64>) -> String {
    match balance {
        Some(have) => format!("{question} You have {}.", fmt_stars(have)),
        None => question,
    }
}

pub(super) fn paid_words(bill: &Bill) -> String {
    let to = if bill.seller.is_empty() { String::new() } else { format!(" to {}", bill.seller) };
    format!("Paid {}{to}", fmt_stars(bill.stars))
}

impl App {
    /// `options` with the Stars allowed for each message to this chat.
    pub(super) fn priced(&self, chat_id: i64, options: SendOptions) -> SendOptions {
        SendOptions { stars: self.agreed.get(&chat_id).copied().unwrap_or(0), ..options }
    }

    /// Media of message `id` that is paid for, or the invoice in it.
    pub(super) fn buy_message(&mut self, id: i64) -> Task<Message> {
        match self.open.as_ref().map(|open| open.id) {
            Some(chat_id) => self.ask_to_pay(Invoice::Message { chat_id, message_id: id }),
            None => Task::none(),
        }
    }

    /// Fetch what is to be paid, then ask.
    pub(super) fn ask_to_pay(&mut self, invoice: Invoice) -> Task<Message> {
        self.info("Asking for the price…");
        Task::perform(bill_and_balance(invoice, self.me), Message::BillReady)
    }

    pub(super) fn on_bill(&mut self, result: Result<(Bill, Option<i64>), String>) -> Task<Message> {
        self.status = None;
        match result {
            Ok((bill, balance)) => {
                self.stars = balance.or(self.stars);
                match too_few(&bill, balance) {
                    Some(short) => self.error(short),
                    None => self.questions.push_back(Confirm::Pay { bill, balance }),
                }
            }
            Err(e) => self.error(e),
        }
        Task::none()
    }

    pub(super) fn on_paid(&mut self, bill: &Bill, result: Result<(), String>) -> Task<Message> {
        match result {
            Ok(()) => self.info(paid_words(bill)),
            Err(e) => self.error(format!("Not paid: {e}")),
        }
        Task::none()
    }

    /// Ask what waits to be asked once its keys can't be typed by accident:
    /// a payment never interrupts writing.
    pub(super) fn ask_next(&mut self) {
        let typing = self.mode != Mode::Normal || self.emoji.as_ref().is_some_and(|picker| picker.focused);
        if self.confirm.is_some() || self.questions.is_empty() {
            return;
        }
        let typing = typing || self.settings.as_ref().is_some_and(|s| s.typing());
        if typing || self.profile_gallery.is_some() {
            if self.status.is_none() {
                self.info("Something waits to be paid: Esc shows it");
            }
            return;
        }
        self.confirm = self.questions.pop_front();
        self.asked_at = Instant::now();
        self.status = None;
    }

    pub(super) fn on_send_failed(&mut self, u: tdlib_rs::types::UpdateMessageSendFailed) {
        let chat_id = u.message.chat_id;
        tg::sent_silently(chat_id, u.old_message_id);
        let Some(stars) = stars::price_asked(&u.message) else {
            let why = match u.error.message.strip_prefix("ALLOW_PAYMENT_REQUIRED_").and_then(|n| n.parse().ok()) {
                Some(stars) => format!("this chat takes {} a message; allow it there with :paid on", fmt_stars(stars)),
                None => u.error.message,
            };
            self.error(format!("Not sent: {why}"));
            return;
        };
        // An allowed price that changed is asked about again.
        self.agreed.remove(&chat_id);
        let id = u.message.id;
        if let Some(open) = self.open.as_mut().filter(|open| open.id == chat_id) {
            open.edit(|msgs| msgs.retain(|m| m.id != u.old_message_id && m.id != id));
            open.extras.message_price = stars;
        }
        // Many at once (an album, a long text) are one question.
        let waiting = self.confirm.iter_mut().chain(&mut self.questions).find_map(|question| match question {
            Confirm::PaidMessages(unpaid) if unpaid.chat_id == chat_id && unpaid.stars == stars => Some(unpaid),
            _ => None,
        });
        let text = tg::message_text(&u.message.content, true);
        if let Some(unpaid) = waiting {
            unpaid.ids.push(id);
            unpaid.ids.sort_unstable();
            if unpaid.text.is_empty() {
                unpaid.text = text;
            }
            return;
        }
        let to = self.chats.get(&chat_id).map_or_else(|| "This chat".to_owned(), |chat| chat.title.clone());
        self.questions.push_back(Confirm::PaidMessages(Unpaid { chat_id, to, ids: vec![id], stars, text }));
        self.status = None;
    }

    /// Only `y` pays; keys that mean nothing here leave the question.
    pub(super) fn key_pay(&mut self, question: Confirm, key: NKey) -> Task<Message> {
        let no = matches!(key, NKey::Char('n' | 'q') | NKey::Esc);
        if !no && self.asked_at.elapsed() < TOO_SOON {
            self.confirm = Some(question);
            return Task::none();
        }
        match question {
            Confirm::Pay { bill, .. } if key == NKey::Char('y') => {
                self.info("Paying…");
                Task::perform(stars::pay(bill.clone()), move |result| Message::Paid { bill: bill.clone(), result })
            }
            Confirm::PaidMessages(unpaid) if matches!(key, NKey::Char('y' | 'a')) => {
                if key == NKey::Char('a') {
                    self.agreed.insert(unpaid.chat_id, unpaid.stars);
                }
                Task::perform(stars::resend(unpaid.chat_id, unpaid.ids, unpaid.stars), Message::Done)
            }
            Confirm::PaidMessages(unpaid) if no => {
                let here = self.open.as_ref().is_some_and(|open| open.id == unpaid.chat_id);
                if here && self.input.is_empty() && self.forward.is_none() {
                    self.input.set(&unpaid.text);
                    self.scroll_messages();
                }
                self.info("Not sent, nothing paid");
                Task::perform(tg::delete(unpaid.chat_id, unpaid.ids, false), Message::Done)
            }
            _ if no => {
                self.info("Nothing paid");
                Task::none()
            }
            question => {
                self.confirm = Some(question);
                Task::none()
            }
        }
    }

    /// `:paid [on|off]`: messages to the open chat go without asking.
    pub(super) fn paid_command(&mut self, arg: Option<&str>) {
        let Some((chat_id, price)) = self.open.as_ref().map(|open| (open.id, open.extras.message_price)) else {
            self.error("Open a chat first (Enter)");
            return;
        };
        if price == 0 {
            self.info("Messages here are free");
            return;
        }
        let each = fmt_stars(price);
        match arg {
            Some("on") => {
                self.agreed.insert(chat_id, price);
                self.info(format!("Each message here is paid with {each} without asking, until Vimgram closes"));
            }
            Some("off") => {
                self.agreed.remove(&chat_id);
                self.info("Asks before paying for messages here");
            }
            None if self.agreed.contains_key(&chat_id) => self.info(format!("{each} a message, paid without asking (:paid off)")),
            None => self.info(format!("{each} a message, asked each time (:paid on stops asking)")),
            Some(_) => self.error("Usage: :paid [on|off]"),
        }
    }

    /// `:stars`, or for your own profile.
    pub(super) fn load_stars(&self, show: bool) -> Task<Message> {
        Task::perform(stars::star_balance(self.me), move |result| Message::StarBalance { show, result })
    }

    pub(super) fn on_star_balance(&mut self, show: bool, result: Result<i64, String>) -> Task<Message> {
        match result {
            Ok(count) => {
                self.stars = Some(count);
                if show {
                    self.info(format!("You have {}", fmt_stars(count)));
                }
            }
            Err(e) if show => self.error(e),
            Err(_) => {}
        }
        Task::none()
    }
}
