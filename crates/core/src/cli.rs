//! The read-only command contract for local AI agents (#585): what `rhythm
//! cli` asks and what Rhythm answers, as JSON with one versioned schema. The
//! answers are facts from this device's profile; a caller writes any summary.
//! Nothing here writes to the profile, makes a network request or shows a
//! window. [`crate::app::Cli`] builds the replies; `docs/ARCHITECTURE.md`
//! "Agent CLI" describes the schema.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The schema of every request and reply. A change that a schema-1 caller
/// would misread needs a new number.
pub const SCHEMA: u32 = 1;
/// The largest request a caller may send.
pub const MAX_REQUEST: usize = 64 * 1024;
/// The largest reply; the bounds below keep every command far under it.
pub const MAX_REPLY: usize = 4 * 1024 * 1024;
/// `notices` lists this many notices unless the caller asks for another number.
pub const DEFAULT_NOTICES: u32 = 50;
pub const MAX_NOTICES: u32 = 200;
/// The longest `calendar` range, in days after `from`: the store's own bound.
pub const MAX_CALENDAR_DAYS: i64 = 62;
/// `notice` returns at most this many bytes of reader text.
pub const MAX_BODY: usize = 64 * 1024;
/// `mails` lists this many messages unless the caller asks for another number.
pub const DEFAULT_MAILS: u32 = 50;
pub const MAX_MAILS: u32 = 200;
/// `mail` returns at most this many bytes of a message's plain text.
pub const MAX_MAIL_BODY: usize = 64 * 1024;

/// One request. Dates are `YYYY-MM-DD`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// What matters today: recommendations, unread notices, open tasks, the
    /// next seven days' todos and dates, and today's meals.
    Today,
    /// Every Cybercampus task of the synced term.
    Tasks,
    /// Todos, notice dates, academic events and task deadlines in a range.
    Calendar { from: String, to: String },
    /// The newest notices of subscribed boards, from `since` on.
    Notices {
        since: Option<String>,
        limit: Option<u32>,
    },
    /// One notice with its reader text, dates and attachments.
    Notice { id: i64 },
    /// The profile and interests behind recommendations.
    Interests,
    /// The dormitory menu's current and next week.
    Meals,
    /// The newest synced mail across every account and synced folder.
    Mails { limit: Option<u32> },
    /// One synced mail message with its plain text.
    Mail { id: i64 },
}

impl Command {
    /// The request a caller sends for this command.
    pub fn request(&self) -> String {
        let (command, args) = match self {
            Self::Today => ("today", json!({})),
            Self::Tasks => ("tasks", json!({})),
            Self::Calendar { from, to } => ("calendar", json!({ "from": from, "to": to })),
            Self::Notices { since, limit } => {
                ("notices", json!({ "since": since, "limit": limit }))
            }
            Self::Notice { id } => ("notice", json!({ "id": id })),
            Self::Interests => ("interests", json!({})),
            Self::Meals => ("meals", json!({})),
            Self::Mails { limit } => ("mails", json!({ "limit": limit })),
            Self::Mail { id } => ("mail", json!({ "id": id })),
        };
        json!({ "schema": SCHEMA, "command": command, "args": args }).to_string()
    }

    /// Reads and checks a request. Unknown commands, unknown or missing
    /// arguments and out-of-range values are refused.
    pub fn parse(request: &[u8]) -> Result<Self, Error> {
        if request.len() > MAX_REQUEST {
            return Err(Error::invalid("요청이 너무 깁니다."));
        }
        let Ok(Value::Object(mut request)) = serde_json::from_slice::<Value>(request) else {
            return Err(Error::invalid("요청을 읽을 수 없습니다."));
        };
        if request.get("schema").and_then(Value::as_u64) != Some(SCHEMA.into()) {
            return Err(Error::invalid(
                "이 버전의 Rhythm이 읽을 수 없는 요청 형식입니다.",
            ));
        }
        let args = match request.remove("args") {
            None | Some(Value::Null) => serde_json::Map::new(),
            Some(Value::Object(args)) => args,
            Some(_) => return Err(Error::invalid("요청의 인수를 읽을 수 없습니다.")),
        };
        let mut args = Args(args);
        let command = match request.get("command").and_then(Value::as_str) {
            Some("today") => Self::Today,
            Some("tasks") => Self::Tasks,
            Some("calendar") => {
                let from = args.date("from")?.ok_or_else(|| missing("from"))?;
                let to = args.date("to")?.ok_or_else(|| missing("to"))?;
                let span = i64::from((day(&to) - day(&from)).get_days());
                if !(0..=MAX_CALENDAR_DAYS).contains(&span) {
                    return Err(Error::invalid(format!(
                        "기간은 시작일부터 {MAX_CALENDAR_DAYS}일 안으로 정해 주세요."
                    )));
                }
                Self::Calendar { from, to }
            }
            Some("notices") => {
                let since = args.date("since")?;
                let limit = args.limit(MAX_NOTICES)?;
                Self::Notices { since, limit }
            }
            Some("mails") => Self::Mails {
                limit: args.limit(MAX_MAILS)?,
            },
            Some("mail") => match args.take("id").as_ref().and_then(Value::as_i64) {
                Some(id @ 1..) => Self::Mail { id },
                Some(_) | None => return Err(Error::invalid("메일 번호가 올바르지 않습니다.")),
            },
            Some("notice") => match args.take("id").as_ref().and_then(Value::as_i64) {
                Some(id @ 1..) => Self::Notice { id },
                Some(_) | None => return Err(Error::invalid("공지 번호가 올바르지 않습니다.")),
            },
            Some("interests") => Self::Interests,
            Some("meals") => Self::Meals,
            _ => return Err(Error::invalid("알 수 없는 명령입니다.")),
        };
        args.finish()?;
        Ok(command)
    }
}

/// A request's arguments; every one must be read exactly once.
struct Args(serde_json::Map<String, Value>);

impl Args {
    /// The argument, with an explicit `null` read as absent.
    fn take(&mut self, name: &str) -> Option<Value> {
        self.0.remove(name).filter(|value| !value.is_null())
    }

    fn date(&mut self, name: &str) -> Result<Option<String>, Error> {
        match self.take(name) {
            None => Ok(None),
            Some(Value::String(text)) if valid_day(&text) => Ok(Some(text)),
            Some(_) => Err(Error::invalid(format!(
                "{name}은 YYYY-MM-DD 형식의 날짜여야 합니다."
            ))),
        }
    }

    /// An optional `limit` from 1 to `max`.
    fn limit(&mut self, max: u32) -> Result<Option<u32>, Error> {
        match self.take("limit") {
            None => Ok(None),
            Some(value) => match value.as_u64() {
                Some(limit @ 1..) if limit <= max.into() => Ok(Some(limit as u32)),
                _ => Err(Error::invalid(format!(
                    "limit은 1부터 {max}까지의 수여야 합니다."
                ))),
            },
        }
    }

    fn finish(self) -> Result<(), Error> {
        match self.0.keys().next() {
            Some(name) => Err(Error::invalid(format!("알 수 없는 인수입니다: {name}"))),
            None => Ok(()),
        }
    }
}

fn missing(name: &str) -> Error {
    Error::invalid(format!("{name} 날짜가 필요합니다."))
}

fn valid_day(text: &str) -> bool {
    canonical_day(text).is_some()
}

/// A `YYYY-MM-DD` day. jiff also reads other ISO 8601 forms, which the
/// contract does not allow.
fn canonical_day(text: &str) -> Option<jiff::civil::Date> {
    let day: jiff::civil::Date = text.parse().ok()?;
    (day.to_string() == text).then_some(day)
}

/// A day that [`valid_day`] accepted.
pub(crate) fn day(text: &str) -> jiff::civil::Date {
    canonical_day(text).expect("checked by valid_day")
}

/// Why a request got no data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The request is malformed or out of range.
    Invalid,
    /// The `cli` extension, or the one the command reads, is off.
    ExtensionOff,
    /// No notice or mail message has that id.
    NotFound,
    /// Another instance holds the profile and does not answer.
    Locked,
    /// The profile could not be read.
    Unavailable,
}

/// An error reply: a code for programs and a Korean message for people.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Error {
    pub code: ErrorCode,
    pub message: String,
}

impl Error {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Invalid, message)
    }
    pub(crate) fn off(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::ExtensionOff, message)
    }
    pub(crate) fn unavailable(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Unavailable, message)
    }
}

/// A reply ready to write to the caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    json: String,
    error: Option<ErrorCode>,
}

impl Reply {
    pub(crate) fn data(generated_at: &str, freshness: Value, data: Value) -> Self {
        let json = json!({
            "schema": SCHEMA,
            "generated_at": generated_at,
            "freshness": freshness,
            "data": data,
        })
        .to_string();
        if json.len() > MAX_REPLY {
            return Self::error(Error::unavailable("답이 너무 커서 보낼 수 없습니다."));
        }
        Self { json, error: None }
    }

    pub fn error(error: Error) -> Self {
        Self {
            json: json!({ "schema": SCHEMA, "error": error }).to_string(),
            error: Some(error.code),
        }
    }

    /// A reply that the running app sent `rhythm cli` over its endpoint. It
    /// must be a schema-1 reply; it is passed on as one line of JSON, and an
    /// error code this build does not know ends the command with status 1.
    pub fn received(reply: &[u8]) -> Result<Self, Error> {
        let unreadable = || Error::unavailable("실행 중인 Rhythm의 답을 읽을 수 없습니다.");
        if reply.len() > MAX_REPLY {
            return Err(unreadable());
        }
        let Ok(Value::Object(reply)) = serde_json::from_slice::<Value>(reply) else {
            return Err(unreadable());
        };
        if reply.get("schema").and_then(Value::as_u64) != Some(SCHEMA.into()) {
            return Err(unreadable());
        }
        let error = match (reply.get("data"), reply.get("error")) {
            (Some(_), None) => None,
            (None, Some(error)) => Some(
                error
                    .get("code")
                    .and_then(|code| ErrorCode::deserialize(code).ok())
                    .unwrap_or(ErrorCode::Unavailable),
            ),
            _ => return Err(unreadable()),
        };
        Ok(Self {
            json: Value::Object(reply).to_string(),
            error,
        })
    }

    /// The reply as one line of JSON.
    pub fn json(&self) -> &str {
        &self.json
    }

    /// The process exit status for this reply: 0 with data, 2 for a request
    /// the caller must change, 1 otherwise.
    pub fn exit_code(&self) -> i32 {
        match self.error {
            None => 0,
            Some(ErrorCode::Invalid) => 2,
            Some(_) => 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(value: Value) -> Result<Command, Error> {
        Command::parse(value.to_string().as_bytes())
    }

    #[test]
    fn every_command_round_trips_through_its_request() {
        for command in [
            Command::Today,
            Command::Tasks,
            Command::Calendar {
                from: "2026-12-01".into(),
                to: "2026-12-31".into(),
            },
            Command::Notices {
                since: None,
                limit: None,
            },
            Command::Notices {
                since: Some("2026-12-01".into()),
                limit: Some(200),
            },
            Command::Notice { id: 7 },
            Command::Interests,
            Command::Meals,
            Command::Mails { limit: None },
            Command::Mails { limit: Some(200) },
            Command::Mail { id: 3 },
        ] {
            assert_eq!(
                Command::parse(command.request().as_bytes()).unwrap(),
                command
            );
        }
    }

    #[test]
    fn arguments_are_optional_only_where_the_command_allows() {
        assert_eq!(
            parse(json!({"schema": 1, "command": "today"})).unwrap(),
            Command::Today
        );
        assert_eq!(
            parse(json!({"schema": 1, "command": "notices", "args": null})).unwrap(),
            Command::Notices {
                since: None,
                limit: None
            }
        );
        let error =
            parse(json!({"schema": 1, "command": "calendar", "args": {"from": "2026-12-01"}}))
                .unwrap_err();
        assert_eq!(error.code, ErrorCode::Invalid);
        assert_eq!(error.message, "to 날짜가 필요합니다.");
    }

    #[test]
    fn malformed_and_out_of_range_requests_are_refused() {
        let refused = [
            json!([]),
            json!({"command": "today"}),
            json!({"schema": 2, "command": "today"}),
            json!({"schema": 1}),
            json!({"schema": 1, "command": "mark_read"}),
            json!({"schema": 1, "command": "today", "args": []}),
            json!({"schema": 1, "command": "today", "args": {"extra": 1}}),
            json!({"schema": 1, "command": "notices", "args": {"limit": 0}}),
            json!({"schema": 1, "command": "notices", "args": {"limit": 201}}),
            json!({"schema": 1, "command": "notices", "args": {"limit": "5"}}),
            json!({"schema": 1, "command": "notices", "args": {"since": "2026-12-1"}}),
            json!({"schema": 1, "command": "notices", "args": {"since": "2026-02-30"}}),
            // Only `YYYY-MM-DD`: other forms that parsers have read are refused (#690).
            json!({"schema": 1, "command": "notices", "args": {"since": " 2026-1-05"}}),
            json!({"schema": 1, "command": "notices", "args": {"since": "+202-01-05"}}),
            json!({"schema": 1, "command": "notices", "args": {"since": "2026-1-5"}}),
            json!({"schema": 1, "command": "notices", "args": {"since": "20261205"}}),
            json!({"schema": 1, "command": "notices", "args": {"since": "+002026-12-05"}}),
            json!({"schema": 1, "command": "notices", "args": {"since": "2026-12-05T00:00"}}),
            json!({"schema": 1, "command": "notices", "args": {"since": "2026-12-05[UTC]"}}),
            json!({"schema": 1, "command": "notice", "args": {"id": 0}}),
            json!({"schema": 1, "command": "notice", "args": {"id": "7"}}),
            json!({"schema": 1, "command": "notice"}),
            json!({"schema": 1, "command": "mails", "args": {"limit": 0}}),
            json!({"schema": 1, "command": "mails", "args": {"limit": 201}}),
            json!({"schema": 1, "command": "mails", "args": {"folder": "INBOX"}}),
            json!({"schema": 1, "command": "mail", "args": {"id": -1}}),
            json!({"schema": 1, "command": "mail"}),
            json!({"schema": 1, "command": "calendar", "args": {"from": "2026-12-02", "to": "2026-12-01"}}),
            json!({"schema": 1, "command": "calendar", "args": {"from": "2026-12-01", "to": "2027-02-02"}}),
        ];
        for request in refused {
            let error = parse(request.clone()).unwrap_err();
            assert_eq!(error.code, ErrorCode::Invalid, "{request}");
        }
        assert!(parse(json!({"schema": 1, "command": "calendar", "args": {"from": "2026-12-01", "to": "2027-02-01"}})).is_ok());
        assert_eq!(
            Command::parse(b"not json").unwrap_err().code,
            ErrorCode::Invalid
        );
        let long = format!(
            r#"{{"schema":1,"command":"today","pad":"{}"}}"#,
            "x".repeat(MAX_REQUEST)
        );
        assert_eq!(
            Command::parse(long.as_bytes()).unwrap_err().message,
            "요청이 너무 깁니다."
        );
    }

    #[test]
    fn replies_carry_the_schema_and_an_exit_status() {
        let reply = Reply::data("2026-12-13T09:00:00+09:00", json!({}), json!({"x": 1}));
        assert_eq!(reply.exit_code(), 0);
        assert_eq!(
            serde_json::from_str::<Value>(reply.json()).unwrap(),
            json!({"schema": 1, "generated_at": "2026-12-13T09:00:00+09:00", "freshness": {}, "data": {"x": 1}})
        );
        let invalid = Reply::error(Error::invalid("알 수 없는 명령입니다."));
        assert_eq!(invalid.exit_code(), 2);
        assert_eq!(
            serde_json::from_str::<Value>(invalid.json()).unwrap(),
            json!({"schema": 1, "error": {"code": "invalid", "message": "알 수 없는 명령입니다."}})
        );
        assert_eq!(
            Reply::error(Error::new(ErrorCode::Locked, "…")).exit_code(),
            1
        );
        let huge = Reply::data("t", json!({}), json!("x".repeat(MAX_REPLY)));
        assert_eq!(huge.exit_code(), 1);
    }

    #[test]
    fn a_received_reply_keeps_its_content_and_exit_status() {
        let sent = Reply::data("2026-12-13T09:00:00+09:00", json!({}), json!({"x": 1}));
        assert_eq!(Reply::received(sent.json().as_bytes()).unwrap(), sent);
        let invalid = Reply::error(Error::invalid("알 수 없는 명령입니다."));
        assert_eq!(Reply::received(invalid.json().as_bytes()).unwrap(), invalid);
        // A newer app's code: an error all the same, passed on unchanged.
        let newer = json!({"schema": 1, "error": {"code": "busy", "message": "…"}});
        let received = Reply::received(newer.to_string().as_bytes()).unwrap();
        assert_eq!(received.exit_code(), 1);
        assert_eq!(
            serde_json::from_str::<Value>(received.json()).unwrap(),
            newer
        );
        // Pretty-printed by someone else: passed on as one line.
        let pretty = serde_json::to_string_pretty(&json!({"schema": 1, "data": {}})).unwrap();
        assert!(!Reply::received(pretty.as_bytes())
            .unwrap()
            .json()
            .contains('\n'));
        for refused in [
            &b"not json"[..],
            br#"{"schema": 2, "data": {}}"#,
            br#"{"schema": 1}"#,
            br#"{"schema": 1, "data": {}, "error": {"code": "invalid"}}"#,
            br#"[]"#,
        ] {
            assert_eq!(
                Reply::received(refused).unwrap_err().code,
                ErrorCode::Unavailable
            );
        }
        let huge = format!(r#"{{"schema":1,"data":"{}"}}"#, "x".repeat(MAX_REPLY));
        assert!(Reply::received(huge.as_bytes()).is_err());
    }
}
