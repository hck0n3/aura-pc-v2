//! The requests to the stores, behind a trait so the rules can be tested without a network.

use std::future::Future;
use std::time::Duration;

/// Desktop Chrome: the store pages and Spotify's web API are read as a browser reads them.
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Clone, Debug, Default)]
pub struct Request {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    /// A JSON body makes it a POST.
    pub body: Option<String>,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Self {
        Self { url: url.into(), ..Self::default() }
    }
}

#[derive(Clone, Debug)]
pub struct Answer {
    pub status: u16,
    pub body: String,
}

impl Answer {
    pub fn ok(self) -> Option<String> {
        (200..300).contains(&self.status).then_some(self.body)
    }
}

pub trait Web: Send + Sync {
    /// `None` when nothing answered.
    fn send(&self, request: Request) -> impl Future<Output = Option<Answer>> + Send;
}

impl Web for reqwest::Client {
    async fn send(&self, r: Request) -> Option<Answer> {
        let mut b = match r.body {
            Some(body) => self.post(&r.url).header("Content-Type", "application/json").body(body),
            None => self.get(&r.url),
        };
        b = b.timeout(Duration::from_secs(15));
        if !r.headers.iter().any(|(name, _)| *name == "User-Agent") {
            b = b.header("User-Agent", UA);
        }
        for (name, value) in r.headers {
            b = b.header(name, value);
        }
        let answer = b.send().await.ok()?;
        let status = answer.status().as_u16();
        Some(Answer { status, body: answer.text().await.ok()? })
    }
}
