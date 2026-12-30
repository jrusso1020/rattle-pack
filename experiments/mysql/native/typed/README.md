Experimental public target :pack_mysql_typed exports TypedMysql.open(port).
insert_with_key(Insert<M>,Column<M,Id>). Only canonical explicit literal-id keys
on an actual single-column InnoDB PRIMARY KEY are admitted. No RETURNING, public
lookup, generated-ID support or new ABI. Same-transaction scalar readback decodes
before commit; failures roll back. Trigger-free metadata and exact caller-id readback are required; concurrent DDL
is unsupported.
Both old/new libraries share :registry; exact two raw wrappers moved there, private
harness includes it once. Old9 signatures and shared model sources are unchanged.
Declared19 combined premises are an allowlist, not a passed formal verdict.
Compiler/link diagnostics passed; package analysis/proof/runtime remain pending.
Exact owner branch mysql/native-typed-insert uses the unchanged existing main guard
and requires its nested typed receipt. No extra jobs/caps/unproved fallback.

Corrective admission requires an actual signed BIGINT id column (VARCHAR and
unsigned keys are unsupported), port >0, and SQL <=8192 bytes. Nullable Text in
the native wrapper uses a same-transaction keyed IS NULL probe, then the unchanged
strict scalar operation only for a non-NULL cell; no old ABI status is widened.
The mixed fixture checks Binary and Text NULL/empty/default independently.
