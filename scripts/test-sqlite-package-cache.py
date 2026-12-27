"""No proof/Bazel actions: missing-seed and flag/provenance contract checks."""
import pathlib,tempfile,subprocess,os
repo=pathlib.Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory() as d:
 root=pathlib.Path(d);fake=root/'bazel';marker=root/'called'
 fake.write_text('#!/bin/sh\ntouch "'+str(marker)+'"\nexit 9\n');fake.chmod(0o755)
 for cache in ['',str(root/'missing')]:
  env=dict(os.environ,BAZEL=str(fake),RATTLE='/unused',TMPDIR=d,SQLITE_REQUIRE_MAIN_SEED='1',BAZEL_DISK_CACHE=cache)
  result=subprocess.run(['python3',str(repo/'scripts/native-sqlite-package')],env=env,capture_output=True,text=True)
  assert result.returncode!=0 and 'refusing cold proof' in result.stderr
  assert not marker.exists()
source=(repo/'scripts/native-sqlite-package').read_text()
assert '--modify_execution_info=^(?!Rattle(Theorem|Contracts)$).*=+no-cache' in source
workflow=(repo/'.github/workflows/native-sqlite-package.yml').read_text()
assert 'scripts/ci-seed restore' in workflow and 'scripts/ci-seed import "$EXPECTED"' in workflow
assert 'fail-on-cache-miss: true' in workflow
assert workflow.index('scripts/ci-seed import')<workflow.index('Run one hard-bounded')
print('PASS missing/invalid cache fail before Bazel; unchanged receipt verifier and fresh-action flags')
