use crate::helpers::*;

#[test]
fn invalid_owner() {
    TestCase::new(file!()).run("--validate");
}
