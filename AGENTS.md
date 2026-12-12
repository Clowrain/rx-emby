# Agent Instructions

## Commands
| Task | Command |
|------|---------|
| Backend check | `cargo check` |
| Recognizer regression tests | `cargo test --bin rx-emby sync::recognizer::tests` |
| Frontend build | `cd frontend && npm run build` |
| Scrape audit SQL | `docker exec -i rx-emby-pg psql -U media_admin -d xiaoya_media < docs/sql/scrape_audit.sql` |

## External References
| Need | File |
|------|------|
| Recognizer & scraper rules (REQUIRED before editing) | `docs/RECOGNIZER-RULES.md` |
| Emby REST API contract | `docs/EMBY-REST-API-SPEC.md` |
| Emby compatibility plan | `docs/EMBY-API-COMPATIBILITY-PLAN.md` |
| Scrape audit queries | `docs/sql/scrape_audit.sql` |

## Key Conventions
- **Recognizer / scraper changes**: Before editing `src/sync/recognizer/`, `src/sync/parser.rs`, `src/sync/batch_db.rs`, or `src/scraper/`, read `docs/RECOGNIZER-RULES.md`.
- **Mandatory regression & doc sync**: Any change to recognition, episode/season parsing, version scoring, or scraping rules MUST add both positive and guard cases to `src/sync/recognizer/tests.rs`, pass `cargo test --bin rx-emby sync::recognizer::tests`, and update `docs/RECOGNIZER-RULES.md` in the same change.
- **No blind rule relaxation**: Verify guardrails against real library edge cases (e.g., `[1931]` movie years vs `S02E1964` long-running anime, `X-Men` hyphen titles vs `-Group` tails, `UHD原盘` vs `4kyu.cc`, `A Quiet Place` vs `O Offer尽调局`).
- **Frontend output**: `cd frontend && npm run build` emits static assets to `web_ui/`; do not edit `web_ui/` by hand.
