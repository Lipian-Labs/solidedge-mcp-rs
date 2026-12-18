# ui

The window of `se-index-browser`, drawn with GPUI Kit's components (`Input`, `DataTable`).

## How it works

`Browser` owns the open index and four pieces of state: the search input, the type table, the member table and the chosen member. Each change of the search text asks the index for the matching types, fills the type table and selects its first row. The type table's selection event lists that type's members; the member table's selection event fills the parameter panel. The tables hold only rows: `Browser` does every query.

When there is no index, `main` opens the window on `Notice` instead, with the reason and what to do.

## Files

| File | What it holds |
|---|---|
| `mod.rs` | Re-exports `Browser` and `Notice`. |
| `browser.rs` | The view: state, the three event handlers and the layout. |
| `types_table.rs` | The type table's columns and cells. |
| `members_table.rs` | The member table's columns and cells. |
| `detail.rs` | The parameter panel under the member table. |
| `notice.rs` | The window's content when there is no index. |

## Things to know

- Selecting row 0 after a search goes through the table's own `SelectRow` event, so a click and a search list members by the same path.
- The signature column is last and wide on purpose: the table scrolls sideways, and the whole signature is in the parameter panel.
