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
