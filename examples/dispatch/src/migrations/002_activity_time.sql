ALTER TABLE public.activity ADD COLUMN occurred_at timestamptz;
ALTER TABLE public.activity ALTER COLUMN occurred_at SET DEFAULT CURRENT_TIMESTAMP;
REVOKE INSERT ON public.activity FROM dispatch_app;
GRANT INSERT (ticket_id, version, status) ON public.activity TO dispatch_app;
