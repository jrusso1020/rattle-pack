PHASES=('main','scalars','generated')
def coverage_for(phase):
    if phase not in PHASES:raise ValueError('invalid phase')
    return 'CRUD/no-op/association-single-parent-zero-multi-null-scope-order/pages/version-history/stale/missing/append-failure/rollback/reopen' if phase=='main' else ('bool/default/NULL/empty/UTF8/null-predicates/mixed-version/Date-default-NULL-bounds-edit-rollback-reopen/exact-Decimal-pair-default-NULL-bounds-rollback-reopen/Time-microsecond-default-NULL-bounds-rollback-reopen' if phase=='scalars' else 'generated-key/default/no-op/duplicate/rollback/trigger/explicit-ID/missing-ID/unsigned-overflow/reopen')
