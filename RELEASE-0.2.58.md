KAY POS Rust 0.2.58 for Windows x64.

- Category quick buttons now show the best-selling products first, using the same net sold quantity order as All.
- Search results retain this order. Equal quantities sort by product name and ID for a stable result.
- Ranking applies before the visible product limit, so top sellers remain on the first page.

Validation: regression coverage for All/category/search ordering, tied quantities, unsold products and visible-page limits.

No database migration or shop data changes. Finish sales and sign out before installing through Settings > App Updates.
