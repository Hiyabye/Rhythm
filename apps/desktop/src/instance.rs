//! Single instance (#344). The first launch holds the data-directory lock; a
//! later one that finds it taken hands its arguments to the first over a
//! local socket and exits. The first then shows its window, or on Windows
//! hands a notification click to core. macOS and Linux use a Unix socket in
//! the private `run/` folder; Windows a named pipe for this identifier and
//! session.

use gpui_kit::App;
use rhythm_core::{app::OpenError, lifecycle::LaunchMode};
use std::{path::Path, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Far above any real argument list; a longer message is dropped.
const MAX_MESSAGE: u32 = 64 * 1024;
/// How long a later launch keeps trying: the first takes the lock just before
/// it starts listening.
const CONNECT_FOR: Duration = Duration::from_secs(3);
/// How long either side waits for the other once connected.
const EXCHANGE_FOR: Duration = Duration::from_secs(2);
/// The first launch's answer once it has the arguments.
const ACK: u8 = 1;
pub(crate) const UPDATE_RELAUNCH: &str = "RHYTHM_UPDATE_RELAUNCH";
/// The last argument of a forwarded launch that came with a Wayland
/// activation token (#647), which the first launch needs to come forward:
/// the token is tied to the click that started the later launch. The first
/// launch takes it off before reading the arguments; a build without this
/// ignores it like any unknown argument.
const TOKEN_ARG: &str = "--xdg-activation-token=";

pub(crate) fn take_update_relaunch() -> bool {
    let marked = std::env::var_os(UPDATE_RELAUNCH).is_some();
    // The caller runs before starting threads.
    std::env::remove_var(UPDATE_RELAUNCH);
    marked
}

/// An acknowledged launch has already been delivered. An update relaunch
/// must instead own the profile as soon as its predecessor drops the lock.
pub(crate) fn open_or_forward<T>(
    relaunch: bool,
    mut open: impl FnMut() -> Result<T, OpenError>,
    forward: impl FnOnce() -> bool,
    mut wait: impl FnMut(Duration),
) -> Option<Result<T, OpenError>> {
    let mut result = open();
    if !matches!(result, Err(OpenError::Locked(_))) {
        return Some(result);
    }
    if !relaunch && forward() {
        return None;
    }
    let attempts = if relaunch { 100 } else { 50 };
    for _ in 0..attempts {
        wait(Duration::from_millis(100));
        result = open();
        if !matches!(result, Err(OpenError::Locked(_))) {
            break;
        }
    }
    Some(result)
}

#[cfg(test)]
mod update_launch_tests {
    use super::{open_or_forward, take_update_relaunch, OpenError, UPDATE_RELAUNCH};
    use std::{cell::Cell, process::Command, time::Duration};

    #[test]
    fn relaunch_waits_for_the_lock_without_forwarding() {
        let opens = Cell::new(0);
        let waits = Cell::new(0);
        let result = open_or_forward(
            true,
            || {
                opens.set(opens.get() + 1);
                if opens.get() == 3 {
                    Ok(())
                } else {
                    Err(OpenError::Locked("busy".into()))
                }
            },
            || panic!("a relaunch must not forward"),
            |interval| {
                assert_eq!(interval, Duration::from_millis(100));
                waits.set(waits.get() + 1);
            },
        );
        assert!(matches!(result, Some(Ok(()))));
        assert_eq!(waits.get(), 2);
    }

    #[test]
    fn ordinary_launch_forwards_then_only_waits_if_no_one_answers() {
        assert!(open_or_forward::<()>(
            false,
            || Err(OpenError::Locked("busy".into())),
            || true,
            |_| panic!("the launch was delivered"),
        )
        .is_none());
        let results = Cell::new(0);
        assert!(matches!(
            open_or_forward(
                false,
                || if results.get() == 0 {
                    Err(OpenError::Locked("busy".into()))
                } else {
                    Ok(())
                },
                || false,
                |_| results.set(results.get() + 1),
            ),
            Some(Ok(()))
        ));
        assert_eq!(results.get(), 1);
    }

    #[test]
    fn retry_is_bounded_and_only_retries_locked_errors() {
        for (relaunch, attempts) in [(true, 100), (false, 50)] {
            let mut waited = Duration::ZERO;
            assert!(matches!(
                open_or_forward::<()>(
                    relaunch,
                    || Err(OpenError::Locked("busy".into())),
                    || false,
                    |interval| waited += interval,
                ),
                Some(Err(OpenError::Locked(_)))
            ));
            assert_eq!(waited, Duration::from_millis(100 * attempts));
        }
        assert!(matches!(
            open_or_forward::<()>(
                true,
                || Err(OpenError::Failed("build error".into())),
                || panic!(),
                |_| panic!(),
            ),
            Some(Err(OpenError::Failed(_)))
        ));
    }

    #[test]
    fn update_relaunch_marker_is_consumed() {
        if std::env::var_os(UPDATE_RELAUNCH).is_some() {
            assert!(take_update_relaunch());
            assert!(!take_update_relaunch());
            assert!(std::env::var_os(UPDATE_RELAUNCH).is_none());
            return;
        }
        // Only a dedicated test process mutates its environment. It executes
        // no app startup, opens no store, and runs only this test.
        let outcome = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "instance::update_launch_tests::update_relaunch_marker_is_consumed",
                "--test-threads=1",
            ])
            .env(UPDATE_RELAUNCH, "123")
            .output()
            .unwrap();
        assert!(
            outcome.status.success(),
            "{}",
            String::from_utf8_lossy(&outcome.stdout)
        );
        assert!(String::from_utf8_lossy(&outcome.stdout).contains("1 passed"));
    }
}

/// The activation token the desktop gave this launch, which a later launch
/// forwards. GPUI takes it from the environment for a first launch's window.
pub(crate) fn activation_token() -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    std::env::var("XDG_ACTIVATION_TOKEN")
        .ok()
        .filter(|token| !token.is_empty())
}

/// `args` with `token` appended as [`TOKEN_ARG`].
fn with_token(args: &[String], token: Option<&str>) -> Vec<String> {
    let mut args = args.to_vec();
    args.extend(token.map(|token| format!("{TOKEN_ARG}{token}")));
    args
}

/// The arguments without [`TOKEN_ARG`], and its token if it ends them.
fn split_token(args: &[String]) -> (Vec<String>, Option<String>) {
    let token = args
        .last()
        .and_then(|last| last.strip_prefix(TOKEN_ARG))
        .filter(|token| !token.is_empty())
        .map(str::to_owned);
    let args = args
        .iter()
        .filter(|argument| !argument.starts_with(TOKEN_ARG))
        .cloned()
        .collect();
    (args, token)
}

/// Hands `args` (without the executable) and this launch's activation token
/// to the running app. An error means it could not be reached, and the
/// caller explains the taken lock instead.
pub(crate) async fn forward(
    data_root: &Path,
    args: &[String],
    token: Option<&str>,
) -> Result<(), String> {
    let message = encode(&with_token(args, token));
    if message.len() > MAX_MESSAGE as usize {
        return Err("요청이 너무 깁니다.".into());
    }
    let mut stream = tokio::time::timeout(CONNECT_FOR, endpoint::connect(data_root))
        .await
        .map_err(|_| "실행 중인 Rhythm에 연결하지 못했습니다.".to_string())??;
    tokio::time::timeout(EXCHANGE_FOR, async {
        stream.write_u32_le(message.len() as u32).await?;
        stream.write_all(&message).await?;
        stream.read_u8().await
    })
    .await
    .map_err(|_| "실행 중인 Rhythm이 응답하지 않았습니다.".to_string())?
    .map_err(|error| error.to_string())
    .and_then(|ack| match ack {
        ACK => Ok(()),
        _ => Err("실행 중인 Rhythm이 요청을 받지 않았습니다.".into()),
    })
}

/// Listens on the runtime for later launches and handles each on the UI
/// thread. Without a listener the app still runs; a later launch then shows
/// the lock message.
pub(crate) fn listen(data_root: &Path, runtime: &tokio::runtime::Runtime, cx: &mut App) {
    let listener = match runtime.block_on(endpoint::Listener::bind(data_root)) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("Lifecycle: 두 번째 실행을 받을 수 없습니다: {error}");
            return;
        }
    };
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    runtime.spawn(async move {
        let mut listener = listener;
        loop {
            let mut stream = match listener.accept().await {
                Ok(stream) => stream,
                Err(error) => {
                    eprintln!("Lifecycle: 두 번째 실행 연결을 받지 못했습니다: {error}");
                    // A persistent failure must not spin.
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            };
            let sender = sender.clone();
            tokio::spawn(async move {
                match receive(&mut stream).await {
                    Ok(args) => {
                        let _ = sender.send(args);
                    }
                    Err(error) => {
                        eprintln!("Lifecycle: 두 번째 실행 요청을 받지 못했습니다: {error}")
                    }
                }
            });
        }
    });
    cx.spawn(async move |cx| {
        while let Some(args) = receiver.recv().await {
            cx.update(|cx| handle(&args, cx));
        }
    })
    .detach();
}

/// Reads one length-prefixed request and acknowledges it. A Windows pipe
/// cannot half-close while the client waits for the answer.
async fn receive<S>(stream: &mut S) -> Result<Vec<String>, String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    tokio::time::timeout(EXCHANGE_FOR, async {
        let length = stream
            .read_u32_le()
            .await
            .map_err(|error| error.to_string())?;
        if length > MAX_MESSAGE {
            return Err("요청이 너무 깁니다.".to_string());
        }
        let mut message = vec![0; length as usize];
        stream
            .read_exact(&mut message)
            .await
            .map_err(|error| error.to_string())?;
        stream
            .write_u8(ACK)
            .await
            .map_err(|error| error.to_string())?;
        Ok(decode(&message))
    })
    .await
    .map_err(|_| "요청이 제때 오지 않았습니다.".to_string())?
}

/// A later launch: a notification click goes to core (Windows); anything else
/// shows the window, without taking focus for a login launch.
fn handle(args: &[String], cx: &mut App) {
    let (args, token) = split_token(args);
    if crate::activation::dispatch(&args, cx) {
        return;
    }
    if LaunchMode::from_args(&args).autostart {
        crate::window::reveal_main(cx);
    } else {
        crate::window::show_main_activated(token, cx);
    }
}

/// Arguments cannot contain NUL on either platform, so it separates them.
fn encode(args: &[String]) -> Vec<u8> {
    args.join("\0").into_bytes()
}

fn decode(message: &[u8]) -> Vec<String> {
    if message.is_empty() {
        return Vec::new();
    }
    String::from_utf8_lossy(message)
        .split('\0')
        .map(str::to_owned)
        .collect()
}

#[cfg(unix)]
mod endpoint {
    use std::{io, path::Path, path::PathBuf};
    use tokio::net::{UnixListener, UnixStream};

    fn socket(data_root: &Path) -> PathBuf {
        data_root.join("run").join("instance.sock")
    }

    pub(super) struct Listener(UnixListener);

    impl Listener {
        /// Only this user can enter `run/`, so only this user can connect.
        pub(super) async fn bind(data_root: &Path) -> io::Result<Self> {
            use std::os::unix::fs::PermissionsExt;
            let run = data_root.join("run");
            std::fs::create_dir_all(&run)?;
            std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700))?;
            let path = socket(data_root);
            // A socket left by a crash. This launch holds the data lock, so no
            // other running Rhythm can own it.
            match std::fs::remove_file(&path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
            UnixListener::bind(path).map(Self)
        }

        pub(super) async fn accept(&mut self) -> io::Result<UnixStream> {
            self.0.accept().await.map(|(stream, _)| stream)
        }
    }

    /// Retries until the first launch listens; the caller bounds the time.
    pub(super) async fn connect(data_root: &Path) -> Result<UnixStream, String> {
        let path = socket(data_root);
        loop {
            match UnixStream::connect(&path).await {
                Ok(stream) => return Ok(stream),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    ) =>
                {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
                Err(error) => return Err(error.to_string()),
            }
        }
    }
}

#[cfg(windows)]
mod endpoint {
    use std::{io, os::windows::io::AsRawHandle, path::Path};
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };
    use windows::Win32::{
        Foundation::{ERROR_PIPE_BUSY, HANDLE},
        System::{
            Pipes::GetNamedPipeServerProcessId, RemoteDesktop::ProcessIdToSessionId,
            Threading::GetCurrentProcessId,
        },
    };

    fn session_of(process: u32) -> io::Result<u32> {
        let mut session = 0;
        unsafe { ProcessIdToSessionId(process, &mut session) }?;
        Ok(session)
    }

    /// Pipe names are machine-wide, so the name carries the session: each
    /// signed-in user's Rhythm has its own.
    fn name(_data_root: &Path) -> io::Result<String> {
        let name = format!(
            r"\\.\pipe\{}.instance.{}",
            crate::IDENTIFIER,
            session_of(unsafe { GetCurrentProcessId() })?
        );
        // Give each test fixture a pipe of its own, separate from the app.
        #[cfg(test)]
        let name = format!(
            "{name}.test.{}",
            _data_root.file_name().unwrap().to_string_lossy()
        );
        Ok(name)
    }

    pub(super) struct Listener {
        name: String,
        next: NamedPipeServer,
    }

    impl Listener {
        /// `first_pipe_instance` fails if another process already made the
        /// pipe, so nothing else can sit in front of this one.
        pub(super) async fn bind(data_root: &Path) -> io::Result<Self> {
            let name = name(data_root)?;
            let next = ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(&name)?;
            Ok(Self { name, next })
        }

        pub(super) async fn accept(&mut self) -> io::Result<NamedPipeServer> {
            self.next.connect().await?;
            // The next instance exists before this one is handed out.
            let next = ServerOptions::new()
                .reject_remote_clients(true)
                .create(&self.name)?;
            Ok(std::mem::replace(&mut self.next, next))
        }
    }

    /// Retries until the first launch listens; the caller bounds the time.
    /// The pipe's server must run in this session, or the arguments (which
    /// may hold a one-use notification token) are not sent.
    pub(super) async fn connect(data_root: &Path) -> Result<NamedPipeClient, String> {
        let name = name(data_root).map_err(|error| error.to_string())?;
        let client = loop {
            match ClientOptions::new().open(&name) {
                Ok(client) => break client,
                Err(error)
                    if error.kind() == io::ErrorKind::NotFound
                        || error.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) =>
                {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
                Err(error) => return Err(error.to_string()),
            }
        };
        let mut server = 0;
        unsafe { GetNamedPipeServerProcessId(HANDLE(client.as_raw_handle()), &mut server) }
            .map_err(|error| error.to_string())?;
        let ours = session_of(unsafe { GetCurrentProcessId() }).map_err(|e| e.to_string())?;
        if session_of(server).map_err(|e| e.to_string())? != ours {
            return Err("다른 세션의 Rhythm에는 실행 요청을 보내지 않습니다.".into());
        }
        Ok(client)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_survive_the_message() {
        for args in [
            vec![],
            vec!["--autostart".to_string()],
            vec![
                "rhythm-win://notification/abc".into(),
                "한글 경로".into(),
                "".into(),
            ],
        ] {
            assert_eq!(decode(&encode(&args)), args);
        }
    }

    #[test]
    fn only_a_trailing_token_argument_is_taken_and_none_is_left() {
        let args = vec!["--autostart".to_string()];
        assert_eq!(
            split_token(&with_token(&args, Some("a=b"))),
            (args.clone(), Some("a=b".into()))
        );
        assert_eq!(split_token(&with_token(&args, None)), (args.clone(), None));
        // Typed by hand before other arguments, or empty: no token, and
        // never an argument for the launch mode.
        let early = [format!("{TOKEN_ARG}x"), "--autostart".into()];
        assert_eq!(split_token(&early), (args.clone(), None));
        assert_eq!(split_token(&with_token(&args, Some(""))), (args, None));
    }

    #[tokio::test]
    async fn a_frame_split_across_writes_is_received_without_a_half_close() {
        let args = vec!["--autostart".to_string(), "두 번째".to_string()];
        let message = encode(&args);
        let (mut first, mut later) = tokio::io::duplex(1);
        let writer = async {
            later.write_u32_le(message.len() as u32).await.unwrap();
            for chunk in message.chunks(3) {
                later.write_all(chunk).await.unwrap();
            }
            later.read_u8().await
        };
        let (received, ack) = tokio::join!(
            receive(&mut first),
            tokio::time::timeout(EXCHANGE_FOR, writer)
        );
        assert_eq!(received, Ok(args));
        assert_eq!(ack.unwrap().unwrap(), ACK);
    }

    #[tokio::test]
    async fn a_truncated_frame_is_refused_without_an_answer() {
        let (mut first, mut later) = tokio::io::duplex(1024);
        later.write_u32_le(4).await.unwrap();
        later.write_all(b"abc").await.unwrap();
        later.shutdown().await.unwrap();

        let received = receive(&mut first).await;
        assert!(
            received.is_err(),
            "accepted a truncated frame: {received:?}"
        );
        drop(first);
        assert!(later.read_u8().await.is_err());
    }

    /// A real named pipe or a Unix socket that replaces a stale socket file.
    #[cfg(any(unix, windows))]
    #[tokio::test]
    async fn a_later_launch_hands_its_arguments_to_the_first() {
        let root = std::env::temp_dir().join(format!("rhythm-instance-{}", std::process::id()));
        #[cfg(unix)]
        {
            std::fs::create_dir_all(root.join("run")).unwrap();
            std::fs::write(root.join("run/instance.sock"), b"stale").unwrap();
        }
        let mut listener = endpoint::Listener::bind(&root).await.unwrap();
        let first = tokio::spawn(async move {
            let mut stream = listener.accept().await.unwrap();
            receive(&mut stream).await
        });
        let args = vec!["--autostart".to_string(), "두 번째".to_string()];
        forward(&root, &args, Some("토큰")).await.unwrap();
        assert_eq!(
            split_token(&first.await.unwrap().unwrap()),
            (args, Some("토큰".into()))
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(root.join("run"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[tokio::test]
    async fn an_oversized_message_is_refused_without_an_answer() {
        let (mut first, mut later) = tokio::io::duplex(1024);
        later.write_u32_le(MAX_MESSAGE + 1).await.unwrap();
        assert_eq!(receive(&mut first).await, Err("요청이 너무 깁니다.".into()));
        drop(first);
        assert!(later.read_u8().await.is_err());
    }
}
