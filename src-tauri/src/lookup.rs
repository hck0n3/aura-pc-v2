//! How Aura looks things up on YouTube Music by itself: for a music request and for the smart queue.

use std::future::Future;
use std::sync::Mutex;

use innertube::models::browse::SearchSuggestions;
use innertube::{Error, InnerTube, Locale, YouTubeClient};
use tokio::time::{timeout, Duration, Instant};

use crate::db::Db;

/// An answer comes in about one second.
const ANONYMOUS_WAIT: Duration = Duration::from_secs(4);
pub const LOOKUP_WAIT: Duration = Duration::from_secs(9);
/// How long the anonymous searches are left alone after one was refused, when there is an account.
const REFUSED_FOR: Duration = Duration::from_secs(30 * 60);
/// The same with none: asking on only makes everyone wait, and keeps YouTube refusing.
const REST: Duration = Duration::from_secs(2 * 60);

/// How long YouTube Music is left alone after refusing suggestions: one more question per letter only
/// keeps it refusing.
const TYPING_REST: Duration = Duration::from_secs(30);

/// What YouTube Music offers while a search is typed.
pub async fn while_typing(
    it: &InnerTube,
    client: &YouTubeClient,
    db: &Db,
    text: &str,
) -> Result<SearchSuggestions, Error> {
    static REFUSED: Mutex<Option<Instant>> = Mutex::new(None);
    let refused = || REFUSED.lock().unwrap_or_else(|e| e.into_inner());
    if refused().is_some_and(|at| at.elapsed() < TYPING_REST) {
        return Err(Error::Other("YouTube refused suggestions a moment ago".into()));
    }
    let answer = it.suggestions_while_typing(client, text, locale(db)).await;
    *refused() = answer.is_err().then(Instant::now);
    answer
}

static REFUSED: Mutex<Option<Instant>> = Mutex::new(None);

pub fn refuse() {
    *REFUSED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}

fn refused_within(time: Duration) -> bool {
    REFUSED.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|at| at.elapsed() < time)
}

/// A lookup that is over in this time, one way or the other.
pub async fn within<T, F>(
    wait: Duration,
    it: &InnerTube,
    lookup: impl Fn(InnerTube) -> F,
) -> Result<T, Error>
where
    F: Future<Output = Result<T, Error>>,
{
    // Waiting for the session to heal would take longer than the whole lookup has.
    let answer = timeout(wait, innertube::without_healing(lookup(it.clone()))).await;
    answer.unwrap_or_else(|_| Err(Error::Other("no answer".into())))
}

/// A search nobody typed: with no account, so that it stays out of the account's search history,
/// and with it when YouTube does not answer that. YouTube limits the anonymous ones by address,
/// slowly: it can take many seconds to refuse each.
pub async fn ask<T, F>(
    anonymous: &InnerTube,
    account: Option<&InnerTube>,
    search: impl Fn(InnerTube) -> F,
) -> Result<T, Error>
where
    F: Future<Output = Result<T, Error>>,
{
    let rest = if account.is_some() { REFUSED_FOR } else { REST };
    let mut answer = Err(Error::Other("YouTube refused a search a moment ago".into()));
    if !refused_within(rest) {
        answer = within(ANONYMOUS_WAIT, anonymous, &search).await;
        if let Err(e) = &answer {
            tracing::warn!(error = %e, account = account.is_some(), "an anonymous search was refused");
            refuse();
        }
    }
    match account {
        Some(account) if answer.is_err() => within(LOOKUP_WAIT, account, search).await,
        _ => answer,
    }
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

    #[tokio::test]
    async fn a_refused_search_is_made_as_the_account_and_so_are_the_next() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let session = innertube::Session {
            cookie: Some("SAPISID=x".into()),
            ..innertube::Session::default()
        };
        let it = InnerTube::new(session, None).unwrap();
        let account = it.as_account_in(Locale { hl: "es".into(), gl: "HN".into() });
        assert!(account.is_some());
        // Only the first question, the one without the account, is refused.
        let asked = AtomicUsize::new(0);
        let search = |_| {
            let n = asked.fetch_add(1, Ordering::Relaxed);
            async move {
                if n == 0 {
                    Err(Error::Other("403".into()))
                } else {
                    Ok(n)
                }
            }
        };
        assert_eq!(ask(&it, account.as_ref(), search).await.ok(), Some(1));
        assert_eq!(ask(&it, account.as_ref(), search).await.ok(), Some(2));
    }
}
