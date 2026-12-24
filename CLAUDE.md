# Bookstacker

A small, fast ebook reader for macOS in Rust. AppKit windows, Core Text typesetting, no web view.

## Commands

- Test: `cargo test`
- App bundle: `scripts/bundle.sh` makes `target/Bookstacker.app`; `scripts/bundle.sh fast` builds quicker
- Signed, notarized zip: `scripts/release.sh`
- After changing dependencies: `python3 scripts/licenses.py`
- Stress test with damaged files: `bookstacker --test fuzz <list> <seconds> [seed]`
- Check many books: `bookstacker --test layout <file listing book paths>`
- Draw a page to PNG: `bookstacker --test shot <book> <out.png> [progress 0-1] [w h]`
- Launch timing: set `BOOKSTACKER_BENCH=1`; the app quits after the first page
- iPhone app for the simulator: `ios/build.sh` (makes the Xcode project from `ios/project.yml`)
- Keep test runs out of the real recents: set `BOOKSTACKER_STATE=<scratch file>`

## Layout

`src/lib.rs` is the engine, shared by both apps. `src/main.rs` starts the Mac app; `ios/` is a Swift app that calls the engine through `src/ios.rs` and `ios/Bookstacker.h`, which must match.

- `book.rs` common book model; `epub.rs`, `mobi.rs`, `pdf.rs`, `other.rs`, `mac.rs` read formats into it
- `html.rs`, `css.rs` parse markup into blocks; `layout.rs` sets lines and pages
- `engine.rs` lays out on demand, draws and caches pages; `app.rs` window, menus, input, page turns
- `state.rs` settings and reading positions

iOS cannot run other programs, so RTF, Office and CBR/CB7/CBT files are Mac only.

Apple's document converters and `bsdtar` run in a separate process with limits (`other.rs`, `helper`), because damaged files can hang them.

A reading position is (section, UTF-16 offset), so it survives font and window changes.

<!-- Config review due: 2027-06 -->
