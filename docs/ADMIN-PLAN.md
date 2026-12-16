# Admin console • 2026-12-16

1. [x] Start at origin/main 213176f. Port only the service from 6cb4bfc, preserve the independent CLI and embedded server. Back up both before edits.
2. [x] Review service contracts, models, existing HTML and error paths. English is the only console locale. Keep same-origin assets and CSP.
3. [x] Separate inbound and output controls. Preserve validation-only fields, repeated sources and formats. Link errors to controls. Protect unsaved edits.
4. [x] Connect filtered history to the selected endpoint. Keep raw values out of errors, caller responses and logs. Explain snapshot retry semantics.
5. [x] Verify Rust and JS checks, synthetic SQLite flows, keyboard and narrow screens. Record limits and open a PR without deployment.

## Design references

Use [GOV.UK error summaries](https://design-system.service.gov.uk/components/error-summary/) with inline messages and focus. Following [Microsoft Research on design homogenization](https://www.microsoft.com/en-us/research/publication/interrogating-design-homogenization-in-web-vibe-coding/), prioritize the actual source-to-column relationship over generic dashboard metrics.

## Status

The service, responsive editor and admin-only diagnostic are implemented.
The original checkout and local design notes remain outside this branch.
- Built the service with `cargo build --offline -p osom-service`. The build cache used file copies when hard links were unavailable.
- `cargo test --workspace --offline` passed 98 tests. The opt-in PostgreSQL and MySQL test needs disposable databases and was skipped.
- `node --test osom-service/tests/admin.test.cjs` passed four tests. Service formatting and Git whitespace checks passed.
- Browser preview used the rendered page, current assets and synthetic in-memory API responses. Checked desktop at 1440 px, field cards at 390 px and creating a date mapping at 320 px. Verified summary focus, error links, reopening a validation-only row, history navigation and locking.
- Separately ran the compiled binary on loopback with fresh SQLite files. Confirmed served JS/CSS match the working tree, one valid row is written, invalid input writes zero rows and only the admin event displays the configured field diagnostic.
- No live provider requests. Real assistive technology and simultaneous writes from multiple admin sessions remain untested. The version preflight is advisory, since the API does not offer a conditional write.
- Review on GitHub against main. No merge or deployment.

## PR 23 review iteration

- [x] Confirm the review base bd69504, back up affected files, locate the two flagged expressions.
- [x] Replace computed property access with closed maps and explicit fields. Regression tests cover prototype names, projection and repeated fields.
- [x] Extract editor, history and row helpers. Loops use `for…of`.
- [x] On local SQLite, Tab from the form summary opens the named field, and Tab from a failed job opens its source field. At 320 px the pair stacks and the page does not scroll sideways.
- [x] Push to the existing branch and recheck hosted reports without changing rules or rewriting history. Hosted Codacy and GitGuardian run again after the push. Rules stay enabled and history stays as it is.

Codacy rules on this file disagree with each other, so none are disabled:

- Security asks to stop `object[key]`. Membership and examples now use `Set` and `Map`. Another rule forbids ES2015 `Set`, `Map`, `const`, arrows and destructuring, while a third rule asks for `Set` and `for…of`. The closed lookups stay, because they remove the injection sink.
- `null` remains the explicit empty result: no column, no provider match, and no HTTP body. Replacing it with `undefined` trips the same family of rules and would blur a missing column with a missing value.
- GitGuardian incident 43349801 points at commit `b718812` in `osom-service/src/admin.js`, where a field label said Password beside an environment-variable name. The current tree stores only the variable name. History is not rewritten and the alert is not dismissed.

## Cell script

Optional `transform(value)` on a mapped field. Empty text keeps the current copy, including date reformatting. The editor and a `.py` upload save the same script text on the endpoint. The child process receives the cell value only. Limits: 16384 bytes, 15 seconds to start, 2 seconds per cell, 65536 bytes of result. The panel states the contract in Polish, including `def transform(value): return value`.
