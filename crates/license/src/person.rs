//! Whose device this is, as the license server counts people: one person has up to three devices, and
//! a shared license is two people with one device each. A person is a Google account.
//!
//! The server gets tags, never the email or the handle: each is hashed with the license key, so the
//! same account has other tags under another license. `LicensePerson.kt` on Android writes the same
//! text; the two must agree, or one person's phone and computer would count as two people.

use sha2::{Digest, Sha256};

fn tag(key: &str, kind: &str, value: &str) -> Option<String> {
    let value = value.trim().to_lowercase();
    if value.is_empty() || value == "undefined" || value == "null" {
        return None;
    }
    let hash = Sha256::digest(format!("aura-person:{}|{kind}:{value}", key.trim()));
    Some(hash[..16].iter().map(|b| format!("{b:02x}")).collect())
}

/// The tags of the account known by `names` (`kind:value`, as `profiles.rs` keeps them). Google
/// leaves some names out of some answers, so all that outlive a session go: one in common is the
/// same person. Empty when nobody is signed in.
pub fn tags(key: &str, names: &[String]) -> Vec<String> {
    // The email first: it is the one the server can tell the owner of a master key by.
    ["email", "sync", "handle"]
        .into_iter()
        .flat_map(|wanted| {
            names.iter().filter_map(move |name| name.split_once(':').filter(|(k, _)| *k == wanted))
        })
        // `channel||user` on a brand channel, `user||` on the personal one: both go, or one account
        // would be two people.
        .flat_map(|(kind, value)| value.split("||").map(move |value| (kind, value)))
        .filter_map(|(kind, value)| tag(key, if kind == "email" { "mail" } else { kind }, value))
        .take(8)
        .collect()
}

/// Whether `person` is somebody else than the `owner` a license came from by QR. With nobody signed
/// in, or no owner known, it is not. `LicensePerson.another` on Android.
pub fn another(owner: &[String], person: Option<&[String]>) -> bool {
    !owner.is_empty()
        && person.is_some_and(|p| !p.is_empty() && !p.iter().any(|tag| owner.contains(tag)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tags_are_the_ones_android_computes() {
        let names =
            ["session:ga-1", "handle:@ana", "email:Ana@Example.com ", "sync:123||", "name:Ana"];
        let names: Vec<String> = names.map(str::to_owned).to_vec();
        // The same three values as LicensePersonTest.kt.
        assert_eq!(
            tags("KEY-1", &names),
            [
                "c82f2e3a6808ebf881d977101793394e",
                "23d7e6c42e0e981311eea3a071612966",
                "566a86d70c90624cb904a0cfb0d37372"
            ]
        );
        assert_ne!(tags("KEY-2", &names), tags("KEY-1", &names));
    }

    #[test]
    fn a_brand_channel_is_the_same_person_as_the_account_behind_it() {
        let personal = tags("KEY-1", &["sync:123||".to_owned()]);
        let brand = tags("KEY-1", &["sync:777||123".to_owned()]);
        assert_eq!((personal.len(), brand.len()), (1, 2));
        assert!(brand.contains(&personal[0]));
    }

    #[test]
    fn a_session_with_no_name_is_nobody() {
        let names = ["session:ga-1", "sync:undefined", "email:null", "name:Ana"].map(str::to_owned);
        assert!(tags("KEY-1", &names).is_empty());
        assert!(tags("KEY-1", &[]).is_empty());
    }

    #[test]
    fn one_name_in_common_is_the_same_owner() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let owner = names(&["a", "b"]);
        assert!(another(&owner, Some(&names(&["c"]))));
        assert!(!another(&owner, Some(&names(&["c", "b"]))));
        assert!(!another(&owner, Some(&[])));
        assert!(!another(&owner, None));
        assert!(!another(&[], Some(&names(&["c"]))));
    }
}
