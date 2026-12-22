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
    /// Eintrag in der Liste
    pub fn id(&self) -> Option<i64> {
        self.item.map(|(id, ..)| id)
    }

    pub fn problem(&self, kind: Kind, detail: Option<String>) -> Problem {
        Problem { id: self.id(), name: self.name.clone(), kind, detail }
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
    let of_zip = |n: &&str| n.len() == 2 && digits(n);
    if let Some(n) = ext.strip_prefix('z').filter(of_zip) {
        return Some((format!("{stem}.zip"), n.parse().ok()?));
    }
    // Alte Zaehlung: x.rar, x.r00 … x.r99, x.s00 …
    let (letter, n) = ext.split_at_checked(1)?;
    let hundreds = ["r", "s", "t"].iter().position(|l| *l == letter)? as u32;
    (n.len() == 2 && digits(n)).then(|| Some((format!("{stem}.rar"), hundreds * 100 + n.parse::<u32>().ok()? + 2)))?
}

/// Wie `part_of`, aber mit jeder .zip: Sie ist der letzte Teil von x.z01, x.z02 … x.zip. Ob es die
/// anderen gibt, sagt ihr Name nicht.
fn set_of(name: &str) -> Option<(String, u32)> {
    part_of(name).or_else(|| is_zip(name).then(|| (name.to_lowercase(), u32::MAX)))
}

fn is_zip(name: &str) -> bool {
    name.to_lowercase().ends_with(".zip")
}

/// Gleich fuer jede Schreibweise desselben Pfads
pub fn path_key(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").to_lowercase()
}

fn folder_key(p: &Path) -> String {
    path_key(p.parent().unwrap_or(p))
}

/// So hiesse Teil `n`, wenn ein anderer Teil `like` heisst.
fn name_like(like: &str, n: u32) -> String {
    let (stem, ext) = like.rsplit_once('.').unwrap_or((like, ""));
    if ext.bytes().all(|b| b.is_ascii_digit()) {
        return format!("{stem}.{n:03}");
    }
    if ext.starts_with(['z', 'Z']) {
        return format!("{stem}.z{n:02}");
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
    let Some((set, _)) = set_of(&item.filename) else { return vec![item.id] };
    let same: Vec<(i64, u32)> =
        items.iter().filter_map(|i| set_of(&i.filename).filter(|(s, _)| *s == set).map(|(_, n)| (i.id, n))).collect();
    // Lauter .zip: gleicher Name, aber jede fuer sich
    if same.iter().all(|(_, n)| *n == u32::MAX) {
        return vec![item.id];
    }
    same.into_iter().map(|(id, _)| id).collect()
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
    let (Some((set, number)), Some(folder)) = (set_of(&item.filename), path.parent()) else { return vec![of(item, 1)] };
    let here = folder_key(&path);
    let mut found = BTreeMap::from([(number, of(item, number))]);
    for i in items.iter().filter(|i| folder_key(Path::new(&i.path)) == here) {
        if let Some((_, n)) = set_of(&i.filename).filter(|(s, _)| *s == set) {
            found.entry(n).or_insert_with(|| of(i, n));
        }
    }
    for entry in folder.read_dir().into_iter().flatten().flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        if let Some((_, n)) = set_of(&name).filter(|(s, _)| *s == set) {
            found.entry(n).or_insert_with(|| Part { number: n, name, path: entry.path(), item: None });
        }
    }
    if let Some(mut zip) = found.remove(&u32::MAX) {
        zip.number = found.keys().last().map_or(1, |n| n + 1);
        found.insert(zip.number, zip);
    }
    found.into_values().collect()
}

/// Ein Archiv mit allen Teilen, die im selben Ordner in der Liste stehen
pub struct Pack<'a> {
    set: String,
    /// Nummer 1 hat der, den 7-Zip oeffnet.
    parts: Vec<(u32, &'a Item)>,
}

impl<'a> Pack<'a> {
    pub fn items(&self) -> impl Iterator<Item = &'a Item> {
        self.parts.iter().map(|(_, i)| *i)
    }

    /// Der Eintrag, ueber den Velo das Archiv anspricht. `None`: Teil 1 fehlt oder Velo kann es nicht oeffnen.
    fn lead(&self) -> Option<&'a Item> {
        self.parts.iter().find(|(n, i)| *n == 1 && opens(&i.filename)).map(|(_, i)| *i)
    }

    /// Teil 1, sobald alle Teile in der Liste fertig sind
    pub fn ready(&self) -> Option<&'a Item> {
        self.lead().filter(|_| self.items().all(|i| i.state == State::Done))
    }

    /// Fehlt hier noch eine dieser Dateien?
    pub fn lacks(&self, files: &BySet) -> bool {
        let here = |name: &String| self.items().any(|i| i.filename.eq_ignore_ascii_case(name));
        files.get(&self.set).is_some_and(|names| !names.iter().all(here))
    }
}

/// Dateinamen nach der Kennung ihres Archivs
pub type BySet = HashMap<String, Vec<String>>;

pub fn by_set<'a>(names: impl Iterator<Item = &'a String>) -> BySet {
    let mut all = BySet::new();
    for name in names {
        if let Some((set, _)) = set_of(name) {
            all.entry(set).or_default().push(name.clone());
        }
    }
    all
}

/// Kann 7-Zip damit anfangen? Eine Kopie wie film.part2 (1).rar gehoert zu keinem Archiv: Die anderen
/// Teile heissen nicht so.
fn opens(name: &str) -> bool {
    let name = name.to_lowercase();
    let copied = name.strip_suffix(").rar").and_then(|n| n.rsplit_once(" (")).filter(|(_, n)| n.parse::<u32>().is_ok());
    let part = copied.and_then(|(film, _)| part_of(&format!("{film}.rar"))).is_some_and(|(set, _)| set.ends_with(".part.rar"));
    !part && [".zip", ".7z", ".rar"].iter().any(|e| name.ends_with(e))
}

/// Alle Archive der Liste. Geht sie nur einmal durch, auch wenn es viele sind.
pub fn packs(items: &[Item]) -> Vec<Pack<'_>> {
    let (mut packs, mut known) = (Vec::<Pack>::new(), HashMap::new());
    for i in items {
        let Some((set, n)) = set_of(&i.filename) else {
            if opens(&i.filename) {
                packs.push(Pack { set: i.filename.to_lowercase(), parts: vec![(1, i)] });
            }
            continue;
        };
        let at = *known.entry((folder_key(Path::new(&i.path)), set.clone())).or_insert(packs.len());
        if at == packs.len() {
            packs.push(Pack { set, parts: Vec::new() });
        }
        packs[at].parts.push((n, i));
    }
    let mut out = Vec::with_capacity(packs.len());
    for mut p in packs {
        if p.parts.iter().all(|(n, _)| *n == u32::MAX) {
            // Gleicher Name, aber jede fuer sich
            out.extend(p.parts.into_iter().map(|(_, i)| Pack { set: p.set.clone(), parts: vec![(1, i)] }));
            continue;
        }
        if is_zip(&p.set) {
            // Die .zip kommt zuletzt, geoeffnet wird aber sie
            p.parts.iter_mut().for_each(|(n, _)| *n = n.checked_add(1).unwrap_or(1));
        }
        out.push(p);
    }
    out
}

/// Der Eintrag, ueber den Velo das Archiv zu diesem Eintrag anspricht
pub fn lead(item: &Item, items: &[Item]) -> Option<Item> {
    packs(items).iter().find(|p| p.items().any(|i| i.id == item.id))?.lead().cloned()
}

/// Heissen alle Teile so, wie 7-Zip sie ausgehend von Teil 1 sucht? Neben film.part2.rar koennte auch
/// film.part02.rar liegen, gelesen hat es dann nur eine davon.
pub fn in_step(all: &[Part]) -> bool {
    let numbered = |p: &&Part| part_of(&p.name).is_some_and(|(set, _)| set.ends_with(".part.rar"));
    let Some(first) = all.first().filter(|p| all.len() > 1 && numbered(p)) else { return true };
    all.iter().all(|p| p.name.eq_ignore_ascii_case(&name_like(&first.name, p.number)))
}

/// Diese Datei oeffnet 7-Zip: Teil 1, bei x.z01 … x.zip die .zip.
pub fn first(all: &[Part], item: &Item) -> PathBuf {
    if let Some(zip) = all.last().filter(|p| is_zip(&p.name) && p.path.is_file()) {
        return zip.path.clone();
    }
    all.iter().find(|p| p.number == 1 && p.path.is_file()).map_or_else(|| PathBuf::from(&item.path), |p| p.path.clone())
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
    // Alle Teile sind gleich gross, nur der letzte darf kleiner sein. Bei .z01 … .zip gilt das nicht.
    let even = parts.last().is_none_or(|p| !is_zip(&p.name));
    if let Some((usual, n)) = even.then_some(()).and(usual_size(ready.iter().filter(|(p, _)| p.number < last).map(|(_, len)| *len))) {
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

    /// Eintrag ohne Datei auf der Platte
    pub fn entry(id: i64, state: State, path: &str) -> Item {
        let filename = path.rsplit(['/', '\\']).next().unwrap().to_string();
        Item { filename, path: path.into(), ..crate::awake::tests::item(id, state) }
    }

    /// Bietet Velo ein Archiv an, wenn dieser Eintrag fertig wird?
    fn offered(item: &Item, items: &[Item]) -> Option<i64> {
        packs(items).iter().find(|p| p.items().any(|i| i.id == item.id))?.ready().map(|i| i.id)
    }

    #[test]
    fn einzelnes_archiv_sofort_anderes_nie() {
        let list = [entry(1, State::Done, "D:/a.zip"), entry(2, State::Done, "D:/a.pdf"), entry(3, State::Running, "D:/b.7z")];
        assert_eq!([0, 1, 2].map(|i| offered(&list[i], &list)), [Some(1), None, None]);
        let one = entry(1, State::Done, "D:/a.7z.001");
        assert_eq!(offered(&one, std::slice::from_ref(&one)), None);
    }

    #[test]
    fn mehrteiliges_erst_wenn_alle_teile_fertig_sind_und_dann_teil_1() {
        let mut list = vec![
            entry(1, State::Done, "D:\\A\\Film.part1.rar"),
            entry(2, State::Done, "d:/a/film.part2.rar"),
            entry(3, State::Running, "D:/A/Film.part3.rar"),
            entry(4, State::Running, "D:/A/Serie.part1.rar"),
            entry(5, State::Running, "D:/B/Film.part4.rar"),
        ];
        assert_eq!(offered(&list[1], &list), None);
        list[2].state = State::Done;
        assert_eq!(offered(&list[2], &list), Some(1));
        assert_eq!(offered(&list[1], &list[1..3]), None, "Teil 1 fehlt");
        let mut old = [entry(1, State::Done, "D:/a.rar"), entry(2, State::Running, "D:/a.r00")];
        assert_eq!(offered(&old[0], &old), None);
        old[1].state = State::Done;
        assert_eq!(offered(&old[1], &old), Some(1));
    }

    /// So nennt Velo einen Teil, der noch einmal geladen wird. 7-Zip findet dazu nie die anderen.
    #[test]
    fn kopie_eines_teils_ist_kein_eigenes_archiv() {
        let list = [
            entry(1, State::Done, "D:/Film.part1.rar"),
            entry(2, State::Done, "D:/Film.part2.rar"),
            entry(3, State::Done, "D:/Film.part2 (1).rar"),
            entry(4, State::Done, "D:/Film.Part1 (12).RAR"),
            entry(5, State::Done, "D:/Film (1).rar"),
            entry(6, State::Done, "D:/Film.party (1).rar"),
        ];
        assert_eq!([0, 1, 2, 3, 4, 5].map(|i| offered(&list[i], &list)), [Some(1), Some(1), None, None, Some(5), Some(6)]);
    }

    #[test]
    fn alte_zip_reihe_wartet_auf_alle_teile_und_oeffnet_die_zip() {
        let mut list = [entry(1, State::Done, "D:/X.zip"), entry(2, State::Running, "D:/x.z01"), entry(3, State::Done, "D:/y.zip")];
        assert_eq!(offered(&list[0], &list), None);
        list[1].state = State::Done;
        assert_eq!(offered(&list[1], &list), Some(1));
        assert_eq!((siblings(&list[0], &list), siblings(&list[2], &list)), (vec![1, 2], vec![3]));
        // Dieselbe .zip doppelt bleibt ein einzelnes Archiv
        let twice = [entry(1, State::Done, "D:/x.zip"), entry(2, State::Running, "D:/x.zip")];
        assert_eq!((offered(&twice[0], &twice), siblings(&twice[0], &twice)), (Some(1), vec![1]));
    }

    #[test]
    fn alte_zip_reihe_die_zip_ist_der_letzte_teil() {
        let dir = tempfile::tempdir().unwrap();
        // Teile duerfen hier verschieden gross sein
        let items = listed(dir.path(), &[("x.zip", b"12"), ("x.z01", b"345"), ("x.z02", b"6789"), ("x.z04", b"0")]);
        for i in &items {
            assert_eq!(parts(i, &items).iter().map(|p| p.number).collect::<Vec<_>>(), [1, 2, 4, 5]);
        }
        assert_eq!(problems(&items), [(None, "x.z03".into(), Kind::Missing, None)]);
        assert_eq!(first(&parts(&items[1], &items), &items[1]), Path::new(&items[0].path));
        let one = listed(dir.path(), &[("y.zip", b"12")]);
        assert_eq!(parts(&one[0], &one).len(), 1);
    }
}
