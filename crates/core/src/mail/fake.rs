//! A scripted IMAP server over an in-memory pipe, for tests: it answers the
//! commands a read-only session sends and records every command it receives
//! (a LOGIN's password redacted), so a test can prove what was sent. Folders
//! with [`Mailbox`] contents answer EXAMINE, `UID SEARCH SINCE` and `UID
//! FETCH` from synthetic RFC 5322 messages the test writes; the contents are
//! shared, so a test can change them between syncs.
use super::{BoxStream, Connector, Error};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};

/// One message of a scripted folder.
#[derive(Clone, Debug)]
pub struct Message {
    pub uid: u32,
    pub flags: Vec<&'static str>,
    /// The INTERNALDATE's day; the time is always 09:30:00 +0900.
    pub day: jiff::civil::Date,
    pub raw: Vec<u8>,
    /// The RFC822.SIZE the server announces; the raw length when `None`.
    pub size: Option<u32>,
    /// A `BODY.PEEK[]` of this message sends half its literal and then
    /// nothing more, as a slow or stuck link would.
    pub stall: bool,
}

impl Message {
    pub fn new(uid: u32, day: jiff::civil::Date, raw: impl Into<Vec<u8>>) -> Self {
        Self {
            uid,
            flags: Vec::new(),
            day,
            raw: raw.into(),
            size: None,
            stall: false,
        }
    }
    pub fn flags(mut self, flags: &[&'static str]) -> Self {
        self.flags = flags.to_vec();
        self
    }
    fn size(&self) -> u32 {
        self.size.unwrap_or(self.raw.len() as u32)
    }
    /// The header block, through its empty line.
    fn header(&self) -> &[u8] {
        let end = self
            .raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map_or(self.raw.len(), |i| i + 4);
        &self.raw[..end]
    }
}

/// A scripted folder's contents.
#[derive(Clone, Debug)]
pub struct Mailbox {
    pub uid_validity: u32,
    pub messages: Vec<Message>,
}

/// Every scripted folder by name, shared by all connections of a script.
#[derive(Clone, Debug, Default)]
pub struct Mailboxes(Arc<Mutex<BTreeMap<String, Mailbox>>>);

impl Mailboxes {
    pub fn set(&self, name: &str, mailbox: Mailbox) {
        self.0.lock().unwrap().insert(name.to_owned(), mailbox);
    }
    /// Changes a folder in place (flags, an expunge, a new UIDVALIDITY).
    pub fn change(&self, name: &str, change: impl FnOnce(&mut Mailbox)) {
        change(
            self.0
                .lock()
                .unwrap()
                .get_mut(name)
                .expect("a scripted folder"),
        );
    }
    fn get(&self, name: &str) -> Option<Mailbox> {
        self.0.lock().unwrap().get(name).cloned()
    }
}

/// Called with each body FETCH's number (1 for the first) as it arrives,
/// before the reply: a test cancels or switches `email` off here.
#[derive(Clone)]
pub struct OnBodyFetch(Arc<dyn Fn(usize) + Send + Sync>);

impl std::fmt::Debug for OnBodyFetch {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("OnBodyFetch")
    }
}

/// How the server answers LOGIN.
#[derive(Clone, Debug)]
pub enum Login {
    Accept,
    /// `NO` with this text.
    No(String),
    /// `BAD` with this text.
    Bad(String),
}

/// One LIST entry: attributes as sent (`\HasNoChildren \Sent`) and the
/// mailbox name as sent, before quoting.
#[derive(Clone, Debug)]
pub struct Entry {
    pub attributes: &'static str,
    pub name: &'static str,
}

#[derive(Clone, Debug)]
pub struct Script {
    pub greeting: &'static str,
    pub login: Login,
    pub folders: Vec<Entry>,
    /// Closes the connection when this command verb arrives, unanswered.
    pub close_on: Option<&'static str>,
    /// Sends the greeting and then never answers anything.
    pub hang: bool,
    pub mailboxes: Mailboxes,
    /// Folders whose EXAMINE gets a tagged NO.
    pub refuse_examine: Vec<&'static str>,
    pub on_body_fetch: Option<OnBodyFetch>,
    /// How many body FETCHes the servers of this script have received.
    pub body_fetches: Arc<Mutex<usize>>,
}

impl Script {
    /// A server that accepts the login and lists `folders`.
    pub fn accepting(folders: Vec<Entry>) -> Self {
        Self {
            greeting: "* OK [CAPABILITY IMAP4rev1 SPECIAL-USE] Fake IMAP ready",
            login: Login::Accept,
            folders,
            close_on: None,
            hang: false,
            mailboxes: Mailboxes::default(),
            refuse_examine: Vec::new(),
            on_body_fetch: None,
            body_fetches: Arc::default(),
        }
    }

    /// Calls `hook` at each body FETCH (see [`OnBodyFetch`]).
    pub fn on_body_fetch(mut self, hook: impl Fn(usize) + Send + Sync + 'static) -> Self {
        self.on_body_fetch = Some(OnBodyFetch(Arc::new(hook)));
        self
    }

    /// Gmail's folders with a Korean interface: SPECIAL-USE roles on
    /// localized names (modified UTF-7).
    pub fn gmail_korean() -> Self {
        Self::accepting(vec![
            entry("\\HasNoChildren", "INBOX"),
            entry("\\HasChildren \\Noselect", "[Gmail]"),
            entry("\\All \\HasNoChildren", "[Gmail]/&yATMtLz0rQDVaA-"),
            entry("\\Drafts \\HasNoChildren", "[Gmail]/&x4TC3Lz0rQDVaA-"),
            entry("\\HasNoChildren \\Sent", "[Gmail]/&vPSwuNO4ycDVaA-"),
            entry("\\HasNoChildren \\Junk", "[Gmail]/&wqTTOA-"),
            entry("\\Flagged \\HasNoChildren", "[Gmail]/&vMTUXNO4ycDVaA-"),
            entry("\\HasNoChildren \\Trash", "[Gmail]/&1zTJwNG1-"),
            entry("\\HasNoChildren \\Important", "[Gmail]/&yRHGlA-"),
        ])
    }

    /// Naver-style English folder names with SPECIAL-USE roles, plus a
    /// folder named like a role that carries no attribute.
    pub fn naver_english() -> Self {
        Self::accepting(vec![
            entry("", "INBOX"),
            entry("\\Sent", "Sent Messages"),
            entry("\\Drafts", "Drafts"),
            entry("\\Trash", "Deleted Messages"),
            entry("\\Junk", "Spam"),
            entry("", "Trash"),
            entry("", "Classes/CSE4100"),
        ])
    }

    /// Hands every connection a new server running this script and returns
    /// the shared command log.
    pub fn connector(self) -> (Connector, Commands) {
        let commands = Commands::default();
        let log = commands.clone();
        let connector = Connector::scripted(move |_| {
            let script = self.clone();
            let log = log.clone();
            Box::pin(async move { Ok(script.spawn(log)) })
        });
        (connector, commands)
    }

    /// Starts the server on one end of a pipe and returns the other end.
    pub fn spawn(self, commands: Commands) -> BoxStream {
        let (client, server) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move {
            let _ = self.serve(server, commands).await;
        });
        Box::new(client)
    }

    async fn serve(self, stream: DuplexStream, commands: Commands) -> std::io::Result<()> {
        let mut stream = BufReader::new(stream);
        stream
            .write_all(format!("{}\r\n", self.greeting).as_bytes())
            .await?;
        if self.hang {
            // Keep the pipe open without answering until the client gives up.
            let mut sink = Vec::new();
            let _ = tokio::io::AsyncReadExt::read_to_end(&mut stream, &mut sink).await;
            return Ok(());
        }
        let mut line = String::new();
        // The examined folder's name, when it has scripted contents.
        let mut selected: Option<String> = None;
        loop {
            line.clear();
            if stream.read_line(&mut line).await? == 0 {
                return Ok(());
            }
            let line = line.trim_end();
            let (tag, rest) = line.split_once(' ').unwrap_or((line, ""));
            let (verb, arguments) = rest.split_once(' ').unwrap_or((rest, ""));
            let verb = verb.to_ascii_uppercase();
            let selected = &mut selected;
            commands.push(if verb == "LOGIN" {
                format!("LOGIN {}", arguments.split(' ').next().unwrap_or(""))
            } else {
                rest.to_owned()
            });
            if self.close_on == Some(verb.as_str()) {
                return Ok(());
            }
            if verb == "UID" {
                let (reply, stalled) = self.uid(tag, arguments, selected.as_deref());
                stream.write_all(&reply).await?;
                if stalled {
                    let mut sink = Vec::new();
                    let _ = tokio::io::AsyncReadExt::read_to_end(&mut stream, &mut sink).await;
                    return Ok(());
                }
                continue;
            }
            let reply = match verb.as_str() {
                "LOGIN" => match &self.login {
                    Login::Accept => format!("{tag} OK LOGIN completed\r\n"),
                    Login::No(text) => format!("{tag} NO {text}\r\n"),
                    Login::Bad(text) => format!("{tag} BAD {text}\r\n"),
                },
                "LIST" => {
                    let mut reply = String::new();
                    for folder in &self.folders {
                        reply.push_str(&format!(
                            "* LIST ({}) \"/\" \"{}\"\r\n",
                            folder.attributes, folder.name
                        ));
                    }
                    reply + &format!("{tag} OK LIST completed\r\n")
                }
                "EXAMINE" if self.refuse_examine.contains(&arguments.trim_matches('"')) => {
                    *selected = None;
                    format!("{tag} NO [NONEXISTENT] Mailbox unavailable\r\n")
                }
                "EXAMINE" => {
                    let name = arguments.trim_matches('"');
                    let (exists, validity, next) = match self.mailboxes.get(name) {
                        Some(mailbox) => {
                            *selected = Some(name.to_owned());
                            let next = mailbox.messages.iter().map(|m| m.uid).max().unwrap_or(0);
                            (mailbox.messages.len(), mailbox.uid_validity, next + 1)
                        }
                        None => {
                            *selected = None;
                            (3, 1_700_000_001, 42)
                        }
                    };
                    format!(
                        "* FLAGS (\\Answered \\Flagged \\Deleted \\Seen \\Draft)\r\n\
                         * {exists} EXISTS\r\n* 0 RECENT\r\n\
                         * OK [PERMANENTFLAGS ()] No permanent flags permitted\r\n\
                         * OK [UIDVALIDITY {validity}] UIDs valid\r\n\
                         * OK [UIDNEXT {next}] Predicted next UID\r\n\
                         {tag} OK [READ-ONLY] EXAMINE completed\r\n"
                    )
                }
                "LOGOUT" => {
                    stream
                        .write_all(
                            format!("* BYE Logging out\r\n{tag} OK LOGOUT completed\r\n")
                                .as_bytes(),
                        )
                        .await?;
                    return Ok(());
                }
                _ => format!("{tag} BAD Unknown command\r\n"),
            };
            stream.write_all(reply.as_bytes()).await?;
        }
    }
}

impl Script {
    /// `UID SEARCH SINCE <day>` and `UID FETCH <set> (<items>)` against the
    /// examined folder; anything else is BAD.
    /// The reply, and whether the server stalls after sending it.
    fn uid(&self, tag: &str, arguments: &str, selected: Option<&str>) -> (Vec<u8>, bool) {
        let bad = || {
            (
                format!("{tag} BAD Unsupported UID command\r\n").into_bytes(),
                false,
            )
        };
        let Some(mailbox) = selected.and_then(|name| self.mailboxes.get(name)) else {
            return bad();
        };
        let (command, rest) = arguments.split_once(' ').unwrap_or((arguments, ""));
        match command.to_ascii_uppercase().as_str() {
            "SEARCH" => {
                let Some(day) = rest
                    .strip_prefix("SINCE ")
                    .and_then(|day| jiff::fmt::strtime::parse("%d-%b-%Y", day).ok())
                    .and_then(|day| day.to_date().ok())
                else {
                    return bad();
                };
                let uids: Vec<String> = mailbox
                    .messages
                    .iter()
                    .filter(|message| message.day >= day)
                    .map(|message| message.uid.to_string())
                    .collect();
                let mut reply = String::from("* SEARCH");
                for uid in uids {
                    reply.push(' ');
                    reply.push_str(&uid);
                }
                (
                    format!("{reply}\r\n{tag} OK SEARCH completed\r\n").into_bytes(),
                    false,
                )
            }
            "FETCH" => {
                let Some((set, items)) = rest.split_once(' ') else {
                    return bad();
                };
                let wanted = parse_set(set);
                let body = match items {
                    "(UID FLAGS INTERNALDATE RFC822.SIZE)" => None,
                    "(UID BODY.PEEK[])" => Some(false),
                    "(UID BODY.PEEK[HEADER])" => Some(true),
                    _ => return bad(),
                };
                if body.is_some() {
                    let number = {
                        let mut count = self.body_fetches.lock().unwrap();
                        *count += 1;
                        *count
                    };
                    if let Some(OnBodyFetch(hook)) = &self.on_body_fetch {
                        hook(number);
                    }
                }
                let mut reply = Vec::new();
                for (index, message) in mailbox.messages.iter().enumerate() {
                    if !wanted.contains(&message.uid) {
                        continue;
                    }
                    let sequence = index + 1;
                    match body {
                        None => reply.extend(
                            format!(
                                "* {sequence} FETCH (UID {} FLAGS ({}) INTERNALDATE \"{} 09:30:00 +0900\" RFC822.SIZE {})\r\n",
                                message.uid,
                                message.flags.join(" "),
                                message.day.strftime("%d-%b-%Y"),
                                message.size(),
                            )
                            .into_bytes(),
                        ),
                        Some(header) => {
                            let (name, bytes) = if header {
                                ("BODY[HEADER]", message.header())
                            } else {
                                ("BODY[]", &message.raw[..])
                            };
                            reply.extend(
                                format!(
                                    "* {sequence} FETCH (UID {} {name} {{{}}}\r\n",
                                    message.uid,
                                    bytes.len()
                                )
                                .into_bytes(),
                            );
                            if message.stall && !header {
                                reply.extend_from_slice(&bytes[..bytes.len() / 2]);
                                return (reply, true);
                            }
                            reply.extend_from_slice(bytes);
                            reply.extend_from_slice(b")\r\n");
                        }
                    }
                }
                reply.extend(format!("{tag} OK FETCH completed\r\n").into_bytes());
                (reply, false)
            }
            _ => bad(),
        }
    }
}

/// An IMAP sequence set of UIDs (`3,5:9`).
fn parse_set(set: &str) -> Vec<u32> {
    let mut uids = Vec::new();
    for part in set.split(',') {
        match part.split_once(':') {
            Some((start, end)) => {
                if let (Ok(start), Ok(end)) = (start.parse::<u32>(), end.parse::<u32>()) {
                    uids.extend(start.min(end)..=start.max(end));
                }
            }
            None => uids.extend(part.parse::<u32>()),
        }
    }
    uids
}

pub fn entry(attributes: &'static str, name: &'static str) -> Entry {
    Entry { attributes, name }
}

/// Every command the fake servers of one connector received, in order,
/// without tags.
#[derive(Clone, Default)]
pub struct Commands(Arc<Mutex<Vec<String>>>);

impl Commands {
    fn push(&self, command: String) {
        self.0.lock().unwrap().push(command);
    }
    pub fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
    /// The verbs of [`Self::all`], upper case.
    pub fn verbs(&self) -> Vec<String> {
        self.all()
            .iter()
            .map(|command| command.split(' ').next().unwrap_or("").to_ascii_uppercase())
            .collect()
    }
}

/// A connector whose connect fails with `error`, as an unreachable server's.
pub fn failing(error: Error) -> Connector {
    Connector::scripted(move |_| Box::pin(async move { Err(error) }))
}
