---
name: sigma-refactor
description: Guide behavior-preserving cleanup of Sigma Rust handlers and modules when simplifying control flow, extracting shared behavior, or reorganizing the source tree.
---

Pick one maintenance problem a reader can demonstrate. For example, two send handlers might resolve the same alias differently. Trace the entry point, callers, existing shared implementation, and tests. If the two paths already behave differently, establish which differences callers rely on before merging them.

Choose a boundary you can describe in Sigma terms. In send-message, constructing the text message belongs in the handler and resolving its destination belongs in shared sending code. A helper that just forwards all its arguments usually adds another lookup for the reader. When extracting a module, keep its internal types private where possible and check references in build and documentation scripts as well as Rust imports.

Identify an observable behavior at risk and run its existing offline test before and after the edit. Add focused coverage if a real boundary lacks it. For example, a parser cleanup should still accept literal option-looking message text after `--`. Check the final diff from the command entry point, including errors and early returns. Use the root AGENTS.md checks for the completed Rust change.
