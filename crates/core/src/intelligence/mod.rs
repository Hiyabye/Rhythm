pub mod classification;
#[cfg(test)]
mod embedding_evaluation;
#[cfg(test)]
mod evaluation;
pub mod model_storage;
pub mod models;
mod server;
#[cfg(unix)]
pub use server::stop_orphan;
#[cfg(test)]
mod test_worker;

use serde::Serialize;
use serde_json::{json, Value};
use server::{Launch, Server};
use std::{
    future::Future,
    path::{Path, PathBuf},
};
#[cfg(windows)]
use tokio::process::Child;
use tokio::time::Duration;

#[derive(Clone, Serialize)]
pub struct WorkerStatus {
    pub state: String,
    pub runtime_available: bool,
    pub model: Option<String>,
    pub detail: Option<String>,
}
impl WorkerStatus {
    pub fn unavailable(detail: &str) -> Self {
        Self {
            state: "unavailable".into(),
            runtime_available: false,
            model: None,
            detail: Some(detail.into()),
        }
    }
}

/// Parses `/v1/embeddings` into `count` unit-length vectors in input order.
/// A malformed, duplicate, non-finite or wrong-length vector rejects the batch
/// instead of producing a silently misaligned classification.
fn parse_embeddings(value: &Value, count: usize) -> Result<Vec<Vec<f32>>, String> {
    let data = value["data"]
        .as_array()
        .ok_or("AI 엔진의 임베딩 응답이 올바르지 않습니다.")?;
    if data.len() != count {
        return Err("AI 엔진이 요청한 수와 다른 임베딩을 반환했습니다.".into());
    }
    let mut ordered: Vec<Option<Vec<f32>>> = vec![None; count];
    let mut dimension = None;
    for item in data {
        let index = item["index"]
            .as_u64()
            .filter(|index| (*index as usize) < count)
            .ok_or("AI 엔진의 임베딩 순서가 올바르지 않습니다.")? as usize;
        let raw = item["embedding"]
            .as_array()
            .filter(|values| !values.is_empty() && values.len() <= MAX_EMBED_DIM)
            .ok_or("AI 엔진의 임베딩 벡터가 올바르지 않습니다.")?;
        if dimension.is_some_and(|dimension| dimension != raw.len()) {
            return Err("AI 엔진의 임베딩 차원이 일치하지 않습니다.".into());
        }
        dimension = Some(raw.len());
        let mut vector = Vec::with_capacity(raw.len());
        let mut norm = 0f64;
        for value in raw {
            let value = value
                .as_f64()
                .filter(|value| value.is_finite())
                .ok_or("AI 엔진의 임베딩 값이 올바르지 않습니다.")?;
            norm += value * value;
            vector.push(value as f32);
        }
        let norm = norm.sqrt();
        if norm <= 1e-12 {
            return Err("AI 엔진이 빈 임베딩을 반환했습니다.".into());
        }
        for value in &mut vector {
            *value = (*value as f64 / norm) as f32;
        }
        if ordered[index].replace(vector).is_some() {
            return Err("AI 엔진의 임베딩 순서가 중복되었습니다.".into());
        }
    }
    ordered
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| "AI 엔진의 임베딩 응답이 완전하지 않습니다.".into())
}

fn backend_name(backend: Option<&str>) -> &str {
    match backend {
        Some("cpu") => "CPU",
        Some("metal") => "Metal",
        Some("cuda") => "CUDA",
        _ => "미확인",
    }
}

#[cfg(windows)]
struct WorkerJob(std::os::windows::io::OwnedHandle);

#[cfg(windows)]
impl WorkerJob {
    fn new() -> Result<Self, String> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle};
        use windows::{
            core::PCWSTR,
            Win32::{
                Foundation::HANDLE,
                System::JobObjects::{
                    CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
                    JOBOBJECT_BASIC_LIMIT_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                },
            },
        };
        // SAFETY: null security attributes make the unnamed job handle non-inheritable.
        let raw = unsafe { CreateJobObjectW(None, PCWSTR::null()) }
            .map_err(|error| format!("AI 작업 보호를 설정하지 못했습니다: {error}"))?;
        // SAFETY: CreateJobObjectW returned a new handle; ownership moves to OwnedHandle.
        let job = Self(unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(raw.0) });
        let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
            BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
                LimitFlags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: the valid structure and handle live throughout this synchronous call.
        unsafe {
            SetInformationJobObject(
                HANDLE(job.0.as_raw_handle()),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(|error| format!("AI 작업 보호를 설정하지 못했습니다: {error}"))?;
        Ok(job)
    }

    fn assign(&self, child: &Child) -> Result<(), String> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{Foundation::HANDLE, System::JobObjects::AssignProcessToJobObject};
        let process = child
            .raw_handle()
            .ok_or("AI 작업 프로세스가 이미 종료되었습니다.")?;
        // SAFETY: both handles remain owned by their respective objects for this call.
        unsafe { AssignProcessToJobObject(HANDLE(self.0.as_raw_handle()), HANDLE(process)) }
            .map_err(|error| format!("AI 작업 보호를 적용하지 못했습니다: {error}"))
    }

    /// Puts a child started with `CREATE_SUSPENDED` in the job, then lets it
    /// run, so it never runs outside the job: if Rhythm dies before the
    /// assignment, the server never starts loading or listening.
    fn adopt(&self, child: &Child) -> Result<(), String> {
        self.assign(child)?;
        resume(child)
    }
}

/// Resumes the threads of a child started with `CREATE_SUSPENDED`. Neither std
/// nor tokio returns the primary thread's handle, so its threads are found by
/// owner, as `process-wrap` does.
#[cfg(windows)]
fn resume(child: &Child) -> Result<(), String> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows::Win32::{
        Foundation::HANDLE,
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD,
                THREADENTRY32,
            },
            Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME},
        },
    };
    let failed = |error: windows::core::Error| format!("AI 엔진을 시작하지 못했습니다: {error}");
    let pid = child
        .id()
        .ok_or("AI 작업 프로세스가 이미 종료되었습니다.")?;
    // SAFETY: a thread snapshot takes no pointers.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }.map_err(failed)?;
    // SAFETY: the snapshot handle is new; ownership moves to OwnedHandle.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot.0) };
    let snapshot = HANDLE(snapshot.as_raw_handle());
    let mut entry = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut resumed = 0;
    // SAFETY: `entry` is a sized THREADENTRY32 that outlives each call.
    let mut next = unsafe { Thread32First(snapshot, &mut entry) };
    while next.is_ok() {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: opening a thread by id takes no pointers.
            let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID) }
                .map_err(failed)?;
            // SAFETY: the thread handle is new; ownership moves to OwnedHandle.
            let thread = unsafe { OwnedHandle::from_raw_handle(thread.0) };
            // SAFETY: the handle stays open for the call.
            if unsafe { ResumeThread(HANDLE(thread.as_raw_handle())) } == u32::MAX {
                return Err(failed(windows::core::Error::from_thread()));
            }
            resumed += 1;
        }
        // SAFETY: as for Thread32First.
        next = unsafe { Thread32Next(snapshot, &mut entry) };
    }
    if resumed == 0 {
        return Err("AI 엔진을 시작하지 못했습니다.".into());
    }
    Ok(())
}

const LOAD_DEADLINE: Duration = Duration::from_secs(180);
/// Embedding a bounded batch is prefill-only; a slow disk load dominates.
const EMBED_DEADLINE: Duration = Duration::from_secs(120);
/// One classification batch. Larger batches lose cancellation granularity and
/// make a dropped future strand more work in the serial server.
const MAX_EMBED_BATCH: usize = 32;
const MAX_EMBED_INPUT_BYTES: usize = 8 * 1024;
const MAX_EMBED_DIM: usize = 8192;
const STOPPED: &str = "AI 엔진이 중지되었습니다. 다음 요청 때 다시 시작합니다.";
/// The error of a load or request that `embed_until`'s interrupt ended. Not an
/// engine failure: no CPU fallback and no failed status.
const INTERRUPTED: &str = "AI 작업이 중단되었습니다.";
/// Classification input is bounded, so a large context only reserves memory.
/// 8K matches the pinned embedding model's trained context.
const EMBED_CONTEXT: u32 = 8192;

/// Bundled `llama-server` builds below the `llama/` resource directory.
/// macOS ships one Metal build that can also run entirely on CPU; Windows
/// and Linux ship a CPU build only.
fn bundled(llama: &Path, pooling: &str) -> (Option<Launch>, Launch) {
    let name = format!("llama-server{}", std::env::consts::EXE_SUFFIX);
    let launch = |executable: PathBuf, backend| Launch {
        executable,
        backend,
        context: EMBED_CONTEXT,
        pooling: pooling.to_owned(),
    };
    if cfg!(target_os = "macos") {
        let executable = llama.join("metal").join(&name);
        (
            Some(launch(executable.clone(), "metal")),
            launch(executable, "cpu"),
        )
    } else {
        (None, launch(llama.join("cpu").join(&name), "cpu"))
    }
}

/// Owns the local embedding process. Requests are serial under the owning
/// Tokio mutex; the server starts on the first request for a model.
pub struct Worker {
    gpu: Option<Launch>,
    cpu: Launch,
    runtime: PathBuf,
    active_gpu: bool,
    fallback_reason: Option<String>,
    server: Option<Server>,
    status: WorkerStatus,
}
impl Worker {
    /// `llama` is the bundled resource directory; `runtime` is the private
    /// app-data directory that holds the socket or access key.
    pub fn configured(llama: &Path, runtime: &Path, pooling: &str) -> Self {
        let (gpu, cpu) = bundled(llama, pooling);
        Self::with_launches(gpu, cpu, runtime)
    }

    fn with_launches(gpu: Option<Launch>, cpu: Launch, runtime: &Path) -> Self {
        let active_gpu = gpu
            .as_ref()
            .is_some_and(|launch| launch.executable.is_file());
        Self {
            gpu,
            cpu,
            runtime: runtime.to_owned(),
            active_gpu,
            fallback_reason: None,
            server: None,
            status: WorkerStatus::unavailable(STOPPED),
        }
    }

    /// The build in use: the single Metal-capable macOS build, even when it
    /// ran on CPU, or the Windows CPU build.
    fn build_backend(&self) -> &'static str {
        self.gpu.as_ref().unwrap_or(&self.cpu).backend
    }

    fn selected_launch(&self) -> Result<Launch, String> {
        if self.active_gpu {
            self.gpu.clone().ok_or("GPU 작업 파일이 없습니다.".into())
        } else {
            Ok(self.cpu.clone())
        }
    }

    fn add_fallback_detail(&mut self) {
        if let Some(reason) = &self.fallback_reason {
            let detail = self.status.detail.take().unwrap_or_default();
            self.status.detail = Some(format!("CPU 전환: {reason} · {detail}"));
        }
    }

    fn fall_back_to_cpu(&mut self, reason: &str) {
        self.active_gpu = false;
        // Error strings come from this module or bounded server responses.
        self.fallback_reason = Some(reason.chars().take(240).collect());
    }

    fn can_fall_back(&self) -> bool {
        self.active_gpu
    }

    /// Starts the server for `path` unless it is already running.
    async fn ensure_server(
        &mut self,
        path: &Path,
        interrupt: &mut (impl Future<Output = ()> + Unpin),
    ) -> Result<(), String> {
        if !path.is_file()
            || path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_none_or(|extension| !extension.eq_ignore_ascii_case("gguf"))
        {
            return Err("로컬 GGUF 모델 파일을 찾을 수 없습니다.".into());
        }
        self.observe_exit();
        if self
            .server
            .as_ref()
            .is_some_and(|server| server.model == path)
        {
            return Ok(());
        }
        self.stop_server().await;
        let launch = self.selected_launch()?;
        let server =
            match Server::start(&launch, path, &self.runtime, LOAD_DEADLINE, interrupt).await {
                Ok(server) => server,
                Err(error) if error != INTERRUPTED && self.can_fall_back() => {
                    self.fall_back_to_cpu(&error);
                    let cpu = self.cpu.clone();
                    Server::start(&cpu, path, &self.runtime, LOAD_DEADLINE, interrupt).await?
                }
                Err(error) => return Err(error),
            };
        self.server = Some(server);
        Ok(())
    }

    async fn stop_server(&mut self) {
        if let Some(server) = self.server.take() {
            server.stop().await;
        }
    }

    /// Reaps the process, then records the failure for the status surface.
    async fn fail(&mut self, error: &str) {
        self.stop_server().await;
        self.status.state = "failed".into();
        self.status.detail = Some(error.to_owned());
    }

    /// `embed_until` that is never interrupted.
    #[cfg(test)]
    pub async fn embed(&mut self, path: &Path, inputs: &[String]) -> Result<Vec<Vec<f32>>, String> {
        self.embed_until(path, inputs, &mut std::future::pending())
            .await
    }

    /// Embeds a bounded batch in order. Vectors are unit length, so callers
    /// only need a dot product. When `interrupt` completes first, a model
    /// load or request in flight is abandoned, the process is reaped before
    /// this returns, and the result is `Err(INTERRUPTED)`. Owner contract on
    /// other cancellation: drop the future, then call `shutdown`.
    pub async fn embed_until(
        &mut self,
        path: &Path,
        inputs: &[String],
        interrupt: &mut (impl Future<Output = ()> + Unpin),
    ) -> Result<Vec<Vec<f32>>, String> {
        if inputs.is_empty()
            || inputs.len() > MAX_EMBED_BATCH
            || inputs
                .iter()
                .any(|text| text.trim().is_empty() || text.len() > MAX_EMBED_INPUT_BYTES)
        {
            return Err("임베딩 입력 범위를 확인해 주세요.".into());
        }
        let body = json!({"input": inputs, "model": "rhythm-embedding"}).to_string();
        self.status.state = "busy".into();
        let mut result = self.embed_once(path, &body, inputs.len(), interrupt).await;
        if let Err(error) = &result {
            if error != INTERRUPTED && self.can_fall_back() {
                let error = error.clone();
                self.stop_server().await;
                self.fall_back_to_cpu(&error);
                result = self.embed_once(path, &body, inputs.len(), interrupt).await;
            }
        }
        match &result {
            Ok(_) => {
                self.status = WorkerStatus {
                    state: "ready".into(),
                    runtime_available: true,
                    model: Some(path.to_string_lossy().into_owned()),
                    detail: Some(format!(
                        "빌드 백엔드: {} · 실제 불러온 백엔드: {}",
                        backend_name(Some(self.build_backend())),
                        backend_name(self.server.as_ref().map(|server| server.loaded_backend))
                    )),
                };
                self.add_fallback_detail();
            }
            Err(error) if error == INTERRUPTED => self.shutdown().await,
            Err(error) => self.fail(error).await,
        }
        result
    }

    async fn embed_once(
        &mut self,
        path: &Path,
        body: &str,
        count: usize,
        interrupt: &mut (impl Future<Output = ()> + Unpin),
    ) -> Result<Vec<Vec<f32>>, String> {
        self.ensure_server(path, interrupt).await?;
        let server = self
            .server
            .as_mut()
            .ok_or("AI 엔진이 실행 중이 아닙니다.")?;
        // An abandoned request leaves the server in place for the caller to reap.
        let response = tokio::select! {
            response = server.embeddings(body, EMBED_DEADLINE) => response?,
            () = &mut *interrupt => return Err(INTERRUPTED.into()),
        };
        parse_embeddings(&response, count)
    }

    /// A model file may be removed or replaced next, or an installer may
    /// replace the executable. Do not proceed until the current process is
    /// known to have exited and been reaped.
    pub async fn stop_confirmed(&mut self) -> Result<(), String> {
        if let Some(server) = self.server.take() {
            server.stop_confirmed().await?;
        }
        self.status = WorkerStatus::unavailable(STOPPED);
        Ok(())
    }
    pub fn observe_exit(&mut self) {
        if self.server.as_mut().is_some_and(Server::exited) {
            self.server = None;
            self.status = WorkerStatus {
                state: "failed".into(),
                runtime_available: false,
                model: None,
                detail: Some(
                    "AI 엔진이 예기치 않게 종료되었습니다. 다음 요청 때 다시 시작합니다.".into(),
                ),
            };
        }
    }
    pub fn status(&mut self) -> WorkerStatus {
        self.observe_exit();
        self.status.clone()
    }
    /// Test-only: select the CPU launch directly, the same `-ngl 0 --device none`
    /// command the macOS build falls back to on a GPU failure.
    #[cfg(test)]
    pub(super) fn force_cpu(&mut self) {
        self.gpu = None;
        self.active_gpu = false;
        self.fallback_reason = None;
    }
    #[cfg(test)]
    pub(super) fn process_id(&self) -> Option<u32> {
        self.server.as_ref().and_then(Server::process_id)
    }
    pub async fn shutdown(&mut self) {
        self.stop_server().await;
        self.status = WorkerStatus::unavailable(STOPPED);
    }
}

#[cfg(test)]
impl Worker {
    /// A CPU-only embedding worker against one test executable. Its runtime
    /// folder goes beside the executable, in the test's own temporary folder,
    /// so it is removed with that folder.
    pub(super) fn embedding(executable: &Path) -> Self {
        let cpu = Launch {
            executable: executable.to_owned(),
            backend: "cpu",
            context: 4096,
            pooling: "last".into(),
        };
        let runtime = executable.with_file_name("run");
        Self::with_launches(None, cpu, &runtime)
    }
}

/// The staged real build (`node scripts/stage-llama.mjs`), if present.
#[cfg(test)]
pub fn staged_llama() -> Option<PathBuf> {
    let directory = std::env::var_os("RHYTHM_LLAMA_TEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/binaries/llama")
        });
    directory.is_dir().then_some(directory)
}

#[cfg(test)]
mod tests;
