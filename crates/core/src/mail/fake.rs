//! A scripted IMAP server over an in-memory pipe, for tests: it answers the
//! commands a read-only session sends and records every command it receives
//! (a LOGIN's password redacted), so a test can prove what was sent.
use super::{BoxStream, Connector, Error};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};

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
        }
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
        loop {
            line.clear();
            if stream.read_line(&mut line).await? == 0 {
                return Ok(());
            }
            let line = line.trim_end();
            let (tag, rest) = line.split_once(' ').unwrap_or((line, ""));
            let (verb, arguments) = rest.split_once(' ').unwrap_or((rest, ""));
            let verb = verb.to_ascii_uppercase();
            commands.push(if verb == "LOGIN" {
                format!("LOGIN {}", arguments.split(' ').next().unwrap_or(""))
            } else {
                rest.to_owned()
            });
            if self.close_on == Some(verb.as_str()) {
                return Ok(());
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
                "EXAMINE" => format!(
                    "* FLAGS (\\Answered \\Flagged \\Deleted \\Seen \\Draft)\r\n\
                     * 3 EXISTS\r\n* 0 RECENT\r\n\
                     * OK [PERMANENTFLAGS ()] No permanent flags permitted\r\n\
                     * OK [UIDVALIDITY 1700000001] UIDs valid\r\n\
                     * OK [UIDNEXT 42] Predicted next UID\r\n\
                     {tag} OK [READ-ONLY] EXAMINE completed\r\n"
                ),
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
