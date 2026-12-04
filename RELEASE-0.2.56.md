# KAY POS 0.2.56

- Archive customers without deleting their receipts, sales history, credit balances or payment records.
- Archived customers are hidden from the active customer list and Sales selection. Use Customers > Archived > Restore customer to make them available again.
- Existing debts can still be collected while a customer is archived. New sales and new credit entries require restoring the customer first.
- Archive and Restore require Manage permission and show confirmation and success dialogs. Database backups preserve archived status.

Validated with customer Archive/Restore UI tests, SQLite history/credit/checkout-recovery and backup compatibility tests, isolated PostgreSQL migration/filter/restore tests, and the core and desktop regression suites.

Install from Settings > App Updates. Finish current work and sign out before installation. Existing customer records are retained; an additive archive table is created automatically when needed.
