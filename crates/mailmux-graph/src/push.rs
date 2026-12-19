//! Change notifications (webhooks): one subscription per mailbox on
//! `me/messages`, so any change in any folder wakes the account's sync. The
//! notification carries no data Mailmux uses beyond "something changed";
//! the delta sync then fetches what did.

use chrono::{DateTime, Utc};
use mailmux_core::{PushRequest, PushSubscription};
use reqwest::Method;
use serde::Deserialize;
use serde_json::json;

use crate::api::{seg, Body, REQUEST_TIMEOUT};
use crate::error::GraphError;
use crate::GraphProvider;

/// Graph allows mail subscriptions of just under 7 days; renew well before.
pub const MAX_LIFETIME_MINUTES: i64 = 10_000;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubscriptionJson {
    id: String,
    expiration_date_time: String,
}

impl SubscriptionJson {
    fn into_core(self) -> Result<PushSubscription, GraphError> {
        let expires = DateTime::parse_from_rfc3339(&self.expiration_date_time)
            .map_err(|e| GraphError::Permanent(format!("bad subscription expiry: {e}")))?
            .with_timezone(&Utc);
        Ok(PushSubscription { id: self.id, expires })
    }
}

fn graph_time(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

impl GraphProvider {
    pub(crate) async fn subscribe(&self, req: &PushRequest<'_>) -> Result<PushSubscription, GraphError> {
        // Graph calls `notification_url` with a validation token before it answers.
        let body = json!({
            "changeType": "created,updated,deleted",
            "notificationUrl": req.notification_url,
            "lifecycleNotificationUrl": req.lifecycle_url,
            "resource": "me/messages",
            "expirationDateTime": graph_time(req.expires),
            "clientState": req.client_state,
        });
        let s: SubscriptionJson = self
            .api
            .send_json(Method::POST, "subscriptions", Body::Json(body), REQUEST_TIMEOUT)
            .await?;
        s.into_core()
    }

    pub(crate) async fn renew(&self, id: &str, expires: DateTime<Utc>) -> Result<PushSubscription, GraphError> {
        let s: SubscriptionJson = self
            .api
            .send_json(
                Method::PATCH,
                &format!("subscriptions/{}", seg(id)?),
                Body::Json(json!({ "expirationDateTime": graph_time(expires) })),
                REQUEST_TIMEOUT,
            )
            .await?;
        s.into_core()
    }

    pub(crate) async fn unsubscribe(&self, id: &str) -> Result<(), GraphError> {
        match self
            .api
            .send_json::<serde_json::Value>(Method::DELETE, &format!("subscriptions/{}", seg(id)?), Body::None, REQUEST_TIMEOUT)
            .await
        {
            Ok(_) | Err(GraphError::NotFound(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }
}

/// One entry of a notification POST (change or lifecycle event).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    pub subscription_id: String,
    #[serde(default)]
    pub client_state: Option<String>,
    /// `reauthorizationRequired`, `subscriptionRemoved` or `missed` on the
    /// lifecycle URL; absent for change notifications.
    #[serde(default)]
    pub lifecycle_event: Option<String>,
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(default)]
    value: Vec<Notification>,
}

/// Parse the body Graph posts to a notification or lifecycle URL.
pub fn parse_notifications(body: &[u8]) -> Result<Vec<Notification>, serde_json::Error> {
    Ok(serde_json::from_slice::<Envelope>(body)?.value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_change_and_lifecycle_notifications() {
        let body = br#"{"value":[
            {"subscriptionId":"s1","clientState":"secret","changeType":"created","resource":"Users/x/Messages/y",
             "subscriptionExpirationDateTime":"2026-12-22T10:00:00+00:00","tenantId":"t"},
            {"subscriptionId":"s1","clientState":"secret","lifecycleEvent":"reauthorizationRequired"}]}"#;
        let n = parse_notifications(body).unwrap();
        assert_eq!(n.len(), 2);
        assert_eq!(n[0].client_state.as_deref(), Some("secret"));
        assert_eq!(n[0].lifecycle_event, None);
        assert_eq!(n[1].lifecycle_event.as_deref(), Some("reauthorizationRequired"));
        assert!(parse_notifications(b"nope").is_err());
    }

    #[test]
    fn graph_times_have_seven_digit_fractions() {
        let s = SubscriptionJson { id: "s".into(), expiration_date_time: "2026-12-22T18:23:45.9356913Z".into() };
        assert_eq!(graph_time(s.into_core().unwrap().expires), "2026-12-22T18:23:45Z");
    }
}
