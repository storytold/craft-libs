//! The one request that costs credits.
use super::{
    Generator,
    disk::{Disk, Held, Kept, NoLock},
    quote::{Approval, NotSent, Submitted},
    record::{JobId, Privacy, Record, Stage, token},
    records::unix,
};
use crate::{
    clock::CancelToken,
    error::{Error, ErrorKind},
    http::{Once, picture_log_is_safe},
};
use serde_json::{Value, json};
use std::sync::Arc;

const GENERATE: &str = "/v1/omni_gen/generate/image";
/// What ArtCraft says about an identifier it has seen before.
const REPEATED: &str = "repeated idempotency token";

impl Generator {
    /// Sends the approved request once. Nothing in this crate sends it again.
    ///
    /// Before that it asks ArtCraft whose session it is, what the picture costs now and how many
    /// credits there are, and writes the record to the disk. This call can take as long as
    /// [`crate::AccountConfig::generate_timeout`].
    ///
    /// The cancel, the age of the approval and the permission are looked at for the last time when the
    /// connection for the request is open, right before it goes out. A cancel does not cut the opening
    /// short. After the last look it is ignored, since only the answer says whether credits were spent. A
    /// price that changes while the connection is opened is not seen.
    ///
    /// The record of a request that was not sent is deleted. When its file cannot be deleted, or another
    /// window keeps the records locked for longer than a few seconds, the record counts as deleted in this
    /// app only, and later calls of this method and of [`Self::advance`] try again. When the app ends before
    /// that worked, the picture is [`super::JobState::Unsure`] at the next start, and
    /// [`super::Records::allow_new_try`] closes the question.
    ///
    /// # Errors
    /// [`NotSent`] says why no request went out. After an answer there is no error, also when it could
    /// not be written down. Then [`super::Job::unsaved`] is true.
    pub fn submit(&self, approval: Approval, cancel: &CancelToken) -> Result<Submitted, NotSent> {
        approval.is_good()?;
        picture_log_is_safe().map_err(NotSent::Unreachable)?;
        let disk = &self.inner.records.disk;
        if !Arc::ptr_eq(disk, &approval.quote.records.disk) {
            return Err(NotSent::OtherAccount);
        }
        let _sending = disk.lock_sending().map_err(|refused| match refused {
            NoLock::Held => NotSent::Busy,
            NoLock::Failed(error) => NotSent::Record(error),
        })?;
        nothing_is_open(disk)?;
        let (balance, clock_ahead) = self.still_true(&approval, cancel)?;
        let id = JobId::random().ok_or_else(|| NotSent::Record(Error::new(ErrorKind::Internal, "the system gave no random numbers")))?;
        // The questions above take time, and so does the disk.
        still_wanted(&approval, cancel)?;
        let record = self.first_record(id, &approval, balance, clock_ahead);
        let _job = start_record(disk, &record)?;
        let cancel = cancel.clone();
        let wanted = move || still_wanted(&approval, &cancel);
        let signed = &self.inner.signed;
        // Opening the connection takes time too, so it is asked again when that is done.
        let sent = wanted().and_then(|()| signed.core.http.post_once(GENERATE, &generate_body(&record), &signed.session, wanted));
        match sent {
            Ok(answer) => self.note(record, answer),
            Err(refused) => {
                disk.delete(&record.id);
                Err(refused)
            }
        }
    }

    /// Asks again for everything the person saw. Returns the balance, and how far ArtCraft's clock is
    /// ahead.
    fn still_true(&self, approval: &Approval, cancel: &CancelToken) -> Result<(u64, Option<i64>), NotSent> {
        let generator = self.clone();
        let account = cancel.run(move |_| generator.inner.signed.check()).map_err(|error| match error.kind {
            ErrorKind::Auth => NotSent::SignedOut,
            ErrorKind::Cancelled => NotSent::Cancelled,
            _ => NotSent::Unreachable(error),
        })?;
        if account.id != self.inner.records.disk.account() {
            return Err(NotSent::OtherAccount);
        }
        let (generator, settings) = (self.clone(), approval.quote.settings.clone());
        let now = cancel.run(move |_| generator.inner.price(&settings)).map_err(|error| before_sending(error, NotSent::PriceUnknown))?;
        let price = now.credits;
        if price != approval.quote.credits {
            return Err(NotSent::PriceChanged { was: approval.quote.credits, now: price });
        }
        let generator = self.clone();
        let read = cancel.run(move |_| generator.inner.signed.core.credits(&generator.inner.signed.session));
        let balance = read.map_err(|error| before_sending(error, NotSent::BalanceUnknown))?.total;
        if balance < price { Err(NotSent::NotEnough { price, balance }) } else { Ok((balance, now.clock_ahead)) }
    }

    fn first_record(&self, id: JobId, approval: &Approval, balance: u64, clock_ahead: Option<i64>) -> Record {
        let quote = &approval.quote;
        Record {
            id,
            account: self.inner.records.disk.account().to_owned(),
            pressed_at: unix(self.inner.signed.core.clock.date()),
            clock_ahead,
            settings: quote.settings.clone(),
            model_name: quote.model_name.clone(),
            description: approval.description.clone(),
            price: quote.credits,
            balance,
            stage: Stage::Sending,
            job: None,
            media: None,
            file: None,
            failure: None,
            save_problem: None,
            private: Privacy::NotYet,
            missing_since: None,
            waiting: true,
            removed: false,
        }
    }

    /// Writes down what the answer says.
    fn note(&self, record: Record, answer: Once) -> Result<Submitted, NotSent> {
        let disk = &self.inner.records.disk;
        let id = record.id.clone();
        let job = |stage: Stage, token: Option<String>| {
            let changed = disk.change(&id, |record| {
                (record.stage, record.job) = (stage, token.clone());
                Ok(())
            });
            // The file of the record was damaged or deleted meanwhile. The answer still counts.
            let kept = changed.unwrap_or_else(|_| {
                let record = Record { stage, job: token, ..record.clone() };
                disk.keep(record.clone());
                Kept { record, unsaved: true }
            });
            disk.job_when(&kept, false)
        };
        let unsure = || Submitted::Unsure(disk.job_when(&Kept { record: record.clone(), unsaved: false }, false));
        Ok(match answer {
            Once::Yes(reply) => match token(reply.body.get("inference_job_token")) {
                Some(token) => Submitted::Started(job(Stage::Started, Some(token))),
                None => unsure(),
            },
            Once::Refused { status: 400, message } if message == REPEATED => unsure(),
            Once::Refused { status: 400, .. } => Submitted::Refused(job(Stage::Refused, None)),
            Once::Refused { status, .. } => {
                disk.delete(&id);
                if status == 402 { Submitted::NotEnoughCredits } else { Submitted::SignInEnded }
            }
            Once::NotSent(error) => {
                disk.delete(&id);
                return Err(before_sending(error, NotSent::Unreachable));
            }
            Once::Unsure => unsure(),
        })
    }
}

/// The press is recent enough, and the person has neither stopped it nor taken the permission back.
fn still_wanted(approval: &Approval, cancel: &CancelToken) -> Result<(), NotSent> {
    approval.is_good()?;
    cancel.check().map_err(|_| NotSent::Cancelled)
}

/// An error of a question about the price or the balance.
fn before_sending(error: Error, unknown: impl FnOnce(Error) -> NotSent) -> NotSent {
    match error.kind {
        ErrorKind::Auth => NotSent::SignedOut,
        ErrorKind::Cancelled => NotSent::Cancelled,
        ErrorKind::Network => NotSent::Unreachable(error),
        _ => unknown(error),
    }
}

/// Looks for an earlier picture that has to be settled first. The caller holds the sending lock, so a
/// record that says "sending" is never a request on its way. Another window may hold that job's own
/// lock for a moment, and that is no reason to go on. A file that the system does not give now can hold
/// an open question, so nothing is sent. A damaged one holds up nothing, since nobody could answer it.
fn nothing_is_open(disk: &Disk) -> Result<(), NotSent> {
    disk.write_newer();
    let listed = disk.every_record().map_err(NotSent::Record)?;
    let records = || listed.kept.iter().map(|kept| &kept.record);
    if let Some(open) = records().find(|record| record.stage == Stage::Sending) {
        return Err(NotSent::Unanswered(open.id.clone()));
    }
    // While another window has the change lock, a deletion here can hide the picture that the window found.
    if records().any(Record::holds_up_the_next) || disk.found_after_deletion().iter().any(Record::holds_up_the_next) {
        return Err(NotSent::Busy);
    }
    listed.not_read.map_or(Ok(()), |error| Err(NotSent::Record(error)))
}

/// Puts the record on the disk before anything is sent.
fn start_record(disk: &Disk, record: &Record) -> Result<Held, NotSent> {
    let lock = disk.lock_job(&record.id).map_err(|refused| match refused {
        NoLock::Held => NotSent::Busy,
        NoLock::Failed(error) => NotSent::Record(error),
    })?;
    disk.create(record).map_err(NotSent::Record)?;
    Ok(lock)
}

/// The price request with the description and the identifier.
fn generate_body(record: &Record) -> Value {
    let mut body = record.settings.body();
    body.insert("idempotency_token".to_owned(), json!(record.id.as_str()));
    body.insert("prompt".to_owned(), json!(record.description));
    Value::Object(body)
}
