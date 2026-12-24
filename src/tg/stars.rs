//! Telegram Stars: the balance, and paying for media and invoices.

use super::*;

/// What is paid for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invoice {
    /// Paid media, or an invoice sent as a message.
    Message { chat_id: i64, message_id: i64 },
    /// The name in an invoice link.
    Name(String),
}

impl Invoice {
    fn input(self) -> enums::InputInvoice {
        match self {
            Invoice::Message { chat_id, message_id } => {
                enums::InputInvoice::Message(types::InputInvoiceMessage { chat_id, message_id })
            }
            Invoice::Name(name) => enums::InputInvoice::Name(types::InputInvoiceName { name }),
        }
    }
}

/// A price in Stars, as Telegram gives it: what the user agrees to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bill {
    pub invoice: Invoice,
    pub form_id: i64,
    pub stars: i64,
    /// A subscription: charged again every so many seconds.
    pub period: Option<i32>,
    pub title: String,
    pub seller: String,
}

impl Bill {
    /// "Pay 50 Stars to Shop for «Hat»?"
    pub fn question(&self) -> String {
        let mut text = format!("Pay {}", fmt_stars(self.stars));
        if let Some(period) = self.period {
            text.push_str(&format!(" {}", fmt_period(period)));
        }
        if !self.seller.is_empty() {
            text.push_str(&format!(" to {}", self.seller));
        }
        if !self.title.is_empty() {
            text.push_str(&format!(" for «{}»", self.title));
        }
        text + "?"
    }
}

/// "1 Star", "1_500 Stars".
pub fn fmt_stars(stars: i64) -> String {
    format!("{} {}", fmt_count(stars), if stars == 1 { "Star" } else { "Stars" })
}

pub(super) fn fmt_period(secs: i32) -> String {
    match secs / 86_400 {
        0 => format!("every {secs} seconds"),
        1 => "every day".into(),
        7 => "every week".into(),
        28..=31 => "every month".into(),
        365 | 366 => "every year".into(),
        days => format!("every {days} days"),
    }
}

/// An amount in the smallest units of `currency`: "12.50 EUR"; Stars as such.
pub fn fmt_price(currency: &str, amount: i64) -> String {
    let digits = match currency {
        "XTR" => return fmt_stars(amount),
        "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF" | "UGX" | "VND" | "VUV" | "XAF"
        | "XOF" | "XPF" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        _ => 2,
    };
    let unit = 10_i64.pow(digits);
    if digits == 0 {
        return format!("{} {currency}", fmt_count(amount));
    }
    let sign = if amount < 0 { "-" } else { "" };
    let (whole, rest) = (amount.abs() / unit, amount.abs() % unit);
    format!("{sign}{}.{rest:0width$} {currency}", fmt_count(whole), width = digits as usize)
}

/// Asks what `invoice` costs. Nothing is paid.
pub async fn bill(invoice: Invoice) -> Res<Bill> {
    let enums::PaymentForm::PaymentForm(form) =
        functions::get_payment_form(invoice.clone().input(), None, client()).await.map_err(err)?;
    let (stars, period) = match form.r#type {
        enums::PaymentFormType::Stars(price) => (price.star_count, None),
        enums::PaymentFormType::StarSubscription(plan) => (plan.pricing.star_count, Some(plan.pricing.period)),
        enums::PaymentFormType::Regular(_) => {
            return Err("This is paid by card, not with Stars: pay it in an official Telegram app".into());
        }
    };
    let seller = match functions::get_user(form.seller_bot_user_id, client()).await {
        Ok(enums::User::User(user)) if form.seller_bot_user_id != 0 => User::from(&user).name,
        _ => String::new(),
    };
    Ok(Bill { invoice, form_id: form.id, stars, period, title: form.product_info.title, seller })
}

/// Pays a bill the user has agreed to: exactly the price they saw, or
/// Telegram refuses it.
pub async fn pay(bill: Bill) -> Res<()> {
    let enums::PaymentResult::PaymentResult(result) = functions::send_payment_form(
        bill.invoice.input(), bill.form_id, String::new(), String::new(), None, 0, client(),
    ).await.map_err(err)?;
    if result.success { Ok(()) } else { Err("The payment needs a check Vimgram can't show".into()) }
}

/// Stars on the user's account.
pub async fn star_balance(me: i64) -> Res<i64> {
    let owner = MessageSender::User(types::MessageSenderUser { user_id: me });
    let enums::StarTransactions::StarTransactions(found) =
        functions::get_star_transactions(owner, String::new(), None, String::new(), 1, client()).await.map_err(err)?;
    Ok(found.star_amount.star_count)
}

/// What a message that wasn't sent must be paid with, when that is why.
pub fn price_asked(message: &types::Message) -> Option<i64> {
    match &message.sending_state {
        Some(enums::MessageSendingState::Failed(failed)) if failed.can_retry => {
            Some(failed.required_paid_message_star_count).filter(|&stars| stars > 0)
        }
        _ => None,
    }
}

/// Send again messages that failed, for `stars` each.
pub async fn resend(chat_id: i64, ids: Vec<i64>, stars: i64) -> Res<()> {
    let total = stars * ids.len() as i64;
    functions::resend_messages(chat_id, ids, None, total, client()).await.map(|_| ()).map_err(err)
}

/// An invoice that was paid.
pub fn is_paid(content: &MessageContent) -> bool {
    matches!(content, MessageContent::MessageInvoice(invoice) if invoice.receipt_message_id != 0)
}

/// The text of an invoice message; its picture is shown above it.
pub(super) fn invoice_text(invoice: &types::MessageInvoice) -> String {
    let info = &invoice.product_info;
    let mut lines = vec![format!("🧾 {}", info.title)];
    if !info.description.text.is_empty() {
        lines.push(info.description.text.clone());
    }
    let price = fmt_price(&invoice.currency, invoice.total_amount);
    let test = if invoice.is_test { " (test)" } else { "" };
    lines.push(if invoice.receipt_message_id != 0 { format!("✓ Paid: {price}{test}") } else { format!("Price: {price}{test}") });
    lines.join("\n")
}

/// Telegram leaves out the button of an invoice when it only says "Pay".
pub(super) fn invoice_buttons(content: &MessageContent, buttons: BotButtons) -> BotButtons {
    match content {
        MessageContent::MessageInvoice(invoice) if buttons.is_empty() && invoice.receipt_message_id == 0 => {
            let label = format!("Pay {}", fmt_price(&invoice.currency, invoice.total_amount));
            vec![vec![BotButton { label, action: BotAction::Buy }]]
        }
        _ => buttons,
    }
}

/// Photos and videos sold for Stars: as themselves once bought, else a
/// blurred preview with the price.
pub(super) fn paid_media(paid: &types::MessagePaidMedia) -> Vec<Media> {
    paid.media
        .iter()
        .filter_map(|item| match item {
            enums::PaidMedia::Photo(p) => photo_media(&p.photo),
            enums::PaidMedia::Video(v) => Some(video_media(&v.video)),
            enums::PaidMedia::Preview(p) => {
                // Unknown sizes come as 0.
                let side = |n: i32, unknown: u32| u32::try_from(n).ok().filter(|&n| n > 0).unwrap_or(unknown);
                Some(Media::Locked {
                    width: side(p.width, 320),
                    height: side(p.height, 240),
                    duration: p.duration,
                    mini: minithumbnail(p.minithumbnail.as_ref()),
                    stars: paid.star_count,
                })
            }
            enums::PaidMedia::Unsupported => None,
        })
        .collect()
}

pub(super) fn paid_files(paid: &types::MessagePaidMedia) -> Vec<&types::File> {
    paid.media
        .iter()
        .flat_map(|item| match item {
            enums::PaidMedia::Photo(p) => photo_files(&p.photo),
            enums::PaidMedia::Video(v) => video_files(&v.video),
            _ => Vec::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices_for_people() {
        assert_eq!(fmt_price("XTR", 1), "1 Star");
        assert_eq!(fmt_price("XTR", 1500), "1_500 Stars");
        assert_eq!(fmt_price("EUR", 1205), "12.05 EUR");
        assert_eq!(fmt_price("JPY", 1205), "1_205 JPY");
        assert_eq!(fmt_price("KWD", 1205), "1.205 KWD");
    }

    #[test]
    fn a_bill_says_what_is_paid_and_to_whom() {
        let bill = Bill {
            invoice: Invoice::Name("x".into()),
            form_id: 1,
            stars: 50,
            period: None,
            title: "Hat".into(),
            seller: "Shop".into(),
        };
        assert_eq!(bill.question(), "Pay 50 Stars to Shop for «Hat»?");
        let plan = Bill { period: Some(2_592_000), title: String::new(), ..bill };
        assert_eq!(plan.question(), "Pay 50 Stars every month to Shop?");
    }

    fn invoice(receipt_message_id: i64) -> MessageContent {
        MessageContent::MessageInvoice(types::MessageInvoice {
            product_info: types::ProductInfo { title: "Hat".into(), ..Default::default() },
            currency: "XTR".into(),
            total_amount: 50,
            receipt_message_id,
            ..Default::default()
        })
    }

    #[test]
    fn an_invoice_has_a_pay_button_until_it_is_paid() {
        assert_eq!(message_text(&invoice(0), false), "🧾 Hat\nPrice: 50 Stars");
        assert_eq!(message_text(&invoice(7), false), "🧾 Hat\n✓ Paid: 50 Stars");
        assert!(matches!(invoice_buttons(&invoice(0), Vec::new())[0][0].action, BotAction::Buy));
        assert!(invoice_buttons(&invoice(7), Vec::new()).is_empty());
    }

    #[test]
    fn paid_media_is_locked_until_bought() {
        let content = MessageContent::MessagePaidMedia(types::MessagePaidMedia {
            star_count: 10,
            media: vec![enums::PaidMedia::Preview(types::PaidMediaPreview { width: 100, height: 50, ..Default::default() })],
            caption: types::FormattedText { text: "look".into(), entities: Vec::new() },
            show_caption_above_media: false,
        });
        assert!(matches!(media(&content)[..], [Media::Locked { width: 100, height: 50, stars: 10, .. }]));
        assert_eq!(message_text(&content, false), "look");
    }
}
