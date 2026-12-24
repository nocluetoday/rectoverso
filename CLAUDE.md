# Rectoverso

A small, fast ebook reader for macOS in Rust. AppKit windows, Core Text typesetting, no web view.

## Commands

- Test: `cargo test`
- App bundle: `scripts/bundle.sh` makes `target/Rectoverso.app`; `scripts/bundle.sh fast` builds quicker
- Signed, notarized zip: `scripts/release.sh`
- After changing dependencies: `python3 scripts/licenses.py`
- Stress test with damaged files: `rectoverso --test fuzz <list> <seconds> [seed]`
- Check many books: `rectoverso --test layout <file listing book paths>`
- Draw a page to PNG: `rectoverso --test shot <book> <out.png> [progress 0-1] [w h]`
- Launch timing: set `RECTOVERSO_BENCH=1`; the app quits after the first page
- Keep test runs out of the real recents: set `RECTOVERSO_STATE=<scratch file>`

## Layout

- `book.rs` common book model; `epub.rs`, `mobi.rs`, `pdf.rs`, `other.rs`, `mac.rs` read formats into it
- `html.rs`, `css.rs` parse markup into blocks; `layout.rs` sets lines and pages
- `engine.rs` lays out on demand, draws and caches pages; `app.rs` window, menus, input, page turns
- `state.rs` settings and reading positions

Apple's document converters and `bsdtar` run in a separate process with limits (`other.rs`, `helper`), because damaged files can hang them.

A reading position is (section, UTF-16 offset), so it survives font and window changes.

<!-- Config review due: 2027-06 -->
