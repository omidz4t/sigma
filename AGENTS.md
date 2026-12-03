# Developing Sigma

## Find the owner

This is a map of the paths most relevant to maintenance. Follow a command from its parser to its handler before deciding where a change belongs.

```text
src/
  main.rs              Startup, early commands and account lifecycle
  cli.rs               Argument parsing and validation
  handlers/            Command entry points and command-specific help
  help.rs              Help registry and rendering
  output.rs            Human and machine-readable output
  account.rs           Account context and storage locks
  accounts.rs          Named account management
  aliases.rs           Saved target names
  web_transport.rs     Web transport implementation
  agents/              Sigma runtime workers, registry, sessions and actions
  tests.rs             Cross-command and offline behavior tests
tests/fixtures/        Test inputs
scripts/               Reference generation, live tests and release tooling
docs/                  Maintained guides and generated reference
landing/src/           Website routes, components and reference data
examples/              Runnable usage examples
skills/sigma/          Skill distributed to Sigma users
.agents/skills/        Codex workflows for maintaining this repository
.codex/agents/         Project-specific Codex review roles
.claude/                Claude Code reviewers and shared skill links
.github/workflows/     Build, test and publication workflows
```

## Write for the next maintainer

Keep command syntax and examples with the handler. Put behavior used by several commands with the feature that owns it. For example, text and file sends should share target resolution, while choosing the message type belongs to the individual command. Name functions for the action a reader will recognize at the call site. Explain ordering constraints, such as subscribing before a handshake, where the order matters.

Group files when they change together and can expose a small module interface. Start with private items and widen visibility for actual callers. A file's length alone is a poor reason to split it. When moving a feature, update module declarations, callers and any scripts that read its source paths. Keep mechanical moves independently reviewable from behavior changes.

## Check the contract

Preserve argument boundaries, exit behavior, JSON Lines records and existing account data during cleanup. Keep account locks alive across protected operations. Help and version must work before opening storage. Use offline contexts and temporary account paths for ordinary checks. Keep private invitations, identities and relay details out of examples, fixtures and commits.

For Rust changes use the CI checks below. See [development](docs/development.md) and [testing](docs/testing.md) for command wiring and test setup. For changes to CLI help or landing content, see [landing instructions](landing/AGENTS.md).

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```
