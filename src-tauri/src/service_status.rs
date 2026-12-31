//! Whether what Aura needs is answering: Settings ▸ About ▸ Service status.

use std::time::{Duration, Instant};

const SERVICES: [(&str, &str); 3] = [
    ("catalog", "https://music.youtube.com/"),
    ("covers", "https://aura-edge.toberto4000.workers.dev/"),
    ("aura", license::backend::BASE),
];

#[derive(serde::Serialize)]
pub struct Service {
    id: &'static str,
    /// How long it took to answer. `None`: it did not.
    ms: Option<u64>,
}

/// A page that is not there, or that takes no such request, is still a server that answers.
fn answers(status: u16) -> bool {
    status < 500
}

async fn ask(id: &'static str, url: &str) -> Service {
    let since = Instant::now();
    let reply = crate::http::client().head(url).timeout(Duration::from_secs(10)).send().await;
    let up = reply.is_ok_and(|r| answers(r.status().as_u16()));
    Service { id, ms: up.then(|| since.elapsed().as_millis() as u64) }
}

#[tauri::command]
pub async fn service_status() -> Vec<Service> {
    futures_util::future::join_all(SERVICES.map(|(id, url)| ask(id, url))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_broken_server_counts_as_down() {
        assert!(answers(200) && answers(302) && answers(404) && answers(405));
        assert!(!answers(500) && !answers(503) && !answers(530));
    }
}
