CREATE TABLE public.portable_savepoint_rows(id BIGINT PRIMARY KEY,label VARCHAR(20) NOT NULL UNIQUE) ENGINE=InnoDB;
CREATE TABLE public.portable_nested_boards(id BIGINT AUTO_INCREMENT PRIMARY KEY,name VARCHAR(20) NOT NULL) ENGINE=InnoDB;CREATE TABLE public.portable_nested_entries(id BIGINT AUTO_INCREMENT PRIMARY KEY,board BIGINT NOT NULL,title VARCHAR(8) NOT NULL,UNIQUE(board,title),FOREIGN KEY(board) REFERENCES public.portable_nested_boards(id)) ENGINE=InnoDB;
-- Static synthetic bootstrap; mysql CLI text protocol supports CREATE TRIGGER.
CREATE TABLE portable_tickets(id BIGINT PRIMARY KEY,queue BIGINT NOT NULL,priority BIGINT NOT NULL) ENGINE=InnoDB;
CREATE TABLE portable_edits(id BIGINT PRIMARY KEY,payload BIGINT NOT NULL,version BIGINT NOT NULL DEFAULT 1) ENGINE=InnoDB;
CREATE TABLE portable_history(id BIGINT PRIMARY KEY,ticket BIGINT NOT NULL,version BIGINT NOT NULL,payload BIGINT NOT NULL,UNIQUE(ticket,version),FOREIGN KEY(ticket) REFERENCES portable_edits(id)) ENGINE=InnoDB;
INSERT INTO portable_edits VALUES(42,10,9223372036854775807);
CREATE TABLE portable_scalars(id BIGINT PRIMARY KEY,due DATE DEFAULT '2000-02-29',clock_time TIME(6) DEFAULT '12:34:56.123456',flag BOOLEAN DEFAULT FALSE,note VARCHAR(64) DEFAULT 'fallback-note',label VARCHAR(64) NOT NULL DEFAULT 'fallback-label',version BIGINT NOT NULL DEFAULT 1) ENGINE=InnoDB;
CREATE TABLE portable_generated(id BIGINT AUTO_INCREMENT PRIMARY KEY,payload BIGINT NOT NULL UNIQUE,stamp BIGINT NOT NULL DEFAULT 19) ENGINE=InnoDB;
CREATE TABLE portable_generated_side(id BIGINT AUTO_INCREMENT PRIMARY KEY,parent BIGINT NOT NULL) ENGINE=InnoDB AUTO_INCREMENT=9000;
CREATE TRIGGER generated_side AFTER INSERT ON portable_generated FOR EACH ROW INSERT INTO portable_generated_side(parent) VALUES(NEW.id);
CREATE TABLE portable_invoices(id BIGINT PRIMARY KEY,amount DECIMAL(18,4) NOT NULL DEFAULT '12.3400',rebate DECIMAL(18,4) DEFAULT '1.2500') ENGINE=InnoDB;

CREATE TABLE public.portable_child_events(id BIGINT PRIMARY KEY,child BIGINT NULL,scope BIGINT NOT NULL,value BIGINT NULL);INSERT INTO public.portable_child_events VALUES(201,9,7,5),(101,8,7,NULL),(202,NULL,7,9),(100,8,7,4),(200,9,7,NULL),(102,8,6,9),(203,2,7,7);CREATE TABLE public.portable_families(id BIGINT PRIMARY KEY);CREATE TABLE public.portable_children(id BIGINT PRIMARY KEY,family BIGINT NULL,scope BIGINT NOT NULL,value BIGINT NULL);INSERT INTO public.portable_families VALUES(1),(2),(3);INSERT INTO public.portable_children VALUES(4,2,9,7),(8,2,8,8),(2,2,9,NULL),(6,NULL,9,6),(9,3,8,9);

CREATE TABLE public.portable_owned_edits(id BIGINT PRIMARY KEY,payload BIGINT NOT NULL,version BIGINT NOT NULL DEFAULT 1,owner BIGINT NOT NULL DEFAULT 9) ENGINE=InnoDB;CREATE TABLE public.portable_owned_history(id BIGINT PRIMARY KEY,ticket BIGINT NOT NULL,version BIGINT NOT NULL,payload BIGINT NOT NULL,UNIQUE(ticket,version),FOREIGN KEY(ticket) REFERENCES public.portable_owned_edits(id)) ENGINE=InnoDB;

CREATE TABLE public.portable_version_deletes(id BIGINT PRIMARY KEY,owner BIGINT NOT NULL,payload BIGINT NOT NULL,version BIGINT NOT NULL) ENGINE=InnoDB;
CREATE TABLE public.portable_delete_audit(id BIGINT PRIMARY KEY,value BIGINT NOT NULL) ENGINE=InnoDB;

CREATE TABLE public.portable_bulk_rows(id BIGINT PRIMARY KEY,value BIGINT NOT NULL,optional BIGINT NULL) ENGINE=InnoDB;
