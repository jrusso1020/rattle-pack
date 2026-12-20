-- Apply to an empty, disposable database named pack.
BEGIN;
CREATE ROLE pack_app LOGIN;
CREATE TABLE public.notes (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY CHECK (id > 0),
    body text NOT NULL CHECK (
        octet_length(body) BETWEEN 1 AND 256 AND
        body COLLATE "C" !~ '[^ -~]' AND btrim(body) <> ''
    )
);
GRANT CONNECT ON DATABASE pack TO pack_app;
GRANT USAGE ON SCHEMA public TO pack_app;
GRANT SELECT, INSERT (body) ON public.notes TO pack_app;
COMMIT;
