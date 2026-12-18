use crate::helpers::*;

#[test]
fn did_owner() {
    TestCase::new(file!())
        .with_remote("git@tangled.org:did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/knope")
        .run("--generate");
}
