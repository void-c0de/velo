//! Netzzugriffe neben den Downloads: Links pruefen, Updates. Sie haengen an derselben
//! Schnittstelle und enden, sobald eine andere gilt.

use std::future::Future;
use std::net::IpAddr;
use std::time::Duration;

use velo_engine::reqwest::Client;

use crate::{Error, Manager, Result};

/// Worueber Velo gerade laedt: gewaehlte Schnittstelle und gebundene Adresse.
pub(crate) type Line = (Option<String>, Option<IpAddr>);

/// So schnell merkt eine laufende Abfrage, dass eine andere Leitung gilt.
const POLL: Duration = Duration::from_millis(100);

/// Zugang fuer alles, was kein Download ist. Folgt keinen Weiterleitungen.
pub struct Access {
    mgr: Manager,
    client: Client,
    line: Line,
}

impl Access {
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// Ist eine Schnittstelle gewaehlt?
    pub fn bound(&self) -> bool {
        self.line.0.is_some()
    }

    /// Bricht `work` ab, sobald die Schnittstelle fehlt oder eine andere gewaehlt ist.
    pub async fn run<T>(&self, work: impl Future<Output = T>) -> Result<T> {
        self.mgr.on_line(&self.line, work).await
    }
}

impl Manager {
    pub(crate) fn line(&self) -> Line {
        (self.settings().interface, self.inner.engine.bind())
    }

    /// Fehler, solange die gewaehlte Schnittstelle fehlt. Fragt die Adapter ab, kann also dauern.
    pub fn access(&self) -> Result<Access> {
        let line = self.line();
        self.net_guard()?;
        Ok(Access { client: self.inner.engine.page_client()?, mgr: self.clone(), line })
    }

    pub(crate) async fn on_line<T>(&self, line: &Line, work: impl Future<Output = T>) -> Result<T> {
        let changed = async {
            while self.line() == *line {
                tokio::time::sleep(POLL).await;
            }
        };
        tokio::select! {
            biased;
            () = changed => Err(Error::Network("Die Netzwerkschnittstelle hat gewechselt. Bitte noch einmal versuchen.".into())),
            r = work => Ok(r),
        }
    }

    /// Wie `on_line`, beginnt auf der neuen Leitung aber von vorn. `work` fragt selbst `net_guard`.
    pub(crate) async fn on_any_line<T, F: Future<Output = T>>(&self, work: impl Fn() -> F) -> T {
        loop {
            let line = self.line();
            if let Ok(r) = self.on_line(&line, work()).await {
                return r;
            }
            // Gerade umgestellt: Die Bindung folgt der Einstellung erst nach einem Moment
            tokio::time::sleep(POLL * 3).await;
        }
    }
}
