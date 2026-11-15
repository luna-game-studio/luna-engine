# Conventions

## Source text

Code comments, log and error messages, and test names describe behavior directly. They never cite a document, ADR, issue or PR (no `See docs/...`, `Fixes #42`, `issue_42_...`).

Commit messages and PR descriptions may reference issues (e.g. `Fixes #42`).

## Doc translations

A change to a doc entry's English updates its Chinese translation (`zh-CN.docs.toml` of its docs directory) in the same change, or leaves it stale: `check_docs` then reports it, and the translation is updated later. How to write the Chinese: `docs/agents/zh-CN-style.md`.
