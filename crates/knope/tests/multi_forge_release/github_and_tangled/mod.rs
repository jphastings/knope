use crate::helpers::{
    GitCommand::{Commit, Tag},
    TestCase,
};

/// Run a dry-run release for a repo configured for both GitHub and Tangled.
///
/// # Expected
///
/// A release is announced on GitHub, then the tag is published to Tangled.
#[test]
fn github_and_tangled_release() {
    TestCase::new(file!())
        .with_remote("https://tangled.org/alice.example.com/knope")
        .git(&[
            Commit("feat: Existing feature"),
            Tag("v1.0.0"),
            Commit("feat: New feature"),
        ])
        .run("release --dry-run");
}
