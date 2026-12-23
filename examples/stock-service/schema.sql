CREATE ROLE stock_service_app LOGIN;
CREATE TABLE public.stock_service_stock (
    id integer PRIMARY KEY CHECK (id = 1),
    available bigint NOT NULL CHECK (available BETWEEN 0 AND 100)
);
INSERT INTO public.stock_service_stock VALUES (1, 100);
CREATE TABLE public.stock_service_reservations (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    units bigint NOT NULL CHECK (units BETWEEN 1 AND 5)
);
CREATE TABLE public.stock_service_audit (
    reservation_id bigint PRIMARY KEY REFERENCES public.stock_service_reservations(id)
);
GRANT SELECT ON public.stock_service_stock, public.stock_service_reservations, public.stock_service_audit TO stock_service_app;
GRANT UPDATE (available) ON public.stock_service_stock TO stock_service_app;
GRANT INSERT (units) ON public.stock_service_reservations TO stock_service_app;
GRANT INSERT (reservation_id) ON public.stock_service_audit TO stock_service_app;
GRANT USAGE ON SEQUENCE public.stock_service_reservations_id_seq TO stock_service_app;
