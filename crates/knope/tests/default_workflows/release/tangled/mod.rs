use crate::helpers::{
    GitCommand::{Commit, Tag},
    TestCase,
};

/// Run the default `release` workflow for a repo configured for Tangled.
///
/// # Expected
///
/// The generated workflow publishes the tag to Tangled.
#[test]
fn tangled_release() {
    TestCase::new(file!())
        .with_remote("https://tangled.org/alice.example.com/knope")
        .git(&[
            Commit("feat: Existing feature"),
            Tag("v1.0.0"),
            Commit("feat: New feature"),
        ])
        .run("release --dry-run");
}
