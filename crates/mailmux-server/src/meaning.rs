//! Search by meaning: a language model on the user's own hardware turns each
//! message into a vector in the background, newest mail first, and a search
//! into another one; the closest messages are the answer.

use std::time::{Duration, Instant};

use anyhow::Context;
use mailmux_core::{BlobHash, MessageId, ThreadId};
use mailmux_store::vectors::{self, Todo};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::watch;

use crate::error::{ApiError, ApiResult};
use crate::keys::blob_aad;
use crate::state::AppState;

const BATCH: i64 = 8;
/// How soon a new message can be found, at most.
const IDLE: Duration = Duration::from_secs(30);
/// Characters read per message: what it is about is said early, and longer
/// texts take longer and blur.
const MAX_CHARS: usize = 1500;
const MAX_QUERY: usize = 500;
/// A slow machine may take long for a batch, or to load the model.
const TIMEOUT: Duration = Duration::from_secs(300);
const QUERY_TIMEOUT: Duration = Duration::from_secs(20);

pub struct Embedder {
    http: reqwest::Client,
    url: String,
    model: String,
    /// Not in the admin's own network: gets no mail that a user keeps back.
    pub outside: bool,
}

#[derive(Debug)]
enum Failed {
    /// It answered that this input is no good.
    Refused(String),
    NoModel,
    Other(anyhow::Error),
}

#[derive(Deserialize)]
struct Answer {
    data: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    index: usize,
    embedding: Vec<f32>,
}

impl Embedder {
    pub fn new(url: &str, model: &str) -> anyhow::Result<Self> {
        // Mail goes to the configured address and nowhere else.
        let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy().timeout(TIMEOUT).build()?;
        let outside = !reqwest::Url::parse(url).is_ok_and(|u| crate::api::ai::own(&u));
        Ok(Self { http, outside, url: url.trim_end_matches('/').into(), model: model.into() })
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// Models are trained with set words around a question and a document.
    fn question(&self, q: &str) -> String {
        match self.family() {
            "embeddinggemma" => format!("task: search result | query: {q}"),
            "nomic-embed-text" => format!("search_query: {q}"),
            _ => q.into(),
        }
    }

    fn document(&self, title: &str, text: &str) -> String {
        match self.family() {
            "embeddinggemma" => format!("title: {} | text: {text}", if title.is_empty() { "none" } else { title }),
            "nomic-embed-text" => format!("search_document: {title}\n{text}"),
            _ => format!("{title}\n{text}"),
        }
    }

    fn family(&self) -> &str {
        let name = self.model.split(':').next().unwrap_or_default();
        name.rsplit('/').next().unwrap_or_default()
    }

    /// What is close enough to `best first` to be an answer. Something is
    /// always closest, also when no mail is about the question.
    pub fn good(&self, found: Vec<(ThreadId, MessageId, f64)>) -> Vec<(ThreadId, MessageId)> {
        // Measured: unrelated texts stay below 0.2 with this model.
        let floor = if self.family() == "embeddinggemma" { 0.2 } else { 0.0 };
        let best = found.first().map_or(0.0, |f| f.2);
        let least = (best * 0.6).max(floor);
        found.into_iter().take_while(|f| f.2 >= least).map(|f| (f.0, f.1)).collect()
    }

    async fn embed(&self, texts: &[String], timeout: Duration) -> Result<Vec<Option<Vec<f32>>>, Failed> {
        let send = async {
            let res = self.http.post(format!("{}/v1/embeddings", self.url)).timeout(timeout);
            let res = res.json(&json!({ "model": self.model, "input": texts })).send().await?;
            let status = res.status();
            anyhow::Ok((status, res.bytes().await?))
        };
        let (status, body) = send.await.map_err(Failed::Other)?;
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(Failed::NoModel);
        }
        if status == reqwest::StatusCode::BAD_REQUEST {
            return Err(Failed::Refused(String::from_utf8_lossy(&body).chars().take(200).collect()));
        }
        if !status.is_success() {
            return Err(Failed::Other(anyhow::anyhow!("answered {status}")));
        }
        let a: Answer = serde_json::from_slice(&body).map_err(|e| Failed::Other(e.into()))?;
        let mut out = vec![None; texts.len()];
        if a.data.len() != texts.len() {
            return Err(Failed::Other(anyhow::anyhow!("{} vectors for {} texts", a.data.len(), texts.len())));
        }
        for i in a.data {
            *out.get_mut(i.index).ok_or_else(|| Failed::Other(anyhow::anyhow!("index out of range")))? = vectors::unit(i.embedding);
        }
        Ok(out)
    }

    /// Has Ollama download the model.
    async fn pull(&self) -> anyhow::Result<()> {
        tracing::info!(model = self.model, "downloading the model for search by meaning");
        let res = self.http.post(format!("{}/api/pull", self.url)).timeout(Duration::from_secs(3600));
        let res = res.json(&json!({ "model": self.model, "stream": false })).send().await?;
        anyhow::ensure!(res.status().is_success(), "downloading {} answered {}", self.model, res.status());
        tracing::info!(model = self.model, "model ready");
        Ok(())
    }

    /// What to look for, for a request.
    pub async fn search_vector(&self, words: &str) -> ApiResult<Vec<f32>> {
        self.query(words).await.map_err(|err| {
            tracing::warn!(error = ?err, "the model for search by meaning did not answer");
            ApiError::Upstream("the model for search by meaning did not answer".into())
        })
    }

    async fn query(&self, q: &str) -> anyhow::Result<Vec<f32>> {
        let q = self.question(&q.chars().take(MAX_QUERY).collect::<String>());
        match self.embed(&[q], QUERY_TIMEOUT).await {
            Ok(mut v) => v.pop().flatten().context("empty vector"),
            Err(Failed::NoModel) => anyhow::bail!("the model is not there yet"),
            Err(Failed::Refused(e)) => anyhow::bail!("refused: {e}"),
            Err(Failed::Other(e)) => Err(e),
        }
    }
}

pub async fn run(st: AppState, mut shutdown: watch::Receiver<bool>) {
    let Some(e) = &st.embedder else { return };
    let mut failing = false;
    loop {
        let start = Instant::now();
        tokio::select! {
            _ = st.disk.room() => {}
            _ = shutdown.changed() => return,
        }
        let pause = tokio::select! {
            r = batch(&st, e) => match r {
                Ok(n) => {
                    if failing {
                        tracing::info!("search by meaning works again");
                    }
                    failing = false;
                    // Rest as long as it worked: searches and other
                    // programs need the processor too.
                    if n > 0 { start.elapsed() } else { IDLE }
                }
                Err(err) => {
                    if !failing {
                        tracing::warn!(error = ?err, "reading mail for search by meaning failed; trying again every minute");
                    }
                    failing = true;
                    Duration::from_secs(60)
                }
            },
            _ = shutdown.changed() => return,
        };
        tokio::select! {
            _ = tokio::time::sleep(pause) => {}
            _ = shutdown.changed() => return,
        }
    }
}

async fn batch(st: &AppState, e: &Embedder) -> anyhow::Result<usize> {
    let mut tx = st.store.system_tx().await?;
    let todo = vectors::todo(&mut tx, e.model(), BATCH, e.outside).await?;
    tx.commit().await?;
    let mut texts = Vec::new();
    for t in &todo {
        // An unreadable message still has its subject.
        let body = body(st, t).await.unwrap_or_else(|err| {
            tracing::debug!(message = %t.id.0, error = ?err, "message unreadable");
            String::new()
        });
        let empty = body.is_empty() && t.subject.trim().is_empty();
        texts.push((!empty).then(|| e.document(t.subject.trim(), &format!("{}\n{body}", t.from))));
    }
    let some: Vec<String> = texts.iter().flatten().cloned().collect();
    let mut made = match if some.is_empty() { Ok(vec![]) } else { e.embed(&some, TIMEOUT).await } {
        Ok(v) => v,
        Err(Failed::NoModel) => {
            e.pull().await?;
            return Ok(1);
        }
        Err(Failed::Other(err)) => return Err(err),
        // One of them is no good: find out which.
        Err(Failed::Refused(_)) => {
            let mut all = Vec::new();
            for s in &some {
                all.push(match e.embed(std::slice::from_ref(s), TIMEOUT).await {
                    Ok(mut v) => v.pop().flatten(),
                    Err(Failed::Refused(why)) => {
                        tracing::debug!(why, "message refused by the model");
                        None
                    }
                    Err(Failed::NoModel) => anyhow::bail!("the model is gone"),
                    Err(Failed::Other(err)) => return Err(err),
                });
            }
            all
        }
    }
    .into_iter();
    for (t, text) in todo.iter().zip(&texts) {
        let v = if text.is_some() { made.next().flatten() } else { None };
        let mut tx = st.store.user_tx(t.user).await?;
        vectors::put(&mut tx, t.id, e.model(), v.as_deref()).await?;
        tx.commit().await?;
    }
    Ok(todo.len())
}

async fn body(st: &AppState, t: &Todo) -> anyhow::Result<String> {
    let hash = BlobHash(t.blob_hash.clone());
    let ct = st.blobs.get(t.user, &hash).await?;
    let raw = st.keys.dek(&st.store, t.user).await?.decrypt(&ct, &blob_aad(t.user, &hash))?;
    Ok(tokio::task::spawn_blocking(move || own_words(&mailmux_mime::parse(&raw).text_body)).await?)
}

/// The start of a body without quoted lines, addresses of links and runs of
/// blanks.
fn own_words(text: &str) -> String {
    let mut out = String::new();
    let words = text.lines().filter(|l| !l.trim_start().starts_with('>')).flat_map(str::split_whitespace);
    for w in words.filter(|w| !w.contains("://")) {
        // Bytes, so at least as short as asked for.
        if out.len() + w.len() >= MAX_CHARS {
            break;
        }
        out.push_str(w);
        out.push(' ');
    }
    out.truncate(out.trim_end().len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::post;
    use axum::{Json, Router};
    use serde_json::Value;

    #[test]
    fn only_the_authors_own_words() {
        assert_eq!(own_words("Hi  Anna,\n\nsee https://a.example/x?y here\n> old text\n >> older\nBye"), "Hi Anna, see here Bye");
        assert!(own_words(&"parola ".repeat(1000)).len() < MAX_CHARS);
        assert_eq!(own_words(&"x".repeat(5000)), "");
    }

    #[test]
    fn knows_a_model_outside() {
        for (url, outside) in [("http://ollama:11434", false), ("http://192.168.1.5:11434/", false), ("https://api.example.com", true), ("nonsense", true)] {
            assert_eq!(Embedder::new(url, "m").unwrap().outside, outside, "{url}");
        }
    }

    #[test]
    fn far_ones_are_no_answer() {
        let e = Embedder::new("http://x/", "embeddinggemma:300m").unwrap();
        let ids: Vec<_> = (0..4).map(|_| (ThreadId(uuid::Uuid::new_v4()), MessageId(uuid::Uuid::new_v4()))).collect();
        let found = |s: &[f64]| s.iter().zip(&ids).map(|(s, i)| (i.0, i.1, *s)).collect::<Vec<_>>();
        assert_eq!(e.good(found(&[0.5, 0.31, 0.29])), ids[..2]);
        assert_eq!(e.good(found(&[0.25, 0.21, 0.19])), ids[..2]);
        assert!(e.good(found(&[0.13, 0.12])).is_empty());
        assert!(e.good(vec![]).is_empty());
    }

    #[tokio::test]
    async fn talks_to_an_embeddings_server() {
        let app = Router::new().route(
            "/v1/embeddings",
            post(|Json(q): Json<Value>| async move {
                let input = q["input"].as_array().unwrap().clone();
                let bad = |s: &str| input.iter().any(|i| i.as_str().unwrap().contains(s));
                match (q["model"].as_str().unwrap(), bad("bad"), bad("short")) {
                    ("none", ..) => (axum::http::StatusCode::NOT_FOUND, Json(json!({}))),
                    (_, true, _) => (axum::http::StatusCode::BAD_REQUEST, Json(json!({ "error": "too long" }))),
                    (_, _, true) => (axum::http::StatusCode::OK, Json(json!({ "data": [] }))),
                    // In any order.
                    _ => {
                        let data: Vec<Value> = (0..input.len()).rev().map(|i| json!({ "index": i, "embedding": [0, i, 0] })).collect();
                        (axum::http::StatusCode::OK, Json(json!({ "data": data })))
                    }
                }
            }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let e = Embedder::new(&url, "some-model").unwrap();
        let t = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // A vector of zeros points nowhere; the others have length 1.
        assert_eq!(e.embed(&t(&["a", "b", "c"]), TIMEOUT).await.unwrap(), [None, Some(vec![0.0, 1.0, 0.0]), Some(vec![0.0, 1.0, 0.0])]);
        assert!(matches!(e.embed(&t(&["a", "bad"]), TIMEOUT).await, Err(Failed::Refused(_))));
        assert!(matches!(e.embed(&t(&["short"]), TIMEOUT).await, Err(Failed::Other(_))));
        assert!(matches!(Embedder::new(&url, "none").unwrap().embed(&t(&["a"]), TIMEOUT).await, Err(Failed::NoModel)));
        assert!(e.query("a").await.is_err());
    }
}
