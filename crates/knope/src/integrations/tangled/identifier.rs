use std::{fmt, str::FromStr};

use miette::Diagnostic;
use serde::{Deserialize, Serialize};

/// An atproto account reference: a handle (stored lowercased) or a DID.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) enum Identifier {
    Handle(String),
    Did(String),
}

#[derive(Debug, Diagnostic, thiserror::Error)]
#[error("`{0}` is not a valid atproto handle or DID")]
#[diagnostic(
    code(tangled::invalid_identifier),
    help("Use a handle like `alice.example.com` or a DID like `did:plc:…`.")
)]
pub(crate) struct InvalidIdentifier(pub(crate) String);

impl FromStr for Identifier {
    type Err = InvalidIdentifier;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        if is_did(s) {
            Ok(Self::Did(s.to_string()))
        } else if is_handle(s) {
            Ok(Self::Handle(s.to_ascii_lowercase()))
        } else {
            Err(InvalidIdentifier(s.to_string()))
        }
    }
}

impl TryFrom<String> for Identifier {
    type Error = InvalidIdentifier;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl From<Identifier> for String {
    fn from(value: Identifier) -> Self {
        match value {
            Identifier::Handle(text) | Identifier::Did(text) => text,
        }
    }
}

impl fmt::Display for Identifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Handle(text) | Self::Did(text) => f.write_str(text),
        }
    }
}

fn is_did(s: &str) -> bool {
    if let Some(id) = s.strip_prefix("did:plc:") {
        id.len() == 24 && id.chars().all(|c| matches!(c, 'a'..='z' | '2'..='7'))
    } else if let Some(host) = s.strip_prefix("did:web:") {
        let (name, port) = host.split_once("%3A").unwrap_or((host, "0"));
        !name.is_empty()
            && !port.is_empty()
            && port.chars().all(|c| c.is_ascii_digit())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    } else {
        false
    }
}

fn is_handle(s: &str) -> bool {
    if s.len() > 253 {
        return false;
    }
    let labels: Vec<&str> = s.split('.').collect();
    let valid_label = |label: &&str| {
        (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    labels.len() >= 2
        && labels.iter().all(valid_label)
        && labels
            .last()
            .is_some_and(|tld| tld.starts_with(|c: char| c.is_ascii_alphabetic()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_handles_and_dids() {
        assert_eq!(
            "alice.example.com".parse::<Identifier>().unwrap(),
            Identifier::Handle("alice.example.com".into())
        );
        assert_eq!(
            "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"
                .parse::<Identifier>()
                .unwrap(),
            Identifier::Did("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa".into())
        );
        assert_eq!(
            "did:web:example.com".parse::<Identifier>().unwrap(),
            Identifier::Did("did:web:example.com".into())
        );
    }

    #[test]
    fn identifier_lowercases_handles() {
        assert_eq!(
            " Alice.Example.COM\n"
                .parse::<Identifier>()
                .unwrap()
                .to_string(),
            "alice.example.com"
        );
    }

    #[test]
    fn rejects_everything_else() {
        for bad in [
            "",
            "alice",
            "knope-dev",
            "alice.123",
            "-alice.example.com",
            "alice@example.com",
            "did:plc:short",
            "did:plc:AAAAAAAAAAAAAAAAAAAAAAAA",
            "did:key:z6Mkexample",
            "did:web:",
        ] {
            assert!(
                bad.parse::<Identifier>().is_err(),
                "{bad:?} should be rejected"
            );
        }
    }
}
