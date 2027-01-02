//! Aura's AI, the same one the phone asks: a model behind Aura's own server, with no key and nothing
//! about who asks.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const URL: &str = "https://round-math-d64e.toberto4000.workers.dev/ai";
const MODEL: &str = "@cf/openai/gpt-oss-120b";
const TRIES: u32 = 2;
const TIMEOUT: Duration = Duration::from_secs(60);
/// How long it is left alone once it failed: its daily quota is used up, most of the time, and
/// asking again only makes whoever asked wait.
const REST: Duration = Duration::from_secs(10 * 60);

static FAILED: Mutex<Option<Instant>> = Mutex::new(None);

pub fn resting() -> bool {
    let failed = *FAILED.lock().unwrap_or_else(|e| e.into_inner());
    failed.is_some_and(|at| at.elapsed() < REST)
}

/// It answered with this error, and not for the way it was asked.
pub fn note_failure(status: reqwest::StatusCode) {
    if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        *FAILED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }
}

/// `read` turns the answer into what is wanted, or `None` when it does not hold it.
pub async fn ask_for<T>(
    system: &str,
    user: &str,
    max_tokens: u32,
    read: impl Fn(&str) -> Option<T>,
) -> Result<T, String> {
    if resting() {
        return Err("the AI failed a moment ago".into());
    }
    let body = json!({
        "model": MODEL,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user },
        ],
        "temperature": 0.0,
        "max_tokens": max_tokens,
        "reasoning_effort": "low",
    })
    .to_string();
    let mut problem = String::new();
    for attempt in 1..=TRIES {
        let request = crate::http::client()
            .post(URL)
            .header("Content-Type", "application/json")
            .timeout(TIMEOUT)
            .body(body.clone());
        let answer = match request.send().await {
            Ok(answer) => answer,
            Err(e) if e.is_timeout() => return Err("the AI took too long".into()),
            Err(e) => {
                problem = e.without_url().to_string();
                wait(attempt, None).await;
                continue;
            }
        };
        let status = answer.status();
        if !status.is_success() {
            problem = format!("the AI answered HTTP {}", status.as_u16());
            if !(status.is_server_error() || matches!(status.as_u16(), 408 | 425 | 429)) {
                return Err(problem);
            }
            if attempt == TRIES {
                note_failure(status);
            }
            let after = answer.headers().get("retry-after");
            let after = after.and_then(|v| v.to_str().ok()?.parse().ok());
            wait(attempt, after).await;
            continue;
        }
        let text = answer.text().await.map_err(|e| e.without_url().to_string())?;
        return read_answer(&text, read).ok_or_else(|| "the AI gave no usable answer".into());
    }
    Err(problem)
}

async fn wait(attempt: u32, retry_after_secs: Option<u64>) {
    if attempt == TRIES {
        return;
    }
    let ms = retry_after_secs.map_or(1_000 * u64::from(attempt), |s| s * 1_000);
    tokio::time::sleep(Duration::from_millis(ms.min(10_000))).await;
}

/// This model sometimes leaves its answer in `reasoning` and the content empty.
fn read_answer<T>(body: &str, read: impl Fn(&str) -> Option<T>) -> Option<T> {
    let body: Value = serde_json::from_str(body).ok()?;
    let message = &body["choices"][0]["message"];
    let text = |field: &str| message[field].as_str().map(str::trim).filter(|t| !t.is_empty());
    read(text("content").or_else(|| text("reasoning"))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_may_come_as_reasoning() {
        let read = |body: &str| read_answer(body, |t| Some(t.to_owned()));
        let said = r#"{"choices":[{"message":{"content":" hola ","reasoning":"x"}}]}"#;
        assert_eq!(read(said).as_deref(), Some("hola"));
        let thought = r#"{"choices":[{"message":{"content":"","reasoning":"{}"}}]}"#;
        assert_eq!(read(thought).as_deref(), Some("{}"));
        assert_eq!(read(r#"{"choices":[]}"#), None);
    }
}
