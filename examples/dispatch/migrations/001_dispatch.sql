-- Install only in a new, disposable database. The service owns no tables.
BEGIN;
CREATE ROLE dispatch_app LOGIN;
CREATE TABLE public.projects (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY CHECK (id > 0),
    name text NOT NULL UNIQUE CHECK (
        octet_length(name) BETWEEN 1 AND 64 AND
        name COLLATE "C" !~ '[^ -~]' AND btrim(name) <> ''
    )
);
CREATE TABLE public.tickets (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY CHECK (id > 0),
    project_id bigint NOT NULL REFERENCES public.projects(id),
    title text NOT NULL CHECK (
        octet_length(title) BETWEEN 1 AND 128 AND
        title COLLATE "C" !~ '[^ -~]' AND btrim(title) <> ''
    ),
    priority text NOT NULL CHECK (priority IN ('normal','high')),
    status text NOT NULL DEFAULT 'open' CHECK (status IN ('open','doing','done')),
    version bigint NOT NULL DEFAULT 1 CHECK (version > 0)
);
CREATE INDEX tickets_by_project ON public.tickets (project_id, id);
CREATE TABLE public.activity (
    ticket_id bigint NOT NULL REFERENCES public.tickets(id),
    version bigint NOT NULL CHECK (version > 0),
    status text NOT NULL CHECK (status IN ('open','doing','done')),
    PRIMARY KEY (ticket_id, version)
);
GRANT CONNECT ON DATABASE pack TO dispatch_app;
GRANT USAGE ON SCHEMA public TO dispatch_app;
GRANT SELECT, INSERT (name) ON public.projects TO dispatch_app;
GRANT SELECT, INSERT (project_id, title, priority), UPDATE (status, version) ON public.tickets TO dispatch_app;
GRANT SELECT, INSERT ON public.activity TO dispatch_app;
COMMIT;
