# Bundled fallback fonts

These fonts are embedded into the `rust-glass` crate so that text always has
at least one face to shape, even on platforms where the system font database
is empty at runtime (notably **iOS**, where `fontdb::load_system_fonts()`
finds nothing and cosmic-text would otherwise panic with
`no default font found`).

They are only loaded when the system font set is empty, so desktop and mobile
keep using their native interface font.

| File                 | Family name        | Source / license                                   |
| -------------------- | ------------------ | ------------------------------------------------- |
| `DejaVuSans.ttf`     | `DejaVu Sans`      | DejaVu Sans, based on Bitstream Vera (Bitstream), |
|                      |                    | DejaVu changes in the public domain.              |
| `DejaVuSansMono.ttf` | `DejaVu Sans Mono` | Same as above.                                     |

DejaVu Fonts License (Bitstream Vera + public domain): the fonts may be
redistributed and embedded in software, including under a different name, as
long as this notice is retained. See https://dejavu-fonts.github.io/License.html
