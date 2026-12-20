//! Sagt dem Nutzer einmal pro Start, dass Velo seine Datenbank nicht wie gewohnt benutzen kann.
//! Eigenes Fenster statt kurzer Meldung: Es geht um seine Liste.

use std::sync::Mutex;

use tauri::Manager as _;
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use velo_core::Trouble;

use crate::local;

/// Wartet, bis die Oberflaeche ihre Sprache gemeldet hat
#[derive(Default)]
pub struct Pending(pub Mutex<Option<Trouble>>);

pub fn tell(app: &tauri::AppHandle) {
    let Some(t) = app.state::<Pending>().0.lock().unwrap().take() else { return };
    app.dialog().message(text(&t)).title("Velo").kind(MessageDialogKind::Warning).show(|_| {});
}

fn text(t: &Trouble) -> String {
    match t {
        Trouble::Damaged { aside, kept } => {
            let what = if *kept > 0 {
                local("Velos Datenbank war beschädigt. Lesbare Einträge hat Velo übernommen, einige können fehlen. Gerettet: {}. Deine geladenen Dateien sind noch da.", "Velo’s database was damaged. Velo kept the entries it could still read, but some may be missing. Recovered: {}. Your downloaded files are still there.")
            } else {
                local("Velos Datenbank war beschädigt. Velo beginnt deshalb mit einer leeren Liste. Deine geladenen Dateien sind noch da.", "Velo’s database was damaged, so Velo is starting with an empty list. Your downloaded files are still there.")
            };
            let what = what.replace("{}", &kept.to_string());
            let next = local("Prüfe bitte die Einstellungen, vor allem die Netzwerkschnittstelle (VPN). Die alte Datenbank ist aufgehoben:", "Please check the settings, especially the network interface (VPN). The old database has been kept:");
            format!("{what}\n\n{next}\n{}", aside.display())
        }
        Trouble::Unavailable { reason } => {
            let what = local("Velo kann seine Datenbank gerade nicht öffnen. Vielleicht benutzt sie ein anderes Programm, etwa eine Datensicherung, oder das Laufwerk ist voll.", "Velo cannot open its database right now. Another program may be using it, such as a backup, or the drive may be full.");
            let next = local("Deine Liste ist noch da, wird aber nicht angezeigt. Was du jetzt hinzufügst oder änderst, ist nach dem Beenden weg. Behebe die Ursache und starte Velo neu.", "Your list still exists but is not shown. Anything you add or change now is lost when you quit. Fix the cause, then restart Velo.");
            let reason = reason.trim_start_matches("Datenbank: ");
            format!("{what}\n\n{next}\n\n({reason})")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nennt_den_ort_der_alten_datenbank_und_den_grund() {
        let t = text(&Trouble::Damaged { aside: "C:/Daten/velo.db.kaputt-1".into(), kept: 0 });
        assert!(t.ends_with("C:/Daten/velo.db.kaputt-1") && t.contains("VPN") && t.contains("leeren Liste"), "{t}");
        let t = text(&Trouble::Damaged { aside: "C:/Daten/velo.db.kaputt-1".into(), kept: 12 });
        assert!(t.contains("Gerettet: 12.") && !t.contains("leeren Liste"), "{t}");
        let t = text(&Trouble::Unavailable { reason: "Datenbank: database is locked".into() });
        assert!(t.ends_with("(database is locked)"), "{t}");
    }
}
