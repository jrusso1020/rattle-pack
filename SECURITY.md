# Reporting security issues

Please [report a vulnerability privately on GitHub](https://github.com/jrusso1020/rattle-pack/security/advisories/new). Keep sensitive details out of public issues, pull requests and CI logs. Include the commit or tag, affected package, expected behavior, impact and a minimal reproduction using synthetic data. Remove keys, connection strings, personal information and private payloads.

This project is an experimental source preview. Reports against main and the newest preview are most useful. Fixes target main. Older previews have no guaranteed backports.

## Scope

Report unexpected input acceptance, resource exhaustion, proof or build integrity problems, and violations of documented isolation or transaction guarantees. Include any changed toolchain pins. The [verification guide](docs/verification.md) describes which properties are checked.

Run only trusted code in disposable environments. The HTTP parser implements a restricted subset. The default PostgreSQL client assumes isolated loopback with trust authentication. The [mutual TLS example](docs/database.md#postgresql-through-a-mutual-tls-proxy) depends on a trusted local proxy and private socket directory. Access to that socket grants use of the proxy’s database identity. Keep examples away from public networks, production systems and real data. Review changes before running a contributor's scripts or proof toolchain locally.
