//! The user's Outlook calendars, with a consent of their own
//! ([`crate::oauth::CALENDAR_SCOPES`]). Events are plain Graph JSON.

use mailmux_core::ProviderError;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::{seg, Api, Body, Page, REQUEST_TIMEOUT};
use crate::error::GraphError;
use crate::oauth::CALENDAR_SCOPES;
use crate::GraphConfig;

/// Marks the events Mailmux made: which event of a calendar file it is, and
/// that file.
const KEY: &str = "String {6f0c1f0e-52a7-4f0b-9b7e-3f6f0d9c2a51} Name MailmuxKey";
const FILE: &str = "String {6f0c1f0e-52a7-4f0b-9b7e-3f6f0d9c2a51} Name MailmuxFile";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlookCalendar {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub can_edit: bool,
    #[serde(default)]
    pub is_default_calendar: bool,
}

/// One date of a series.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    pub id: String,
    /// In UTC, as `2026-07-01T07:00:00.0000000`.
    pub start: String,
}

pub struct CalendarClient {
    api: Api,
}

#[derive(Deserialize)]
struct Item {
    id: String,
    #[serde(default)]
    start: Option<Value>,
}

type Result<T> = std::result::Result<T, ProviderError>;

/// In a URL's query, between quotes.
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// What Exchange calls an event whose `uid` it did not make itself
/// (MS-OXCICAL 2.1.3.1.1.20.26).
fn wrapped(uid: &str) -> String {
    let mut data = b"vCal-Uid\x01\0\0\0".to_vec();
    data.extend(uid.as_bytes());
    data.push(0);
    let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02X}")).collect::<String>();
    format!("040000008200E00074C5B7101A82E008{}{}{}", "0".repeat(40), hex(&(data.len() as u32).to_le_bytes()), hex(&data))
}

impl CalendarClient {
    /// `cfg.refresh_token` is the calendar consent's.
    pub fn new(cfg: GraphConfig) -> Result<Self> {
        Ok(Self { api: Api::with_scopes(cfg, CALENDAR_SCOPES)? })
    }

    /// Signs in. Returns the refresh token to keep, when it is a new one.
    pub async fn sign_in(&self) -> Result<Option<String>> {
        self.api.access_token().await?;
        Ok(self.api.take_rotated())
    }

    async fn all(&self, path: &str, query: &[(&str, String)]) -> std::result::Result<Vec<Value>, GraphError> {
        let mut page: Page<Value> = self.api.get(path, query, None).await?;
        let mut out = std::mem::take(&mut page.value);
        while let Some(l) = page.next_link.take() {
            page = self.api.get_link(&l, None).await?;
            out.append(&mut page.value);
        }
        Ok(out)
    }

    /// The calendars events can be added to, the user's main one first.
    pub async fn calendars(&self) -> Result<Vec<OutlookCalendar>> {
        let query = [("$select", "id,name,canEdit,isDefaultCalendar".to_string()), ("$top", "100".into())];
        let found = self.all("me/calendars", &query).await?;
        let mut out: Vec<OutlookCalendar> = found.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect();
        out.retain(|c| c.can_edit);
        out.sort_by_key(|c| !c.is_default_calendar);
        Ok(out)
    }

    /// The name of the time zone the user's mailbox is set to.
    pub async fn time_zone(&self) -> Result<String> {
        let v: Value = self.api.get("me/mailboxSettings", &[], None).await?;
        let zone = v["timeZone"].as_str().filter(|z| !z.is_empty());
        Ok(zone.ok_or_else(|| GraphError::Permanent("the mailbox names no time zone".into()))?.to_string())
    }

    /// The events made for `key`, and the calendar file they came from.
    pub async fn find(&self, calendar: &str, key: &str) -> Result<(Vec<String>, Option<String>)> {
        let filter = format!("singleValueExtendedProperties/Any(ep: ep/id eq {} and ep/value eq {})", quoted(KEY), quoted(key));
        let query = [("$filter", filter), ("$select", "id".into()), ("$top", "50".into())];
        let found = self.all(&format!("me/calendars/{}/events", seg(calendar)?), &query).await?;
        let ids: Vec<String> = found.iter().filter_map(|e| Some(e["id"].as_str()?.to_string())).collect();
        let Some(first) = ids.first() else { return Ok((ids, None)) };
        // Lists shorten long values.
        let expand = format!("singleValueExtendedProperties($filter=id eq {})", quoted(FILE));
        let one: Value = self.api.get(&format!("me/events/{}", seg(first)?), &[("$select", "id".into()), ("$expand", expand)], None).await?;
        let file = one["singleValueExtendedProperties"][0]["value"].as_str().map(str::to_string);
        Ok((ids, file))
    }

    /// Whether Exchange put the event with this `uid` in the user's calendar
    /// itself, from an invitation.
    pub async fn has_uid(&self, uid: &str) -> Result<bool> {
        let filter = format!("iCalUId eq {} or iCalUId eq {}", quoted(uid), quoted(&wrapped(uid)));
        match self.all("me/events", &[("$filter", filter), ("$select", "id".into())]).await {
            Ok(v) => Ok(!v.is_empty()),
            Err(GraphError::Permanent(e)) => {
                tracing::debug!(error = %e, "Outlook could not look for an event");
                Ok(false)
            }
            Err(e) => Err(e.into()),
        }
    }

    fn marked(mut event: Value, key: &str, file: &str) -> Value {
        event["singleValueExtendedProperties"] = json!([{ "id": KEY, "value": key }, { "id": FILE, "value": file }]);
        event
    }

    /// Returns the event's id.
    pub async fn create(&self, calendar: &str, event: Value, key: &str, file: &str) -> Result<String> {
        let body = Body::Json(Self::marked(event, key, file));
        let made: Item = self.api.send_json(Method::POST, &format!("me/calendars/{}/events", seg(calendar)?), body, REQUEST_TIMEOUT).await?;
        Ok(made.id)
    }

    pub async fn update(&self, id: &str, event: Value, key: &str, file: &str) -> Result<()> {
        self.change(id, Self::marked(event, key, file)).await
    }

    /// Changes one event, or one date of a series.
    pub async fn change(&self, id: &str, event: Value) -> Result<()> {
        let _: Value = self.api.send_json(Method::PATCH, &format!("me/events/{}", seg(id)?), Body::Json(event), REQUEST_TIMEOUT).await?;
        Ok(())
    }

    /// Deletes one event, or one date of a series.
    pub async fn delete(&self, id: &str) -> Result<()> {
        match self.api.send_json::<Value>(Method::DELETE, &format!("me/events/{}", seg(id)?), Body::None, REQUEST_TIMEOUT).await {
            Ok(_) | Err(GraphError::NotFound(_)) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// The dates of a series between two times in UTC (`2026-07-01T07:00:00Z`).
    pub async fn occurrences(&self, id: &str, from: &str, to: &str) -> Result<Vec<Occurrence>> {
        let query =
            [("startDateTime", from.to_string()), ("endDateTime", to.into()), ("$select", "id,start".into()), ("$top", "500".into())];
        let found = self.all(&format!("me/events/{}/instances", seg(id)?), &query).await?;
        let read = |v: Value| {
            let i: Item = serde_json::from_value(v).ok()?;
            Some(Occurrence { start: i.start?["dateTime"].as_str()?.to_string(), id: i.id })
        };
        Ok(found.into_iter().filter_map(read).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exchange_identifiers() {
        // "040000008200E00074C5B7101A82E008", 4 + 8 + 8 zero bytes, the size.
        let w = wrapped("a");
        assert_eq!(w, "040000008200E00074C5B7101A82E00800000000000000000000000000000000000000000E0000007643616C2D55696401000000".to_string() + "6100");
        assert_eq!(quoted("o'x"), "'o''x'");
    }
}
