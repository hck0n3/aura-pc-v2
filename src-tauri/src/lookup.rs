//! How Aura looks things up on YouTube Music by itself: for a music request and for the smart queue.

use std::future::Future;
use std::sync::Mutex;

use innertube::models::browse::SearchSuggestions;
use innertube::{Error, InnerTube, Locale, YouTubeClient};
use tokio::time::{timeout, Duration, Instant};

use crate::db::Db;

/// An answer comes in about one second.
pub const ANONYMOUS_WAIT: Duration = Duration::from_secs(4);
const LOOKUP_WAIT: Duration = Duration::from_secs(9);
/// How long the anonymous lookups are left alone after one was refused.
const REFUSED_FOR: Duration = Duration::from_secs(30 * 60);

/// What YouTube offers while a search is typed.
pub async fn while_typing(
    it: &InnerTube,
    client: &YouTubeClient,
    db: &Db,
    text: &str,
) -> Result<SearchSuggestions, Error> {
    it.suggestions_while_typing(client, text, locale(db)).await
}

/// One lookup: with no account, so that it stays out of the account's search history, and with it
/// when YouTube does not answer that. YouTube limits the anonymous ones by address, slowly: it can
/// take many seconds to refuse each.
pub async fn ask<T, F>(
    anonymous: &InnerTube,
    account: Option<&InnerTube>,
    lookup: impl Fn(InnerTube) -> F,
) -> Result<T, Error>
where
    F: Future<Output = Result<T, Error>>,
{
    static REFUSED: Mutex<Option<Instant>> = Mutex::new(None);
    let refused = || REFUSED.lock().unwrap_or_else(|e| e.into_inner());
    let within = |wait: Duration, it: &InnerTube| {
        // Waiting for the session to heal would take longer than the whole lookup has.
        let answer = timeout(wait, innertube::without_healing(lookup(it.clone())));
        async move { answer.await.unwrap_or_else(|_| Err(Error::Other("no answer".into()))) }
    };
    let Some(account) = account else { return within(LOOKUP_WAIT, anonymous).await };
    if !refused().is_some_and(|at| at.elapsed() < REFUSED_FOR) {
        match within(ANONYMOUS_WAIT, anonymous).await {
            Ok(answer) => return Ok(answer),
            Err(e) => {
                tracing::warn!(error = %e, "a lookup goes on as the account");
                *refused() = Some(Instant::now());
            }
        }
    }
    within(LOOKUP_WAIT, account).await
}

/// The app's language and the computer's country: "rock de los 80" in English finds other lists, and
/// a country has its own charts. The pages of the app ask in English.
pub fn locale(db: &Db) -> Locale {
    let system = sys_locale::get_locale();
    locale_from(db.get_setting("locale").as_deref(), system.as_deref())
}

fn locale_from(app: Option<&str>, system: Option<&str>) -> Locale {
    let system: Vec<&str> = system.unwrap_or_default().split(['-', '_', '.']).collect();
    let mut subtags = system.iter().skip(1);
    let country = subtags.find(|t| t.len() == 2 && t.bytes().all(|b| b.is_ascii_uppercase()));
    let hl = match app.filter(|l| !l.is_empty()).unwrap_or(system[0]) {
        "" => "en",
        "zh_Hans" => "zh-CN",
        "zh_Hant" => "zh-TW",
        "he" => "iw",
        other => other.split(['-', '_']).next().unwrap_or(other),
    };
    Locale { gl: country.map_or("US", |c| c).into(), hl: hl.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_in_the_listeners_language_and_country() {
        let of = |app, system| {
            let l = locale_from(app, system);
            format!("{}/{}", l.hl, l.gl)
        };
        assert_eq!(of(Some("es"), Some("es-HN")), "es/HN");
        assert_eq!(of(Some("pt_BR"), Some("en-US")), "pt/US");
        assert_eq!(of(None, Some("zh-Hans-CN")), "zh/CN");
        assert_eq!(of(None, None), "en/US");
    }
}
