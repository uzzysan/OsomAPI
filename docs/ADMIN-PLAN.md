# Admin console • 2026-12-16

1. [x] Start at origin/main 213176f. Port only the service from 6cb4bfc, preserve the independent CLI and embedded server. Back up both before edits.
2. [x] Review service contracts, models, existing HTML and error paths. English is the only console locale. Keep same-origin assets and CSP.
3. [ ] Separate inbound and output controls. Preserve validation-only fields, repeated sources and formats. Link errors to controls. Protect unsaved edits.
4. [ ] Connect filtered history to the selected endpoint. Keep raw values out of errors, caller responses and logs. Explain snapshot retry semantics.
5. [ ] Verify Rust and JS checks, synthetic SQLite flows, keyboard and narrow screens. Record limits and open a PR without deployment.

## Design references

Use [GOV.UK error summaries](https://design-system.service.gov.uk/components/error-summary/) with inline messages and focus. Following [Microsoft Research on design homogenization](https://www.microsoft.com/en-us/research/publication/interrogating-design-homogenization-in-web-vibe-coding/), prioritize the actual source-to-column relationship over generic dashboard metrics.

## Status

Service ported. Work in progress on the editor and job diagnostics.
