# KOReader tab icons for reading mode

`install.sh` (the `reader` phase) copies the `kui.*.svg` files to `/mnt/us/koreader/icons/`, where KOReader looks before its own icons. The reading-mode patch names them as the reader menu's tab icons, so with `/mnt/us/KOREADER_FULL` KOReader shows its own icons again.

| File | Tab | Material Design Icons name |
|---|---|---|
| `kui.contents.svg` | Contents | `table-of-contents` |
| `kui.notes.svg` | Notes (bookmarks, highlights) | `bookmark-outline` |
| `kui.text.svg` | Text (Aa) | `format-letter-case` |
| `kui.lookup.svg` | Look up | `magnify` |
| `kui.listen.svg` | Listen (opens KinAMP's player, when installed) | `headphones` |
| `kui.light.svg` | Display | `white-balance-sunny` |
| `kui.book.svg` | Book | `book-open-page-variant-outline` |
| `kui.back.svg` | ← Back to KUI (leftmost tab) | `arrow-left` |

The icons are unchanged from [Material Design Icons](https://pictogrammers.com/library/mdi/) 7.4.47 by Pictogrammers (`@mdi/svg` on npm), Apache 2.0; the licence is in `LICENSE-MaterialDesignIcons.txt`.
