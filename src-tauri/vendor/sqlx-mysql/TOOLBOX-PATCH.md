# SQLx MySQL 0.9.0 bounded receive patch

Source: crates.io `sqlx-mysql = 0.9.0`, https://github.com/launchbadge/sqlx/tree/v0.9.0/sqlx-mysql . Original MIT / Apache-2.0 licenses retained. Only Cargo.toml, licenses and src are vendored; no nested lockfile or generated registry metadata.

Reason: the locked driver has no public inbound-size option and concatenates unlimited 0xFFFFFF continuation packets. A display truncation cannot protect allocation. Replacing the driver would add another implementation and invalidate P1 behavior; a narrow source patch preserves the existing connection/authentication/TLS implementation.

Changes relative to the published source (plus removal of two upstream trailing spaces in testing/mod.rs and types/str.rs for repository whitespace checks):

- `connection/stream.rs`: reject payload lengths over 2 MiB immediately after the four-byte header, before reading/reserving the body. Every continuation marker is oversized, so no multipart accumulation remains. Bound skipped metadata count to 256.
- `connection/executor.rs`: reject over 256 columns before allocating collections, over 512 KiB total column definitions, and over 1024 prepared parameters. Protocol limit errors carry only the fixed marker `toolbox_mysql_receive_limit`.
- `options/{mod,connect}.rs`: the managed MySQL pool opts out of retrying refused connections. Preserve the original I/O cause and return a terminal error to the pool.
- `type_info.rs`: expose the original unsigned flag, including TINYINT(1).
- `value.rs`: expose `format()` and borrowed `wire_bytes()` so the application preserves exact wire values, including zero dates distinct from SQL NULL; no eager cell copy.

Application tests exercise hostile peers that send oversized headers without bodies, real overwide/large-cell results, and type fidelity. Limit errors invalidate and drop the owned connection. Updating SQLx requires rebasing this documented patch and rerunning those tests. These limits apply to external MySQL connections only; SQLx SQLite/PostgreSQL code is unchanged.

P3 adds one public accessor in connection/mod.rs: `in_transaction()` exposes the existing server protocol flag after completed commands. It does not infer state from submitted SQL. Queries and typed transaction actions share the same owned connection.
