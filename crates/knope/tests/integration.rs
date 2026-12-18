//! Integration tests that exercise Knope workflows against real GitHub, Gitea and Tangled APIs.
//!
//! These tests are `#[ignore]`d by default and only run in dedicated CI jobs
//! where the required secrets (tokens, repo config) are available.
//!
//! Run with: `mise run integration-test`
//!
//! Required environment variables:
//!
//! **GitHub tests:**
//! - `KNOPE_INTEGRATION_GITHUB_TOKEN` — A GitHub fine-grained personal access token for
//!   the test repository, with the permissions documented in `CONTRIBUTING.md`
//! - `KNOPE_INTEGRATION_GITHUB_OWNER` — Owner of the test repository (user or org)
//! - `KNOPE_INTEGRATION_GITHUB_REPO`  — Name of the test repository
//!
//! **Gitea tests:**
//! - `KNOPE_INTEGRATION_GITEA_TOKEN` — A Gitea/Codeberg personal access token
//! - `KNOPE_INTEGRATION_GITEA_HOST`  — Gitea instance URL (e.g. `https://codeberg.org`)
//! - `KNOPE_INTEGRATION_GITEA_OWNER` — Owner of the test repository
//! - `KNOPE_INTEGRATION_GITEA_REPO`  — Name of the test repository
//!
//! **Tangled tests** (these push a branch, a tag and artifacts to a public test repository):
//! - `KNOPE_INTEGRATION_TANGLED_IDENTIFIER`   — Handle or DID of an account that can push to
//!   the test repository
//! - `KNOPE_INTEGRATION_TANGLED_APP_PASSWORD` — An app password for that account
//! - `KNOPE_INTEGRATION_TANGLED_OWNER`        — Owner (handle or DID) of the test repository
//! - `KNOPE_INTEGRATION_TANGLED_REPO`         — Name of the test repository

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod integration_gitea;
mod integration_github;
mod integration_helpers;
mod integration_tangled;
