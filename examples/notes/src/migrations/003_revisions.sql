ALTER TABLE public.notes ADD COLUMN version bigint NOT NULL DEFAULT 1 CHECK (version > 0);
CREATE TABLE public.note_revisions (
    note_id bigint NOT NULL REFERENCES public.notes(id),
    version bigint NOT NULL CHECK (version > 0),
    body text NOT NULL CHECK (
        octet_length(body) BETWEEN 1 AND 256 AND
        body COLLATE "C" !~ '[^ -~]' AND btrim(body) <> ''
    ),
    PRIMARY KEY (note_id, version)
);
INSERT INTO public.note_revisions (note_id, version, body)
SELECT id, version, body FROM public.notes;
GRANT UPDATE (body, version) ON public.notes TO pack_app;
GRANT SELECT, INSERT ON public.note_revisions TO pack_app;
