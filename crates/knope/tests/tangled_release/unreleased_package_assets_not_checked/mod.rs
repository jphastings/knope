use crate::helpers::{
    GitCommand::{Commit, Tag},
    TestCase,
};

#[test]
fn unreleased_package_assets_not_checked() {
    TestCase::new(file!())
        .with_remote("https://tangled.org/alice.example.com/knope")
        .git(&[
            Commit("feat: Existing feature"),
            Tag("first/v1.2.3"),
            Tag("second/v0.4.6"),
            Commit("feat!: New breaking feature"),
            Tag("second/v0.5.0"),
        ])
        .run("release --dry-run");
}
