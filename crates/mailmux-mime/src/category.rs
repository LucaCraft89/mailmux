//! Inbox categories from headers alone: no language model, no network.
//! Gmail accounts use Gmail's own `CATEGORY_*` labels instead (the store
//! prefers them); this is for every other account.

use serde::{Deserialize, Serialize};

use crate::ParsedMessage;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// People writing to you, and anything not recognised.
    Primary,
    /// Receipts, notifications, alerts, account mail.
    Updates,
    /// Marketing and newsletters.
    Promotions,
    /// Social networks.
    Social,
    /// Discussion lists.
    Forums,
}

impl Category {
    pub const ALL: [Category; 5] =
        [Category::Primary, Category::Updates, Category::Promotions, Category::Social, Category::Forums];

    pub fn as_str(self) -> &'static str {
        match self {
            Category::Primary => "primary",
            Category::Updates => "updates",
            Category::Promotions => "promotions",
            Category::Social => "social",
            Category::Forums => "forums",
        }
    }

    pub fn parse(s: &str) -> Option<Category> {
        Category::ALL.into_iter().find(|c| c.as_str().eq_ignore_ascii_case(s.trim()))
    }
}

/// Senders of social networks (the domain or any subdomain of it).
const SOCIAL: &[&str] = &[
    "facebookmail.com",
    "facebook.com",
    "instagram.com",
    "linkedin.com",
    "twitter.com",
    "x.com",
    "tiktok.com",
    "pinterest.com",
    "redditmail.com",
    "reddit.com",
    "discord.com",
    "snapchat.com",
    "tumblr.com",
    "quora.com",
    "meetup.com",
    "nextdoor.com",
    "threads.net",
    "youtube.com",
    "whatsapp.com",
    "bsky.app",
    "strava.com",
    "goodreads.com",
];

/// Sender names used for machine mail that is not marketing.
const NOTIFIERS: &[&str] = &["notification", "notifications", "notify", "alert", "alerts", "updates", "security"];

/// Sender names, and the first label of sender domains, used for marketing
/// (`promotion@aliexpress.com`, `deals.aliexpress.com`, `e-mail.microsoft.com`).
const MARKETING: &[&str] = &[
    "promo",
    "promos",
    "promotion",
    "promotions",
    "deals",
    "offers",
    "offerte",
    "marketing",
    "newsletter",
    "newsletters",
    "news",
    "e-mail",
    "e-mails",
    "emails",
    "email",
    "em",
    "mkt",
    "campaign",
    "campaigns",
];

/// Further first labels of sender domains that only bulk senders use
/// (`mail.aliexpress.com`, `engage.xbox.com`); never sender names, where
/// `info@` or `mail@` are often a person's or a small business's own.
const MARKETING_DOMAINS: &[&str] = &["mail", "mailing", "mailer", "engage", "info", "communication", "communications", "comms"];

/// Words in a subject that mark account or order mail (English and Italian).
const TRANSACTIONAL: &[&str] = &[
    "receipt",
    "invoice",
    "order",
    "shipped",
    "shipping",
    "delivery",
    "delivered",
    "payment",
    "verify",
    "verification",
    "password",
    "security",
    "sign-in",
    "sign in",
    "login",
    "code",
    "confirm",
    "confirmation",
    "reservation",
    "booking",
    "ticket",
    "statement",
    "subscription",
    "ricevuta",
    "fattura",
    "ordine",
    "spedizione",
    "spedito",
    "consegna",
    "consegnato",
    "pagamento",
    "verifica",
    "codice",
    "conferma",
    "prenotazione",
    "biglietto",
    "accesso",
    "sicurezza",
    "abbonamento",
];

fn has_word(hay: &str, word: &str) -> bool {
    hay.match_indices(word).any(|(i, _)| {
        let before = hay[..i].chars().next_back();
        let after = hay[i + word.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

pub fn classify(p: &ParsedMessage) -> Category {
    use crate::CertifiedKind::{Accepted, Delivered, TakenOver};
    if let Some(c) = &p.certified {
        // Receipts that all is well are for the record.
        return if matches!(c.kind, Accepted | Delivered | TakenOver) { Category::Updates } else { Category::Primary };
    }
    let from = p.from.as_ref().map(|f| f.address.to_ascii_lowercase()).unwrap_or_default();
    let (local, domain) = from.rsplit_once('@').unwrap_or(("", ""));
    // First label of a sender subdomain, digits dropped (`email2` = `email`).
    let sub = domain
        .split('.')
        .next()
        .filter(|_| domain.matches('.').count() >= 2)
        .unwrap_or("")
        .trim_end_matches(|c: char| c.is_ascii_digit());
    if SOCIAL.iter().any(|d| domain == *d || domain.ends_with(&format!(".{d}"))) {
        return Category::Social;
    }
    if p.list_post {
        return Category::Forums;
    }
    let subject = p.subject.as_deref().unwrap_or("").to_lowercase();
    let transactional = TRANSACTIONAL.iter().any(|w| has_word(&subject, w));
    let notifier = NOTIFIERS.iter().any(|w| has_word(local, w)) || sub.contains("notif");
    let marketing = MARKETING.iter().any(|w| local == *w || local.starts_with(&format!("{w}-")) || local.starts_with(&format!("{w}.")) || sub == *w)
        || MARKETING_DOMAINS.contains(&sub);
    let bulk = p.list_unsubscribe.is_some()
        || marketing
        || p.bulk_level.is_some_and(|n| n >= 4)
        || matches!(p.precedence.as_deref(), Some("bulk" | "junk" | "list"));
    let machine = p.auto_submitted.as_deref().is_some_and(|v| v.starts_with("auto-generated"))
        || ["noreply", "no-reply", "no_reply", "donotreply", "do-not-reply"].iter().any(|w| local.contains(w));
    if bulk {
        return if transactional || notifier { Category::Updates } else { Category::Promotions };
    }
    if machine || notifier {
        return Category::Updates;
    }
    Category::Primary
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EmailAddress, ListUnsubscribe};

    fn msg(from: &str, subject: &str) -> ParsedMessage {
        ParsedMessage {
            from: Some(EmailAddress { name: None, address: from.into() }),
            subject: Some(subject.into()),
            ..Default::default()
        }
    }

    fn bulk(mut p: ParsedMessage) -> ParsedMessage {
        p.list_unsubscribe = Some(ListUnsubscribe { uris: vec!["https://x/u".into()], one_click: true });
        p
    }

    #[test]
    fn people_are_primary() {
        assert_eq!(classify(&msg("anna@example.com", "Dinner on Friday?")), Category::Primary);
        // A subject word alone does not make a person's mail an update.
        assert_eq!(classify(&msg("anna@example.com", "The order of the talks")), Category::Primary);
    }

    #[test]
    fn social_networks() {
        assert_eq!(classify(&msg("notification@facebookmail.com", "New comment")), Category::Social);
        assert_eq!(classify(&bulk(msg("messages-noreply@linkedin.com", "You appeared"))), Category::Social);
        assert_eq!(classify(&msg("a@notx.com", "hi")), Category::Primary);
    }

    #[test]
    fn lists_marketing_and_updates() {
        let mut list = bulk(msg("dev@lists.example.org", "[dev] RFC: new API"));
        list.list_post = true;
        assert_eq!(classify(&list), Category::Forums);
        assert_eq!(classify(&bulk(msg("news@shop.example", "50% off this weekend"))), Category::Promotions);
        assert_eq!(classify(&bulk(msg("noreply@shop.example", "Your order has shipped"))), Category::Updates);
        assert_eq!(classify(&bulk(msg("noreply@shop.example", "Il tuo ordine è stato spedito"))), Category::Updates);
        assert_eq!(classify(&bulk(msg("notifications@github.com", "Re: [org/repo] Fix bug (#12)"))), Category::Updates);
        assert_eq!(classify(&msg("no-reply@bank.example", "New sign-in to your account")), Category::Updates);
        // Marketing senders without List-Unsubscribe.
        assert_eq!(classify(&msg("promotion@aliexpress.com", "Scopri gli articoli più votati")), Category::Promotions);
        assert_eq!(classify(&msg("ae-notice04.a1@deals.aliexpress.com", "Super sconti")), Category::Promotions);
        assert_eq!(classify(&msg("windows@e-mail.microsoft.com", "What's new")), Category::Promotions);
        assert_eq!(classify(&msg("deals@shop.example", "Your order has shipped")), Category::Updates);
        assert_eq!(classify(&msg("ae-trigger06@mail.aliexpress.com", "Amati da tantissimi clienti")), Category::Promotions);
        assert_eq!(classify(&msg("microsoft@email2.office.com", "Novità")), Category::Promotions);
        assert_eq!(classify(&msg("windows@notificationemails.microsoft.com", "Il tuo PC")), Category::Updates);
        assert_eq!(classify(&msg("info@shop.example", "Domanda")), Category::Primary);
        // A plain company address is not marketing.
        assert_eq!(classify(&msg("anna@email.it", "ciao")), Category::Primary);
        let mut graded = msg("team@shop.example", "Hello");
        graded.bulk_level = Some(7);
        assert_eq!(classify(&graded), Category::Promotions);
        graded.bulk_level = Some(2);
        assert_eq!(classify(&graded), Category::Primary);
        let mut auto = msg("billing@host.example", "Monthly report");
        auto.auto_submitted = Some("auto-generated".into());
        assert_eq!(classify(&auto), Category::Updates);
    }

    #[test]
    fn names_round_trip() {
        for c in Category::ALL {
            assert_eq!(Category::parse(c.as_str()), Some(c));
        }
        assert_eq!(Category::parse("PROMOTIONS"), Some(Category::Promotions));
        assert_eq!(Category::parse("nope"), None);
    }
}
