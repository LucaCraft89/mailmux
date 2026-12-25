//! The one-time code of a sign-in or a confirmation, to copy with one tap.
//! Rather none than a wrong one: a code counts only near words that say what
//! it is for.

use std::sync::LazyLock;

use regex::Regex;

use crate::ParsedMessage;

const MAX_TEXT: usize = 6_000;
/// How far a code may stand after the words that announce it, or before.
const AFTER: usize = 220;
const BEFORE: usize = 90;

/// What says that a one-time code is near.
static ABOUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)
        (verification|security|log[\ -]?in|sign[\ -]?in|access|authentication|authorization|confirmation|activation|one[\ -]time|single[\ -]use|temporary|2fa|two[\ -]factor|two[\ -]step)
            [\ -](\w+\ ){0,2}(code|pin|password|passcode)\b
        | \b(code|pin|passcode)\ (to|for)\ (\w+\ ){0,3}(verify|confirm|log|sign|access|complete)
        | \b(enter|use)\ (this|the|the\ following|following)\ (\w+\ ){0,2}(code|pin|passcode)\b
        | \b(otp|passcode)\b
        | \bcodice\ (\w+\ ){0,2}((di|d'|per)\ ?(la\ |l')?)?(verifica|sicurezza|accesso|accedere|conferma|autenticazione|attivazione|temporaneo|monouso|otp)
        | \b(bestätigungs|sicherheits|verifizierungs|anmelde|zugangs|einmal|aktivierungs)-?(code|kennwort|passwort|pin)\b
        | \bcode\ (\w+\ ){0,1}(de\ |d['’])(la\ )?(vérification|sécurité|confirmation|connexion|accès|validation|authentification)
        | \bcódigo\ (\w+\ ){0,1}(de\ )?(verificación|seguridad|acceso|confirmación|inicio|un\ solo\ uso|verificação|segurança|confirmação)
        ",
    )
    .unwrap()
});

/// Codes of another kind, whatever else the message says.
static OTHER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(promo|discount|coupon|voucher|gift|referral|invite|booking|reservation|order|tracking|postal|zip|area|error|tax|sconto|promozionale|prenotazione|ordine|fiscale|cliente|gutschein|réduction|descuento)[\w ]{0,14}(code|codice|código|number|numero|nummer|pin)\b|\b(codice|code|código) (sconto|promo\w*|fiscale|cliente|prenotazione|ordine|promo|postal|de réduction|de descuento)|\bcode (at|during) (the )?checkout",
    )
    .unwrap()
});

static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]{3}[ -][0-9]{3}|[0-9]{4,8}|[A-Z0-9]{6,8}").unwrap());

pub fn login_code(p: &ParsedMessage) -> Option<String> {
    let subject = p.subject.as_deref().unwrap_or_default();
    std::panic::catch_unwind(|| find(subject, &p.text_body)).unwrap_or_default()
}

fn find(subject: &str, body: &str) -> Option<String> {
    let body: String = body.chars().take(MAX_TEXT).collect();
    let text = format!("{subject}\n{body}").replace('\u{a0}', " ");
    let about: Vec<_> = ABOUT.find_iter(&text).map(|m| (m.start(), m.end())).collect();
    if about.is_empty() {
        return None;
    }
    let other: Vec<_> = OTHER.find_iter(&text).map(|m| (m.start(), m.end())).collect();
    CODE.find_iter(&text)
        .filter_map(|m| {
            let (s, e) = (m.start(), m.end());
            let (before, after) = (&text[..s], &text[e..]);
            if !stands_alone(before, after) || !plausible(m.as_str(), before) {
                return None;
            }
            // Another kind of code right before it.
            if other.iter().any(|o| o.1 <= s && s - o.1 < 40 && !text[o.1..s].contains('.')) {
                return None;
            }
            let far = about
                .iter()
                .filter_map(|a| if a.1 <= s { (s - a.1 <= AFTER).then_some(s - a.1) } else { (a.0 >= e && a.0 - e <= BEFORE).then(|| a.0 - e) })
                .min()?;
            let alone = before.rsplit('\n').next().is_none_or(|l| l.trim().is_empty()) && after.split('\n').next().is_none_or(|l| l.trim().is_empty());
            Some((if alone { 0 } else { 1 }, far, m.as_str()))
        })
        .min()
        .map(|(_, _, c)| c.replace([' ', '-'], ""))
}

/// Not a piece of a longer number, a word, an address or an amount.
fn stands_alone(before: &str, after: &str) -> bool {
    let b = before.chars().next_back();
    let mut a = after.chars();
    let (a, next) = (a.next(), a.next());
    let glue = |c: char| c.is_alphanumeric() || "/#&=@_+%$€£".contains(c);
    // `G-123456` is Google's; `12-345678` is something else.
    let dash = |b: char| "-.,:".contains(b) && before.chars().rev().nth(1).is_some_and(|c| c.is_ascii_digit());
    let money = before.trim_end().ends_with(['$', '€', '£', '#', '+']);
    // `0432 123456` is a phone number, not two codes.
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let group = b == Some(' ') && digit(before.chars().rev().nth(1)) || a == Some(' ') && digit(next);
    !money
        && !group
        && !b.is_some_and(|c| glue(c) || dash(c))
        && !a.is_some_and(glue)
        && !a.is_some_and(|c| "-.,:".contains(c) && next.is_some_and(char::is_alphanumeric))
        && !after.trim_start().starts_with(['€', '$', '£', '%'])
}

fn plausible(code: &str, before: &str) -> bool {
    let digits = code.chars().filter(char::is_ascii_digit).count();
    let letters = code.chars().filter(char::is_ascii_uppercase).count();
    if letters > 0 {
        // A word in capitals is none.
        return digits > 0;
    }
    // A year, unless it follows a colon.
    let year = digits == 4 && code.len() == 4 && (code.starts_with("19") || code.starts_with("20"));
    !year || before.trim_end().ends_with(':')
}

#[cfg(test)]
mod tests {
    use super::find;

    #[test]
    fn codes() {
        for (subject, body, want) in [
            ("Cloudflare Access login code for proxy.example", "Your Cloudflare Access code\n\n498323\n\nThis code expires after 10 minutes or if you request a new code.\n\n101 Townsend Street, San Francisco 94107", "498323"),
            ("482913 is your verification code", "Hello", "482913"),
            ("Google Verification Code", "Dear user,\nUse this code: G-204518\nThank you", "204518"),
            ("Sign in", "Enter this code to sign in: 123 456. It is valid for 10 minutes.", "123456"),
            ("Il tuo codice", "Il tuo codice di verifica è 55120. Scade tra 5 minuti.", "55120"),
            ("Accesso", "Usa il codice per accedere:\n\n8841\n\nTrenitalia 2026", "8841"),
            ("Anmeldung", "Ihr Bestätigungscode lautet 771204.", "771204"),
            ("Connexion", "Votre code de vérification : 33 est faux, le bon est 904411", "904411"),
            ("Acceso", "Tu código de seguridad es 118822", "118822"),
            ("Your GitHub launch code", "Here's your GitHub launch code!\nContinue by entering the code below. Your one-time code is\n\n00417723\n", "00417723"),
            ("Steam", "Your sign-in code is\n\nK7MF2Q\n\nOr ignore this", "K7MF2Q"),
        ] {
            assert_eq!(find(subject, body).as_deref(), Some(want), "{subject}");
        }
    }

    #[test]
    fn no_codes() {
        for (subject, body) in [
            ("Order 123456", "Thanks for your order 123456. Total 1234 EUR"),
            ("20% off", "Use the following code at the checkout: SAVE2026X. Discount code: 445566"),
            ("Security update", "We changed how login works in 2026. Call 555 123 or visit https://x.example/verify/123456?code=998877"),
            ("Sale", "Use this code at checkout: SAVE26"),
            ("Your booking", "Your booking code: 889123. Security check opens at 1400."),
            ("Invoice", "Fattura 20260012, codice fiscale 12345678"),
            ("Login codes", "Never share your login code with anybody. Our phone: +39 0432 123456"),
        ] {
            assert_eq!(find(subject, body), None, "{subject}");
        }
    }
}
