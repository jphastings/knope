use crate::helpers::*;

#[test]
fn repo_did_remote() {
    TestCase::new(file!())
        .with_remote("https://tangled.org/did:plc:bbbbbbbbbbbbbbbbbbbbbbbb")
        .run("--generate");
}
