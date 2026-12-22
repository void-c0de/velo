//! Downloads, die nur im Browser des Nutzers starten (JavaScript, Captcha).
//!
//! Velo oeffnet die Seite mit einer einmaligen Kennung hinter `#`. Die Erweiterung laesst
//! sich die Kennung bestaetigen, klickt sich zum Download durch und schickt ihn mit der
//! Kennung zurueck. Captchas loest immer der Nutzer.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use url::Url;
use velo_links::other_number;

/// So viele Tabs arbeiten gleichzeitig, der Rest wartet.
const MAX_OPEN: usize = 2;
/// Meldet sich die Erweiterung so lange nicht, muss der Nutzer selbst klicken.
const CLAIM_TIMEOUT: Duration = Duration::from_secs(30);
const WORK_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const MAX_JOBS: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Waiting,
    /// Tab geoeffnet, Erweiterung hat sich noch nicht gemeldet
    Open,
    /// Erweiterung klickt sich durch
    Working,
    /// Nutzer muss ein Captcha loesen
    Captcha,
    /// Nutzer muss den Download selbst starten
    Manual,
    /// Aus der letzten Sitzung: wartet auf „Fortsetzen“
    Paused,
}

/// Was einen Neustart ueberlebt. Keine Kennung, die alte gilt dann nicht mehr.
#[derive(Serialize, Deserialize)]
struct Saved {
    url: String,
    #[serde(flatten)]
    wish: Wish,
}

/// Wahl des Nutzers, wenn am Ziel schon eine Datei liegt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Existing {
    Replace,
    Rename,
}

/// Was beim Download aus dem Browser gelten soll.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wish {
    pub filename: Option<String>,
    pub folder: Option<String>,
    /// Im LinkGrabber gewaehlter Ordner, geht dem des Browsers vor
    pub dir: Option<String>,
    pub existing: Option<Existing>,
    /// Eintrag der Liste, der hier seinen frischen Link bekommt
    pub entry: Option<i64>,
    /// Der Link war abgelaufen: an derselben Stelle weiterladen. Sonst faengt `entry` von vorn an.
    pub go_on: bool,
}

#[derive(Clone, Debug)]
pub struct Job {
    pub token: String,
    pub url: Url,
    pub wish: Wish,
    pub status: Status,
    claimed: bool,
    /// „Erneut öffnen“ geklickt: wartet nicht auf einen freien Download-Platz
    urgent: bool,
    since: Instant,
}

/// Ansicht fuer die Oberflaeche. `id` ist die Kennung.
#[derive(Clone, Debug, Serialize)]
pub struct JobView {
    pub id: String,
    pub name: String,
    pub host: String,
    pub status: Status,
    /// Wartet, bis ein Download-Platz frei wird
    pub no_slot: bool,
    /// Der Platz ist fuer eine Seite vergeben, die noch offen ist
    pub page_first: bool,
}

/// Eintrag der Liste: Nummer und `created_at`, denn Nummern werden neu vergeben.
pub type Entry = (i64, i64);

/// Stand der Download-Plaetze, siehe `browser_queue::slots`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slots {
    pub free: usize,
    /// Geloeste Downloads, die noch auf ihren Start warten
    pub solved: usize,
    /// Kommt alles, was gerade laedt, aus dem Browser?
    pub all_browser: bool,
    /// `Jobs::arriving`, als die Liste gelesen wurde
    pub arriving: usize,
}

impl Slots {
    /// So viele Seiten duerfen offen oder geloest sein. Ist alles belegt, auch durch normale
    /// Downloads, ist es trotzdem eine: Sonst bekaemen die jeden frei werdenden Platz.
    fn room(&self) -> usize {
        if self.free == 0 && !self.all_browser { 1 } else { self.free }
    }
}

#[derive(Default)]
pub struct Jobs {
    list: Vec<Job>,
    /// Geloest und in der Liste, solange sie dort warten oder laden. In dieser Reihenfolge.
    pub solved: Vec<Entry>,
    /// Geloest, aber noch nicht in der Liste
    pub arriving: usize,
    /// Dateinamen dazu, soweit bekannt
    pub arriving_names: Vec<String>,
    /// Beim letzten Nachsehen fehlte ein Download-Platz
    no_slot: bool,
    /// ... und zwar nur wegen offener Seiten
    page_first: bool,
}

/// Nur echte Webseiten ohne Zugangsdaten in der Adresse.
fn web_url(input: &str) -> Option<Url> {
    let u = Url::parse(input.trim()).ok()?;
    (matches!(u.scheme(), "http" | "https") && u.host_str().is_some() && u.username().is_empty() && u.password().is_none())
        .then_some(u)
}

/// Grobe Seite ohne Subdomain, damit `www.` und Dateiserver nicht als zweiter Hoster zaehlen.
pub fn site(u: &Url) -> String {
    let h = u.host_str().unwrap_or("");
    if matches!(u.host(), Some(url::Host::Domain(_))) {
        let p: Vec<&str> = h.split('.').collect();
        p[p.len().saturating_sub(2)..].join(".")
    } else {
        h.to_string()
    }
}

fn new_token() -> Result<String, String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Nennt der Browser eine andere Nummer, als der Auftrag erwartet? Unsichtbare Zeichen zaehlen nicht.
fn other_file(j: &Job, name: Option<&str>) -> bool {
    let clean = velo_engine::filename::sanitize;
    matches!((j.wish.filename.as_deref(), name), (Some(w), Some(n)) if other_number(&clean(w), &clean(n)))
}

impl Job {
    fn name(&self) -> Option<String> {
        self.wish.filename.clone().or_else(|| velo_engine::filename::from_url(self.url.as_str()))
    }
}

impl Jobs {
    /// Dateien, die noch in die Liste kommen, auch aus der letzten Sitzung.
    pub fn expected(&self) -> Vec<String> {
        self.list.iter().filter_map(Job::name).chain(self.arriving_names.iter().cloned()).collect()
    }

    /// Ein Auftrag je Seite. Nur mehrere Eintraege derselben Seite brauchen je einen eigenen.
    pub fn add_wish(&mut self, url: &str, wish: Wish, now: Instant) -> Result<String, String> {
        let url = web_url(url).ok_or("Dieser Link lässt sich nicht im Browser öffnen.")?;
        let same = |j: &&mut Job| j.url == url && (wish.entry.is_none() || j.wish.entry.is_none_or(|e| Some(e) == wish.entry));
        if let Some(j) = self.list.iter_mut().find(same) {
            if j.status == Status::Paused {
                j.status = Status::Waiting;
            }
            if wish.entry.is_some() {
                j.wish = wish;
            }
            return Ok(j.token.clone());
        }
        if self.list.len() >= MAX_JOBS {
            return Err("Zu viele Links warten schon auf den Browser.".into());
        }
        let token = new_token()?;
        self.list.push(Job { token: token.clone(), url, wish, status: Status::Waiting, claimed: false, urgent: false, since: now });
        Ok(token)
    }

    /// Stellt die Seite eines Eintrags an, dessen Link abgelaufen ist. `quiet`: Nach einem Neustart
    /// wartet das auf „Fortsetzen“, es sei denn, der Browser ist damit schon beschaeftigt.
    pub fn renew(&mut self, url: &str, wish: Wish, quiet: bool, now: Instant) -> Result<(), String> {
        let active: Vec<String> = self.list.iter().filter(|j| j.status != Status::Paused).map(|j| j.token.clone()).collect();
        let token = self.add_wish(url, wish, now)?;
        let idle = !active.contains(&token);
        let Some(j) = self.get(&token) else { return Ok(()) };
        match j.status {
            Status::Waiting if quiet && idle => j.status = Status::Paused,
            // Dort ging es nicht von selbst weiter, und der Nutzer will es noch einmal versuchen
            Status::Manual if !quiet => self.retry(&token, now)?,
            _ => {}
        }
        Ok(())
    }

    /// Eintraege, fuer die der Browser noch unterwegs ist.
    pub fn entries(&self) -> Vec<i64> {
        self.list.iter().filter(|j| j.status != Status::Paused).filter_map(|j| j.wish.entry).collect()
    }

    /// Auftraege abgelaufener Downloads, fuer die gerade kein Tab arbeitet.
    pub fn idle_refreshes(&self) -> Vec<Job> {
        let active = |j: &Job| matches!(j.status, Status::Open | Status::Working | Status::Captcha);
        self.list.iter().filter(|j| j.wish.go_on && !active(j)).cloned().collect()
    }

    /// Der Download gehoerte doch nicht zu diesem Auftrag: Er bleibt offen, wie er war.
    pub fn put_back(&mut self, job: Job) {
        if !self.list.iter().any(|j| j.url == job.url && j.wish.entry == job.wish.entry) {
            self.list.push(job);
        }
    }

    /// Naechste Adresse, die jetzt geoeffnet werden soll (mit Kennung).
    /// `online`: false, solange das gewaehlte VPN fehlt. Dann bleibt alles in der Schlange.
    /// Geloeste Links laufen ab: Die Seite geht erst auf, wenn ihre Datei bald laden kann.
    pub fn next_page(&mut self, now: Instant, online: bool, slots: Slots) -> Option<String> {
        (self.no_slot, self.page_first) = (false, false);
        if !online {
            return None;
        }
        let active = |j: &Job| matches!(j.status, Status::Open | Status::Working | Status::Captcha);
        let hosts: Vec<String> = self.list.iter().filter(|j| active(j)).map(|j| site(&j.url)).collect();
        if hosts.len() >= MAX_OPEN {
            return None;
        }
        // Auch beim Selbstklicken ist der Tab noch offen, und sein Download kann jederzeit kommen
        let pages = hosts.len() + self.list.iter().filter(|j| j.status == Status::Manual).count();
        let solved = slots.solved + self.arriving.max(slots.arriving);
        self.no_slot = pages + solved >= slots.room();
        self.page_first = self.no_slot && solved < slots.room();
        let ready = |j: &Job| j.status == Status::Waiting && !hosts.contains(&site(&j.url));
        // Vom Nutzer verlangt: Dann zaehlt nur die Hoechstzahl der Tabs
        let urgent = self.list.iter().position(|j| j.urgent && j.status == Status::Waiting);
        let i = urgent.or_else(|| self.list.iter().position(ready).filter(|_| !self.no_slot))?;
        let j = &mut self.list[i];
        j.status = Status::Open;
        j.urgent = false;
        j.since = now;
        let mut u = j.url.clone();
        let mark = format!("velo-job={}", j.token);
        let fragment = u.fragment().filter(|f| !f.is_empty()).map_or(mark.clone(), |f| format!("{f}&{mark}"));
        u.set_fragment(Some(&fragment));
        Some(u.into())
    }

    pub fn waiting(&self) -> bool {
        self.list.iter().any(|j| j.status == Status::Waiting)
    }

    /// Alle Auftraege zum Sichern, leer ohne Auftraege.
    pub fn save(&self) -> Option<String> {
        let saved = |j: &Job| Saved { url: j.url.to_string(), wish: j.wish.clone() };
        let all: Vec<Saved> = self.list.iter().map(saved).collect();
        (!all.is_empty()).then(|| serde_json::to_string(&all).expect("Auftraege sind serialisierbar"))
    }

    /// Nach dem Start: alte Auftraege mit neuen Kennungen. Sie oeffnen von selbst keine Seiten.
    pub fn restore(&mut self, saved: &str, now: Instant) {
        for s in serde_json::from_str::<Vec<Saved>>(saved).unwrap_or_default() {
            if let Ok(token) = self.add_wish(&s.url, s.wish, now)
                && let Some(j) = self.get(&token)
            {
                j.status = Status::Paused;
            }
        }
    }

    /// Alles aus der letzten Sitzung wieder anstellen.
    pub fn resume_all(&mut self) {
        for j in self.list.iter_mut().filter(|j| j.status == Status::Paused) {
            j.status = Status::Waiting;
        }
    }

    /// Kommt hier ohne den Nutzer noch etwas?
    pub fn busy(&self) -> bool {
        self.list.iter().any(|j| !matches!(j.status, Status::Manual | Status::Paused))
    }

    /// Stellt den Auftrag mit neuer Kennung erneut an.
    pub fn retry(&mut self, token: &str, now: Instant) -> Result<(), String> {
        let fresh = new_token()?;
        let j = self.get(token).ok_or("Auftrag nicht gefunden.")?;
        j.token = fresh;
        j.claimed = false;
        j.status = Status::Waiting;
        j.since = now;
        Ok(())
    }

    /// Wie `retry`, vom Nutzer verlangt: Die Seite geht als naechste auf, auch ohne freien Platz.
    pub fn retry_now(&mut self, token: &str, now: Instant) -> Result<(), String> {
        let i = self.list.iter().position(|j| j.token == token);
        self.retry(token, now)?;
        if let Some(i) = i {
            self.list[i].urgent = true;
        }
        Ok(())
    }

    /// Meldung der Erweiterung. `false`: Kennung unbekannt oder schon benutzt.
    pub fn event(&mut self, token: &str, event: &str, now: Instant) -> bool {
        let Some(j) = self.get(token) else { return false };
        if event == "claim" {
            if j.claimed || !matches!(j.status, Status::Open | Status::Manual) {
                return false;
            }
            j.claimed = true;
            j.status = Status::Working;
            j.since = now;
            return true;
        }
        if !j.claimed {
            return false;
        }
        match event {
            "working" => j.status = Status::Working,
            // Nur Nachfrage vor einem Klick: Stand bleibt
            "clicked" => return true,
            "captcha" => j.status = Status::Captcha,
            "stuck" => j.status = Status::Manual,
            "closed" => {
                self.remove(token);
                return true;
            }
            _ => return false,
        }
        j.since = now;
        true
    }

    /// Download ist da: Auftrag abschliessen und seine Angaben liefern.
    pub fn finish(&mut self, token: &str) -> Option<Job> {
        let i = self.list.iter().position(|j| j.token == token && j.claimed)?;
        Some(self.list.remove(i))
    }

    /// Der Server nennt eine andere Nummer als erwartet (Teil 60 statt 61): falsche Zuordnung.
    /// Der Auftrag bleibt dann offen und der Nutzer startet ihn selbst.
    pub fn mixed_up(&mut self, token: &str, name: Option<&str>, now: Instant) -> bool {
        let Some(j) = self.get(token) else { return false };
        let wrong = other_file(j, name);
        if wrong {
            j.status = Status::Manual;
            j.since = now;
        }
        wrong
    }

    /// Zu welchem Auftrag gehoert dieser Download? Der Auftrag ist damit erledigt.
    pub fn take(&mut self, token: Option<&str>, referer: Option<&str>, name: Option<&str>, now: Instant) -> Option<Job> {
        match token {
            Some(token) if self.mixed_up(token, name, now) => None,
            // Tab von vor einem Neustart oder von einem abgebrochenen Auftrag: Nur der Name zaehlt
            Some(token) => self.finish(token).or_else(|| self.finish_named(referer, name)),
            None => self.finish_named(referer, name).or_else(|| self.finish_manual(referer, name)),
        }
    }

    /// Offene Auftraege dieser Seite
    fn open_on<'a>(&'a self, referer: Option<&str>, status: &'a [Status]) -> impl Iterator<Item = (usize, &'a Job)> {
        let from = referer.and_then(|r| Url::parse(r).ok());
        let here = move |j: &Job| from.as_ref().is_some_and(|f| f.host_str() == j.url.host_str());
        self.list.iter().enumerate().filter(move |(_, j)| status.contains(&j.status) && here(j))
    }

    /// Auftrag, der genau diese Datei erwartet, auch aus der letzten Sitzung.
    fn finish_named(&mut self, referer: Option<&str>, name: Option<&str>) -> Option<Job> {
        let clean = velo_engine::filename::sanitize;
        let same = |j: &Job| matches!((j.wish.filename.as_deref(), name), (Some(w), Some(n)) if clean(w).eq_ignore_ascii_case(&clean(n)));
        let i = self.open_on(referer, &[Status::Manual, Status::Paused]).find(|(_, j)| same(j))?.0;
        Some(self.list.remove(i))
    }

    /// Nutzer hat selbst geklickt (Erweiterung ohne Kennung): genau ein offener Auftrag der Seite.
    /// Nennt der Browser einen Namen, darf er dem erwarteten nicht widersprechen.
    /// Auftraege aus der letzten Sitzung zaehlen nicht: Um die hat Velo gerade nicht gebeten.
    fn finish_manual(&mut self, referer: Option<&str>, name: Option<&str>) -> Option<Job> {
        let i = {
            let mut open = self.open_on(referer, &[Status::Manual]);
            let (i, j) = open.next()?;
            (open.next().is_none() && !other_file(j, name)).then_some(i)?
        };
        Some(self.list.remove(i))
    }

    pub fn remove(&mut self, token: &str) {
        self.list.retain(|j| j.token != token);
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// Haengende Auftraege an den Nutzer geben. `true`, wenn sich etwas geaendert hat.
    pub fn expire(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for j in &mut self.list {
            let limit = match j.status {
                Status::Open => CLAIM_TIMEOUT,
                Status::Working | Status::Captcha => WORK_TIMEOUT,
                Status::Waiting | Status::Manual | Status::Paused => continue,
            };
            if now.duration_since(j.since) >= limit {
                j.status = Status::Manual;
                j.since = now;
                changed = true;
            }
        }
        changed
    }

    pub fn views(&self) -> Vec<JobView> {
        self.list
            .iter()
            .map(|j| JobView {
                id: j.token.clone(),
                name: j.name().unwrap_or_else(|| j.url.host_str().unwrap_or_default().into()),
                host: j.url.host_str().unwrap_or_default().into(),
                status: j.status,
                no_slot: self.no_slot && j.status == Status::Waiting,
                page_first: self.page_first && j.status == Status::Waiting,
            })
            .collect()
    }

    fn get(&mut self, token: &str) -> Option<&mut Job> {
        self.list.iter_mut().find(|j| j.token == token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Jobs {
        fn add(&mut self, url: &str, filename: Option<String>, folder: Option<String>, now: Instant) -> Result<String, String> {
            self.add_wish(url, Wish { filename, folder, ..Default::default() }, now)
        }

        /// Naechste Seite, wenn genug Download-Plaetze frei sind
        pub(crate) fn next_to_open(&mut self, now: Instant, online: bool) -> Option<String> {
            self.next_page(now, online, slots(MAX_JOBS, 0, false))
        }
    }

    fn slots(free: usize, solved: usize, all_browser: bool) -> Slots {
        Slots { free, solved, all_browser, arriving: 0 }
    }

    const THREE: [&str; 3] = ["https://a.example/1", "https://b.example/2", "https://c.example/3"];

    #[test]
    fn seiten_gehen_nur_auf_wenn_die_datei_bald_laden_kann() {
        for (free, solved, all_browser, arriving, pages) in [
            (4, 0, false, 0, 2), // Hoechstzahl der Tabs
            (1, 0, false, 0, 1),
            (2, 1, true, 0, 1),
            (2, 2, false, 0, 0),
            (2, 0, false, 1, 1), // wird gerade eingetragen
            (0, 0, false, 0, 1), // alles mit normalen Downloads belegt
            (0, 1, false, 0, 0),
            (0, 0, false, 1, 0),
            (0, 0, true, 0, 0), // alles mit Downloads aus dem Browser belegt
        ] {
            let (mut j, t) = jobs(&THREE);
            j.arriving = arriving;
            let opened = (0..3).filter(|_| j.next_page(t, true, slots(free, solved, all_browser)).is_some()).count();
            assert_eq!(opened, pages, "frei {free}, geloest {solved}, nur Browser {all_browser}, unterwegs {arriving}");
        }
    }

    #[test]
    fn wartende_nennen_den_fehlenden_platz() {
        let (mut j, t) = jobs(&THREE);
        let missing = |j: &Jobs| j.views().iter().map(|v| v.no_slot).collect::<Vec<_>>();
        assert!(j.next_page(t, true, slots(1, 0, false)).is_some());
        assert!(j.next_page(t, true, slots(1, 0, false)).is_none());
        assert_eq!(missing(&j), [false, true, true]);
        // Ohne VPN liegt es nicht am Platz
        assert!(j.next_page(t, false, slots(1, 0, false)).is_none());
        assert_eq!(missing(&j), [false; 3]);
        // Platz frei: von selbst weiter
        assert!(j.next_page(t, true, slots(2, 0, false)).is_some());
        assert!(j.next_page(t, true, slots(3, 0, false)).is_none());
        assert_eq!(missing(&j), [false; 3], "jetzt fehlt ein Tab, kein Platz");
    }

    #[test]
    fn erneut_oeffnen_wartet_nicht_auf_einen_platz() {
        let (mut j, t) = jobs(&THREE);
        let last = j.list[2].token.clone();
        let full = slots(0, 1, true);
        j.retry_now(&last, t).unwrap();
        assert!(j.next_page(t, false, full).is_none(), "nie ohne VPN");
        let url = j.next_page(t, true, full).unwrap();
        assert!(url.starts_with("https://c.example/3#"), "{url}");
        assert!(j.next_page(t, true, full).is_none(), "gilt nur fuer diesen Auftrag");
        // Die Hoechstzahl der Tabs bleibt
        assert!(j.next_page(t, true, slots(9, 0, false)).is_some());
        let b = j.list[1].token.clone();
        j.retry_now(&b, t).unwrap();
        assert!(j.next_page(t, true, slots(9, 0, false)).is_none());
        // Das VPN fiel weg: Der Auftrag stellt sich normal wieder an
        let c = token_of(&url);
        j.list.retain(|j| j.token == c);
        j.retry(&c, t).unwrap();
        assert!(j.next_page(t, true, full).is_none());
    }

    /// Niemand ist am PC: Der Tab bleibt offen, also geht nicht die naechste Seite auf Vorrat auf.
    #[test]
    fn eine_seite_zum_selbstklicken_belegt_ihren_platz() {
        for stuck in [false, true] {
            let (mut j, mut t) = jobs(&THREE);
            let full = slots(0, 0, false);
            let first = token_of(&j.next_page(t, true, full).unwrap());
            if stuck {
                assert!(j.event(&first, "claim", t) && j.event(&first, "stuck", t));
            }
            for _ in 0..3 {
                t += WORK_TIMEOUT;
                j.expire(t);
                assert_eq!(j.views()[0].status, Status::Manual);
                assert_eq!(j.next_page(t, true, full), None);
                assert_eq!(j.views().iter().map(|v| v.page_first).collect::<Vec<_>>(), [false, true, true]);
            }
            assert_eq!(j.next_page(t, true, slots(0, 1, false)), None);
            assert!(j.views()[1].no_slot && !j.views()[1].page_first, "hier fehlt wirklich ein Platz");
            // Mit genug Plaetzen haelt sie niemanden auf, auch nicht als einer der zwei Tabs
            assert!(j.next_page(t, true, slots(3, 0, false)).is_some());
            assert!(j.next_page(t, true, slots(3, 0, false)).is_some());
            // Der Nutzer hat geladen oder abgebrochen: weiter
            let (mut j, t) = jobs(&THREE);
            let first = token_of(&j.next_page(t, true, full).unwrap());
            j.expire(t + CLAIM_TIMEOUT);
            assert_eq!(j.next_page(t, true, full), None);
            j.remove(&first);
            assert!(j.next_page(t, true, full).is_some());
        }
    }

    #[test]
    fn erneut_oeffnen_geht_auch_neben_einem_tab_desselben_hosters() {
        let (mut j, t) = jobs(&["https://host.example/1", "https://host.example/2", "https://c.example/3"]);
        let first = token_of(&j.next_to_open(t, true).unwrap());
        assert!(j.event(&first, "claim", t) && j.event(&first, "stuck", t));
        assert!(j.next_to_open(t, true).unwrap().starts_with("https://host.example/2#"));
        j.retry_now(&first, t).unwrap();
        let url = j.next_page(t, true, slots(0, 0, false)).unwrap();
        assert!(url.starts_with("https://host.example/1#"), "{url}");
        assert_eq!(j.next_to_open(t, true), None, "zwei Tabs sind offen");
    }

    /// Zwei Eintraege derselben Seite neu laden: Jeder braucht seinen eigenen Link.
    #[test]
    fn jeder_eintrag_bekommt_seinen_link() {
        let (mut j, t) = jobs(&["https://example.com/1"]);
        let first = j.list[0].token.clone();
        let entry = |id| Wish { entry: Some(id), ..Default::default() };
        assert_eq!(j.add_wish("https://example.com/1", entry(7), t).unwrap(), first, "wartet schon");
        assert_eq!(j.add_wish("https://example.com/1", entry(7), t).unwrap(), first);
        assert_ne!(j.add_wish("https://example.com/1", entry(8), t).unwrap(), first);
        j.add("https://example.com/1", None, None, t).unwrap();
        assert_eq!(j.list.iter().map(|j| j.wish.entry).collect::<Vec<_>>(), [Some(7), Some(8)]);
    }

    #[test]
    fn abgelaufene_links_oeffnen_nach_einem_neustart_keinen_tab() {
        let (mut j, t) = jobs(&[]);
        let page = "https://example.com/1";
        let wish = |go_on| Wish { entry: Some(7), go_on, ..Default::default() };
        j.renew(page, wish(true), true, t).unwrap();
        assert_eq!((j.views()[0].status, j.entries()), (Status::Paused, vec![]));
        assert!(j.next_to_open(t, true).is_none());
        j.renew(page, wish(true), true, t).unwrap();
        assert_eq!(j.views()[0].status, Status::Paused, "auch beim zweiten Mal nicht");

        // Der Nutzer setzt fort
        j.renew(page, wish(true), false, t).unwrap();
        assert_eq!(j.entries(), [7]);
        let old = token_of(&j.next_to_open(t, true).unwrap());
        j.renew(page, wish(true), true, t).unwrap();
        assert_eq!(j.views()[0].status, Status::Open, "laeuft schon");
        // Die Seite blieb haengen: „Fortsetzen“ oeffnet sie neu
        assert!(j.event(&old, "claim", t) && j.event(&old, "stuck", t));
        j.renew(page, wish(true), false, t).unwrap();
        assert_ne!(token_of(&j.next_to_open(t, true).unwrap()), old);
        assert_eq!(j.views().len(), 1);

        // Erst nach dem Neustart erledigt: immer noch weiter statt von vorn
        let mut k = Jobs::default();
        k.restore(&j.save().unwrap(), t);
        assert!(k.list[0].wish.go_on);
        // „Neu laden“ geht vor
        j.add_wish(page, wish(false), t).unwrap();
        assert!(!j.list[0].wish.go_on);
    }

    fn token_of(url: &str) -> String {
        url.rsplit_once("velo-job=").unwrap().1.to_string()
    }

    fn jobs(urls: &[&str]) -> (Jobs, Instant) {
        let (mut j, t) = (Jobs::default(), Instant::now());
        for u in urls {
            j.add(u, None, None, t).unwrap();
        }
        (j, t)
    }

    #[test]
    fn nur_webadressen_ohne_zugangsdaten() {
        let (mut j, t) = jobs(&[]);
        for u in ["file:///c:/x.exe", "javascript:alert(1)", "https://a:b@example.com/x", "ms-settings:", "", "data:text/html,x"] {
            assert!(j.add(u, None, None, t).is_err(), "{u}");
        }
        assert!(j.add("https://example.com/x", None, None, t).is_ok());
    }

    #[test]
    fn teil_60_wird_nie_als_teil_61_gespeichert() {
        assert!(other_number("Film.part61.rar", "film.part60.rar"));
        assert!(other_number("Film.r01", "Film.r02"));
        assert!(other_number("Film.part61.rar", "Film_HD-x264.part60.rar"), "anders benannt, andere Teilnummer");
        for (a, b) in [
            ("Film.part61.rar", "Film.part61.rar"),
            ("Film.part1.rar", "Film.part01.rar"),
            ("Film.part61.rar", "download.rar"),
            ("Film.part61.rar", "Anderer Name.part61.rar"),
            ("123.zip", "987.zip"),
        ] {
            assert!(!other_number(a, b), "{a} / {b}");
        }
        let (mut j, t) = (Jobs::default(), Instant::now());
        j.add("https://a.example/61", Some("Film.part61.rar".into()), None, t).unwrap();
        let token = token_of(&j.next_to_open(t, true).unwrap());
        assert!(j.event(&token, "claim", t));
        assert!(!j.mixed_up(&token, None, t) && !j.mixed_up(&token, Some("Film.part61.rar"), t));
        assert!(j.mixed_up(&token, Some("Film.part60.rar"), t));
        assert_eq!(j.views()[0].status, Status::Manual, "Teil 61 fehlt noch");

        // Der Nutzer klickt selbst auf einen anderen Teil derselben Seite
        let page = Some("https://a.example/");
        assert!(j.take(None, page, Some("Film.part63.rar"), t).is_none());
        // Zwei offene Auftraege: der genaue Name entscheidet
        j.add("https://a.example/64", Some("Film.part64.rar".into()), None, t).unwrap();
        j.list[1].status = Status::Manual;
        assert_eq!(j.take(None, page, Some("film.part64.rar"), t).unwrap().url.path(), "/64");
        assert_eq!(j.take(None, page, Some("Film.part61.rar"), t).unwrap().token, token);
    }

    /// Velo erwartet den bereinigten Namen, der Browser nennt noch den des Servers.
    #[test]
    fn getarnter_name_findet_seinen_auftrag() {
        for (wish, name) in [("Film.rar", "Film\u{200f}.rar"), ("Film\u{200f}.rar", "Film.rar")] {
            let (mut j, t) = (Jobs::default(), Instant::now());
            for (url, file) in [("https://a.example/1", wish), ("https://a.example/2", "Anders.rar")] {
                j.add(url, Some(file.into()), None, t).unwrap();
            }
            j.list.iter_mut().for_each(|j| j.status = Status::Manual);
            let found = j.take(None, Some("https://a.example/"), Some(name), t);
            assert_eq!(found.map(|j| j.url.path().to_string()).as_deref(), Some("/1"));
        }
    }

    /// Ein unsichtbares Zeichen im Namen des Servers verdeckt die falsche Nummer nicht.
    #[test]
    fn getarnter_name_verdeckt_keine_falsche_nummer() {
        for (wish, name) in [("Folge 3.mkv", "Folge 4\u{200f}.mkv"), ("Film.part61.rar", "Film.part60\u{200f}.rar"), ("Folge 3\u{200f}.mkv", "Folge 4.mkv")] {
            let (mut j, t) = (Jobs::default(), Instant::now());
            j.add("https://a.example/1", Some(wish.into()), None, t).unwrap();
            let token = token_of(&j.next_to_open(t, true).unwrap());
            assert!(j.event(&token, "claim", t));
            assert!(j.take(Some(&token), None, Some(name), t).is_none(), "{wish} / {name}");
            // Jetzt wartet der Auftrag auf einen Klick des Nutzers
            j.list[0].status = Status::Manual;
            assert!(j.take(None, Some("https://a.example/"), Some(name), t).is_none(), "{wish} / {name}");
        }
    }

    #[test]
    fn ohne_vpn_wird_keine_seite_geoeffnet() {
        let (mut j, t) = jobs(&["https://example.com/1"]);
        assert_eq!(j.next_to_open(t, false), None);
        assert_eq!(j.views()[0].status, Status::Waiting, "Auftrag muss erhalten bleiben");
        assert!(j.next_to_open(t, true).is_some());
    }

    #[test]
    fn hoechstens_zwei_tabs_gleichzeitig() {
        let (mut j, t) = jobs(&["https://example.com/1", "https://b.example.org/2#teil", "https://c.example.net/3", "https://example.com/1"]);
        let a = j.next_to_open(t, true).unwrap();
        let b = j.next_to_open(t, true).unwrap();
        assert!(a.starts_with("https://example.com/1#velo-job="));
        assert!(b.starts_with("https://b.example.org/2#teil&velo-job="));
        assert_eq!(j.next_to_open(t, true), None);
        let token = token_of(&a);
        assert!(j.event(&token, "claim", t));
        assert!(j.finish(&token).is_some());
        assert!(j.next_to_open(t, true).unwrap().contains("/3#"));
        assert_eq!(j.views().len(), 2, "doppelter Link nur einmal");
    }

    #[test]
    fn vor_jedem_klick_darf_die_erweiterung_nachfragen() {
        let (mut j, t) = jobs(&["https://example.com/1"]);
        assert!(j.waiting());
        let token = token_of(&j.next_to_open(t, true).unwrap());
        assert!(!j.waiting());
        assert!(!j.event(&token, "clicked", t), "erst nach der Bestaetigung");
        assert!(j.event(&token, "claim", t));
        assert!(j.event(&token, "clicked", t));
        assert_eq!(j.views()[0].status, Status::Working);
    }

    /// Zwei Tabs desselben Hosters lassen sich nicht sicher auseinanderhalten: Teil 2 hiesse sonst Teil 1.
    #[test]
    fn je_hoster_nur_ein_tab() {
        let (mut j, t) = jobs(&["https://host.example/1", "https://www.host.example/2", "https://anderer.test/3"]);
        let a = j.next_to_open(t, true).unwrap();
        assert!(j.next_to_open(t, true).unwrap().starts_with("https://anderer.test/3#"));
        assert_eq!(j.next_to_open(t, true), None);
        assert!(j.event(&token_of(&a), "claim", t));
        assert!(j.finish(&token_of(&a)).is_some());
        assert!(j.next_to_open(t, true).unwrap().starts_with("https://www.host.example/2#"));
    }

    #[test]
    fn falsche_oder_benutzte_kennung_wird_abgelehnt() {
        let (mut j, t) = jobs(&["https://example.com/1"]);
        let waiting = j.list[0].token.clone();
        assert!(!j.event(&waiting, "claim", t), "Tab ist noch nicht offen");
        let token = token_of(&j.next_to_open(t, true).unwrap());
        assert_eq!(token.len(), 32);
        assert!(!j.event("0".repeat(32).as_str(), "claim", t));
        assert!(!j.event(&token, "captcha", t), "erst bestaetigen");
        assert!(j.finish(&token).is_none());
        assert!(j.event(&token, "claim", t));
        assert!(!j.event(&token, "claim", t), "nur einmal");
        assert!(!j.event(&token, "unsinn", t));
        assert!(j.finish(&token).is_some());
        assert!(j.finish(&token).is_none());
    }

    #[test]
    fn haengende_auftraege_gehen_an_den_nutzer() {
        let (mut j, t) = jobs(&["https://example.com/1", "https://example.org/2"]);
        let a = token_of(&j.next_to_open(t, true).unwrap());
        let b = token_of(&j.next_to_open(t, true).unwrap());
        assert!(j.event(&b, "claim", t));
        assert!(j.event(&b, "captcha", t));
        assert!(!j.expire(t + CLAIM_TIMEOUT / 2));
        assert!(j.expire(t + CLAIM_TIMEOUT));
        assert_eq!(j.views().iter().map(|v| v.status).collect::<Vec<_>>(), [Status::Manual, Status::Captcha]);
        // selbst geklickt: nur passende Seite
        assert!(j.take(None, None, None, t).is_none());
        assert!(j.take(None, Some("https://example.org/"), None, t).is_none());
        assert_eq!(j.take(None, Some("https://example.com/"), None, t).unwrap().token, a);
    }

    #[test]
    fn erneut_versuchen_macht_alte_kennung_ungueltig() {
        let (mut j, t) = jobs(&["https://example.com/1"]);
        let a = token_of(&j.next_to_open(t, true).unwrap());
        assert!(j.event(&a, "claim", t) && j.event(&a, "stuck", t));
        j.retry(&a, t).unwrap();
        let b = token_of(&j.next_to_open(t, true).unwrap());
        assert_ne!(a, b);
        assert!(!j.event(&a, "claim", t));
        assert!(j.event(&b, "claim", t));
        assert!(j.event(&b, "closed", t));
        assert!(j.views().is_empty());
    }

    #[test]
    fn auftraege_ueberleben_einen_neustart_und_warten_auf_den_nutzer() {
        let (mut j, t) = (Jobs::default(), Instant::now());
        assert_eq!(j.save(), None);
        j.add("https://example.com/1#teil", Some("a.rar".into()), Some("Paket".into()), t).unwrap();
        j.add("https://example.org/2", None, None, t).unwrap();
        let old = token_of(&j.next_to_open(t, true).unwrap());
        assert!(j.event(&old, "claim", t));
        let saved = j.save().unwrap();
        assert!(!saved.contains(&old) && !saved.contains("velo-job"), "Kennungen gehoeren nicht auf die Platte: {saved}");

        let mut j = Jobs::default();
        j.restore(&saved, t);
        assert!(j.views().iter().all(|v| v.status == Status::Paused));
        assert_eq!((j.views()[0].name.as_str(), j.list[0].wish.folder.as_deref()), ("a.rar", Some("Paket")));
        assert!(!j.waiting() && !j.busy() && j.next_to_open(t, true).is_none(), "keine Tabs ohne Nachfrage");
        assert!(!j.expire(t + WORK_TIMEOUT * 2));
        assert!(!j.event(&old, "claim", t) && j.finish(&old).is_none(), "alte Kennung gilt nicht mehr");
        assert_eq!(j.save().unwrap(), saved, "auch ein zweiter Neustart verliert nichts");

        // Einzeln fortsetzen, dann den Rest
        let id = j.views()[1].id.clone();
        j.retry(&id, t).unwrap();
        let url = j.next_to_open(t, true).unwrap();
        assert!(url.starts_with("https://example.org/2#velo-job=") && !url.contains(&id));
        assert!(j.next_to_open(t, true).is_none());
        j.resume_all();
        assert!(j.busy() && j.next_to_open(t, true).unwrap().starts_with("https://example.com/1#teil&velo-job="));
    }

    /// „Ersetzen“ und „Neu laden“ duerfen nach einem Neustart nicht zu einem zweiten Download werden.
    #[test]
    fn wuensche_ueberleben_einen_neustart() {
        let (mut j, t) = jobs(&[]);
        let wish = |entry, existing| Wish { filename: Some("a.rar".into()), existing, entry, ..Default::default() };
        let all = [wish(None, Some(Existing::Replace)), wish(Some(7), None), wish(Some(8), None)];
        j.add_wish("https://example.com/1", all[0].clone(), t).unwrap();
        j.add_wish("https://example.com/2", all[1].clone(), t).unwrap();
        j.add_wish("https://example.com/2", all[2].clone(), t).unwrap();
        let saved = j.save().unwrap();

        let mut j = Jobs::default();
        j.restore(&saved, t);
        assert_eq!(j.list.iter().map(|j| j.wish.clone()).collect::<Vec<_>>(), all);
        assert!(j.list.iter().all(|j| j.status == Status::Paused));
    }

    #[test]
    fn unbrauchbar_gesichertes_wird_uebersprungen() {
        let (mut j, t) = jobs(&[]);
        for saved in ["", "{}", "[1]", r#"[{"url":"file:///c:/x"}]"#] {
            j.restore(saved, t);
            assert!(j.views().is_empty(), "{saved}");
        }
    }

    #[test]
    fn gesicherter_auftrag_laeuft_nach_erneutem_hinzufuegen() {
        let (mut j, t) = jobs(&["https://example.com/1", "https://example.org/2"]);
        let saved = j.save().unwrap();
        j.clear();
        j.restore(&saved, t);
        j.add("https://example.com/1", None, None, t).unwrap();
        assert_eq!(j.views().iter().map(|v| v.status).collect::<Vec<_>>(), [Status::Waiting, Status::Paused]);
    }

    #[test]
    fn gesicherter_auftrag_nimmt_nur_die_datei_mit_seinem_namen() {
        let (mut j, t) = (Jobs::default(), Instant::now());
        j.add("https://example.com/5", Some("Film.part05.rar".into()), Some("Film".into()), t).unwrap();
        j.add("https://example.org/2", None, None, t).unwrap();
        let saved = j.save().unwrap();
        let old = "0".repeat(32);
        let mut j = Jobs::default();
        j.restore(&saved, t);

        // Tage spaeter: ein ganz anderer Download von derselben Seite, auch aus einem alten Tab
        let page = Some("https://example.com/");
        for token in [None, Some(old.as_str())] {
            for name in [Some("Handbuch.pdf"), Some("Film.part06.rar"), None] {
                assert!(j.take(token, page, name, t).is_none(), "{token:?} {name:?}");
            }
            assert!(j.take(token, Some("https://example.org/"), None, t).is_none(), "ohne Namen nicht sicher");
        }
        assert_eq!(j.save().unwrap(), saved, "beide Auftraege warten weiter");

        // Der Tab aus der letzten Sitzung war noch offen
        let done = j.take(Some(&old), page, Some("film.part05.rar"), t).unwrap();
        assert_eq!((done.url.path(), done.wish.folder.as_deref()), ("/5", Some("Film")));
        assert_eq!(j.views().len(), 1);
    }

    #[test]
    fn unbekannte_kennung_gibt_keinem_anderen_auftrag_die_datei() {
        let (mut j, t) = (Jobs::default(), Instant::now());
        j.add("https://example.com/1", Some("Bild.zip".into()), None, t).unwrap();
        let a = token_of(&j.next_to_open(t, true).unwrap());
        assert!(j.event(&a, "claim", t) && j.event(&a, "stuck", t));
        // In Velo abgebrochen, der Tab war noch offen
        let page = Some("https://example.com/");
        assert!(j.take(Some(&"f".repeat(32)), page, Some("Anderes.zip"), t).is_none());
        assert_eq!(j.views()[0].status, Status::Manual);
        // Selbst geklickt, und der Hoster nennt die Datei anders: wie bisher
        assert!(j.take(None, page, Some("download.zip"), t).is_some());
    }
}
