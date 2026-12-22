# Classic and Flat interface styles

Settings > Appearance > Display preferences > Interface style:

- Classic — original interface: default for existing installations; original CSS and saved colors remain in use.
- Flat — clean & compact: opt-in screen-only styling for shared cards, forms, product lists, tables, navigation, metrics and dialogs.

Choose a style and Save Settings. Returning to Classic restores the existing presentation without deleting Light/Dark preferences or custom palettes. The choice is stored as ui_design in this computer's existing local appearance file. Other clients and shop database records are unaffected.

Implementation: src/ui_design.rs, assets/flat-ui.css, App root data-ui-design attribute. Every Flat rule is scoped to that attribute inside @media screen. Existing font baseline fixes, popup positioning, modal stacking, layout grids and print/PDF rendering remain owned by existing code.

Validation:
- cargo test -p pos_desktop --locked: 93 passed, 5 intentionally ignored.
- Default/invalid values fall back to Classic; explicit save accepts Classic/Flat.
- Temporary-file persistence test switches Flat back to Classic, retaining the theme and custom palette while a second client stays unchanged.
- Browser inspection of an isolated shared-CSS fixture verified Classic/Flat card styling and Light/Dark dialogs. This is a CSS preview, not a complete live-shop workflow test.

Included in Windows update 0.2.59.
