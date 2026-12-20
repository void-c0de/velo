//! Mehrteilige Archive: Sind alle Teile da, vollstaendig und jeder an seinem Platz?

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::Serialize;
use velo_core::{Item, State};

use velo_links::part_number;
use crate::rar5;

/// Mehr Teile hat kein echtes Archiv, dann ist die Nummer Teil des Namens.
const MAX_PARTS: u32 = 9999;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Missing,
    /// Laedt noch oder wartet
    Loading,
    /// Pausiert oder fehlgeschlagen
    Stopped,
    Size,
    /// Gleicher Inhalt wie `detail`
    Same,
    /// Enthaelt laut Kopf Teil `detail`
    Other,
    Damaged,
    /// Einer von mehreren, unter denen der Fehler steckt
    Suspect,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    /// Eintrag in der Liste. Ohne ihn kann Velo den Teil nicht neu laden.
    pub id: Option<i64>,
    pub name: String,
    pub kind: Kind,
    pub detail: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Part {
    pub number: u32,
    pub name: String,
    pub path: PathBuf,
    /// Eintrag, Stand und erwartete Groesse
    item: Option<(i64, State, Option<u64>)>,
}

impl Part {
    pub fn problem(&self, kind: Kind, detail: Option<String>) -> Problem {
        Problem { id: self.item.map(|(id, ..)| id), name: self.name.clone(), kind, detail }
    }
}

/// Kennung des mehrteiligen Archivs und Nummer des Teils (wie `partOf` in listactions.ts).
fn part_of(name: &str) -> Option<(String, u32)> {
    let name = name.to_lowercase();
    let (stem, ext) = name.rsplit_once('.')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if ext == "rar" {
        return Some(match stem.rsplit_once(".part") {
            Some((film, n)) if digits(n) => (format!("{film}.part.rar"), part_number(&name)?),
            _ => (name.clone(), 1),
        });
    }
    if ext.len() == 3 && digits(ext) && [".7z", ".zip", ".rar"].iter().any(|e| stem.ends_with(e)) {
        return Some((format!("{stem}.001"), ext.parse().ok()?));
    }
    // Alte Zaehlung: x.rar, x.r00 … x.r99, x.s00 …
    let (letter, n) = ext.split_at_checked(1)?;
    let hundreds = ["r", "s", "t"].iter().position(|l| *l == letter)? as u32;
    (n.len() == 2 && digits(n)).then(|| Some((format!("{stem}.rar"), hundreds * 100 + n.parse::<u32>().ok()? + 2)))?
}

/// So hiesse Teil `n`, wenn ein anderer Teil `like` heisst.
fn name_like(like: &str, n: u32) -> String {
    let (stem, ext) = like.rsplit_once('.').unwrap_or((like, ""));
    if ext.bytes().all(|b| b.is_ascii_digit()) {
        return format!("{stem}.{n:03}");
    }
    let lower = stem.to_lowercase();
    if ext.eq_ignore_ascii_case("rar")
        && let Some(at) = lower.rfind(".part").filter(|_| lower.len() == stem.len()).map(|i| i + 5)
        && part_number(like).is_some()
    {
        let width = stem.len() - at;
        return format!("{}{n:0width$}.{ext}", &stem[..at]);
    }
    match n {
        1 => format!("{stem}.rar"),
        _ => format!("{stem}.{}{:02}", ["r", "s", "t"][((n - 2) / 100).min(2) as usize], (n - 2) % 100),
    }
}

/// Eintraege, deren Name zum selben Archiv gehoert, in jedem Ordner: Beim Verschieben liegen die
/// Teile eine Zeit lang verteilt.
pub fn siblings(item: &Item, items: &[Item]) -> Vec<i64> {
    let set = part_of(&item.filename).map(|(s, _)| s);
    let same = |i: &&Item| i.id == item.id || (set.is_some() && part_of(&i.filename).map(|(s, _)| s) == set);
    items.iter().filter(same).map(|i| i.id).collect()
}

/// Alle Teile desselben Archivs im selben Ordner, aus der Liste und von der Platte, Teil 1 zuerst.
pub fn parts(item: &Item, items: &[Item]) -> Vec<Part> {
    let path = PathBuf::from(&item.path);
    let of = |i: &Item, number| Part {
        number,
        name: i.filename.clone(),
        path: PathBuf::from(&i.path),
        item: Some((i.id, i.state, i.size)),
    };
    let (Some((set, number)), Some(folder)) = (part_of(&item.filename), path.parent()) else { return vec![of(item, 1)] };
    let key = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    let mut found = BTreeMap::from([(number, of(item, number))]);
    for i in items.iter().filter(|i| Path::new(&i.path).parent().is_some_and(|p| key(p) == key(folder))) {
        if let Some((_, n)) = part_of(&i.filename).filter(|(s, _)| *s == set) {
            found.entry(n).or_insert_with(|| of(i, n));
        }
    }
    for entry in folder.read_dir().into_iter().flatten().flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        if let Some((_, n)) = part_of(&name).filter(|(s, _)| *s == set) {
            found.entry(n).or_insert_with(|| Part { number: n, name, path: entry.path(), item: None });
        }
    }
    found.into_values().collect()
}

fn same_content(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let (mut x, mut y) = (vec![0; 256 * 1024], vec![0; 256 * 1024]);
    loop {
        let n = a.read(&mut x)?;
        if n == 0 {
            return Ok(b.read(&mut y)? == 0);
        }
        if b.read_exact(&mut y[..n]).is_err() || x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

fn start_of(path: &Path) -> Option<Vec<u8>> {
    let mut v = Vec::new();
    File::open(path).ok()?.take(64 * 1024).read_to_end(&mut v).ok()?;
    Some(v)
}

/// Haeufigste Groesse, im Zweifel die groessere: Abgebrochenes ist eher zu klein.
fn usual_size(sizes: impl Iterator<Item = u64>) -> Option<(u64, usize)> {
    let mut count = BTreeMap::new();
    for s in sizes {
        *count.entry(s).or_insert(0) += 1;
    }
    count.into_iter().max_by_key(|&(size, n)| (n, size))
}

/// Was dem Entpacken im Weg steht, nach Nummer sortiert.
pub fn check(parts: &[Part]) -> Vec<Problem> {
    let mut found: BTreeMap<u32, Problem> = BTreeMap::new();
    let last = parts.last().map_or(0, |p| p.number);
    let mut ready = Vec::new();
    for p in parts {
        let len = std::fs::metadata(&p.path).ok().filter(|m| m.is_file()).map_or(0, |m| m.len());
        let problem = match p.item {
            Some((_, State::Queued | State::Running, _)) => Some(Kind::Loading),
            Some((_, State::Paused | State::Failed, _)) => Some(Kind::Stopped),
            _ if len == 0 => Some(Kind::Missing),
            Some((_, _, Some(size))) if size != len => Some(Kind::Size),
            _ => None,
        };
        match problem {
            Some(kind) => drop(found.insert(p.number, p.problem(kind, None))),
            None => ready.push((p, len)),
        }
    }
    if let Some(like) = parts.iter().min_by_key(|p| p.name.len()).filter(|_| last <= MAX_PARTS) {
        for n in (1..last).filter(|n| parts.binary_search_by_key(n, |p| p.number).is_err()) {
            found.insert(n, Problem { id: None, name: name_like(&like.name, n), kind: Kind::Missing, detail: None });
        }
    }
    // Alle Teile sind gleich gross, nur der letzte darf kleiner sein
    if let Some((usual, n)) = usual_size(ready.iter().filter(|(p, _)| p.number < last).map(|(_, len)| *len)) {
        let end = ready.iter().find(|(p, _)| p.number == last).map_or(0, |(_, len)| *len);
        for (p, len) in &ready {
            // Zu grosser letzter Teil: Bei nur einem anderen ist der andere zu klein
            let wrong = if p.number == last { *len > usual && n > 1 } else { *len != usual || (end > usual && n == 1) };
            if wrong {
                found.insert(p.number, p.problem(Kind::Size, None));
            }
        }
    }
    ready.retain(|(p, _)| !found.contains_key(&p.number));
    if parts.len() > 1 {
        for (p, _) in &ready {
            if let Some(n) = rar5::volume(&p.path).filter(|n| *n != p.number) {
                found.insert(p.number, p.problem(Kind::Other, Some(n.to_string())));
            }
        }
    }
    let mut groups: HashMap<(u64, Vec<u8>), Vec<&Part>> = HashMap::new();
    for (p, len) in &ready {
        if let Some(start) = start_of(&p.path) {
            groups.entry((*len, start)).or_default().push(p);
        }
    }
    for group in groups.values() {
        let (a, rest) = group.split_first().expect("keine leere Gruppe");
        for b in rest.iter().filter(|b| same_content(&a.path, &b.path).unwrap_or(false)) {
            // Sagt der Kopf schon, welcher falsch ist, reicht der eine
            if !found.contains_key(&a.number) && !found.contains_key(&b.number) {
                found.insert(a.number, a.problem(Kind::Same, Some(b.name.clone())));
            }
            found.entry(b.number).or_insert_with(|| b.problem(Kind::Same, Some(a.name.clone())));
        }
    }
    found.into_values().collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Schreibt die Dateien und legt fuer jede einen fertigen Eintrag an.
    pub fn listed(dir: &Path, files: &[(&str, &[u8])]) -> Vec<Item> {
        let item = |(i, (name, content)): (usize, &(&str, &[u8]))| {
            let path = dir.join(name);
            std::fs::write(&path, content).unwrap();
            Item {
                id: i as i64 + 1,
                url: String::new(),
                filename: (*name).into(),
                path: path.to_string_lossy().into_owned(),
                size: Some(content.len() as u64),
                done: content.len() as u64,
                state: State::Done,
                error: None,
                resumable: true,
                category: None,
                created_at: 0,
                retry_at: None,
                scheduled_at: None,
                pause_at: None,
                position: 0,
                finished_at: None,
            }
        };
        files.iter().enumerate().map(item).collect()
    }

    fn problems(items: &[Item]) -> Vec<(Option<i64>, String, Kind, Option<String>)> {
        check(&parts(&items[0], items)).into_iter().map(|p| (p.id, p.name, p.kind, p.detail)).collect()
    }

    fn part(n: u8, len: usize) -> Vec<u8> {
        (0..len).map(|i| (i as u8).wrapping_mul(n)).collect()
    }

    #[test]
    fn erkennt_die_teile_und_ihre_namen() {
        for (name, set, n, next) in [
            ("Film.part01.rar", "film.part.rar", 1, "Film.part02.rar"),
            ("Film.Part9.RAR", "film.part.rar", 9, "Film.Part10.RAR"),
            ("Film.7z.001", "film.7z.001", 1, "Film.7z.002"),
            ("Film.rar", "film.rar", 1, "Film.r00"),
            ("Film.r99", "film.rar", 101, "Film.s00"),
            ("Film.partitur.rar", "film.partitur.rar", 1, "Film.partitur.r00"),
        ] {
            assert_eq!(part_of(name), Some((set.into(), n)), "{name}");
            assert_eq!(name_like(name, n + 1), next);
        }
        for name in ["Film.zip", "Film.part1.rar.velo-part", "Film.mkv", "Film", "Film.002", "Film.r1", "Film.äöü"] {
            assert_eq!(part_of(name), None, "{name}");
        }
    }

    #[test]
    fn vollstaendiges_archiv_hat_keine_probleme() {
        let dir = tempfile::tempdir().unwrap();
        let items = listed(dir.path(), &[("a.part1.rar", &part(1, 90)), ("a.part2.rar", &part(3, 90)), ("a.part3.rar", &part(5, 20))]);
        assert_eq!(problems(&items), []);
        // Teil 2 und 3 stehen nicht mehr in der Liste, liegen aber da
        assert_eq!(parts(&items[0], &items[..1]).len(), 3);
        assert_eq!(problems(&items[..1]), []);
        let single = listed(dir.path(), &[("b.zip", b"PK")]);
        assert_eq!(problems(&single), []);
        // Teil 1 ist schon umgezogen, die anderen gehoeren trotzdem noch dazu
        let mut halb = listed(dir.path(), &[("a.part1.rar", b"1"), ("A.part2.rar", b"2"), ("b.zip", b"PK"), ("c.zip", b"PK")]);
        halb[0].path = dir.path().join("neu/a.part1.rar").to_string_lossy().into_owned();
        assert_eq!((siblings(&halb[0], &halb), siblings(&halb[2], &halb)), (vec![1, 2], vec![3]));
    }

    #[test]
    fn nennt_luecken_und_unfertige_teile() {
        let dir = tempfile::tempdir().unwrap();
        let x: &[u8] = b"123";
        let mut items = listed(dir.path(), &[("a.part01.rar", x), ("a.part04.rar", x), ("a.part05.rar", x), ("a.part06.rar", x), ("A.part07.rar", b"1")]);
        items[1].state = State::Running;
        items[2].state = State::Failed;
        std::fs::remove_file(&items[3].path).unwrap();
        // Platzhalter eines Downloads im Browser
        std::fs::write(dir.path().join("a.part03.rar"), "").unwrap();
        // Gehoert nicht dazu
        std::fs::write(dir.path().join("b.part02.rar"), x).unwrap();
        assert_eq!(
            problems(&items),
            [
                (None, "a.part02.rar".into(), Kind::Missing, None),
                (None, "a.part03.rar".into(), Kind::Missing, None),
                (Some(2), "a.part04.rar".into(), Kind::Loading, None),
                (Some(3), "a.part05.rar".into(), Kind::Stopped, None),
                (Some(4), "a.part06.rar".into(), Kind::Missing, None),
            ]
        );
    }

    #[test]
    fn nennt_teile_mit_falscher_groesse() {
        let wrong = |sizes: &[usize]| {
            let dir = tempfile::tempdir().unwrap();
            let names: Vec<String> = (1..=sizes.len()).map(|i| format!("a.part{i}.rar")).collect();
            let data: Vec<Vec<u8>> = sizes.iter().enumerate().map(|(i, &len)| part(i as u8 * 2 + 1, len)).collect();
            let files: Vec<(&str, &[u8])> = names.iter().zip(&data).map(|(n, d)| (n.as_str(), d.as_slice())).collect();
            let list = problems(&listed(dir.path(), &files));
            assert!(list.iter().all(|p| p.2 == Kind::Size));
            list.into_iter().map(|p| p.0.unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(wrong(&[90, 90, 70, 90, 30]), [3]);
        assert_eq!(wrong(&[90, 70, 30]), [2], "unklar: der kleinere");
        assert_eq!(wrong(&[90, 90, 95]), [3], "letzter zu gross");
        assert_eq!(wrong(&[50, 90]), [1], "erster kleiner als der letzte");
        // Der Server hatte mehr angekuendigt
        let dir = tempfile::tempdir().unwrap();
        let mut items = listed(dir.path(), &[("c.part1.rar", &part(1, 90)), ("c.part2.rar", &part(3, 20))]);
        items[1].size = Some(30);
        assert_eq!(problems(&items), [(Some(2), "c.part2.rar".into(), Kind::Size, None)]);
    }

    #[test]
    fn nennt_teile_mit_gleichem_inhalt() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (part(3, 300_000), part(5, 300_000));
        let mut c = a.clone();
        c[299_999] ^= 1; // unterscheidet sich erst ganz hinten
        let items = listed(dir.path(), &[("a.rar", &a), ("a.r00", &b), ("a.r01", &c), ("a.r02", &b)]);
        assert_eq!(
            problems(&items),
            [(Some(2), "a.r00".into(), Kind::Same, Some("a.r02".into())), (Some(4), "a.r02".into(), Kind::Same, Some("a.r00".into()))]
        );
    }

    #[test]
    fn rar5_verraet_den_vertauschten_teil() {
        let dir = tempfile::tempdir().unwrap();
        let film = rar5::sample::film();
        // Teil 2 liegt noch einmal als Teil 3 da
        let order = [0, 1, 1, 3, 4];
        let names: Vec<String> = (1..=5).map(|i| format!("Film.part{i}.rar")).collect();
        let files: Vec<(&str, &[u8])> = order.iter().zip(&names).map(|(&i, n)| (n.as_str(), film[i].as_slice())).collect();
        let items = listed(dir.path(), &files);
        assert_eq!(problems(&items), [(Some(3), "Film.part3.rar".into(), Kind::Other, Some("2".into()))]);
    }
}
