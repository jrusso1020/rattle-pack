# Independent main acceptance scenarios

The main gate selects `BUILD.crud`, `BUILD.pages`, and `BUILD.history` in separate fresh external workspaces. Each workspace receives only its selected `src/{scenario}.rs` as `src/main.rs`; its genrule adds only its own helper. All targets remain `//:consumer`, with normal dependency typing/theorems, a conditional verdict, the exact nine legacy foreign-contract names, and `large=True`.

## Assertion inventory

- **crud:** The original `Item` model and `portable` function are retained byte-for-byte. This covers insert/readback, changed and no-op updates, rollback, delete/readback, empty selection, and final reinsert. The original raw COMMIT rejection and duplicate-write poisoning assertions are retained byte-for-byte. The original final Item row count/value 11 assertions run after create and in a separate verify process.
- **pages:** The unchanged shared `ticket_pages::check` retains shuffled inserts and every original paging/filter/tie-break assertion. The new consumer-local `verify_pages` contains the original helper's complete read-only tail verbatim, adding independent-process persistence verification without mutating or changing the shared helper.
- **history:** Calls the unchanged shared `ticket_edits::check`, `ticket_edits::race_checks(db,false)`, and `ticket_edits::verify`. The original stale/version/bounds/history-failure/current-read assertions stay inside those unchanged helpers. Verification runs after create and in a separate process.

The source inventory is based on `cbef453e`; the coordinator confirmed the legacy sources are unchanged at integration base `05e086dda9933a94fbfd83c03849b439402c9c16`. No shared fixture implementation is modified.

## Ordering and boundaries

Scenario execution order is CRUD, pages, history. CRUD poison checks remain with CRUD because they depend on its reinserted Item ID 7. They therefore run before pages/history, whereas the old combined executable ran them after history creation. The tables are disjoint (`native_consumer`, `portable_tickets`, and `portable_edits`/`portable_history`). This ordering change is explicit. Reopen checks remain mandatory for every scenario; no old assertion is removed.

These are independently verified acceptance applications. Their individual conditional verdicts do not establish a compositional theorem for the old combined executable or cross-process global state. The old combined source is retained as an inventory reference, not included in any selected scenario's compilation closure.

All scenarios run sequentially in the existing main service/database and aggregate 3900-second deadline. Resource limits, authenticated model-cache preflight, failure checks, and later raw/typed checks remain unchanged. Exact source-bound scenario receipts must all pass before the main receipt. Aggregate time and theorem memory fit remain unmeasured; the history proof may still exceed limits.

## Local validation

Pinned compiler `3237c1496bb7566637d2bacf51c67d8c984d4e56`: bodies, exports, object, and imports succeeded for all three isolated staged roots. Diagnostic body artifact sizes were 4,606,323 / 4,621,771 / 4,776,679 bytes respectively. These are compilation evidence only, not proof-memory predictions or verified package verdicts. No new theorem or MySQL runtime was run locally.
