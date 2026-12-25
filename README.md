# Bookstacker

A very small, very fast ebook reader for the Mac. Open a book and read it.

![Two pages of Moby-Dick in Bookstacker](docs/screenshot.jpg)

- **Fast.** The first page appears in about 0.15 seconds.
- **Small.** About 1 MB. Native AppKit and Core Text, written in Rust, with no web view.
- **Private.** No account and no tracking ([privacy policy](PRIVACY.md)). The app itself makes no network connections. A web link in a book opens in your browser.
- **Pleasant.** Justified, hyphenated text, two-page spreads, light and dark themes, and a page flip that never slows you down.

This is an early release. Please report books that look wrong.

## Install

You need a Mac with Apple silicon. It is tested on macOS 27 only; older versions may work.

1. Download `Bookstacker.zip` from [Releases](../../releases) and open it.
2. Move Bookstacker to your Applications folder.
3. Open it, then drop a book on the window or press ⌘O.

Bookstacker does not become your default reader. To make it the default, select a book in Finder, press ⌘I, and change "Open with".

## Formats

| Status | Formats |
|---|---|
| Tested on real books or documents | EPUB 2 and 3, MOBI, PDF |
| Tested on small samples | FB2, CBZ, CB7, CBT, TXT, Markdown, HTML, RTF, DOC, DOCX, ODT |
| Experimental, not yet tested | AZW3, CBR |
| Not supported | Books with DRM, Kindle KFX, DjVu |

Bookstacker uses its own fonts and layout, so books with elaborate publisher designs look plainer than in Apple Books. You cannot yet select text, highlight, or zoom and search in PDFs.

## Keys

| Action | Keys |
|---|---|
| Next or previous page | Arrow keys, space, swipe, or click the right or left side |
| Contents | ⌘T |
| Find, find next | ⌘F, ⌘G |
| Go to a page or percentage | ⌘L |
| Next or previous chapter | ⌘→, ⌘← |
| Go back after a link | ⌘[ |
| Text size | ⌘+, ⌘−, ⌘0 |
| One or two pages | ⌘2 |

The buttons at the top right of the window open books, the contents list, search and the appearance settings, in full screen too. ⌘, also opens the appearance settings, and the View menu has them as well.

## iPhone and iPad

An app built on the same engine is in [ios](ios), and is on its way to the App Store. To build it for the simulator, install the tools named in `ios/build.sh` and run it.

## Build

Install [Rust](https://rustup.rs) and the Xcode command line tools, then:

```bash
scripts/bundle.sh
```

This makes `target/Bookstacker.app`. Run the tests with `cargo test`.

## License

[MIT](LICENSE). The libraries it uses are listed in [THIRD-PARTY.txt](THIRD-PARTY.txt).
