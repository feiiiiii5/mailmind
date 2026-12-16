//! The background work: the change queue's worker, and the jobs, each on a lane of its own that runs its rounds one
//! after another.
//!
//! A job is a name, a round, the seconds between rounds and the delay before the first. A round may say the seconds
//! until its next, when it knows better than the interval (reconcile spreads one cycle across the accounts). One that
//! fails, or panics, is logged and counted, and the job goes on at its interval. `Jobs` is what the app holds of
//! them: a kick that runs a job's next round now, and what each last did (`snapshot`, which `/api/debug/jobs` shows).
//!
//! Only `mailmind-server` starts them (`Workers::start`, or `Workers::for_programs` where no person is at it). The
//! served suites start none: their `work` line runs one pass of a job at a time, so what a suite sees depends only on
//! what it sends. A kick of a job this process doesn't schedule is kept by name (`kicked`), so a suite sees what would
//! have run now: `work kicked` runs those rounds.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mm_kernel::log::{self, Field};
use mm_kernel::seams::Clock;
use mm_mailbox::workers::{Kick, Queue, Stop, run_forever};
use serde_json::{Value, json};

use crate::app::App;

const TAG: &str = "jobs";
/// Seconds between automatic syncs.
pub const SYNC_INTERVAL: i64 = 300;
/// The job that reads what a first scan left of a folder's older mail.
pub const OLDER_MAIL: &str = "older-mail";
/// The job that logs out the kept connections that have served long enough.
pub const KEPT: &str = "kept";
/// The job that tries an account's server again while its trouble may pass.
pub const RETRY: &str = "retry";
/// Seconds between the minute's rounds: snoozes woken, follow-ups brought up to date.
pub const CLOCKED_INTERVAL: i64 = 60;

/// What one round came to: the seconds until the next when it knows better than the interval, or the class of what
/// went wrong.
pub type RoundOutcome = Result<Option<i64>, &'static str>;

/// How a job's rounds have gone. Times are the clock's seconds since the epoch.
#[derive(Debug, Default)]
struct Record {
    runs: u64,
    failures: u64,
    running: bool,
    last_started: Option<f64>,
    last_took: Option<f64>,
    last_error: Option<&'static str>,
    /// When its next round is due; None while a round runs.
    next_at: Option<f64>,
}

/// One job, as the app holds it: its timing, its kick and how its rounds went. Its round runs on its lane.
#[derive(Debug)]
pub struct Job {
    name: &'static str,
    every: i64,
    first: i64,
    kicked: Arc<Kick>,
    /// One round at a time.
    turn: Mutex<()>,
    record: Mutex<Record>,
}

impl Job {
    fn record(&self) -> std::sync::MutexGuard<'_, Record> {
        // Each change to a record is whole by the time the lock is let go.
        self.record.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The jobs this process schedules: none until `Workers::start` puts them here.
#[derive(Debug)]
pub struct Jobs {
    clock: Arc<dyn Clock>,
    jobs: Mutex<Vec<Arc<Job>>>,
    /// The jobs kicked that this process doesn't schedule, by name, until `kicked` takes them.
    unscheduled: Mutex<BTreeSet<String>>,
}

impl Jobs {
    pub fn new(clock: Arc<dyn Clock>) -> Jobs {
        Jobs { clock, jobs: Mutex::new(Vec::new()), unscheduled: Mutex::new(BTreeSet::new()) }
    }

    fn now(&self) -> f64 {
        self.clock.now().micros() as f64 / 1e6
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Vec<Arc<Job>>> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Schedule `name`, every `every` seconds, the first `first` seconds after its lane starts. A second job of a
    /// name is a mistake in the program.
    pub fn add(&self, name: &'static str, every: i64, first: i64) -> Arc<Job> {
        let mut jobs = self.held();
        assert!(!jobs.iter().any(|j| j.name == name), "a job named {name} is already scheduled");
        let job = Arc::new(Job {
            name,
            every,
            first,
            kicked: Arc::new(Kick::default()),
            turn: Mutex::new(()),
            record: Mutex::new(Record::default()),
        });
        jobs.push(job.clone());
        job
    }

    /// The names of the jobs scheduled.
    pub fn names(&self) -> Vec<&'static str> {
        self.held().iter().map(|j| j.name).collect()
    }

    /// Run the job's next round now rather than when it is due, if this process schedules it. One it doesn't is kept
    /// by name for `kicked`.
    pub fn kick(&self, name: &str) {
        let jobs = self.held();
        match jobs.iter().find(|j| j.name == name) {
            Some(job) => job.kicked.kick(),
            None => {
                self.unscheduled.lock().unwrap_or_else(PoisonError::into_inner).insert(name.to_owned());
            }
        }
    }

    /// The jobs kicked since this was last asked that this process doesn't schedule, by name, in order: rounds that
    /// would have run now, for whoever runs them by hand (the served suites' `work kicked`).
    pub fn kicked(&self) -> Vec<String> {
        std::mem::take(&mut *self.unscheduled.lock().unwrap_or_else(PoisonError::into_inner)).into_iter().collect()
    }

    /// One round of `job`, now, in this thread, after any round of it already running: the seconds until its next.
    pub fn run(&self, job: &Job, round: &dyn Fn() -> RoundOutcome) -> i64 {
        let _turn = job.turn.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let mut record = job.record();
            record.running = true;
            record.next_at = None;
            record.last_started = Some(self.now());
        }
        let began = Instant::now();
        // A round that panics fails as `Panic`, and the job goes on at its interval.
        let outcome = mm_kernel::errors::caught(round).unwrap_or_else(|fault| Err(fault.class));
        let mut record = job.record();
        record.runs += 1;
        record.running = false;
        record.last_took = Some(began.elapsed().as_secs_f64());
        match outcome {
            Ok(next) => {
                record.last_error = None;
                next.map_or(job.every, |seconds| seconds.max(0))
            }
            Err(class) => {
                record.failures += 1;
                record.last_error = Some(class);
                log::warning(TAG, "%(job)s failed", &[(Field::Job, job.name)], Some(class));
                job.every
            }
        }
    }

    /// The lane: wait out the delay, or a kick, then a round, until `stop`.
    pub fn lane(&self, job: &Job, round: &dyn Fn() -> RoundOutcome, stop: &Stop) {
        stop.wakes(job.kicked.clone());
        let mut delay = job.first;
        while !stop.is_set() {
            job.record().next_at = Some(self.now() + delay as f64);
            job.kicked.wait(Duration::from_secs(u64::try_from(delay).unwrap_or_default()));
            if stop.is_set() {
                return;
            }
            delay = self.run(job, round);
        }
    }

    /// Each job's interval, runs and failures, when its last round started and how long it took, its last error,
    /// and when its next round is due.
    pub fn snapshot(&self) -> Value {
        let jobs = self.held();
        Value::Array(
            jobs.iter()
                .map(|job| {
                    let r = job.record();
                    json!({"name": job.name, "every": job.every as f64, "runs": r.runs, "failures": r.failures,
                           "running": r.running, "last_started": r.last_started, "last_took": r.last_took,
                           "last_error": r.last_error, "next_at": r.next_at})
                })
                .collect(),
        )
    }
}

/// What a lane runs each round.
type Round = Box<dyn Fn() -> RoundOutcome + Send>;

/// The assistant's background jobs and Tidy's, each on a lane of its own: assess, draft-ahead, brief-ahead,
/// review-ahead and tidy.
fn background_lanes(app: &Arc<App>) -> Vec<(Arc<Job>, Round)> {
    use crate::background::{ASSESS_FIRST, ASSESS_INTERVAL, BRIEF_AHEAD, REVIEW_AHEAD, TIDY};
    use mm_assistant::prepared_replies::{DRAFT_TICK_INTERVAL, DRAFT_TICK_STARTUP_DELAY};
    type Of = fn(&crate::background::Background) -> RoundOutcome;
    let mut jobs: Vec<(&'static str, (i64, i64), Of)> =
        vec![("assess", (ASSESS_INTERVAL, ASSESS_FIRST), crate::background::Background::assess_round)];
    if app.background.drafts_ahead {
        jobs.push((
            "draft-ahead",
            (DRAFT_TICK_INTERVAL, DRAFT_TICK_STARTUP_DELAY),
            crate::background::Background::draft_ahead_round,
        ));
    }
    jobs.push(("brief-ahead", BRIEF_AHEAD, crate::background::Background::brief_ahead_round));
    jobs.push(("review-ahead", REVIEW_AHEAD, crate::background::Background::review_ahead_round));
    jobs.push(("tidy", TIDY, crate::background::Background::tidy_round));
    jobs.into_iter()
        .map(|(name, (every, first), round)| {
            let job = app.jobs.add(name, every, first);
            let app = app.clone();
            let round: Round = Box::new(move || round(&app.background));
            (job, round)
        })
        .collect()
}

/// The workers this process started, which a stop ends once each round in progress returns.
#[derive(Debug)]
pub struct Workers {
    stop: Arc<Stop>,
    threads: Vec<JoinHandle<()>>,
}

/// Reconcile's interval and the delay before its first round, from about how long it takes to go round every account
/// (`interval`), or None when that is 0 and it is off.
pub fn reconcile_timing(interval: i64) -> Option<(i64, i64)> {
    (interval > 0).then(|| (interval.max(mm_mailbox::reconcile::EVERY_AT_LEAST), interval.min(120)))
}

/// The expiry rules' interval and the delay before their first round, from the seconds between rounds (`interval`),
/// or None when that is 0 or below and they are off.
pub fn expire_timing(interval: i64) -> Option<(i64, i64)> {
    (interval > 0).then(|| (interval, interval.min(180)))
}

/// What the background work of a process covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does {
    /// A full run's.
    All,
    /// The read-only profile's: nothing that reaches a mail server unasked but the older mail's reading.
    Reads,
    /// An app's for programs alone: mail synced, and nothing changed or asked of the AI.
    Syncs,
}

impl Workers {
    /// Start the background work: the minute's round always, since it needs no mail server, the reading of a first
    /// scan's older mail, which changes nothing there, and the kept connections' sweep; and, unless the process only reads, each
    /// durable queue's worker (the change queue's), the sync, reconcile, the expiry rules and IDLE's workers.
    /// `reconcile_secs` is about how long reconcile takes to go round every account, and `expire_secs` the seconds
    /// between the expiry rules' rounds, each 0 for never.
    pub fn start(app: &Arc<App>, read_only: bool, reconcile_secs: i64, expire_secs: i64) -> Workers {
        Workers::begin(app, if read_only { Does::Reads } else { Does::All }, reconcile_secs, expire_secs)
    }

    /// Start what an app for programs alone does (`Mode::Programs`): all that brings mail in and keeps it as its servers
    /// have it, and nothing a person asks for or is told: no change to a server's mail, no send, no rule and no AI.
    pub fn for_programs(app: &Arc<App>, reconcile_secs: i64) -> Workers {
        Workers::begin(app, Does::Syncs, reconcile_secs, 0)
    }

    fn begin(app: &Arc<App>, does: Does, reconcile_secs: i64, expire_secs: i64) -> Workers {
        let stop = Arc::new(Stop::default());
        let mut lanes: Vec<(Arc<Job>, Round)> = Vec::new();
        if does != Does::Syncs {
            let clocked = app.clone();
            lanes.push((
                app.jobs.add("snooze", CLOCKED_INTERVAL, CLOCKED_INTERVAL),
                Box::new(move || {
                    mm_attention::followups::clocked_round(&clocked.attention.snoozing, &clocked.attention.follow_ups);
                    Ok(None)
                }),
            ));
        }
        // A first scan's older mail, a few steps of each folder a round, newest first. A first scan that leaves
        // some kicks it, a round that leaves more runs the next at once, and after a quit it goes on where the last
        // step stored left it. It only reads the server, and writes only this Mac's database, as opening a folder
        // does, so a process that only reads reads it too: a folder it opened first fills to its oldest message.
        let reading = app.syncing.clone();
        lanes.push((
            app.jobs.add(OLDER_MAIL, mm_mailbox::syncing::OLDER_EVERY, mm_mailbox::syncing::OLDER_FIRST),
            Box::new(move || reading.read_older().map(|more| more.then_some(1)).map_err(|fault| fault.class)),
        ));
        // The kept connections that have served long enough, logged out rather than left to their next lending: a
        // Proton Bridge account's background connection outlives its 90 seconds well before the next sync.
        let keeping = app.kept.clone();
        lanes.push((
            app.jobs.add(KEPT, mm_mailbox::kept::SWEEP_SECONDS, mm_mailbox::kept::SWEEP_SECONDS),
            Box::new(move || {
                keeping.retire_spent();
                Ok(None)
            }),
        ));
        let mut queues: Vec<Arc<dyn Queue>> = Vec::new();
        if does == Does::All {
            queues.push(app.commands.clone());
            // The outbox's worker, which a send kicks, and the drafts saved here pushed to their servers.
            queues.push(app.compose.queue());
        }
        if does != Does::Reads {
            let syncing = app.syncing.clone();
            // Its first round reads each 1Password credential first, so a long-running server needn't ask again.
            let (warming, warmed) = (app.directory.clone(), std::sync::Once::new());
            lanes.push((
                app.jobs.add("sync", SYNC_INTERVAL, 0),
                Box::new(move || {
                    warmed.call_once(|| crate::one_password::warm(&warming));
                    syncing.sync_once();
                    Ok(None)
                }),
            ));
            // An account whose server didn't answer, tried again every few seconds while its trouble may pass, so
            // the trouble ends within moments of the server answering. With none, a round does nothing.
            let retrying = app.syncing.clone();
            let every = mm_mailbox::sync_health::RETRY_SECONDS;
            lanes.push((
                app.jobs.add(RETRY, every, every),
                Box::new(move || {
                    retrying.try_unreached();
                    Ok(None)
                }),
            ));
            if let Some((every, first)) = reconcile_timing(reconcile_secs) {
                let reconciling = app.clone();
                lanes.push((
                    app.jobs.add("reconcile", every, first),
                    Box::new(move || Ok(Some(reconciling.reconciler.round(reconcile_secs)))),
                ));
            }
            if does == Does::All {
                let pushing = app.clone();
                lanes.push((
                    app.jobs.add("draft-push", mm_compose::draft_journal::PUSH_TICK, 5),
                    Box::new(move || pushing.compose.drafting.push_round().map(|_| None).map_err(|fault| fault.class)),
                ));
            }
            if let Some((every, first)) = expire_timing(expire_secs) {
                let expiring = app.clone();
                lanes.push((
                    app.jobs.add("expire", every, first),
                    Box::new(move || {
                        expiring.cleanups.expiry.round().map_err(|fault| fault.class)?;
                        Ok(None)
                    }),
                ));
            }
            // What has gone, let go a month on: keys with no copy left, finished changes and the Assistant's
            // finished batches, daily. It writes, so a process that only reads leaves it.
            let forgetting = app.clone();
            lanes.push((
                app.jobs.add("forget", mm_mailbox::forgetting::EVERY, mm_mailbox::forgetting::FIRST),
                Box::new(move || {
                    forgetting.forgetting.round().map_err(|fault| fault.class)?;
                    forgetting.background.forget_batches_round()
                }),
            ));
            // Old mail's bodies, a dozen a round, so it is full-text searchable: a round says when the next is due.
            let backfilling = app.clone();
            lanes.push((
                app.jobs.add("backfill", mm_mailbox::backfill::EVERY, mm_mailbox::backfill::FIRST),
                Box::new(move || backfilling.backfill.round().map(Some).map_err(|fault| fault.class)),
            ));
            // The assistant's background work: triage, which a sync with new mail kicks; replies drafted ahead,
            // unless MAILMIND_NO_DRAFT_TICK; and the opt-in rounds, the brief and the review written ahead and Tidy.
            if does == Does::All {
                lanes.extend(background_lanes(app));
            }
        }
        let mut threads = Vec::new();
        for queue in queues {
            let stop = stop.clone();
            let name = format!("worker:{}", queue.tag());
            threads.extend(std::thread::Builder::new().name(name).spawn(move || run_forever(&*queue, &stop)));
        }
        for (job, round) in lanes {
            let (stop, app) = (stop.clone(), app.clone());
            let name = format!("job:{}", job.name);
            threads.extend(std::thread::Builder::new().name(name).spawn(move || app.jobs.lane(&job, &*round, &stop)));
        }
        // IDLE's workers, one for each account, unless the process only reads.
        if does != Does::Reads {
            threads.extend(crate::idle_wiring::watch(app, &stop));
        }
        if does == Does::Reads {
            log::info(
                TAG,
                "(auto-sync disabled: the read-only profile refuses any change that would reach a mail server, \
                 and what a full run queued waits for the next; snooze still runs)",
                &[],
            );
        }
        // The AI in force, said once the jobs start: never the service's URL, nor a key.
        if does != Does::Syncs {
            log::info("ai", "%(engine)s", &[(Field::Engine, &app.assistant.describe_engine())]);
        }
        Workers { stop, threads }
    }

    /// End every worker once its round in progress returns, and wait for them.
    pub fn stop(self) {
        self.stop.stop();
        for thread in self.threads {
            let _ = thread.join();
        }
    }
}
