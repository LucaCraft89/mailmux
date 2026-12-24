//! Compares the server's clock with a public time server. A wrong clock
//! refuses two-factor codes and sign-ins and sends scheduled mail at the
//! wrong time, without saying why. Mailmux cannot set the clock: it tells
//! the admins.

use std::time::Duration;

use chrono::{DateTime, Utc};
use tokio::net::UdpSocket;
use tokio::sync::watch;

use crate::state::AppState;

const EVERY: Duration = Duration::from_secs(6 * 3600);
/// While it is wrong, so that the warning goes soon after it is put right.
const EVERY_WRONG: Duration = Duration::from_secs(60);
const PATIENCE: Duration = Duration::from_secs(5);
/// Two-factor codes stand about this much.
const LIMIT_MS: i64 = 30_000;
/// A slow answer says little about the time.
const MAX_ROUND_TRIP_MS: i64 = 2_000;
/// Seconds from 1900 (NTP) to 1970.
const EPOCH: i64 = 2_208_988_800;

/// Seconds the clock is ahead (behind: negative); 0 when it is right.
pub struct Clock(watch::Sender<i64>);

impl Default for Clock {
    fn default() -> Self {
        Self(watch::Sender::new(0))
    }
}

impl Clock {
    pub fn subscribe(&self) -> watch::Receiver<i64> {
        self.0.subscribe()
    }
}

fn to_ntp(t: DateTime<Utc>) -> [u8; 8] {
    let secs = (t.timestamp() + EPOCH) as u32; // wraps in 2036, as NTP does
    let frac = ((u64::from(t.timestamp_subsec_nanos().min(999_999_999)) << 32) / 1_000_000_000) as u32;
    ((u64::from(secs) << 32) | u64::from(frac)).to_be_bytes()
}

/// Milliseconds since 1970, in the 136-year era nearest to `near`.
fn from_ntp(b: &[u8], near: DateTime<Utc>) -> i64 {
    let v = b.iter().take(8).fold(0u64, |v, x| (v << 8) | u64::from(*x));
    let near = near.timestamp() + EPOCH;
    let secs = near + i64::from(((v >> 32) as u32).wrapping_sub(near as u32) as i32);
    (secs - EPOCH) * 1000 + (((v & 0xffff_ffff) * 1000) >> 32) as i64
}

/// How many milliseconds the clock is ahead, from a time server's answer to a
/// question sent at `sent`; None if it is no use.
fn ahead(answer: &[u8], sent: DateTime<Utc>, got: DateTime<Utc>) -> Option<i64> {
    let ok = answer.len() >= 48
        && answer[0] & 7 == 4 // from a server
        && answer[0] >> 6 != 3 // which knows the time itself
        && (1..16).contains(&answer[1])
        && answer[24..32] == to_ntp(sent);
    if !ok {
        return None;
    }
    let (t0, t3) = (sent.timestamp_millis(), got.timestamp_millis());
    let (t1, t2) = (from_ntp(&answer[32..40], sent), from_ntp(&answer[40..48], sent));
    (0..=MAX_ROUND_TRIP_MS).contains(&((t3 - t0) - (t2 - t1))).then_some(((t0 - t1) + (t3 - t2)) / 2)
}

async fn ask(server: &str) -> anyhow::Result<Option<i64>> {
    let addr = tokio::net::lookup_host(server).await?.next().ok_or_else(|| anyhow::anyhow!("no address"))?;
    let socket = UdpSocket::bind(if addr.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" }).await?;
    socket.connect(addr).await?;
    let mut question = [0u8; 48];
    question[0] = 4 << 3 | 3; // version 4, client
    let sent = Utc::now();
    question[40..].copy_from_slice(&to_ntp(sent));
    socket.send(&question).await?;
    let mut answer = [0u8; 128];
    let n = socket.recv(&mut answer).await?;
    Ok(ahead(&answer[..n], sent, Utc::now()))
}

/// None when there is no telling. A clock that seems wrong is looked at twice.
async fn measure(server: &str) -> Option<i64> {
    let once = || async {
        match tokio::time::timeout(PATIENCE, ask(server)).await {
            Ok(Ok(ms)) => ms,
            Ok(Err(e)) => {
                tracing::debug!(error = %e, "cannot ask the time server");
                None
            }
            Err(_) => None,
        }
    };
    let ms = once().await?;
    if ms.abs() < LIMIT_MS {
        return Some(0);
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    let again = once().await?;
    ((again - ms).abs() < LIMIT_MS / 2).then_some(again / 1000)
}

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    let Some(server) = st.config.time_server.clone() else { return };
    let server = if server.contains(':') { server } else { format!("{server}:123") };
    let mut wait = Duration::from_secs(10);
    loop {
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = shutdown.changed() => return,
        }
        let before = *st.clock.0.borrow();
        let now = measure(&server).await.unwrap_or(before);
        // It drifts: news only when it matters.
        if (now == 0) != (before == 0) || (now - before).abs() > 60 {
            if now == 0 {
                tracing::info!("the clock is right again");
            } else {
                tracing::warn!(ahead_secs = now, "the server's clock is wrong");
            }
            st.clock.0.send_replace(now);
        }
        wait = if now == 0 { EVERY } else { EVERY_WRONG };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(sent: DateTime<Utc>, server: DateTime<Utc>) -> [u8; 48] {
        let mut a = [0u8; 48];
        a[0] = 4 << 3 | 4;
        a[1] = 3;
        a[24..32].copy_from_slice(&to_ntp(sent));
        a[32..40].copy_from_slice(&to_ntp(server));
        a[40..48].copy_from_slice(&to_ntp(server));
        a
    }

    #[test]
    fn works_out_how_wrong_the_clock_is() {
        let ms = chrono::Duration::milliseconds;
        for at in ["2026-12-24T12:00:00.250Z", "2036-02-07T06:28:20Z", "2050-01-01T00:00:00Z"] {
            let sent: DateTime<Utc> = at.parse().unwrap();
            for off in [0, 90_000, -90_000, 86_400_000 * 3000] {
                // 40 ms each way; the clock is `off` ahead of the server.
                let a = answer(sent, sent + ms(40) - ms(off));
                let got = ahead(&a, sent, sent + ms(80)).unwrap();
                assert!((got - off).abs() <= 2, "{at} {off} {got}");
            }
        }
    }

    #[test]
    fn answers_that_are_no_use() {
        let sent = Utc::now();
        let later = sent + chrono::Duration::milliseconds(50);
        let good = answer(sent, sent);
        assert!(ahead(&good, sent, later).is_some());
        assert!(ahead(&good[..47], sent, later).is_none());
        assert!(ahead(&good, sent - chrono::Duration::seconds(1), later).is_none(), "to another question");
        assert!(ahead(&good, sent, sent + chrono::Duration::seconds(5)).is_none(), "too slow");
        for (i, v) in [(0, 4 << 3 | 3), (0, 0xe4), (1, 0), (1, 16)] {
            let mut bad = good;
            bad[i] = v;
            assert!(ahead(&bad, sent, later).is_none());
        }
    }
}
