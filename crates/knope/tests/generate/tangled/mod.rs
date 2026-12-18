use crate::helpers::*;

#[test]
fn https_remote() {
    TestCase::new(file!())
        .with_remote("https://tangled.org/alice.example.com/knope")
        .run("--generate");
}

#[test]
fn ssh_remote_with_handle_user() {
    TestCase::new(file!())
        .with_remote("alice.example.com@tangled.org:alice.example.com/knope.git")
        .run("--generate");
}

#[test]
fn mixed_case_handle() {
    TestCase::new(file!())
        .with_remote("https://tangled.org/Alice.Example.com/knope")
        .run("--generate");
}
