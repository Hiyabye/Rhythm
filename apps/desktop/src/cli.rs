//! `rhythm cli …` (#585): the read-only agent CLI. It answers one command
//! with one line of JSON on stdout and exits with the reply's status (0 data,
//! 2 a request to change, 1 otherwise). It asks the running app over its CLI
//! endpoint (`instance::ask`); with none running it opens the profile itself
//! under the data lock, answers without starting anything and closes it.
//! Either way core builds the reply (`App::cli`), and nothing here opens a
//! window, hands a launch over or touches the data folder's other files.

pub(crate) mod path_command;
pub(crate) mod skill;

use crate::instance;
use rhythm_core::{
    app::{App as Rhythm, Config, OpenError},
    cli::{Command, Error, ErrorCode, Reply},
    shell::Shell,
};
use std::{io::Write, path::Path, sync::Arc, time::Duration};

/// The first argument that makes a launch the agent CLI.
pub(crate) const SUBCOMMAND: &str = "cli";
/// `rhythm cli skill`: prints the agent skill (`skill`) instead of a reply.
const SKILL: &str = "skill";
/// The Windows uninstaller's call (`scripts/installer-template.nsi`), which
/// removes the PATH command (`path_command::uninstall`).
#[cfg(any(windows, test))]
pub(crate) const REMOVE_COMMAND: &str = "--remove-cli-command";

/// How long the CLI keeps trying while another launch holds the profile
/// without answering: an app that is starting, or one too old to listen.
const LOCKED_FOR: Duration = Duration::from_secs(5);
const RETRY_EVERY: Duration = Duration::from_millis(100);

const NOT_ANSWERING: &str = "Rhythm이 응답하지 않습니다. 다시 시작해 주세요.";
/// The app runs in another Windows session, such as the desktop while the
/// caller is in an SSH login (#684); waiting would not help.
const IN_OTHER_SESSION: &str =
    "Rhythm이 다른 Windows 세션에서 실행 중이라 이 세션에서는 읽을 수 없습니다. \
그 세션에서 명령을 실행하거나 Rhythm을 종료한 뒤 다시 시도해 주세요.";

pub(crate) const USAGE: &str =
    "쓸 수 있는 명령: today, tasks, calendar --from YYYY-MM-DD --to YYYY-MM-DD, \
notices [--since YYYY-MM-DD] [--limit N], notice <번호>, interests, meals, mails [--limit N], \
mail <번호>, skill";

/// Runs `rhythm cli <args>` and returns the process exit status.
pub(crate) fn main(args: &[String]) -> i32 {
    let (output, status) = match args {
        // Needs no profile and no running app.
        [first] if first == SKILL => (
            skill::text(
                &path_command::name(),
                path_command::this_direct().as_deref(),
                false,
            ),
            0,
        ),
        _ => {
            let reply = run(args);
            (format!("{}\n", reply.json()), reply.exit_code())
        }
    };
    #[cfg(windows)]
    attach_parent_console();
    // An agent reads stdout. A caller that stopped reading gets nothing more,
    // and a Windows release build started with no console has nowhere to write.
    let mut stdout = std::io::stdout().lock();
    let _ = stdout
        .write_all(output.as_bytes())
        .and_then(|()| stdout.flush());
    status
}

/// A Windows release build is a GUI-subsystem program, so typed in a console
/// it has no usable stdout and its reply would be lost (#683). Then it writes
/// to the console of the shell that started it, if any. A caller that captures
/// the output (a pipe or a file) keeps its handle.
#[cfg(windows)]
fn attach_parent_console() {
    use windows::{
        core::w,
        Win32::{
            Foundation::{GENERIC_READ, GENERIC_WRITE},
            Storage::FileSystem::{
                CreateFileW, GetFileType, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_WRITE,
                FILE_TYPE_UNKNOWN, OPEN_EXISTING,
            },
            System::Console::{
                AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
            },
        },
    };
    // A handle can be set but stale: one a console shell passed down, which
    // means nothing to a process without a console.
    let usable = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }.is_ok_and(|handle| {
        !handle.is_invalid() && unsafe { GetFileType(handle) } != FILE_TYPE_UNKNOWN
    });
    if usable || unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_err() {
        return;
    }
    // Attaching need not replace an unset or stale handle, so stdout is
    // pointed at the console itself. The standard library reads the handle at
    // every write and writes to a console as UTF-16, so Korean prints whatever
    // the code page. The handle stays open until the process exits.
    if let Ok(console) = unsafe {
        CreateFileW(
            w!("CONOUT$"),
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    } {
        let _ = unsafe { SetStdHandle(STD_OUTPUT_HANDLE, console) };
    }
}

fn run(args: &[String]) -> Reply {
    let command = match parse(args) {
        Ok(command) => command,
        Err(error) => return Reply::error(error),
    };
    let unavailable = |error: String| Reply::error(Error::new(ErrorCode::Unavailable, error));
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("rhythm-cli")
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => return unavailable(error.to_string()),
    };
    let data_root = match rhythm_core::paths::data_root(crate::IDENTIFIER) {
        Ok(root) => root,
        Err(error) => return unavailable(error),
    };
    let open = || {
        Rhythm::open(Config {
            identifier: crate::IDENTIFIER.into(),
            user_agent: crate::USER_AGENT,
            // The CLI never checks for updates.
            updater: None,
            runtime: runtime.handle().clone(),
            shell: Arc::new(Windowless),
        })
    };
    ask_or_open(
        &runtime,
        &data_root,
        &command.request(),
        open,
        instance::cli_in_other_session,
        std::thread::sleep,
    )
}

/// Asks the running app; with no listener opens the profile itself. While
/// another launch holds the profile without answering, both are retried for
/// [`LOCKED_FOR`], unless `in_other_session` finds the app out of reach.
fn ask_or_open(
    runtime: &tokio::runtime::Runtime,
    data_root: &Path,
    request: &str,
    mut open: impl FnMut() -> Result<Rhythm, OpenError>,
    mut in_other_session: impl FnMut() -> bool,
    mut wait: impl FnMut(Duration),
) -> Reply {
    let attempts = LOCKED_FOR.as_millis() / RETRY_EVERY.as_millis();
    for attempt in 0..=attempts {
        if attempt > 0 {
            wait(RETRY_EVERY);
        }
        match runtime.block_on(instance::ask(data_root, request.as_bytes())) {
            Ok(Some(reply)) => return reply,
            Ok(None) => {}
            Err(error) => return Reply::error(Error::new(ErrorCode::Unavailable, error)),
        }
        match open() {
            // Never `start`ed: no loop, sync or model work runs. Shutting down
            // still waits for anything opening began before the lock goes.
            Ok(app) => {
                return runtime.block_on(async {
                    let reply = app.cli().respond(request.as_bytes()).await;
                    app.shutdown().await;
                    reply
                })
            }
            Err(OpenError::Locked(_)) if in_other_session() => {
                return Reply::error(Error::new(ErrorCode::Locked, IN_OTHER_SESSION))
            }
            Err(OpenError::Locked(_)) => {}
            Err(error) => {
                return Reply::error(Error::new(ErrorCode::Unavailable, error.to_string()))
            }
        }
    }
    Reply::error(Error::new(ErrorCode::Locked, NOT_ANSWERING))
}

/// The closed-app path's shell. Core shows a window only for user actions,
/// which a CLI request never is; refusing keeps it that way.
struct Windowless;

impl Shell for Windowless {
    fn run_on_main_thread(&self, _task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        Err("창 없이 실행 중입니다.".into())
    }
    fn show_main_window(&self) -> Result<(), String> {
        Err("창 없이 실행 중입니다.".into())
    }
}

/// Reads the arguments after `cli`. Core checks the values (dates, ranges)
/// when it answers; this only builds the command.
fn parse(args: &[String]) -> Result<Command, Error> {
    let invalid = |message: String| Error::new(ErrorCode::Invalid, message);
    let Some((name, rest)) = args.split_first() else {
        return Err(invalid(format!("명령이 없습니다. {USAGE}")));
    };
    let mut positional = Vec::new();
    let mut options: Vec<(&str, &str)> = Vec::new();
    let mut rest = rest.iter();
    while let Some(argument) = rest.next() {
        let Some(option) = argument.strip_prefix("--") else {
            positional.push(argument.as_str());
            continue;
        };
        let (key, value) = match option.split_once('=') {
            Some((key, value)) => (key, value),
            None => match rest.next() {
                Some(value) => (option, value.as_str()),
                None => return Err(invalid(format!("--{option}에 값이 필요합니다."))),
            },
        };
        if options.iter().any(|(seen, _)| *seen == key) {
            return Err(invalid(format!("--{key}가 두 번 있습니다.")));
        }
        options.push((key, value));
    }
    let mut take = |key: &str| {
        let index = options.iter().position(|(seen, _)| *seen == key)?;
        Some(options.remove(index).1.to_owned())
    };
    let number = |limit: Option<String>| -> Result<Option<u32>, Error> {
        limit
            .map(|limit| {
                limit
                    .parse()
                    .map_err(|_| invalid("--limit은 수여야 합니다.".into()))
            })
            .transpose()
    };
    let command = match name.as_str() {
        SKILL => return Err(invalid("skill에는 인수를 붙이지 않습니다.".into())),
        "today" => Command::Today,
        "tasks" => Command::Tasks,
        "calendar" => {
            let from = take("from").ok_or_else(|| invalid("--from 날짜가 필요합니다.".into()))?;
            let to = take("to").ok_or_else(|| invalid("--to 날짜가 필요합니다.".into()))?;
            Command::Calendar { from, to }
        }
        "notices" => Command::Notices {
            since: take("since"),
            limit: number(take("limit"))?,
        },
        "mails" => Command::Mails {
            limit: number(take("limit"))?,
        },
        "notice" => match positional.as_slice() {
            [id] => {
                let id = id
                    .parse()
                    .map_err(|_| invalid("공지 번호가 올바르지 않습니다.".into()))?;
                positional.clear();
                Command::Notice { id }
            }
            _ => return Err(invalid("공지 번호 하나가 필요합니다.".into())),
        },
        "mail" => match positional.as_slice() {
            [id] => {
                let id = id
                    .parse()
                    .map_err(|_| invalid("메일 번호가 올바르지 않습니다.".into()))?;
                positional.clear();
                Command::Mail { id }
            }
            _ => return Err(invalid("메일 번호 하나가 필요합니다.".into())),
        },
        "interests" => Command::Interests,
        "meals" => Command::Meals,
        other => return Err(invalid(format!("알 수 없는 명령입니다: {other}. {USAGE}"))),
    };
    if let Some((key, _)) = options.first() {
        return Err(invalid(format!("알 수 없는 옵션입니다: --{key}")));
    }
    if let Some(argument) = positional.first() {
        return Err(invalid(format!("알 수 없는 인수입니다: {argument}")));
    }
    Ok(command)
}

#[cfg(test)]
mod tests;
