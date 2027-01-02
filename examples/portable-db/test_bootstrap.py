"""Static trigger DDL uses text protocol; failed setup must stop acceptance."""
import pathlib, subprocess, unittest
from check import bootstrap_mysql
class Bootstrap(unittest.TestCase):
    def test_static_ddl_uses_cli_text_protocol(self):
        calls=[]
        bootstrap_mysql('synthetic',lambda command,**kwargs:calls.append((command,kwargs)))
        command, options=calls[0]
        self.assertEqual(command[:4],['docker','exec','-i','synthetic'])
        self.assertIn('--database=public',command)
        self.assertIn('CREATE TRIGGER generated_side',options['input'])
        statements='\n'.join(line for line in options['input'].splitlines() if not line.startswith('--'))
        self.assertEqual(statements.count(';'),23)
        association = [
            'CREATE TABLE public.portable_child_events(id BIGINT PRIMARY KEY,child BIGINT NULL,scope BIGINT NOT NULL,value BIGINT NULL)',
            'INSERT INTO public.portable_child_events VALUES(201,9,7,5),(101,8,7,NULL),(202,NULL,7,9),(100,8,7,4),(200,9,7,NULL),(102,8,6,9),(203,2,7,7)',
            'CREATE TABLE public.portable_families(id BIGINT PRIMARY KEY)',
            'CREATE TABLE public.portable_children(id BIGINT PRIMARY KEY,family BIGINT NULL,scope BIGINT NOT NULL,value BIGINT NULL)',
            'INSERT INTO public.portable_families VALUES(1),(2),(3)',
            'INSERT INTO public.portable_children VALUES(4,2,9,7),(8,2,8,8),(2,2,9,NULL),(6,NULL,9,6),(9,3,8,9)',
        ]
        actual=[statement.strip() for statement in statements.split(';') if statement.strip()]
        self.assertEqual(actual[-11:-5],association)
        self.assertEqual(actual[-5:-3],[
            'CREATE TABLE public.portable_owned_edits(id BIGINT PRIMARY KEY,payload BIGINT NOT NULL,version BIGINT NOT NULL DEFAULT 1,owner BIGINT NOT NULL DEFAULT 9) ENGINE=InnoDB',
            'CREATE TABLE public.portable_owned_history(id BIGINT PRIMARY KEY,ticket BIGINT NOT NULL,version BIGINT NOT NULL,payload BIGINT NOT NULL,UNIQUE(ticket,version),FOREIGN KEY(ticket) REFERENCES public.portable_owned_edits(id)) ENGINE=InnoDB'])
        self.assertEqual(actual[-3:-1],[
            'CREATE TABLE public.portable_version_deletes(id BIGINT PRIMARY KEY,owner BIGINT NOT NULL,payload BIGINT NOT NULL,version BIGINT NOT NULL) ENGINE=InnoDB',
            'CREATE TABLE public.portable_delete_audit(id BIGINT PRIMARY KEY,value BIGINT NOT NULL) ENGINE=InnoDB'])
        self.assertEqual(actual[-1],'CREATE TABLE public.portable_bulk_rows(id BIGINT PRIMARY KEY,value BIGINT NOT NULL,optional BIGINT NULL) ENGINE=InnoDB')
        self.assertEqual(actual[:3],[
            'CREATE TABLE public.portable_savepoint_rows(id BIGINT PRIMARY KEY,label VARCHAR(20) NOT NULL UNIQUE) ENGINE=InnoDB',
            'CREATE TABLE public.portable_nested_boards(id BIGINT AUTO_INCREMENT PRIMARY KEY,name VARCHAR(20) NOT NULL) ENGINE=InnoDB',
            'CREATE TABLE public.portable_nested_entries(id BIGINT AUTO_INCREMENT PRIMARY KEY,board BIGINT NOT NULL,title VARCHAR(8) NOT NULL,UNIQUE(board,title),FOREIGN KEY(board) REFERENCES public.portable_nested_boards(id)) ENGINE=InnoDB',
        ])
        workflow=(pathlib.Path(__file__).resolve().parents[2]/'.github/workflows/native-mysql.yml').read_text()
        ready=workflow.index('          test "$ready" = true')
        for statement in association+actual[:3]:
            self.assertEqual(workflow.count(statement),1)
            self.assertGreater(workflow.index(statement),ready)
        self.assertTrue(options['check'])
        self.assertEqual(options['timeout'],20)
    def test_sql_failure_and_timeout_are_fatal(self):
        for timeout in (False,True):
            with self.subTest(timeout=timeout):
                def execute(command,**kwargs):
                    if timeout: raise subprocess.TimeoutExpired(command,20)
                    raise subprocess.CalledProcessError(1,command,stderr='synthetic DDL failure')
                with self.assertRaisesRegex(RuntimeError,'MySQL static bootstrap/text protocol'):
                    bootstrap_mysql('synthetic',execute)
if __name__=='__main__': unittest.main()
