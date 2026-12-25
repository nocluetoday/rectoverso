//! `bookstacker --test fuzz <list> <seconds> [seed]`, `bookstacker --test parse|layout <list>` and `bookstacker --test shot <book> <out.png> [progress] [w h]`: checks without a window.
use crate::{book::Book, engine::*, layout::*};
use std::{path::Path, sync::Arc, time::Instant};

pub const PAPER: Theme = Theme { bg: [0.985, 0.98, 0.965], fg: [0.11, 0.1, 0.09], dim: [0.55, 0.53, 0.5], link: [0.16, 0.36, 0.6], dark: false };

pub fn run() {
    let a: Vec<String> = std::env::args().skip(1).filter(|a| a != "--test").collect();
    let cfg = |w, h| Cfg { font: "Iowan Old Style".into(), size: 19.0, leading: 1.45, justify: true, theme: PAPER, w, h, scale: 2.0, top: Cfg::TOP, bottom: Cfg::BOTTOM };
    match &a[0][..] {
        "shot" => {
            let b = Arc::new(Book::open(Path::new(&a[1])).unwrap());
            let n = |i: usize, d: f64| a.get(i).and_then(|x| x.parse().ok()).unwrap_or(d);
            let e = Engine::new(b, cfg(n(4, 760.0), n(5, 900.0)));
            let l = e.at_progress(n(3, 0.3)).unwrap();
            assert!(save_png(&e.shot(l, Side::Single, None).unwrap(), Path::new(&a[2])));
        }
        "fuzz" => fuzz(&a[1], a[2].parse().unwrap(), a.get(3).and_then(|s| s.parse().ok()).unwrap_or(1)),
        mode => for p in std::fs::read_to_string(&a[1]).unwrap().lines() {
            let t = Instant::now();
            let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
            let b = match Book::open(Path::new(p)) { Ok(b) => Arc::new(b), Err(e) => { println!("ERR {p}: {e}"); continue } };
            let open = ms(t);
            if mode == "parse" {
                let chars: u32 = (0..b.weights.len()).map(|i| b.doc(i).len).sum();
                println!("ok open {open:.1} all {:.0} secs {} toc {} chars {chars} | {}", ms(t), b.weights.len(), b.toc.len(), b.title);
                continue;
            }
            let e = Engine::new(b.clone(), cfg(760.0, 900.0));
            let (mut worst, mut pages, mut over, mut twice) = ((0.0, 0), 0, 0, 0);
            for s in 0..b.weights.len() {
                let t = Instant::now();
                let l = e.laid(s);
                let d = ms(t);
                if d > worst.0 { worst = (d, l.doc.len) }
                pages += l.pages.len();
                // Every row must be on exactly one page, in order, and pages must not overflow.
                let seen: Vec<u32> = l.pages.iter().flat_map(|p| p.rows.iter().map(|r| r.1)).collect();
                assert!(seen.iter().copied().eq(0..l.rows.len() as u32), "rows lost in {p} section {s}");
                // No text may be drawn on two lines.
                let mut drawn: Vec<(i64, i64)> = l.rows.iter().flat_map(|r| &r.items).filter_map(|i| match i {
                    Item::Line { line, base, .. } if *base >= 0 => { let r = unsafe { line.string_range() }; Some((base + r.location as i64, base + (r.location + r.length) as i64)) }
                    _ => None }).collect();
                drawn.sort();
                twice += drawn.windows(2).filter(|w| w[1].0 + 1 < w[0].1).count();
                over += l.pages.iter().filter(|p| p.rows.last().is_some_and(|r| r.0 + l.rows[r.1 as usize].h > e.cfg.text_h() + 1.0)).count();
            }
            println!("ok open {open:.1} all {:.0} pages {pages} overfull {over} twice {twice} worst {:.1} ({} chars) | {}", ms(t), worst.0, worst.1, b.title);
        },
    }
}

/// Damages books at random and reads them the way the app does. Reports panics, and stops on a hang.
/// The damaged file stays in the temporary folder, so a crash can be repeated with `--test layout`.
fn fuzz(list: &str, secs: u64, seed: u64) {
    use std::sync::{Mutex, atomic::{AtomicU64, Ordering::Relaxed}};
    static BEGAN: AtomicU64 = AtomicU64::new(0);
    static PANICS: Mutex<Vec<String>> = Mutex::new(vec![]);
    let start = Instant::now();
    let dir = std::env::temp_dir().join(format!("bookstacker-fuzz-{seed}"));
    std::fs::create_dir_all(&dir).unwrap();
    println!("cases in {}", dir.display());
    std::panic::set_hook(Box::new(|i| PANICS.lock().unwrap().push(i.to_string().replace('\n', " "))));
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if start.elapsed().as_secs() > BEGAN.load(Relaxed) + 30 { println!("HANG"); std::process::exit(3) }
    });
    let mut rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut r = move |n: usize| { rng ^= rng << 13; rng ^= rng >> 7; rng ^= rng << 17; (rng >> 11) as usize % n.max(1) };
    let seeds: Vec<(String, Vec<u8>)> = std::fs::read_to_string(list).unwrap().lines()
        .map(|p| (Path::new(p).extension().unwrap().to_string_lossy().into_owned(), std::fs::read(p).unwrap())).collect();
    let (mut n, mut opened, mut worst) = (0, 0, 0.0f64);
    while start.elapsed().as_secs() < secs {
        let (ext, d) = &seeds[r(seeds.len())];
        let mut d = d.clone();
        for _ in 0..1 + r(12) {
            // Headers and tables at either end hold most of the structure.
            let at = match r(4) { 0 => r(d.len().min(2048)), 1 => d.len() - 1 - r(d.len().min(2048)), _ => r(d.len()) };
            let end = (at + 1 + r(64)).min(d.len());
            match r(8) {
                0 => d[at] ^= 1 << r(8),
                1 => d[at..end].fill(0xFF),
                2 => d[at..end].fill(0),
                3 => for b in &mut d[at..end] { *b = r(256) as u8 },
                4 => { let c = d[at..end].to_vec(); let to = r(d.len()); d.splice(to..to, c); }
                5 => { d.drain(at..end); }
                6 if r(4) == 0 => d.truncate(at.max(1)),
                7 => { let t: &[u8] = [&b"<table><tr><td>"[..], b"<div>", b"</p>", b"<!--", b"&#x110000;", b"<svg", b"<ol start='2147483647'><li>", b"font-size:1e30em;", b"width='-5'"][r(9)];
                    let c = t.repeat(1 + r(400)); d.splice(at..at, c); }
                _ => { let v = [0x7FFF_FFFFu32, 0x8000_0000, 0xFFFF_FFF0, 1, 0x1_0000][r(5)]; for (i, b) in v.to_be_bytes().iter().enumerate() { if let Some(x) = d.get_mut(at + i) { *x = *b } } }
            }
            if d.is_empty() { d.push(0) }
        }
        let p = dir.join(format!("case.{ext}"));
        std::fs::write(&p, &d).unwrap();
        let t = Instant::now();
        BEGAN.store(start.elapsed().as_secs(), Relaxed);
        let run = || {
            let Ok(b) = Book::open(&p) else { return false };
            let b = Arc::new(b);
            let cfg = Cfg { font: "Iowan Old Style".into(), size: 19.0, leading: 1.45, justify: true, theme: PAPER, w: 500.0, h: 700.0, scale: 1.0, top: Cfg::TOP, bottom: Cfg::BOTTOM };
            let e = Engine::new(b.clone(), cfg);
            for f in [0.0, 0.5, 1.0] {
                let Some(l) = e.at_progress(f) else { continue };
                e.shot(l, Side::Left, None);
                e.link_at(l, 100.0, 100.0);
                (e.next(l), e.prev(l), e.chapter(l));
            }
            e.find("the", (0, 0), true);
            b.guess_toc();
            for t in b.toc.iter().take(50) { e.locate(t.sec, e.frag_off(t.sec, &t.frag)); }
            true
        };
        let before = PANICS.lock().unwrap().len();
        let ok = objc2::rc::autoreleasepool(|_| std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)));
        opened += matches!(ok, Ok(true)) as usize;
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let bad = PANICS.lock().unwrap()[before..].first().cloned();
        if let Some(m) = &bad { println!("{} {m}", if ok.is_err() { "PANIC" } else { "caught" }) }
        if ms > 3000.0 { println!("SLOW {ms:.0} ms") }
        if bad.is_some() || ms > 3000.0 { let _ = std::fs::copy(&p, dir.join(format!("bad-{n}.{ext}"))); }
        worst = worst.max(ms);
        n += 1;
    }
    let mut u = unsafe { std::mem::zeroed::<libc::rusage>() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    println!("done {n} cases, {opened} opened, slowest {worst:.0} ms, peak {} MB", u.ru_maxrss >> 20);
}
