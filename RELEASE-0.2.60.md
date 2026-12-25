KAY POS Rust 0.2.60 for Windows x64.

- Fixed connection-pool recovery after a cancelled or interrupted database query. Connection cleanup has a bounded wait, and unusable connections are discarded instead of retaining a pool slot indefinitely.
- Product create/edit failures explicitly await rollback so product, image, variant and wholesale changes remain atomic. Product saves use transaction-local lock and statement deadlines.
- Fixed reconnecting after a cached database pool has been closed.
- New PostgreSQL sessions identify the client and limit abandoned idle transactions. No server-wide setting, database migration or shop data change is included.
- Uncertain save confirmations ask the operator to check the product list before retrying; writes are not automatically retried.

Validation: 149 tests passed across isolated PostgreSQL/SQLite, including single-connection cancellation recovery, repeated late save failures, image/description editing, stock preservation, lock contention, checkout, credit, refunds and location isolation. Windows desktop compilation passed.

Finish sales and sign out before installing through Settings > App Updates or the login-screen updater. Existing database configuration, stock, customer balances and receipt history are preserved. Network/server outages may still cause connection errors.
