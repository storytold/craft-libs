//! A family's licence and NOTICE texts, read through the store on request.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use craft_host::Host;

use crate::index::Family;
use crate::panel::app::{Detail, FontsPanel, Problem, family_key};
use crate::panel::jobs;
use crate::panel::reply::{Reply, STOPPED};
use crate::store::LegalText;

/// A licence or NOTICE text being read, or read.
pub(crate) enum Legal {
    Loading {
        rx: Receiver<jobs::JobResult<Option<String>>>,
        previous_error: Option<String>,
    },
    /// `None` when the family has no such file.
    Ready(Option<String>),
    Failed(String),
    Refused,
}

/// What a licence or NOTICE text is kept by: the family's key, which text, and the file's sha256 (else its path), so a
/// file an index refresh changed is read again.
pub(crate) type LegalKey = (String, LegalText, String);

pub(crate) type LegalTexts = HashMap<LegalKey, Legal>;

pub(crate) fn legal_key(family: &Family, which: LegalText) -> LegalKey {
    let file = match which {
        LegalText::License => family.license_file.as_ref(),
        LegalText::Notice => family.notice_file.as_ref(),
    };
    let identity = match (file, which) {
        (Some(file), _) => file.sha256.clone(),
        (None, LegalText::License) => family.license_path.clone().unwrap_or_default(),
        (None, LegalText::Notice) => String::new(),
    };
    (family_key(&family.source, &family.family), which, identity)
}

impl FontsPanel {
    /// Takes in the texts that were read.
    pub(crate) fn poll_legal(&mut self) {
        for state in self.legal.values_mut() {
            if let Legal::Loading { rx, previous_error } = state {
                match rx.try_recv() {
                    Ok(Some(Ok(text))) => *state = Legal::Ready(text),
                    Ok(Some(Err(e))) => *state = Legal::Failed(e.0),
                    Ok(None) => {
                        *state = previous_error.take().map_or(Legal::Refused, Legal::Failed);
                        self.notice = Some(Problem::OnlyTheUser);
                    }
                    Err(TryRecvError::Empty) => {}
                    // The job answers also when it could not run, so this is not a family without the file.
                    Err(TryRecvError::Disconnected) => *state = Legal::Failed(STOPPED.to_owned()),
                }
            }
        }
    }

    /// Reads the NOTICE of the family the details sheet shows once downloads are allowed: an Apache family's NOTICE is
    /// shown with its fonts.
    pub(crate) fn read_notice(&mut self, host: Option<&Arc<Host>>) {
        let Some((index, i)) = self.index().zip(self.detail_family()) else { return };
        let Some(family) = index.families().get(i).filter(|family| family.notice_file.is_some()) else { return };
        let state = self.legal.get(&legal_key(family, LegalText::Notice));
        if !matches!(state, None | Some(Legal::Refused)) {
            return;
        }
        let retry = matches!(state, Some(Legal::Refused));
        let injected = self.detail_injected;
        if !self.jobs.refuses(injected, false) && self.allowed_for(injected) {
            if retry && self.refused() {
                self.notice = None;
            }
            self.start_legal(host, i, LegalText::Notice, injected);
        }
    }

    fn detail_family(&self) -> Option<usize> {
        match &self.detail {
            Some(Detail::Family(i)) => Some(*i),
            _ => None,
        }
    }

    /// Reads the licence or NOTICE text of the `i`th family through the store, as a job.
    pub(crate) fn load_legal(&mut self, host: Option<&Arc<Host>>, i: usize, which: LegalText) {
        if !self.refuses_injected(false) {
            self.start_legal(host, i, which, self.injected);
        }
    }

    fn start_legal(&mut self, host: Option<&Arc<Host>>, i: usize, which: LegalText, injected: bool) {
        let Some(index) = self.index() else { return };
        let Some(family) = index.families().get(i).cloned() else { return };
        let (tx, rx) = channel();
        let key = legal_key(&family, which);
        let previous_error = match self.legal.remove(&key) {
            Some(Legal::Failed(error)) => Some(error),
            _ => None,
        };
        self.legal.insert(key, Legal::Loading { rx, previous_error });
        let installer = Arc::clone(&self.installer);
        let reply = Reply::new(tx, self.jobs.waker());
        jobs::spawn(
            host,
            "font-licence",
            self.jobs.guarded(injected, false, move |refused| {
                reply.run(|| (!refused).then(|| jobs::download_installer(installer.as_ref(), injected).legal_text(&index, &family, which)));
            }),
        );
    }
}
