# KAY POS 0.2.55

- Show Credit Collections separately by payment method in Sale Summary Payments, without adding repayments to sales totals or sale receipt counts.
- Filter collections by repayment date within the selected date range, including repayments of older invoices.
- Calculate Cash Drawer Balance as received at checkout plus credit collections minus recorded expenses, including non-cash payments.
- Show collections separately on Dashboard and in the A4 portrait Full PDF / Print Full Report, with the updated drawer breakdown.
- Preserve original Credit sales and prevent partial checkout payments or multi-invoice collection allocations from being counted twice.

Validated with 87 desktop tests, 84 core unit tests, 28 standalone integration tests, isolated PostgreSQL collection checks, 534 SQL preparation cases, responsive dashboard checks and native PDF visual verification.

Windows x64 signed update. No database migration or existing shop record changes are included.
