---
title: "Tangled"
---

Details needed to use steps that reference [Tangled](https://tangled.org) repositories.

## Example

```toml
# knope.toml

[tangled]
owner = "alice.example.com"
repo = "knope"
```

`owner` is the handle or DID of the account that owns the repository.
`knope --generate` fills this in from a Tangled Git remote.

## Login

The first time you use a step which requires this config,
you will be prompted for your atproto identifier and an [app password](https://bsky.app/settings/app-passwords),
which Knope stores so it can act on your behalf.
To bypass the prompts, set the `TANGLED_IDENTIFIER` and `TANGLED_APP_PASSWORD` environment variables.

## Not supported yet

- Private repositories.
- SHA-256 repositories. Knope can't open SHA-256 Git repositories yet; repositories created on tangled.org use SHA-1.
