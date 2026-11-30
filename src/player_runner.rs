//! The player runner: loads `build.json` and `content.zip` from the
//! executable's directory, composes the game's runtime from the manifest's
//! profile, and runs it in a window. `--check-content` validates an export
//! without opening a window; `--self-check` renders a fixed number of frames
//! and writes a machine-readable report.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, bail};
use moni_core::build::{BuildManifest, MANIFEST_FILE};
use moni_core::content::{DirectoryContentSource, SharedContent};
use moni_core::engine::Engine;
use moni_core::frame_clock::FrameClock;
use moni_core::host::{CORE_RENDER, CORE_SIMULATION, RenderStatus, SystemStage};
use moni_core::pack::{PackContentSource, verify_pack};
use moni_core::session::RuntimeSession;
use serde_json::json;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

/// Command-line arguments of the player.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PlayerArgs {
    /// Validate the export and exit without opening a window.
    pub check_content: bool,
    /// Render this many frames, then write the report and exit.
    pub self_check_frames: Option<u64>,
    /// Where `--self-check` writes its JSON report.
    pub report: Option<PathBuf>,
    /// Keep the parent console attached (a GUI build otherwise has none).
    pub console: bool,
    pub version: bool,
}

impl PlayerArgs {
    pub fn parse(args: impl IntoIterator<Item = String>) -> anyhow::Result<Self> {
        let mut parsed = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--check-content" => parsed.check_content = true,
                "--self-check" => parsed.self_check_frames = Some(120),
                "--console" => parsed.console = true,
                "--version" => parsed.version = true,
                "--frames" => {
                    let value = args
                        .next()
                        .ok_or_else(|| anyhow::anyhow!("--frames requires a value"))?;
                    let frames: u64 = value
                        .parse()
                        .with_context(|| format!("--frames '{value}' is not a frame count"))?;
                    if frames == 0 {
                        bail!("--frames must be at least 1");
                    }
                    parsed.self_check_frames = Some(frames);
                }
                "--report" => {
                    let value = args
                        .next()
                        .ok_or_else(|| anyhow::anyhow!("--report requires a path"))?;
                    parsed.report = Some(PathBuf::from(value));
                }
                other => bail!("unknown player option '{other}'"),
            }
        }
        if parsed.report.is_some() && parsed.self_check_frames.is_none() {
            bail!("--report requires --self-check");
        }
        Ok(parsed)
    }
}

/// A loaded export: manifest, content pack, and the writable user data root.
pub struct PlayerExport {
    pub root: PathBuf,
    pub manifest: BuildManifest,
    /// The pack itself, for whole-archive verification.
    pub pack: Arc<PackContentSource>,
    pub content: SharedContent,
    pub user_data: SharedContent,
}

impl PlayerExport {
    /// Loads the export next to `executable` and prepares the user data root
    /// (`%LOCALAPPDATA%/Moni/games/<identity>/`).
    pub fn load(executable: &Path) -> anyhow::Result<Self> {
        let root = executable
            .parent()
            .context("the player executable has no parent directory")?
            .to_path_buf();
        let manifest_path = root.join(MANIFEST_FILE);
        let manifest_text = std::fs::read_to_string(&manifest_path).with_context(|| {
            format!(
                "could not read the export manifest {}; is this the game's executable?",
                manifest_path.display()
            )
        })?;
        let manifest =
            BuildManifest::from_json(&manifest_text).map_err(|error| anyhow::anyhow!("{error}"))?;
        let pack_path = root.join(&manifest.content_file);
        let pack = Arc::new(
            PackContentSource::open(&pack_path)
                .with_context(|| format!("could not open {}", pack_path.display()))?,
        );
        let user_root = user_data_root(&manifest.project)?;
        let user_data = Arc::new(DirectoryContentSource::create(&user_root, true)?);
        Ok(Self {
            root,
            manifest,
            content: pack.clone(),
            pack,
            user_data,
        })
    }

    /// Verifies every content-pack entry against the manifest's index.
    pub fn verify_content(&self) -> anyhow::Result<()> {
        verify_pack(&self.pack, &self.manifest.content).map_err(|error| anyhow::anyhow!("{error}"))
    }
}

fn user_data_root(identity: &str) -> anyhow::Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_DATA_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .context("no user data directory (LOCALAPPDATA, XDG_DATA_HOME, or HOME) is set")?;
    Ok(base.join("Moni").join("games").join(identity))
}

/// Entry point shared by the binary and the tests.
pub fn main_entry(args: Vec<String>) -> ExitCode {
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error:#}");
            eprintln!("moni-player: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<String>) -> anyhow::Result<()> {
    let args = PlayerArgs::parse(args)?;
    if args.version {
        println!("moni-player {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let executable = std::env::current_exe().context("could not resolve the player executable")?;
    let export = PlayerExport::load(&executable)?;

    if args.check_content {
        export.verify_content()?;
        let engine = Engine::new();
        let mut session = build_session(&engine, &export)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "ok": true,
                "check": "content",
                "project": export.manifest.project,
                "product": export.manifest.product_name,
                "version": export.manifest.product_version,
                "entries": export.manifest.content.entries.len(),
                "entryScene": export.manifest.entry_scene,
                "plugins": session.host_mut().plugin_ids(),
            }))?
        );
        return Ok(());
    }

    if !args.console {
        // A GUI-subsystem build has no console; attaching only matters for
        // the diagnostic output of a launched-from-shell run.
        attach_parent_console();
    }
    let log_dir = export
        .user_data
        .physical_path("logs")
        .unwrap_or_else(|_| export.root.clone());
    let _guard = crate::logging::init_file(&log_dir)?;
    tracing::info!(
        project = %export.manifest.project,
        version = %export.manifest.product_version,
        "starting the player"
    );

    if let Some(frames) = args.self_check_frames {
        let report = args.report.clone();
        return self_check(export, frames, report);
    }
    run_windowed(export, 0, None).map(|_| ())
}

/// Builds the game session: engine, manifest profile, content pack, user
/// data, the loaded entry scene, and every runtime provider started.
pub fn build_session(_engine: &Engine, export: &PlayerExport) -> anyhow::Result<RuntimeSession> {
    let profile = export.manifest.profile.clone();
    let engine = Engine::new();
    let mut session = RuntimeSession::new(
        engine,
        profile.clone(),
        Arc::clone(&export.content),
        Arc::clone(&export.user_data),
    );
    crate::bootstrap::register_profile(&profile, session.host_mut(), None, &export.content)?;
    session.load_scene(&export.manifest.entry_scene)?;
    for plugin in [moni_core::host::CORE_SCRIPTING, CORE_SIMULATION] {
        if session.host_mut().has_plugin(plugin) {
            session.host_mut().start_plugin(plugin)?;
        }
    }
    session.host_mut().run_stage(SystemStage::Startup)?;
    Ok(session)
}

/// `--check-content` plus a windowed render run: exits non-zero when the
/// export does not render the requested frames. A watchdog ends a run whose
/// present blocks (a window on an invisible desktop), so an automated check
/// never hangs: it writes a timed-out report and exits with a failure code.
fn self_check(export: PlayerExport, frames: u64, report: Option<PathBuf>) -> anyhow::Result<()> {
    let manifest = export.manifest.clone();
    let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watchdog = {
        let finished = std::sync::Arc::clone(&finished);
        let report = report.clone();
        let project = manifest.project.clone();
        std::thread::spawn(move || {
            // Allow 200 ms per requested frame plus a fixed startup budget.
            let timeout = std::time::Duration::from_millis(frames * 200 + 30_000);
            let deadline = Instant::now() + timeout;
            while Instant::now() < deadline {
                if finished.load(std::sync::atomic::Ordering::Acquire) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            // The render loop is blocked (present waits on a window the
            // session cannot show). Record the timeout before exiting.
            if let Some(path) = report.as_deref()
                && let Some(parent) = path.parent()
            {
                let _ = std::fs::create_dir_all(parent);
                let _ = std::fs::write(
                    path,
                    format!(
                        "{{\n  \"ok\": false,\n  \"check\": \"self\",\n  \"project\": \"{project}\",\n  \"error\": \"timed out after {} seconds\",\n  \"requestedFrames\": {frames}\n}}\n",
                        timeout.as_secs()
                    ),
                );
            }
            eprintln!(
                "moni-player: the self-check timed out after {} seconds; the render loop needs an \
                 interactive desktop",
                timeout.as_secs()
            );
            std::process::exit(2);
        })
    };
    let metrics = run_windowed(export, frames, None)?;
    finished.store(true, std::sync::atomic::Ordering::Release);
    let _ = watchdog.join();
    let report_value = json!({
        "ok": metrics.rendered_frames == frames,
        "check": "self",
        "project": manifest.project,
        "product": manifest.product_name,
        "version": manifest.product_version,
        "contentSha256": manifest.content_sha256,
        "frames": metrics.rendered_frames,
        "requestedFrames": frames,
        "ticks": metrics.ticks,
        "scriptErrors": metrics.script_errors,
        "cpuFrameMs": {
            "p50": metrics.cpu_p50,
            "p95": metrics.cpu_p95,
            "max": metrics.cpu_max,
        },
        "gpuTimestampsSupported": metrics.gpu_supported,
        "peakWorkingSetBytes": metrics.peak_working_set,
    });
    if let Some(path) = report {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(&report_value)? + "\n")?;
    }
    println!("{}", serde_json::to_string_pretty(&report_value)?);
    if metrics.rendered_frames != frames {
        bail!(
            "self-check rendered {} of {frames} frames",
            metrics.rendered_frames
        );
    }
    if metrics.script_errors > 0 {
        bail!(
            "self-check observed {} script errors",
            metrics.script_errors
        );
    }
    Ok(())
}

/// Metrics of a windowed run.
#[derive(Debug, Default)]
pub struct RunMetrics {
    pub rendered_frames: u64,
    pub ticks: u64,
    pub script_errors: u64,
    pub cpu_p50: f64,
    pub cpu_p95: f64,
    pub cpu_max: f64,
    pub gpu_supported: bool,
    pub peak_working_set: u64,
}

struct PlayerApp {
    session: Option<RuntimeSession>,
    export: PlayerExport,
    window: Option<Arc<Window>>,
    clock: FrameClock,
    last_update: Instant,
    frame_limit: u64,
    metrics: RunMetrics,
    frame_samples: Vec<f64>,
    failure: Option<anyhow::Error>,
}

impl PlayerApp {
    fn new(export: PlayerExport, frame_limit: u64) -> anyhow::Result<Self> {
        Ok(Self {
            session: None,
            export,
            window: None,
            clock: FrameClock::default_rate(),
            last_update: Instant::now(),
            frame_limit,
            metrics: RunMetrics::default(),
            frame_samples: Vec::new(),
            failure: None,
        })
    }
}

impl ApplicationHandler for PlayerApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let title = format!(
            "{} {}",
            self.export.manifest.product_name, self.export.manifest.product_version
        );
        let attributes = Window::default_attributes().with_title(title);
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                self.failure = Some(anyhow::anyhow!(error));
                event_loop.exit();
                return;
            }
        };
        let mut session = match build_session(&Engine::new(), &self.export) {
            Ok(session) => session,
            Err(error) => {
                self.failure = Some(error);
                event_loop.exit();
                return;
            }
        };
        if session.host_mut().has_plugin(CORE_RENDER) {
            let crash_reports = session.user_data().physical_path("logs/crash-reports").ok();
            if let Some(render) = session
                .host_mut()
                .plugin_mut::<moni_render::plugin::RenderPlugin>(CORE_RENDER)
            {
                render.set_window(Arc::clone(&window));
                if let Some(directory) = crash_reports {
                    render.set_crash_report_dir(directory);
                }
            }
            if let Err(error) = session
                .host_mut()
                .start_plugin(CORE_RENDER)
                .and_then(|()| session.host_mut().run_stage(SystemStage::Startup))
            {
                self.failure = Some(anyhow::Error::new(error));
                event_loop.exit();
                return;
            }
        } else {
            self.failure = Some(anyhow::anyhow!(
                "the export profile provides no renderer; check build.json"
            ));
            event_loop.exit();
            return;
        }
        self.window = Some(window);
        self.last_update = Instant::now();
        self.clock = FrameClock::new(
            self.session
                .as_ref()
                .map_or(60, |session| session.world().tick_rate),
        )
        .unwrap_or_else(|_| FrameClock::default_rate());
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(window) = self.window.clone() else {
            return;
        };
        if window.id() != window_id {
            return;
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::KeyboardInput { event, .. }
                if event.state.is_pressed()
                    && event.logical_key == Key::Named(NamedKey::Escape) =>
            {
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(session) = &mut self.session {
                    session.host_mut().resize(size.width, size.height);
                }
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let elapsed = now.duration_since(self.last_update);
                self.last_update = now;
                let Some(session) = &mut self.session else {
                    return;
                };
                let ticks = self.clock.advance(elapsed);
                if ticks > 0
                    && let Err(error) = session.step(ticks)
                {
                    self.failure = Some(anyhow::Error::new(error));
                    event_loop.exit();
                    return;
                }
                self.metrics.ticks = self.clock.total_ticks();
                let events = session.host_mut().take_events();
                self.metrics.script_errors += events
                    .iter()
                    .filter(|event| matches!(event, moni_core::engine::Event::ScriptError { .. }))
                    .count() as u64;
                let started = Instant::now();
                match session.host_mut().run_stage(SystemStage::Render) {
                    Ok(()) => match session.host_mut().last_render_status() {
                        Some(RenderStatus::Rendered) => {
                            self.metrics.rendered_frames += 1;
                            self.frame_samples
                                .push(started.elapsed().as_secs_f64() * 1_000.0);
                            if self.frame_limit != 0
                                && self.metrics.rendered_frames >= self.frame_limit
                            {
                                event_loop.exit();
                            }
                        }
                        Some(RenderStatus::Skip) => {}
                        Some(RenderStatus::Reconfigure) => {
                            let size = window.inner_size();
                            session.host_mut().resize(size.width, size.height);
                        }
                        None => {}
                    },
                    Err(error) => {
                        self.failure = Some(anyhow::Error::new(error));
                        event_loop.exit();
                    }
                }
                window.request_redraw();
            }
            _ => {}
        }
    }
}

fn run_windowed(
    export: PlayerExport,
    frame_limit: u64,
    _unused: Option<&Path>,
) -> anyhow::Result<RunMetrics> {
    let event_loop = EventLoop::new().context("could not create the player event loop")?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = PlayerApp::new(export, frame_limit)?;
    event_loop
        .run_app(&mut app)
        .context("the player event loop failed")?;
    if let Some(error) = app.failure.take() {
        return Err(error);
    }
    let mut metrics = app.metrics;
    let mut samples = app.frame_samples;
    samples.sort_by(f64::total_cmp);
    metrics.cpu_p50 = percentile(&samples, 0.50);
    metrics.cpu_p95 = percentile(&samples, 0.95);
    metrics.cpu_max = samples.last().copied().unwrap_or(0.0);
    metrics.gpu_supported = app
        .session
        .as_mut()
        .and_then(|session| {
            session
                .host_mut()
                .render_api_mut(CORE_RENDER)
                .map(|render| render.gpu_timestamps_supported())
        })
        .unwrap_or(false);
    metrics.peak_working_set = peak_working_set();
    Ok(metrics)
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() as f64 - 1.0) * fraction).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

fn peak_working_set() -> u64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok =
            unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
        if ok != 0 {
            return counters.PeakWorkingSetSize as u64;
        }
        0
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Attaches to the parent console (a GUI-subsystem build starts without one,
/// so launching from a shell would otherwise lose all output).
fn attach_parent_console() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

/// Shows a blocking message box for a fatal startup failure (a GUI build has
/// no console to report it on).
pub fn show_fatal_dialog(message: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
        let text: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
        let caption: Vec<u16> = "Moni Engine"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                caption.as_ptr(),
                MB_ICONERROR,
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = message;
    }
}

/// Installs a panic hook that writes a crash report into `directory` and
/// shows a dialog, so a shipped game never dies silently.
pub fn install_panic_hook(directory: PathBuf) {
    std::panic::set_hook(Box::new(move |info| {
        let report = format!(
            "moni-player crashed\nthread: {:?}\nmessage: {}\nlocation: {:?}\n\nbacktrace:\n{}\n",
            std::thread::current().name(),
            info,
            info.location(),
            std::backtrace::Backtrace::force_capture()
        );
        let path = directory.join(format!("crash-{}.txt", std::process::id()));
        let written =
            std::fs::create_dir_all(&directory).and_then(|()| std::fs::write(&path, &report));
        match written {
            Ok(()) => tracing::error!("crash report: {}", path.display()),
            Err(error) => tracing::error!("crash report could not be written: {error}"),
        }
        show_fatal_dialog(&format!(
            "{} crashed.\n\nCrash report: {}\nLogs: {}",
            env!("CARGO_PKG_NAME"),
            path.display(),
            directory.display()
        ));
    }));
}

/// Test-only helpers: the export layout used by the tests in this module.
#[cfg(test)]
mod tests {
    use super::*;
    use moni_core::build::{
        BuildManifest, ContentEntry, ContentIndex, MANIFEST_FORMAT, MANIFEST_VERSION,
    };
    use moni_core::pack::{PackFile, write_content_pack};

    #[test]
    fn arguments_parse_and_reject_unknown_options() {
        assert_eq!(
            PlayerArgs::parse(Vec::new()).expect("default"),
            PlayerArgs::default()
        );
        let args = PlayerArgs::parse(
            ["--self-check", "--frames", "42", "--report", "r.json"]
                .into_iter()
                .map(String::from),
        )
        .expect("self check");
        assert_eq!(args.self_check_frames, Some(42));
        assert_eq!(args.report, Some(PathBuf::from("r.json")));
        assert!(
            PlayerArgs::parse(["--report", "r.json"].into_iter().map(String::from)).is_err(),
            "--report needs --self-check"
        );
        assert!(
            PlayerArgs::parse(["--frames", "0"].into_iter().map(String::from)).is_err(),
            "zero frames is rejected"
        );
        assert!(
            PlayerArgs::parse(["--bogus"].into_iter().map(String::from)).is_err(),
            "unknown options fail"
        );
    }

    fn write_export(root: &Path) -> BuildManifest {
        std::fs::create_dir_all(root).expect("export root");
        let files = vec![PackFile {
            path: "scenes/main.mnsc".to_string(),
            bytes: br#"{"format":"moni-scene","version":2,"name":"main","camera":{"position":{"x":0.0,"y":1.0,"z":4.0},"target":{"x":0.0,"y":0.0,"z":0.0}},"entities":[]}"#.to_vec(),
        }];
        write_content_pack(&root.join("content.zip"), &files).expect("pack");
        let mut index = ContentIndex::default();
        for file in &files {
            index.record(
                &file.path,
                &moni_core::build::sha256_hex(&file.bytes),
                file.bytes.len() as u64,
            );
        }
        let manifest = BuildManifest {
            format: MANIFEST_FORMAT.to_string(),
            version: MANIFEST_VERSION,
            project: "player-test".to_string(),
            product_name: "Player Test".to_string(),
            product_version: "1.0.0".to_string(),
            target: moni_core::build::TARGET.to_string(),
            configuration: "release".to_string(),
            engine_version: env!("CARGO_PKG_VERSION").to_string(),
            entry_scene: "scenes/main.mnsc".to_string(),
            content_file: "content.zip".to_string(),
            content_sha256: index.content_sha256().expect("digest"),
            content: index,
            profile: moni_core::profile::Profile::named("minimal").expect("profile"),
            signature: "unsigned".to_string(),
            steps: vec!["pack".to_string()],
        };
        std::fs::write(
            root.join(MANIFEST_FILE),
            manifest.to_json().expect("manifest json"),
        )
        .expect("manifest");
        manifest
    }

    #[test]
    fn an_export_loads_and_verifies_its_content() {
        let root =
            moni_core::scratch::scratch_dir(Path::new(env!("CARGO_MANIFEST_DIR")), "player-export");
        let manifest = write_export(&root);
        let pack = Arc::new(PackContentSource::open(root.join("content.zip")).expect("pack"));
        let export = PlayerExport {
            root: root.clone(),
            manifest: manifest.clone(),
            pack: Arc::clone(&pack),
            content: pack,
            user_data: Arc::new(DirectoryContentSource::new(&root, true).expect("user data")),
        };
        export.verify_content().expect("verifies");

        // A tampered pack entry fails verification with the entry named.
        let mut tampered = manifest;
        tampered.content = ContentIndex {
            entries: vec![ContentEntry {
                path: "scenes/main.mnsc".to_string(),
                sha256: moni_core::build::sha256_hex(b"other"),
                size: 5,
            }],
        };
        let broken = PlayerExport {
            manifest: tampered,
            ..export
        };
        let error = broken.verify_content().expect_err("tampered");
        assert!(error.to_string().contains("content_mismatch"), "{error}");
    }

    #[test]
    fn a_missing_manifest_is_a_clear_error() {
        let root = moni_core::scratch::scratch_dir(
            Path::new(env!("CARGO_MANIFEST_DIR")),
            "player-no-manifest",
        );
        let error = match PlayerExport::load(&root.join("game.exe")) {
            Ok(_) => panic!("a directory without build.json must not load"),
            Err(error) => error,
        };
        assert!(error.to_string().contains(MANIFEST_FILE), "{error}");
    }

    #[test]
    fn percentiles_of_sample_frames() {
        assert_eq!(percentile(&[], 0.5), 0.0);
        assert_eq!(percentile(&[1.0], 0.95), 1.0);
        let samples = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0];
        assert_eq!(percentile(&samples, 0.5), 6.0);
        assert_eq!(percentile(&samples, 0.95), 10.0);
    }
}
