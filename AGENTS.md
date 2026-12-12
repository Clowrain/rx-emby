# Agent Instructions

## Commands
| Task | Command |
|------|---------|
| Backend check | `cargo check` |
| Recognizer & funnel tests | `cargo test --bin rx-emby sync::recognizer::tests && cargo test --bin rx-emby scraper::catalog_matcher::tests && cargo test --bin rx-emby scraper::llm::tests && cargo test --bin rx-emby scraper::browse_tree::tests` |
| Offline full-library parse audit & diff | `cargo run --release -- audit-parse <strm.txt> [--save-snapshot out.tsv] [--diff-snapshot old.tsv]` |
| Import Tier 2 offline catalog | `rx-emby import-catalog (--tmdb-movie <json\|-> \| --tmdb-tv <json\|-> \| --tsv <tsv\|->)` |
| Export lossless PG metadata seed | `bash docs/sql/export_reusable_seed.sh [out.sql]` |
| Playback & AList tests | `cargo test --bin rx-emby web::emby_api::playback && cargo test --bin rx-emby web::emby_api::subtitles && cargo test --bin rx-emby web::emby_api::compat_tests && cargo test --bin rx-emby alist::tests` |
| Frontend tests | `cd frontend && npm test` |
| Frontend build | `cd frontend && npm run build` |
| Scrape audit SQL | `docker exec -i rx-emby-pg psql -U media_admin -d xiaoya_media < docs/sql/scrape_audit.sql` |

## External References
Read the matching document before editing files in its scope:

| Scope | File |
|-------|------|
| `src/web/emby_api/`, `src/alist/`, or sync path normalization | `docs/PLAYBACK-RULES.md` |
| `src/sync/recognizer/`, `src/sync/parser.rs`, `src/sync/batch_db.rs`, or `src/scraper/` | `docs/RECOGNIZER-RULES.md` |
| Emby Dev protocol reference (verify active routes in `src/web/emby_api/mod.rs`) | `docs/EMBY-REST-API-SPEC.md` |
| Database scrape quality audit | `docs/sql/scrape_audit.sql` |

## Key Conventions
- **Recognizer & funnel gate**: Add positive and guard cases to `src/sync/recognizer/tests.rs` (or the matching `scraper::*` test module), pass all recognizer/funnel tests, and update `docs/RECOGNIZER-RULES.md` in the same change.
- **Tier 2 / 3 / 4 invariants**: Populate `catalog_titles` from external IMDb/TMDB exports only; keep LLM output verification-gated through TMDB without direct `tmdb_id` assignment; query `browse_nodes` via indexed `parent_id` and `browse_node_cache`.
- **Playback chain gate**: Keep dual `/emby/*` + `/*` mounting, `EmbyQuery` extraction, non-blocking `HEAD` + 3.5s Soft-Await, `alist_path_locks` singleflight, UA-bound CDN cache isolation, and `xxh3_64` path hashing; pass playback & AList tests and update `docs/PLAYBACK-RULES.md` when contracts change.
- **Frontend assets**: Edit files under `frontend/` and regenerate `web_ui/` with `cd frontend && npm run build`; treat `web_ui/` as build output.
