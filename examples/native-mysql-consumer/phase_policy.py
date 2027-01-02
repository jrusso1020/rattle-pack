"""Fixed disjoint jobs; no caller-defined scenario selection."""
PHASES=('main','associations','nested','savepoint','owned','version_delete','bulk','driver','scalars','generated')
SCENARIOS_BY_PHASE={'main':('crud','pages','history'),'associations':('association','join'),'nested':('nested_create',),'savepoint':('savepoint_recovery',),'driver':(),'owned':('owned_optimistic',),'version_delete':('owned_version_delete',),'bulk':('bulk_insert',),'scalars':(),'generated':()}
def scenarios_for(phase):
    if phase not in PHASES:raise ValueError('invalid phase')
    return SCENARIOS_BY_PHASE[phase]
def coverage_for(phase):
    scenarios=scenarios_for(phase)
    if scenarios:return 'independent-scenarios/'+','.join(scenarios)+'/conditional-create-verify-reopen'
    if phase=='driver':return 'private-raw-always/authorized-typed-only/conditional-create-verify-reopen'
    return ('bool/default/NULL/empty/UTF8/null-predicates/mixed-version/Date-default-NULL-bounds-edit-rollback-reopen/exact-Decimal-pair-default-NULL-bounds-rollback-reopen/Time-microsecond-default-NULL-bounds-rollback-reopen' if phase=='scalars' else 'generated-key/default/no-op/duplicate/rollback/trigger/explicit-ID/missing-ID/unsigned-overflow/reopen')
def premises_for(phase):
    import scenario_policy
    scenarios=scenarios_for(phase)
    if scenarios:return sorted({p for name in scenarios for p in scenario_policy.premises_for(name)})
    return [] if phase=='driver' else scenario_policy.PREMISES
def receipt(phase,source,inventory):
    return {'phase':phase,'source':source,'inventory':inventory,'coverage':coverage_for(phase),'premises':premises_for(phase),'modes':['create','verify'],'status':'passed'}
