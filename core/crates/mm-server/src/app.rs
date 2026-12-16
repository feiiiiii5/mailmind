//! The app as one process holds it: each use case bound to its adapters, this run's CSRF token, the page and the
//! port it is served on. A route reaches a use case here and nowhere else.
//!
//! What the app meets the world through comes in as `Seams`, so the app itself never knows whether it runs for a
//! person or under a test.

use std::path::PathBuf;
use std::sync::Arc;

use mm_accounts::Directory;
use mm_accounts::health::Health;
use mm_compose::snippets::Snippets;
use mm_curation::sweep_plan::StoredPlans;
use mm_kernel::seams::{Clock, Keychain, Outside};
use mm_mailbox::command_ports::Tokens;
use mm_mailbox::commands::{CommandParts, MailCommands};
use mm_mailbox::filing::{Filing, FilingParts};
use mm_mailbox::folders::Folders;
use mm_mailbox::gates::Gates;
use mm_mailbox::image_senders::ImageSenders;
use mm_mailbox::ingest::Ingest;
use mm_mailbox::labels::Labels;
use mm_mailbox::reconcile::{Reconciler, ReconcilerParts};
use mm_mailbox::reversal::Reversals;
use mm_mailbox::server_ops::ServerOps;
use mm_mailbox::session::MailServers;
use mm_mailbox::stats::LiveStats;
use mm_mailbox::sync_ports::Events;
use mm_mailbox::sync_record::SyncRecords;
use mm_mailbox::syncing::{Syncing, SyncingParts};
use mm_mailbox::undo::Undo;
use mm_store::compose::SnippetsDocument;
use mm_store::mailbox_image_senders::ImageSendersDocument;
use mm_store::places::Places;
use mm_store::{ConfigFile, Database, DbKey, PageFiles};

use crate::command_wiring::RandomTokens;
use crate::environment::{Environment, Settings};
use crate::events::Hub;
use crate::filing_wiring::{AroundRounds, CurationFiling, FilingFlags, MuteReverser, SnoozeReverser, UnblockReverser};
use crate::gates::AccountGates;
use crate::heard::Heard;
use crate::page::Page;
use crate::perimeter::Own;
use crate::serve::Work;
use crate::sync_wiring::{DirectoryAccounts, ImapServers, RuleBookClassifier};
use crate::wiring::{CurationPlans, KeptSessions, KnownAccounts, ListedAccounts, LiveSync, MailboxSyncs};
use crate::workers::Jobs;

/// Where the app reads the time and its secrets, and what it asks before it opens a file or reaches a host.
#[derive(Clone, Debug)]
pub struct Seams {
    pub clock: Arc<dyn Clock>,
    pub outside: Arc<dyn Outside>,
    pub keychain: Arc<dyn Keychain>,
    /// What makes a body's HTML safe for the reader and its frame: the sanitizer itself (`real::Sanitizing`), which
    /// only the test launcher takes away, to show the frame's walls hold alone.
    pub sanitizer: Arc<dyn mm_mailbox::ports::Sanitizer>,
    /// A domain's mail servers, which Settings asks of an address's domain (`mail_hosts::SystemMailHosts`): a test's
    /// asks its own nameserver, or none.
    pub mail_hosts: Arc<dyn mm_accounts::ports::MailHosts>,
    /// The model servers running on this Mac, which Settings looks for (`local_ai::LocalModelServers`): the known
    /// ones, a test's stand-ins, or none.
    pub local_ai: Arc<dyn mm_assistant::ports::LocalServers>,
    /// The time the IMAP gates' yields and waits count on: the system's monotonic clock (`gates::Monotonic`), which a
    /// test may hold still to keep a move's try standing aside as long as it likes.
    pub gate_time: Arc<dyn crate::gates::GateTime>,
}

/// How an app is assembled, beside its seams: the names it answers to, the mode it runs in, and in a webmail
/// person's the most their admin lets them spend on AI in a day (none: no cap but their own).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assembly {
    pub own: Own,
    pub mode: Mode,
    pub limit: Option<crate::install_config::AdminLimit>,
}

impl Assembly {
    /// A person's own app on this machine, served on loopback at `port`.
    pub fn desktop(port: u16) -> Assembly {
        Assembly { own: Own::loopback(port), mode: Mode::Desktop, limit: None }
    }
}

/// The mode an app runs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A person's own app on their own machine: the served page, or the Mac app's process.
    Desktop,
    /// The engine alone on a person's own machine, for the programs that read mail over MCP while no app is open
    /// (`mailmind-server mcp serve`): no page and none of its routes, mail synced, and nothing changed on a mail server,
    /// since nobody is there to ask for it.
    Programs,
    /// One webmail person's app in an install that serves many: it sees only the variables a person may
    /// (`Environment::for_person`), and its Directory reads no 1Password, no variable a credential names and no
    /// Proton Bridge password, so a credential of those styles is one this server doesn't read.
    Person,
}

/// The shell a person meets the app in, which the page asks (`/api/shell`) to know what it may offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    /// Their own machine: the served page, or the Mac app.
    Desktop,
    /// A webmail install, signed in to through its mail server.
    Webmail,
}

impl Shell {
    pub fn name(self) -> &'static str {
        match self {
            Shell::Desktop => "desktop",
            Shell::Webmail => "webmail",
        }
    }
}

/// Where the app keeps a person's secrets, which the page's words name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretsKept {
    /// The machine's own Keychain: the login Keychain on a Mac, the device's on a phone.
    Keychain,
    /// Sealed on the server under the install's key (`MAILMIND_INSTALL_KEY_FILE`).
    Sealed,
}

impl SecretsKept {
    pub fn name(self) -> &'static str {
        match self {
            SecretsKept::Keychain => "keychain",
            SecretsKept::Sealed => "sealed",
        }
    }
}

#[derive(Debug)]
pub struct App {
    /// The port it is served on.
    pub port: u16,
    /// The names it answers to, which the Host and Origin checks name.
    pub own: Own,
    /// This run's secret: the CSRF token `serve::answer` guards with, and the key of the cleanup's and a sweep's
    /// confirm tokens. A route never reads it for the request's token, which a session's guard may name instead
    /// (`perimeter::token`).
    pub csrf: String,
    pub page: Page,
    pub directory: Arc<Directory>,
    pub folders: Arc<Folders>,
    /// The sync: a folder's mail into the database (`work sync`, Undo's way back).
    pub ingest: Arc<Ingest>,
    /// Each account's IMAP gate, which every job that talks to its server holds.
    pub gates: Arc<dyn Gates>,
    /// Each account's connection, kept between the jobs that hold its gate: closed on a wake and logged out on a quit.
    pub kept: Arc<mm_mailbox::kept::KeptServers>,
    /// The change queue: a change to the mail on a server, and `work commands`.
    pub commands: Arc<MailCommands>,
    pub undo: Undo,
    pub filing: Arc<Filing>,
    /// A folder a person makes, renames or deletes, on the server and then here.
    pub folder_changes: mm_mailbox::folder_changes::FolderChanges,
    /// A plan a bulk command's preview froze, carried out (`/api/ai/do-confirm`).
    pub plans: mm_mailbox::plans::Plans,
    /// Each account's INBOX synced, one round at a time (`/api/refresh`).
    pub syncing: Arc<Syncing>,
    /// IDLE's workers, one for each account, which `Workers::start` starts: none in the served suites.
    pub realtime: Arc<mm_mailbox::realtime::Realtime>,
    /// Ghosts pruned: mail gone from the server (`/api/reconcile`, `work reconcile`).
    pub reconciler: Reconciler,
    /// Keys with no copy left and finished changes, let go a month on (`work forget`).
    pub forgetting: mm_mailbox::forgetting::Forgetting,
    /// The requests being answered now, which a stop waits for.
    pub work: Arc<Work>,
    /// The reads a person waits on: lists, conversations, the tray of changes.
    pub reading: crate::reading::Reading,
    // The page's own state, and what the app says of itself.
    /// Where the app reads the time.
    pub clock: Arc<dyn Clock>,
    /// The places the page's URLs name.
    pub places: Places,
    /// What the app tells the open tabs: `app.events.publish(Topic::Mute, json!({...}))`, or a use case's
    /// `Arc<dyn Events>`.
    pub events: Arc<Hub>,
    /// The words a person keeps for the composer.
    pub snippets: Snippets,
    /// The senders whose images load without asking, which a message opened reads too.
    pub image_senders: Arc<ImageSenders>,
    /// How each account stands.
    pub health: Health,
    /// What the app asks before it opens a file: the health check's reads of what the process holds among them.
    pub outside: Arc<dyn Outside>,
    /// Each account's stored inbox counted by bucket, kept until something moves them.
    pub stats: Arc<LiveStats>,
    /// The background jobs this process runs, which `Workers::start` schedules: none in the served suites.
    pub jobs: Arc<Jobs>,
    /// A Gmail account's own labels.
    pub labels: Labels,
    // Discovery's, Curation's and Attention's use cases.
    pub discovery: crate::bound::Discovery,
    pub curation: crate::bound::Curation,
    pub attention: crate::bound::Attention,
    pub tidying: crate::bound::Tidying,
    // Accounts' changes, and their test login.
    pub connections: mm_accounts::connections::Connections,
    /// The preset an address's account takes, as Settings asks while it is typed.
    pub presets: mm_accounts::presets::Presets,
    /// Compose's: a send, a draft, the outbox (`work outbox`) and the drafts' pushes (`work drafts`).
    pub compose: crate::compose_wiring::Compose,
    /// Which logins are held back after their server refused them (`/api/sync-retry-account` lets one go).
    pub logins: Arc<mm_accounts::logins::Logins>,
    /// A sender's cleanup and a sweep.
    pub cleanups: crate::cleanup_wiring::Cleanups,
    /// Today & next, an answer to an invite and an event file.
    pub calendar: crate::calendar_wiring::Calendar,
    /// The Assistant's: every AI call, the cost governor, and how AI stands.
    pub assistant: crate::assistant_wiring::Assistant,
    /// The assistant's background work and Tidy's run (`work assess`, `work tidy`), which `Workers::start` schedules.
    pub background: crate::background::Background,
    /// Folders beyond the Inbox, warmed as each sync round ends for the accounts asking (`work warm`).
    pub warming: Arc<mm_mailbox::warm::Warming>,
    /// Old mail's bodies, fetched a little at a time (`work backfill`), which `Workers::start` schedules.
    pub backfill: mm_mailbox::backfill::Backfill,
    /// How the process runs, `full` or `read-only`, as the debug routes say.
    pub profile: &'static str,
    /// A webmail person's tokens for their mailbox, which their session credential logs in with: bound to them as
    /// their App opens (`People`), and given new ones at each sign-in. None on the desktop.
    pub tokens: Option<Arc<crate::install_tokens::InstallTokens>>,
    /// Who hears of an account's change: its logins, IDLE and its kept connection. A provisioning tells them.
    pub account_events: Arc<dyn mm_accounts::ports::AccountEvents>,
    /// The shell it is met in: the webmail for a person's App (`Mode::Person`).
    pub shell: Shell,
    /// Where its secrets are kept.
    pub secrets_kept: SecretsKept,
    /// The install's mail server's own admin page, which its admin adds and removes people on: set by `People` as
    /// a webmail person's App opens, None on the desktop.
    pub stalwart_admin_url: Option<String>,
    /// The zone a webmail person chose, which every use case of their App reads the clock in: a change to their
    /// `time_zone` preference changes it at once. None on the desktop, which is in the machine's own zone.
    pub chosen_zone: Option<Arc<mm_store::zone_file::ChosenZone>>,
    /// The page's lists held as the core's views, a window at a time (`/api/view/open`).
    pub views: crate::views::Views,
    /// MailMind as an MCP server, which `Server::run` answers `/mcp` with: None unless MAILMIND_MCP is on or the app is
    /// for programs alone, and always for a webmail person's App.
    pub mcp: Option<crate::mcp_wiring::Mcp>,
    pub mode: Mode,
}

impl App {
    /// The app over the data in `settings.home`, serving the page built in `dist`, on `port`. It fails, saying why
    /// in words a person can act on and naming no secret, with the kind of way on there is, when the database's key
    /// can't be had or the database isn't ready.
    pub fn assemble(
        environment: &Environment,
        settings: &Settings,
        dist: PathBuf,
        port: u16,
        seams: &Seams,
    ) -> Result<App, crate::database_version::NotStarted> {
        App::assemble_with(environment, settings, dist, &Assembly::desktop(port), seams)
    }

    /// The app over the data in `settings.home`, serving the page built in `dist`, as `assembly` says: the names it
    /// answers to and the mode it runs in. It fails as `assemble` does.
    pub fn assemble_with(
        environment: &Environment,
        settings: &Settings,
        dist: PathBuf,
        assembly: &Assembly,
        seams: &Seams,
    ) -> Result<App, crate::database_version::NotStarted> {
        let Assembly { own, mode, limit } = assembly;
        // A person's App sees only what a person may of the install's environment, whatever it was handed.
        let for_person;
        let environment = match mode {
            Mode::Desktop | Mode::Programs => environment,
            Mode::Person => {
                for_person = environment.for_person();
                &for_person
            }
        };
        // With no person at it, the app changes nothing on a mail server, though it syncs as a full run does.
        let read_only = environment.read_only() || *mode == Mode::Programs;
        let syncs = !environment.read_only() || *mode == Mode::Programs;
        let key: DbKey = crate::database_version::key(environment, &settings.db(), seams)?;
        // A person's secrets are sealed on the server in a webmail install, or wherever the install's key is given.
        let secrets_kept = match (mode, environment.install_key_file()) {
            (Mode::Desktop | Mode::Programs, Ok(None)) => SecretsKept::Keychain,
            _ => SecretsKept::Sealed,
        };
        let csrf = crate::perimeter::new_token().map_err(|_| "the system's random source failed")?;
        let config = Arc::new(ConfigFile::new(settings.config(), seams.outside.clone()));
        // What 1Password gives this process, through the op PATH finds: an account's password, and the API key. A
        // person's App has none, and starts no program.
        let vault: Arc<dyn mm_accounts::ports::OnePassword> = match mode {
            Mode::Desktop | Mode::Programs => {
                Arc::new(crate::one_password::OpCli::new(environment, seams.outside.clone()))
            }
            Mode::Person => Arc::new(crate::one_password::NoOnePassword),
        };
        let op = Arc::new(mm_accounts::one_password::OpReads::new(vault));
        // What the Keychain gives the Assistant for its key, once for each version the config names, which the
        // Directory forgets as it keeps a key again or takes one out.
        let keychain_reads = Arc::new(mm_accounts::keychain_reads::KeychainReads::new(seams.keychain.clone()));
        let directory = Directory::new(config, seams.keychain.clone(), seams.clock.clone())
            .reading_keychain(keychain_reads.clone());
        // A webmail person's mailbox logs in with their tokens, kept in their own sealed items; they have that
        // mailbox alone.
        let install_tokens = match mode {
            Mode::Desktop | Mode::Programs => None,
            Mode::Person => {
                Some(Arc::new(crate::install_tokens::InstallTokens::new(seams.keychain.clone(), seams.clock.clone())))
            }
        };
        let access_tokens = install_tokens.clone().map(|tokens| tokens as Arc<dyn mm_accounts::ports::AccessTokens>);
        let directory = Arc::new(match (mode, &access_tokens) {
            (Mode::Person, Some(tokens)) => {
                directory.reading_tokens(tokens.clone()).provisioned_only().keys_from_install()
            }
            _ => directory
                .reading_op(op.clone())
                .reading_variables(Arc::new(environment.clone()))
                .reading_bridge(environment.bridge()),
        });
        // A password the file holds itself is never used (`mm_accounts::directory::PLAINTEXT`): the app starts all
        // the same, each such account says so, and the log says it once, by their count alone.
        if let Ok(written @ 1..) = directory.passwords_in_file() {
            mm_kernel::log::warning(
                "accounts",
                "mailmind.config.json holds the password of %(count)s account(s) itself, which MailMind never uses: \
                 type each in Settings, which keeps it in the Keychain and takes it out of the file",
                &[(mm_kernel::log::Field::Count, &written.to_string())],
                None,
            );
        }
        // An AI provider's key the file holds itself is never used either (`Off::KeyInFile`): AI says so, and the log
        // says it once, by their count alone.
        if let Ok(written @ 1..) = directory.api_keys_in_file() {
            mm_kernel::log::warning(
                "ai",
                "mailmind.config.json holds %(count)s AI provider's API key(s) itself, which MailMind never uses: keep \
                 each in Settings, which keeps it in the Keychain and takes it out of the file",
                &[(mm_kernel::log::Field::Count, &written.to_string())],
                None,
            );
        }
        // Every session logs in through `login`, which holds back a login its server refused; a refusal, and an
        // account's change, are heard by its logins. This process's own key names each login.
        let mut login_key = [0u8; 32];
        getrandom::fill(&mut login_key).map_err(|_| "the system's random source failed")?;
        let login_key = mm_accounts::login_hold::LoginKey::new(login_key);
        let logins = Arc::new(mm_accounts::logins::Logins::new(login_key, seams.clock.clone()));
        // Each account's syncs now, which its removal stops.
        let flights = Arc::new(mm_mailbox::flights::Flights::default());
        // How the sync stands now, for the digest and each account's health, and what a removal lets go of: bound to
        // the Syncing once it exists.
        let live_sync = Arc::new(LiveSync::default());
        let account_events: Arc<dyn mm_accounts::ports::AccountEvents> = Arc::new(crate::heard::AccountsHeard {
            logins: logins.clone(),
            flights: flights.clone(),
            live_sync: live_sync.clone(),
        });
        // IDLE's workers hear an account added, changed or removed once its logins have (`Realtime::reconcile`).
        let idle_heard = crate::idle_wiring::IdleHeard::over(account_events);
        // And then each account's kept connection, closed when it changes or goes.
        let kept_heard = crate::kept_wiring::KeptHeard::over(idle_heard.clone());
        let account_events: Arc<dyn mm_accounts::ports::AccountEvents> = kept_heard.clone();
        if let Some(tokens) = &install_tokens {
            tokens.tell(&directory, logins.clone(), account_events.clone());
        }
        let database = Arc::new(Database::new(settings.db(), key, seams.outside.clone()));
        let login = Arc::new(crate::login_wiring::ImapLogin {
            directory: directory.clone(),
            outside: seams.outside.clone(),
            database: database.clone(),
            logins: logins.clone(),
            events: account_events.clone(),
            unreached: syncs.then(|| live_sync.clone()),
            tokens: access_tokens.clone(),
        });
        crate::database_version::ready(&database, &*seams.clock)?;
        // What a GentleMail account's connection kept in a plain file of its own before migration 53, carried in.
        #[cfg(target_os = "macos")]
        crate::gentlemail::import_old_ids(&directory, &database);
        // Discovery's, Curation's and Attention's, in the person's own zone: the machine's (`TZ`), or the one a
        // webmail person's preference names, which they may change with their App open.
        let own_zone = mm_store::zone_file::person_zone(environment.zone(), &*seams.outside);
        let chosen_zone = match mode {
            Mode::Desktop | Mode::Programs => None,
            Mode::Person => {
                let chosen = Arc::new(mm_store::zone_file::ChosenZone::new(own_zone.clone()));
                if let Some(name) = chosen_zone_name(&directory) {
                    chosen.choose(&name, &*seams.outside);
                }
                Some(chosen)
            }
        };
        let zone: Arc<dyn mm_kernel::zone::Zone> = match &chosen_zone {
            Some(chosen) => chosen.clone(),
            None => own_zone,
        };
        let gates: Arc<dyn Gates> = Arc::new(AccountGates::timed(seams.gate_time.clone()));
        // Every session on a mail server but IDLE's, which keeps one of its own: each account keeps one connection for
        // the jobs that hold its gate and one for the sessions that don't (the sync, the older mail, the folder rail).
        let kept = Arc::new(mm_mailbox::kept::KeptServers::new(mm_mailbox::kept::KeptParts {
            opener: Arc::new(ImapServers { login: login.clone(), read_only }),
            gates: gates.clone(),
            accounts: Arc::new(crate::kept_wiring::DirectoryKeeping(directory.clone())),
            clock: seams.clock.clone(),
        }));
        kept_heard.tell(&kept);
        let sessions = Arc::new(KeptSessions(kept.clone()));
        let folders = Arc::new(Folders::new(
            Arc::new(KnownAccounts(directory.clone())),
            sessions.clone(),
            database.clone(),
            seams.clock.clone(),
        ));
        // The Assistant's: every AI call, and how AI stands, which the digest says.
        let assistant = crate::assistant_wiring::Assistant::assemble(
            crate::assistant_wiring::Parts {
                database: database.clone(),
                accounts: Arc::new(KnownAccounts(directory.clone())),
                servers: kept.clone(),
                gates: gates.clone(),
                folders: folders.clone(),
                config: Arc::new(ConfigFile::new(settings.config(), seams.outside.clone())),
                keychain: keychain_reads,
                op,
                outside: seams.outside.clone(),
                clock: seams.clock.clone(),
                zone: zone.clone(),
                local_ai: seams.local_ai.clone(),
                person: matches!(mode, Mode::Person),
                install_keys: matches!(mode, Mode::Person).then(|| seams.keychain.clone()),
                limit: limit.clone(),
            },
            environment,
        );
        let discovery = crate::bound::Discovery::assemble(&database, &directory, &folders, &seams.clock, &zone);
        let tidying = crate::bound::Tidying::assemble(&database, &seams.clock);
        // The calendar's, reading a TZID in the system's zone database.
        let zones = Arc::new(mm_store::calendar::SystemZones::new(seams.outside.clone()));
        let servers: Arc<dyn MailServers> = kept.clone();
        // The page's own state, and what the app says of itself.
        let places = Places::new(database.clone(), seams.clock.clone());
        let events = Arc::new(Hub::new().map_err(|_| "the system's random source failed")?);
        let snippets = Snippets::new(Arc::new(SnippetsDocument::new(database.clone(), seams.clock.clone())));
        let image_senders =
            Arc::new(ImageSenders::new(Arc::new(ImageSendersDocument::new(database.clone(), seams.clock.clone()))));
        let syncs = MailboxSyncs(SyncRecords::new(database.clone()), live_sync.clone());
        let health = Health::new(Arc::new(syncs), seams.clock.clone());
        let plans = CurationPlans(StoredPlans::new(
            database.clone(),
            Arc::new(mm_store::curation::CurationStore::new(database.clone(), seams.clock.clone())),
        ));
        let stats =
            Arc::new(LiveStats::new(Arc::new(ListedAccounts(directory.clone())), Arc::new(plans), seams.clock.clone()));
        let labels = Labels::new(database.clone());
        // What the Mailbox and Attention say happened, told to the open tabs.
        let heard = Arc::new(Heard { hub: events.clone(), stats: stats.clone(), folders: folders.clone() });
        let mailbox_events: Arc<dyn Events> = heard.clone();
        // A folder another client deleted or renamed, forgotten once the server is known not to have it.
        folders.forgetting_with(Arc::new(mm_mailbox::gone_folders::GoneFolders::new(
            database.clone(),
            mailbox_events.clone(),
            seams.clock.clone(),
            stats.clone(),
        )));
        let ingest = Arc::new(
            Ingest::new(
                Arc::new(DirectoryAccounts(directory.clone())),
                servers.clone(),
                database.clone(),
                Arc::new(RuleBookClassifier(Arc::new(mm_store::curation::CurationStore::new(
                    database.clone(),
                    seams.clock.clone(),
                )))),
                mailbox_events.clone(),
                seams.clock.clone(),
            )
            .flying_in(flights.clone())
            .reading_only(read_only)
            .forgetting_gone(folders.clone()),
        );
        // A message's body from its server where it isn't stored, on its account's gate; the reads a person waits on.
        // One whose folder has gone from the server forgets the folder.
        let fetch: Arc<dyn mm_mailbox::ports::BodyFetch> = Arc::new(
            mm_mailbox::fetching::Fetching::new(mm_mailbox::fetching::FetchingParts {
                stored: database.clone(),
                kept: database.clone(),
                servers: servers.clone(),
                gates: gates.clone(),
                clock: seams.clock.clone(),
            })
            .forgetting_gone(folders.clone()),
        );

        // A folder's sync as it opens, on a thread counted as the requests being answered are.
        let work = Arc::new(Work::default());
        let jobs = Arc::new(Jobs::new(seams.clock.clone()));
        let syncs = Arc::new(mm_mailbox::opening::FolderOpening::new(mm_mailbox::opening::OpeningParts {
            stored: database.clone(),
            sync: ingest.clone(),
            gates: gates.clone(),
            events: mailbox_events.clone(),
            folders: folders.clone(),
            background: Arc::new(crate::sync_wiring::WorkThreads(work.clone())),
            waits: mm_mailbox::opening::Waits::default(),
            inbox: live_sync.clone(),
            older: jobs.clone(),
        }));
        let reading = crate::reading::Reading::assemble(
            crate::reading::Adapters {
                accounts: Arc::new(KnownAccounts(directory.clone())),
                database: database.clone(),
                syncs,
                ai: Arc::new(crate::assistant_wiring::SharedStatus(assistant.status.clone())),
                folders: folders.clone(),
                invites: mm_calendar::invites::Invites::new(zones.clone(), zone.clone()),
                fetch: fetch.clone(),
                live_sync: live_sync.clone(),
                zone: zone.clone(),
                image_senders: image_senders.clone(),
                snapshots: *mode != Mode::Person,
            },
            environment,
            seams,
        );
        let tokens: Arc<dyn Tokens> = Arc::new(RandomTokens::default());
        let commands = Arc::new(MailCommands::new(CommandParts {
            store: database.clone(),
            accounts: Arc::new(KnownAccounts(directory.clone())),
            server: ServerOps::new(servers.clone(), read_only),
            gates: gates.clone(),
            clock: seams.clock.clone(),
            events: mailbox_events.clone(),
            tokens: tokens.clone(),
            read_only,
        }));
        let reversals = Arc::new(Reversals::new(commands.clone(), ingest.clone()));
        let filing = Arc::new(Filing::new(FilingParts {
            commands: commands.clone(),
            ingest: ingest.clone(),
            folders: folders.clone(),
            gates: gates.clone(),
            clock: seams.clock.clone(),
            events: mailbox_events.clone(),
            tokens,
            stats: stats.clone(),
        }));
        // A person's filters, judged of new Inbox mail as a sync stores it: what they ask is queued as Filing queues it.
        ingest.hear_arrivals(Arc::new(crate::arrival_wiring::ArrivalFlags::new(
            &database,
            &seams.clock,
            &zone,
            filing.clone(),
        )));
        // Curation's and Attention's, which file and queue through the Mailbox, and whose changes Undo takes back.
        let curation_filing = Arc::new(CurationFiling {
            filing: filing.clone(),
            stats: stats.clone(),
            store: Arc::new(mm_store::curation::CurationStore::new(database.clone(), seams.clock.clone())),
            folders: folders.clone(),
            events: mailbox_events.clone(),
        });
        // Stored mail sorted under an older classifier is sorted again, once, here alone (#20): no server is asked.
        // One that fails is tried again at the next start.
        let sorted_by = mm_store::curation::CurationStore::new(database.clone(), seams.clock.clone());
        if let Err(failure) = mm_curation::resort::once(&sorted_by, &sorted_by) {
            let class = match failure {
                mm_kernel::errors::Failure::Fault(fault) => fault.class,
                mm_kernel::errors::Failure::Problem(_) => "Problem",
            };
            mm_kernel::log::warning("curation", "stored mail couldn't be sorted again", &[], Some(class));
        }
        let curation =
            crate::bound::Curation::assemble(&database, &directory, &seams.clock, &zone, curation_filing.clone());
        let flags = Arc::new(FilingFlags(filing.clone()));
        let attention =
            crate::bound::Attention::assemble(&database, &directory, &seams.clock, &zone, flags, heard, read_only);
        let plans = crate::plan_wiring::plans(&filing, &database, &attention.snoozing);
        let undo = Undo::new(
            database.clone(),
            gates.clone(),
            seams.clock.clone(),
            mailbox_events.clone(),
            vec![
                reversals,
                Arc::new(SnoozeReverser(attention.snoozing.clone())),
                Arc::new(MuteReverser(attention.muting.clone())),
                Arc::new(UnblockReverser(curation.screener.clone())),
            ],
        );
        // The servers a cleanup, a sweep and expiry read and move live mail on.
        let cleanup_servers = servers.clone();
        let move_accounts = Arc::new(KnownAccounts(directory.clone()));
        let folder_changes =
            mm_mailbox::folder_changes::FolderChanges::new(mm_mailbox::folder_changes::FolderChangeParts {
                commands: commands.clone(),
                accounts: move_accounts.clone(),
                store: database.clone(),
                folders: folders.clone(),
                clock: seams.clock.clone(),
            });
        // Folders beyond the Inbox, warmed as each sync round ends for the accounts asking; and the body backfill.
        // Who may read mail over MCP, and their Trash among what is warmed.
        let consumers = crate::mcp_wiring::consumers(&database, &seams.clock);
        let serves_mcp = *mode == Mode::Programs || (*mode == Mode::Desktop && environment.mcp());
        let needing = serves_mcp.then(|| consumers.clone());
        let warming = crate::backfill_wiring::warming(&directory, &servers, &ingest, &folders, environment, needing);
        let backfill =
            crate::backfill_wiring::backfill(&directory, &database, &servers, &gates, &folders, &seams.clock);
        let around = Arc::new(AroundRounds {
            snoozing: attention.snoozing.clone(),
            jobs: jobs.clone(),
            commands: commands.clone(),
            realtime: std::sync::OnceLock::new(),
        });
        let syncing = Arc::new(Syncing::new(SyncingParts {
            ingest: ingest.clone(),
            accounts: move_accounts.clone(),
            store: database.clone(),
            folders: folders.clone(),
            events: mailbox_events.clone(),
            clock: seams.clock.clone(),
            around: around.clone(),
            warm: warming.clone(),
        }));
        live_sync.bind(syncing.clone());
        // IDLE: a worker for each account, which `Workers::start` sets going; what it hears syncs those accounts, and a
        // server a sync finds answering again has its worker connect now.
        let realtime = crate::idle_wiring::realtime(&directory, &login, &syncing, read_only, &idle_heard);
        around.bind_realtime(&realtime);
        let reconciler = Reconciler::new(ReconcilerParts {
            store: database.clone(),
            accounts: move_accounts,
            servers,
            gates: gates.clone(),
            folders: folders.clone(),
            events: mailbox_events,
            clock: seams.clock.clone(),
            stats: stats.clone(),
        });
        // Accounts' changes, and their test login.
        let probe = crate::account_wiring::ServerProbe {
            login: login.clone(),
            config: Arc::new(ConfigFile::new(settings.config(), seams.outside.clone())),
            read_only,
        };
        let connections = mm_accounts::connections::Connections::new(
            directory.clone(),
            Arc::new(probe),
            Arc::new(crate::mcp_wiring::ConsumersHeard { first: account_events.clone(), consumers: consumers.clone() }),
            seams.clock.clone(),
        )
        .keeping_mail(Arc::new(crate::account_wiring::KeptMail {
            database: database.clone(),
            gates: gates.clone(),
            flights,
        }));
        // Compose's, over sessions of its own and the config file as it is when each send goes.
        let compose = crate::compose_wiring::Compose::assemble(crate::compose_wiring::Parts {
            database: database.clone(),
            directory: directory.clone(),
            config: Arc::new(ConfigFile::new(settings.config(), seams.outside.clone())),
            outside: seams.outside.clone(),
            // Its copies' sessions log in as every other does, so a refused login is held back here too.
            servers: kept.clone(),
            gates: gates.clone(),
            folders: folders.clone(),
            events: events.clone(),
            ingest: ingest.clone(),
            clock: seams.clock.clone(),
            read_only,
            stats: stats.clone(),
            heard: Arc::new(Heard { hub: events.clone(), stats: stats.clone(), folders: folders.clone() }),
            follow_ups: attention.follow_ups.clone(),
            tokens: access_tokens,
        });
        // A sender's cleanup, a sweep and expiry, which file as the Screener does; a mailto: unsubscribe goes through
        // Compose's outbox.
        let cleanups = crate::cleanup_wiring::Cleanups::assemble(crate::cleanup_wiring::CleanupsParts {
            database: database.clone(),
            directory: directory.clone(),
            servers: cleanup_servers,
            gates: gates.clone(),
            filing: curation_filing,
            clock: seams.clock.clone(),
            zone: zone.clone(),
            secret: csrf.clone(),
            read_only,
            delivery: compose.delivery.clone(),
            outside: seams.outside.clone(),
        });
        let mcp = serves_mcp.then(|| {
            let parts = crate::mcp_wiring::McpParts {
                database: database.clone(),
                directory: directory.clone(),
                folders: folders.clone(),
                fetch: fetch.clone(),
                clock: seams.clock.clone(),
                zone: zone.clone(),
            };
            crate::mcp_wiring::Mcp::assemble(parts, consumers)
        });
        // An answer to an invite goes through Compose's outbox.
        let calendar = crate::calendar_wiring::Calendar::assemble(crate::calendar_wiring::CalendarParts {
            database: database.clone(),
            directory: directory.clone(),
            fetch,
            zones,
            clock: seams.clock.clone(),
            zone: zone.clone(),
            delivery: compose.delivery.clone(),
        });
        // The assistant's background work, and Tidy's run, which files through the Mailbox.
        let background = crate::background::Background::assemble(crate::background::Parts {
            database: database.clone(),
            assistant: &assistant,
            directory: directory.clone(),
            filing: filing.clone(),
            events: events.clone(),
            clock: seams.clock.clone(),
            zone: zone.clone(),
            drafts_ahead: !environment.no_draft_tick(),
            // A backlog goes as a batch unless MAILMIND_NO_BATCHES says otherwise.
            batches: !environment.no_batches(),
        });
        Ok(App {
            outside: seams.outside.clone(),
            port: own.port,
            own: own.clone(),
            csrf,
            page: Page::new(PageFiles::new(dist, seams.outside.clone())),
            directory,
            folders,
            ingest,
            gates,
            kept,
            commands,
            undo,
            filing,
            folder_changes,
            plans,
            syncing,
            realtime,
            reconciler,
            forgetting: mm_mailbox::forgetting::Forgetting::new(database.clone(), seams.clock.clone()),
            work,
            reading,
            clock: seams.clock.clone(),
            places,
            events,
            snippets,
            image_senders,
            health,
            stats,
            jobs,
            labels,
            discovery,
            curation,
            attention,
            tidying,
            connections,
            presets: mm_accounts::presets::Presets::new(seams.mail_hosts.clone()),
            compose,
            logins,
            cleanups,
            calendar,
            assistant,
            background,
            warming,
            backfill,
            profile: environment.profile(),
            tokens: install_tokens,
            account_events,
            shell: match mode {
                Mode::Desktop | Mode::Programs => Shell::Desktop,
                Mode::Person => Shell::Webmail,
            },
            secrets_kept,
            stalwart_admin_url: None,
            chosen_zone,
            views: crate::views::Views::new().map_err(|_| "the system's random source failed")?,
            mcp,
            mode: *mode,
        })
    }
}

/// The time zone a person's preferences name, None where they name none.
fn chosen_zone_name(directory: &Directory) -> Option<String> {
    let preferences = directory.preferences().ok()?;
    let name = preferences.get("preferences")?.get(mm_accounts::preferences::TIME_ZONE)?.as_str()?;
    (!name.is_empty()).then(|| name.to_owned())
}
