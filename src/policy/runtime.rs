//! Policy workers use a bounded data protocol, never a shared Rust ABI or Wayland handles.
use fractal_core::{
    Layout,
    desktop::feedback::ReloadStage,
    protocol::{MAX_MESSAGE, Request, Response, VERSION},
};
use serde_json::Value;
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

struct Worker {
    child: Child,
    socket: UnixStream,
    artifact: PathBuf,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.artifact);
    }
}
impl Worker {
    fn start(artifact: PathBuf) -> Result<Self, String> {
        let (socket, child_socket) = UnixStream::pair().map_err(|e| e.to_string())?;
        socket
            .set_read_timeout(Some(Duration::from_millis(100)))
            .map_err(|e| e.to_string())?;
        socket
            .set_write_timeout(Some(Duration::from_millis(100)))
            .map_err(|e| e.to_string())?;
        let child = Command::new(&artifact)
            .stdin(Stdio::from(std::os::fd::OwnedFd::from(
                child_socket.try_clone().map_err(|e| e.to_string())?,
            )))
            .stdout(Stdio::from(std::os::fd::OwnedFd::from(child_socket)))
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut worker = Self {
            child,
            socket,
            artifact,
        };
        let response = worker.exchange(&Request {
            version: VERSION,
            layout: Layout::default(),
            method: "probe".into(),
            arguments: vec![],
        })?;
        if response.version != VERSION || response.result != serde_json::json!(VERSION) {
            return Err("incompatible policy version".into());
        }
        Ok(worker)
    }
    fn exchange(&mut self, request: &Request) -> Result<Response, String> {
        let bytes = serde_json::to_vec(request).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_MESSAGE {
            return Err("policy request too large".into());
        }
        self.socket
            .write_all(&(bytes.len() as u32).to_be_bytes())
            .map_err(|e| e.to_string())?;
        self.socket.write_all(&bytes).map_err(|e| e.to_string())?;
        let mut size = [0; 4];
        self.socket
            .read_exact(&mut size)
            .map_err(|e| e.to_string())?;
        let size = u32::from_be_bytes(size) as usize;
        if size > MAX_MESSAGE {
            return Err("policy response too large".into());
        }
        let mut bytes = vec![0; size];
        self.socket
            .read_exact(&mut bytes)
            .map_err(|e| e.to_string())?;
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    }
}
struct Runtime {
    active: Option<Worker>,
    previous: Option<Worker>,
    candidates: mpsc::Receiver<Worker>,
}
static RUNTIME: OnceLock<Mutex<Runtime>> = OnceLock::new();
static GENERATION: AtomicU64 = AtomicU64::new(0);
// Host-owned status survives policy process replacement and failure.
static FEEDBACK: Mutex<Option<(ReloadStage, Instant)>> = Mutex::new(None);
fn set_feedback(stage: ReloadStage) {
    if let Ok(mut feedback) = FEEDBACK.lock() {
        *feedback = Some((stage, Instant::now()));
    }
    tracing::debug!(?stage, "Reload feedback changed");
}
pub(crate) fn feedback() -> Option<(ReloadStage, u64)> {
    FEEDBACK.lock().ok()?.as_ref().map(|(stage, since)| {
        (
            *stage,
            since.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        )
    })
}
static REQUESTED_BUILD: AtomicU64 = AtomicU64::new(0);
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}
pub(crate) fn enabled() -> bool {
    RUNTIME.get().is_some()
}
pub(crate) fn request_reload() {
    if enabled() {
        set_feedback(ReloadStage::Queued);
        REQUESTED_BUILD.fetch_add(1, Ordering::Relaxed);
        tracing::info!("Development behavior rebuild requested; application connections stay open");
    } else {
        set_feedback(ReloadStage::Unavailable);
    }
}

/// Try candidates on a copy of the current state before promoting them. If any
/// worker crashes, hangs or corrupts a snapshot, return to the preceding worker.
pub(super) fn evaluate<T>(
    layout: &Layout<u64>,
    method: &str,
    arguments: Vec<Value>,
    expected: &Layout<u64>,
    decode: impl Fn(&Value) -> Option<T>,
) -> Option<(Layout<u64>, T)> {
    let mut runtime = RUNTIME.get()?.lock().ok()?;
    let request = Request {
        version: VERSION,
        layout: layout.clone(),
        method: method.into(),
        arguments,
    };
    let check = |worker: &mut Worker| -> Result<(Layout<u64>, T), String> {
        let response = worker.exchange(&request)?;
        if response.version != VERSION {
            return Err("incompatible response version".into());
        }
        response.layout.validate()?;
        let mut actual = response.layout.windows();
        actual.sort_unstable();
        let mut wanted = expected.windows();
        wanted.sort_unstable();
        if actual != wanted {
            return Err("policy changed the set of application windows".into());
        }
        let result = decode(&response.result).ok_or("invalid policy result")?;
        Ok((response.layout, result))
    };
    // Keep only the newest candidate if several builds completed between frames.
    let mut candidate = None;
    while let Ok(worker) = runtime.candidates.try_recv() {
        candidate = Some(worker);
    }
    if let Some(mut worker) = candidate {
        match check(&mut worker) {
            Ok(response) => {
                runtime.previous = runtime.active.take();
                runtime.active = Some(worker);
                GENERATION.fetch_add(1, Ordering::Relaxed);
                set_feedback(ReloadStage::Applied);
                tracing::info!("Policy reloaded; applications and compositor session preserved");
                return Some(response);
            }
            Err(error) => {
                set_feedback(ReloadStage::Rejected);
                tracing::warn!(%error, "Policy candidate rejected; keeping current policy")
            }
        }
    }
    if let Some(worker) = runtime.active.as_mut() {
        match check(worker) {
            Ok(response) => return Some(response),
            Err(error) => {
                set_feedback(ReloadStage::RolledBack);
                tracing::warn!(%error, "Policy failed; rolling back without disconnecting applications");
                runtime.active = runtime.previous.take();
                GENERATION.fetch_add(1, Ordering::Relaxed);
                if let Some(worker) = runtime.active.as_mut() {
                    match check(worker) {
                        Ok(response) => return Some(response),
                        Err(error) => {
                            tracing::warn!(%error, "Previous policy failed; using built-in policy")
                        }
                    }
                    runtime.active = None;
                    GENERATION.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }
    None
}

fn fingerprint(root: &Path) -> io::Result<Vec<(PathBuf, SystemTime, u64)>> {
    fn walk(path: &Path, out: &mut Vec<(PathBuf, SystemTime, u64)>) -> io::Result<()> {
        if path.is_dir() {
            for entry in fs::read_dir(path)? {
                walk(&entry?.path(), out)?;
            }
        } else if path
            .extension()
            .is_some_and(|ext| ext == "rs" || ext == "toml")
        {
            let metadata = path.metadata()?;
            out.push((path.to_owned(), metadata.modified()?, metadata.len()));
        }
        Ok(())
    }
    let mut files = vec![];
    for path in ["crates", "Cargo.toml", "Cargo.lock"] {
        let path = root.join(path);
        if path.file_name().is_some_and(|name| name == "Cargo.lock") {
            let metadata = path.metadata()?;
            files.push((path, metadata.modified()?, metadata.len()));
        } else {
            walk(&path, &mut files)?;
        }
    }
    files.sort();
    Ok(files)
}

/// All compilation and tests run on a background thread. A failed or stale build
/// never enters the candidate channel and never interrupts the active worker.
pub(crate) fn start(root: PathBuf) -> Result<(), String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    if !root.join("crates/fractal-policy/Cargo.toml").is_file() {
        return Err("--dev requires a FractalWM source checkout".into());
    }
    let (sender, candidates) = mpsc::channel();
    RUNTIME
        .set(Mutex::new(Runtime {
            active: None,
            previous: None,
            candidates,
        }))
        .map_err(|_| "development watcher already started")?;
    thread::Builder::new()
        .name("policy-build".into())
        .spawn(move || {
            let directory = root.join("target/fractalwm-dev");
            if let Err(error) = fs::create_dir_all(&directory) {
                set_feedback(ReloadStage::Failed);
                tracing::error!(%error,"Cannot create policy build directory");
                return;
            }
            let mut last = None;
            let mut generation = 0u64;
            let mut last_requested = 0;
            loop {
                let current = match fingerprint(&root) {
                    Ok(current) => current,
                    Err(error) => {
                        set_feedback(ReloadStage::Failed);
                        tracing::warn!(%error,"Cannot watch policy sources");
                        thread::sleep(Duration::from_secs(1));
                        continue;
                    }
                };
                let requested = REQUESTED_BUILD.load(Ordering::Relaxed);
                if last.as_ref() == Some(&current) && requested == last_requested {
                    thread::sleep(Duration::from_millis(400));
                    continue;
                }
                // Editors may replace several files during a save or refactoring.
                thread::sleep(Duration::from_millis(350));
                if fingerprint(&root).ok().as_ref() != Some(&current) {
                    continue;
                }
                last = Some(current.clone());
                last_requested = requested;
                let log_path = directory.join("build.log");
                let mut build = || -> Result<Worker, String> {
                    let log = fs::File::create(&log_path).map_err(|e| e.to_string())?;
                    for args in [
                        vec!["test", "--workspace", "--exclude", "fractalwm", "--locked"],
                        vec!["build", "-p", "fractal-policy", "--locked"],
                    ] {
                        let status = Command::new("cargo")
                            .args(args)
                            .current_dir(&root)
                            .env("CARGO_TARGET_DIR", directory.join("build"))
                            .stdout(Stdio::from(log.try_clone().map_err(|e| e.to_string())?))
                            .stderr(Stdio::from(log.try_clone().map_err(|e| e.to_string())?))
                            .status()
                            .map_err(|e| e.to_string())?;
                        if !status.success() {
                            return Err(format!("build/tests failed; see {}", log_path.display()));
                        }
                    }
                    if fingerprint(&root).map_err(|e| e.to_string())? != current {
                        return Err(
                            "sources changed during build; discarding stale candidate".into()
                        );
                    }
                    generation += 1;
                    let artifact =
                        directory.join(format!("policy-{}-{generation}", std::process::id()));
                    fs::copy(directory.join("build/debug/fractal-policy"), &artifact)
                        .map_err(|e| e.to_string())?;
                    Worker::start(artifact)
                };
                set_feedback(ReloadStage::Building);
                tracing::info!("Building and testing policy; current session stays active");
                match build() {
                    Ok(worker) => {
                        set_feedback(ReloadStage::Validating);
                        if sender.send(worker).is_err() {
                            return;
                        }
                        tracing::info!(
                            "Policy candidate ready for validation against the running layout"
                        );
                    }
                    Err(error) => {
                        set_feedback(ReloadStage::Failed);
                        tracing::warn!(%error,"Policy reload skipped; keeping current policy")
                    }
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}
