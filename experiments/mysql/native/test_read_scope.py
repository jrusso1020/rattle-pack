"""Compile the exact guard helper as a tiny pure Rust test; no database/proof."""
import pathlib,subprocess,tempfile,os
source=pathlib.Path(__file__).with_name('adapter.rs').read_text()
a=source.index('fn bound_in_list(');b=source.index('impl Session for MysqlSession',a)
helper=source[a:b]
with tempfile.TemporaryDirectory() as d:
 p=pathlib.Path(d);(p/'guard.rs').write_text(helper+'''
#[test] fn grouped_scope(){
 for sql in ["SELECT `id` FROM `tickets` WHERE (`queue` = ?) AND ((`priority` > ?) OR (`priority` = ? AND `id` > ?)) ORDER BY `priority` ASC, `id` ASC LIMIT ?", "SELECT `id` FROM `tickets` WHERE `id` = ?", "SELECT 1 FROM `public`.`tickets` WHERE (`id` = ?) LIMIT 1 FOR UPDATE", "SELECT 1 FROM `public`.`tickets` LIMIT 1 FOR UPDATE"] {assert!(allowed_select(sql));}
 for sql in ["SELECT * FROM `tickets` FOR UPDATE", "SELECT 1 FROM `public`.`tickets` JOIN `public`.`other` LIMIT 1 FOR UPDATE", "SELECT 1 FROM `public`.`tickets` WHERE SLEEP(?) LIMIT 1 FOR UPDATE", "SELECT 1 FROM `public`.`tickets` WHERE `id` = ? ORDER BY `id` LIMIT 1 FOR UPDATE", "SELECT @scope_leak:=?", "SELECT @scope_leak := ?", "SELECT CURRENT_TIMESTAMP", "SELECT CURRENT_USER", "SELECT id FROM tickets WHERE (TABLE other)", "SELECT id FROM tickets UNION TABLE other", "SELECT id FROM tickets FOR UPDATE", "SELECT id FROM tickets WHERE (SELECT id FROM tickets)", "SELECT id FROM tickets WHERE(SELECT id FROM tickets)", "SELECT SLEEP(?)", "SELECT COUNT (*) FROM tickets", "SELECT `id` FROM tickets WHERE SLEEP(?)", "SELECT `id` FROM tickets WHERE (COUNT(*) > ?)", "SELECT `id` FROM tickets WHERE ()", "SELECT `id` FROM tickets WHERE ((`id` = ?)"] {assert!(!allowed_select(sql),"{}",sql);}
}
#[test] fn bounded_in_lists(){
for sql in ["SELECT `id` FROM `public`.`child` WHERE (`parent` IN (?)) ORDER BY `id` ASC LIMIT 8","SELECT `id` FROM `public`.`child` WHERE (`parent` IN (?, ?, ?) AND `id`>?) LIMIT 8","SELECT id FROM t WHERE id in ( ? )"]{assert!(allowed_select(sql),"{}",sql);}
for sql in ["SELECT id FROM t WHERE id IN ()","SELECT id FROM t WHERE id IN (?,)","SELECT id FROM t WHERE id IN (,?)","SELECT id FROM t WHERE id IN (? ?)","SELECT id FROM t WHERE id IN (1)","SELECT id FROM t WHERE id IN (NULL)","SELECT id FROM t WHERE id IN (SELECT id FROM t)","SELECT id FROM t WHERE id IN (SLEEP(?))","SELECT id FROM t WHERE id IN ((?))","SELECT COUNT(*) FROM t WHERE id IN (?)","SELECT id FROM t WHERE id IN (?) OR SLEEP(?)","SELECT id FROM t WHERE id IN (?) UNION SELECT id FROM t","SELECT id FROM t WHERE id IN (?); COMMIT","SELECT id FROM t WHERE id IN (?/*x*/)","SELECT id FROM t WHERE id IN (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"]{assert!(!allowed_select(sql),"{}",sql);}

}
''')
 subprocess.run([os.environ.get('RUSTC','rustc'),'--test',str(p/'guard.rs'),'-o',str(p/'guard')],check=True)
 subprocess.run([str(p/'guard')],check=True)
# Existing denylist still covers controls/comments/dialect escapes before execution.
for token in ['!predicate_groups(sql)', 'sql.starts_with("SELECT ")',"sql.contains(';')","sql.contains('#')",'sql.contains("--")','sql.contains("/*")',"sql.contains('\\0')",'"INTO"','"LOCK"']:
 assert token in source,token
print('PASS exact grouping helper and retained denylist source checks')
