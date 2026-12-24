//! Settings and reading positions, kept in one small text file.
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Turn { Flip = 0, Slide = 1, None = 2 }

#[derive(Clone, Debug, PartialEq)]
pub struct Place { pub path: String, pub sec: usize, pub off: u32, pub time: u64, pub title: String }

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub font: String, pub size: f64, pub leading: f64, pub theme: usize, pub turn: Turn, pub spread: bool, pub justify: bool,
    /// Most recent first.
    pub places: Vec<Place>,
}

impl Default for State {
    fn default() -> Self {
        State { font: "Iowan Old Style".into(), size: 19.0, leading: 1.45, theme: 0, turn: Turn::Flip, spread: true, justify: true, places: vec![] }
    }
}

fn file() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("BOOKSTACKER_STATE") { return Some(p.into()) }
    support("Bookstacker")
}
fn support(app: &str) -> Option<PathBuf> { Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support").join(app).join("state.txt")) }

/// Version 0.1 was called Rectoverso. Its settings and places carry over the first time.
fn saved() -> Option<String> {
    let read = |f: PathBuf| std::fs::read_to_string(f).ok();
    file().and_then(read).or_else(|| if std::env::var_os("BOOKSTACKER_STATE").is_some() { None } else { support("Rectoverso").and_then(read) })
}

impl State {
    pub fn load() -> State { saved().map_or_else(State::default, |s| State::parse(&s)) }

    pub fn parse(s: &str) -> State {
        let mut st = State::default();
        for l in s.lines() {
            let f: Vec<&str> = l.split('\t').collect();
            match f[..] {
                ["font", v] => st.font = v.into(),
                ["size", v] => st.size = v.parse().unwrap_or(19.0f64).clamp(10.0, 48.0),
                ["leading", v] => st.leading = v.parse().unwrap_or(1.45f64).clamp(1.0, 2.5),
                ["theme", v] => st.theme = v.parse().unwrap_or(0),
                ["turn", v] => st.turn = match v { "1" => Turn::Slide, "2" => Turn::None, _ => Turn::Flip },
                ["spread", v] => st.spread = v == "1",
                ["justify", v] => st.justify = v == "1",
                ["book", path, sec, off, time, title] => st.places.push(Place {
                    path: path.into(), sec: sec.parse().unwrap_or(0), off: off.parse().unwrap_or(0), time: time.parse().unwrap_or(0), title: title.into() }),
                _ => {}
            }
        }
        st
    }

    pub fn dump(&self) -> String {
        let mut s = format!("font\t{}\nsize\t{}\nleading\t{}\ntheme\t{}\nturn\t{}\nspread\t{}\njustify\t{}\n",
            self.font, self.size, self.leading, self.theme, self.turn as u8, self.spread as u8, self.justify as u8);
        for p in self.places.iter().take(500) {
            s += &format!("book\t{}\t{}\t{}\t{}\t{}\n", p.path, p.sec, p.off, p.time, p.title.replace(['\t', '\n', '\r'], " "));
        }
        s
    }

    /// Writes to a side file first, so a crash cannot leave a half-written one.
    pub fn save(&self) {
        let Some(f) = file() else { return };
        if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); }
        let tmp = f.with_extension("tmp");
        if std::fs::write(&tmp, self.dump()).is_ok() { let _ = std::fs::rename(tmp, f); }
    }

    pub fn place(&self, path: &str) -> Option<&Place> { self.places.iter().find(|p| p.path == path) }

    pub fn remember(&mut self, path: &str, title: &str, sec: usize, off: u32) {
        if path.contains(['\t', '\n']) { return }
        self.places.retain(|p| p.path != path);
        let time = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
        self.places.insert(0, Place { path: path.into(), sec, off, time, title: title.into() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn round_trips_and_ignores_garbage() {
        let mut s = State { size: 22.0, turn: Turn::Slide, spread: false, ..Default::default() };
        s.remember("/a/b.epub", "A\tB", 3, 77);
        s.remember("/c.epub", "C", 0, 0);
        s.remember("/a/b.epub", "A B", 4, 80);
        assert_eq!(State::parse(&s.dump()), s);
        assert_eq!((s.places.len(), s.places[0].sec), (2, 4));
        assert_eq!(State::parse("junk\nsize\tx\nbook\tonly").size, 19.0);
    }
}
