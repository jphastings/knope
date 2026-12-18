use super::identifier::Identifier;

pub(crate) const TANGLED_HOST: &str = "tangled.org";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Remote {
    pub(crate) host: String,
    pub(crate) path: RemotePath,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RemotePath {
    Named { owner: String, repo: String },
    RepoDid(String),
}

pub(crate) fn parse_remote(url: &str) -> Option<Remote> {
    let (host, path) = if let Some((_, rest)) = url.split_once("://") {
        let (authority, path) = rest.split_once('/')?;
        (authority.rsplit('@').next()?, path)
    } else {
        // scp-style: split at the first `:` after the `@` so DIDs keep their colons
        let (_, rest) = url.split_once('@')?;
        rest.split_once(':')?
    };
    if host.is_empty() || host.contains(char::is_whitespace) {
        return None;
    }

    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path).trim_matches('/');
    let segments: Vec<&str> = path.split('/').collect();
    let path = match segments.as_slice() {
        [did] if did.starts_with("did:") => RemotePath::RepoDid((*did).to_string()),
        [owner, repo] if !owner.is_empty() && !repo.is_empty() => RemotePath::Named {
            owner: owner.strip_prefix('@').unwrap_or(owner).to_string(),
            repo: (*repo).to_string(),
        },
        _ => return None,
    };
    Some(Remote {
        host: host.to_string(),
        path,
    })
}

/// Whether the remote's text names this owner and repo on Tangled, without resolving anything.
pub(crate) fn names_repo(remote: &Remote, owner: &Identifier, repo: &str) -> bool {
    remote.host == TANGLED_HOST
        && matches!(
            &remote.path,
            RemotePath::Named { owner: o, repo: r }
                if o.eq_ignore_ascii_case(&owner.to_string()) && r.eq_ignore_ascii_case(repo)
        )
}

pub(crate) struct RepoIdentity {
    pub(crate) owner_did: String,
    pub(crate) owner_handle: String,
    pub(crate) repo: String,
    pub(crate) repo_did: String,
    pub(crate) knot: String,
}

impl RepoIdentity {
    pub(crate) fn matches(&self, remote: &Remote) -> bool {
        if remote.host != TANGLED_HOST && remote.host != self.knot {
            return false;
        }
        match &remote.path {
            RemotePath::RepoDid(did) => *did == self.repo_did,
            RemotePath::Named { owner, repo } => {
                (owner.eq_ignore_ascii_case(&self.owner_did)
                    || owner.eq_ignore_ascii_case(&self.owner_handle))
                    && repo.eq_ignore_ascii_case(&self.repo)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(host: &str, owner: &str, repo: &str) -> Remote {
        Remote {
            host: host.into(),
            path: RemotePath::Named {
                owner: owner.into(),
                repo: repo.into(),
            },
        }
    }

    #[test]
    fn parses_named_remotes() {
        let expected = Some(named("tangled.org", "alice.example.com", "knope"));
        for url in [
            "https://tangled.org/alice.example.com/knope",
            "https://tangled.org/@alice.example.com/knope.git/",
            "git@tangled.org:alice.example.com/knope.git",
            "alice.example.com@tangled.org:alice.example.com/knope",
            "ssh://git@tangled.org/alice.example.com/knope",
        ] {
            assert_eq!(parse_remote(url), expected, "{url}");
        }
        assert_eq!(
            parse_remote("git@tangled.org:did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/knope"),
            Some(named(
                "tangled.org",
                "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa",
                "knope"
            ))
        );
    }

    #[test]
    fn parses_repo_did_remotes() {
        let expected = |host: &str| {
            Some(Remote {
                host: host.into(),
                path: RemotePath::RepoDid("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb".into()),
            })
        };
        assert_eq!(
            parse_remote("https://tangled.org/did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"),
            expected("tangled.org")
        );
        assert_eq!(
            parse_remote("git@tangled.org:did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"),
            expected("tangled.org")
        );
        assert_eq!(
            parse_remote(
                "https://x-tangled-token:secret@knot1.example.com/did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"
            ),
            expected("knot1.example.com")
        );
    }

    #[test]
    fn rejects_other_shapes() {
        for url in [
            "https://tangled.org/",
            "https://tangled.org/a/b/c",
            "not a url",
            "https://tangled.org/alice.example.com",
        ] {
            assert_eq!(parse_remote(url), None, "{url}");
        }
    }

    #[test]
    fn matches_by_handle_did_or_repo_did() {
        let target = RepoIdentity {
            owner_did: "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa".into(),
            owner_handle: "alice.example.com".into(),
            repo: "knope".into(),
            repo_did: "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb".into(),
            knot: "knot1.example.com".into(),
        };
        let matches = |url: &str| target.matches(&parse_remote(url).unwrap());
        assert!(matches("https://tangled.org/Alice.Example.com/Knope"));
        assert!(matches(
            "git@tangled.org:did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/knope"
        ));
        assert!(matches(
            "https://knot1.example.com/did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"
        ));
        assert!(!matches("https://tangled.org/bob.example.com/knope"));
        assert!(!matches("https://github.com/alice.example.com/knope"));
        assert!(!matches(
            "https://knot2.example.com/did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"
        ));
    }

    #[test]
    fn names_repo_compares_config_text_only() {
        let owner: Identifier = "alice.example.com".parse().unwrap();
        assert!(names_repo(
            &parse_remote("git@tangled.org:Alice.Example.com/knope").unwrap(),
            &owner,
            "knope"
        ));
        assert!(!names_repo(
            &parse_remote("https://tangled.org/did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap(),
            &owner,
            "knope"
        ));
        assert!(!names_repo(
            &parse_remote("https://knot1.example.com/alice.example.com/knope").unwrap(),
            &owner,
            "knope"
        ));
    }
}
