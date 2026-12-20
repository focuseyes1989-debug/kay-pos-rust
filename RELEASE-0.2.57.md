# KAY POS 0.2.57

- Sale Summary > Parent now combines every level of child categories under the main parent, including products assigned directly to that parent.
- Nested categories such as Stationary Group > Equipment > Printers are included in Stationary Group rather than shown as a separate Equipment total.
- Keep distinct receipt counts, quantities, discounts, cost of goods and profit totals accurate without counting lines twice. Categories (Sales) continues to show individual category details.
- Full PDF and Print Full Report use the same corrected Parent totals.

Validated with 84 core unit tests, 31 standalone integration tests, 540 SQL preparation cases and a read-only PostgreSQL check for 2026-12-18: Stationary Group 1,412,000 Ks, 15 receipts and quantity 421; overall sales remain 2,147,600 Ks. Regression coverage includes nested categories, parent-assigned products, legacy category names, cycles, discounts and date boundaries.

Windows x64 signed update. No database migration or existing shop record changes are included. Finish work and sign out before installing from Settings > App Updates.
