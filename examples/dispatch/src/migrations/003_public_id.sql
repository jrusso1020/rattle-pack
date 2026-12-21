ALTER TABLE public.tickets ADD COLUMN public_id uuid NOT NULL UNIQUE DEFAULT gen_random_uuid();
