---
name: sigma-cli-reference
description: Synchronize Sigma command help, examples and generated website reference when CLI syntax, options or documented behavior change.
---

Trace the command through src/cli.rs, its handler HELP, and the registry in src/help.rs. Check docs/cli.md and the feature guide for examples of the affected operation. Use explicit sample IDs or quoted shell variables for invitations. Show how to discover an ID when the example requires one.

From the repository root, build the binary from the same checkout as the help edits. Inspect its actual command output before generating the website data.

```sh
cargo build --locked
./target/debug/sigma send-message --help
python3 scripts/build-reference.py
python3 scripts/prepare-landing.py --binary target/debug/sigma
```

Substitute the affected command for send-message. Review the generated diff, especially when other edits are present in the checkout. landing/src/lib/commands.js derives the command pages from the generated prompt-data.js. Follow landing/AGENTS.md for website checks. Verify the advertised example and option appear on the corresponding page.
