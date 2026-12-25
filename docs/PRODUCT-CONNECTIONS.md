# Product save connection recovery

The reported `pool timed out while waiting for an open connection` means the
client could not obtain a pool slot before its acquisition deadline. A screenshot
does not establish the original cause. Read-only diagnostics found the shop
server reachable, but those observations do not establish conditions at the time
of the failed save. Idle `SELECT 1` sessions cannot safely be attributed to this
client without an application name.

## Changes

- New PostgreSQL sessions identify themselves as `KAY POS Rust`. An idle open
  transaction in these sessions expires after 60 seconds. This is a client session
  setting; no database role or server-wide configuration is changed.
- SQLx's connection-return path normally pings/drains a connection asynchronously.
  Cancellation during a slow query can leave this cleanup waiting while the pool
  slot stays occupied. The new release hook bounds that drain to three seconds;
  broken connections are discarded rather than recycled. Open tracked
  transactions are not returned as available pool connections.
- Product saves use transaction-local five-second lock and twenty-second
  statement deadlines. These settings disappear at commit/rollback and do not
  change other reports/imports or SQLite behavior.
- A failed product write explicitly awaits rollback before reporting the error.
  Rollback itself has a bounded wait. Parent, image, variant and wholesale writes
  remain one atomic transaction. No automatic write retry is added: an uncertain
  commit tells the operator to check the product list before trying again.
- A closed cached pool is replaced on reconnect. Previously `or_insert` could
  return the closed pool even after a replacement had connected successfully.

Network outages and sustained workload can still cause timeouts. The change
prevents tested cleanup/lock paths from holding a pool slot indefinitely; it does
not promise that every external connection failure can be avoided.

## Validation

Only a disposable PostgreSQL cluster bound to `127.0.0.1:55487` and temporary
SQLite databases were used for writes. No shop data, server transactions, schema,
accounts or configuration were changed or terminated.

`product_connections` tests a pool with **one** connection:

- eight repeated late variant failures roll back the already written product
  and image, then allow another query/save;
- successful image create/edit preserves existing and unrelated stock;
- cancelling a thirty-second query frees capacity for a subsequent save within
  eight seconds, with no cancelled insert retained;
- a held row lock produces a bounded failure and rollback; the next save works;
- transaction-local deadlines do not leak into later work;
- a closed cached SQLite pool reconnects and retains its prior stock.

Passed checks:

- `product_connections`: 2 tests (including the explicit isolated PostgreSQL test).
- `product_description`: 1 PostgreSQL test.
- `pos_core --lib`: 84 passed, 4 environment-dependent tests skipped.
- `standalone`: 31 passed, 2 PostgreSQL-specific tests skipped.
- PostgreSQL `checkout`: 30 passed, including stock/credit/rollback/race tests.
- PostgreSQL `refund`: 1 passed.

Windows desktop compilation also passed. Release 0.2.60 includes this fix; see
`RELEASE-0.2.60.md` for the update contents. Installing the update is required
before these guards apply to an existing client.
