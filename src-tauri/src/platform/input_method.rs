//! Live words at the text cursor, through the Thoth Live Words input method.
//!
//! A palette input method (`input-method/`, bundled inside Thoth.app) runs
//! beside the keyboard layout without changing it. While a dictation runs,
//! Thoth selects it: macOS activates it for the frontmost app's text client, and
//! Thoth, over a socket ([`hub`]), has it show the provisional words as marked
//! text and replace them with the final text. Dictated text is never logged.

mod hub;
mod tis;

use crate::transcription::live::{Commit, LiveText};
use hub::Hub;
use parking_lot::Mutex;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tauri::AppHandle;

pub(crate) use hub::Hold;

const BUNDLE_ID: &str = "com.poodle64.inputmethod.ThothLive";
const BUNDLE_NAME: &str = "ThothLive.app";

/// How long the final text waits for the input method to confirm an insertion
/// before the paste route takes over.
const COMMIT_WAIT: Duration = Duration::from_millis(500);

/// How long the install waits for the main thread, which a consent dialog can hold.
const MAIN_THREAD_WAIT: Duration = Duration::from_secs(300);

static HUB: Mutex<Option<Arc<Hub>>> = Mutex::new(None);
static SYNC: Mutex<()> = Mutex::new(());
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

/// The consent dialog is asked once per launch: a refusal is not asked again
/// until the next one.
static ENABLE_ASKED: AtomicBool = AtomicBool::new(false);

// MARK: Bundle and install

/// The input method bundle that ships with this build.
fn bundled_app() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let packaged = exe
        .parent()?
        .parent()?
        .join("Library/Input Methods")
        .join(BUNDLE_NAME);
    if packaged.is_dir() {
        return Some(packaged);
    }
    #[cfg(debug_assertions)]
    {
        let built = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("input-method/build")
            .join(BUNDLE_NAME);
        if built.is_dir() {
            return Some(built);
        }
    }
    None
}

fn info_string(app: &Path, key: &str) -> Option<String> {
    plist::Value::from_file(app.join("Contents/Info.plist"))
        .ok()?
        .as_dictionary()?
        .get(key)?
        .as_string()
        .map(str::to_string)
}

/// Where the input method looks for Thoth's socket: the bundle declares it, so
/// the two sides cannot disagree.
fn socket_path(home: &Path, bundle: &Path) -> Option<PathBuf> {
    info_string(bundle, "ThothLiveSocket").map(|relative| home.join(relative))
}

/// The files that decide what the input method is: its program and its
/// Info.plist. A different version, certificate or build changes one of them.
const IDENTITY_FILES: [&str; 2] = ["Contents/MacOS/ThothLive", "Contents/Info.plist"];

fn same_bundle(a: &Path, b: &Path) -> bool {
    IDENTITY_FILES.iter().all(|file| {
        matches!(
            (std::fs::read(a.join(file)), std::fs::read(b.join(file))),
            (Ok(x), Ok(y)) if x == y
        )
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Installed {
    Unchanged,
    Fresh,
    Replaced,
}

/// Copy the bundled input method into `destination_dir` when it is absent or
/// differs from the installed one in program or Info.plist.
fn install_bundle(bundle: &Path, destination_dir: &Path) -> io::Result<Installed> {
    let destination = destination_dir.join(BUNDLE_NAME);
    if same_bundle(bundle, &destination) {
        return Ok(Installed::Unchanged);
    }
    std::fs::create_dir_all(destination_dir)?;
    let staging = destination_dir.join(format!(".{BUNDLE_NAME}.new"));
    let _ = std::fs::remove_dir_all(&staging);
    copy_dir(bundle, &staging)?;
    let existed = destination.exists();
    if existed {
        std::fs::remove_dir_all(&destination)?;
    }
    std::fs::rename(&staging, &destination)?;
    Ok(if existed {
        Installed::Replaced
    } else {
        Installed::Fresh
    })
}

fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn run_on_main(app: &AppHandle, f: impl FnOnce() + Send + 'static) {
    let posted = app.run_on_main_thread(move || objc2::rc::autoreleasepool(|_| f()));
    if let Err(e) = posted {
        tracing::warn!("Live words input method: main thread unavailable: {e}");
    }
}

fn terminate_running() {
    use objc2_app_kit::NSRunningApplication;
    use objc2_foundation::NSString;
    let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(
        &NSString::from_str(BUNDLE_ID),
    );
    for process in running.iter() {
        process.terminate();
    }
}

/// Register the installed input method with the system and enable it. Raises the
/// system's consent dialog the first time. On the main thread.
fn register_and_enable(installed: &Path, replaced: bool) {
    if replaced {
        terminate_running();
    }
    let status = tis::register(installed);
    let Some(source) = tis::InputSource::find(BUNDLE_ID) else {
        tracing::warn!(
            status,
            "Live words input method is not a registered input source"
        );
        return;
    };
    if source.is_enabled() {
        tracing::debug!(status, "Live words input method is enabled");
    } else if !ENABLE_ASKED.swap(true, Ordering::SeqCst) {
        let enabled = source.enable();
        tracing::info!(status, enabled, "Live words input method enable requested");
    }
}

/// Make the input method match the live words setting.
///
/// On: serve the socket and put the bundled input method in place, registered
/// and enabled. Off: stop serving. Blocks on the main thread, so never from the
/// recording path.
pub(crate) fn sync(on: bool) {
    let _serial = SYNC.lock();
    if !on {
        if let Some(hub) = HUB.lock().take() {
            hub.shutdown();
            tracing::info!("Live words input method socket closed");
        }
        return;
    }
    let (Some(bundle), Some(home), Some(app)) =
        (bundled_app(), dirs::home_dir(), crate::app_handle::get())
    else {
        tracing::debug!("Live words input method is not bundled with this build");
        return;
    };
    if HUB.lock().is_none() {
        let Some(path) = socket_path(&home, &bundle) else {
            tracing::warn!("Live words input method declares no socket");
            return;
        };
        match Hub::bind(&path) {
            Ok(hub) => *HUB.lock() = Some(Arc::new(hub)),
            Err(e) => {
                tracing::warn!("Live words socket could not be served: {e}");
                return;
            }
        }
    }
    let destination_dir = home.join("Library/Input Methods");
    let replaced = match install_bundle(&bundle, &destination_dir) {
        Ok(outcome) => {
            tracing::info!(?outcome, "Live words input method installed");
            outcome == Installed::Replaced
        }
        Err(e) => {
            tracing::warn!("Live words input method install failed: {e}");
            return;
        }
    };
    let installed = destination_dir.join(BUNDLE_NAME);
    let (done, finished) = std::sync::mpsc::channel();
    run_on_main(&app, move || {
        register_and_enable(&installed, replaced);
        let _ = done.send(());
    });
    if finished.recv_timeout(MAIN_THREAD_WAIT).is_err() {
        tracing::warn!("Live words input method setup did not finish");
    }
}

// MARK: Dictation

/// Selects and deselects the input method. Always on the main thread, never waited on.
pub(crate) trait SourceOps: Send + Sync {
    fn select(&self);
    fn deselect(&self);
}

struct MainThreadOps {
    app: AppHandle,
}

impl SourceOps for MainThreadOps {
    fn select(&self) {
        run_on_main(&self.app, || {
            let started = std::time::Instant::now();
            match tis::InputSource::find(BUNDLE_ID) {
                Some(source) if source.is_enabled() => {
                    let status = source.select();
                    tracing::info!(
                        status,
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "Live words input method selected"
                    );
                }
                Some(_) => tracing::debug!("Live words input method is not enabled"),
                None => tracing::debug!("Live words input method is not registered"),
            }
        });
    }

    fn deselect(&self) {
        run_on_main(&self.app, || {
            if let Some(source) = tis::InputSource::find(BUNDLE_ID) {
                let status = source.deselect();
                tracing::debug!(status, "Live words input method deselected");
            }
        });
    }
}

/// One dictation's claim on the input method. Dropping it clears whatever it
/// has marked and deselects the input method, unless a later dictation has
/// taken over.
pub(crate) struct Dictation {
    token: u64,
    hub: Arc<Hub>,
    ops: Arc<dyn SourceOps>,
}

/// A dictation for the recording about to start, when live words are served.
pub(crate) fn reserve(app: &AppHandle) -> Option<Dictation> {
    let hub = HUB.lock().clone()?;
    Some(Dictation::new(
        hub,
        Arc::new(MainThreadOps { app: app.clone() }),
    ))
}

/// Keep marked text out of the field while the paste route writes to it.
pub(crate) fn hold() -> Option<Hold> {
    HUB.lock().as_ref().map(|hub| hub.hold())
}

impl Dictation {
    fn new(hub: Arc<Hub>, ops: Arc<dyn SourceOps>) -> Self {
        Self {
            token: NEXT_TOKEN.fetch_add(1, Ordering::SeqCst),
            hub,
            ops,
        }
    }

    /// Take the input method over and ask for it to be selected. Returns at
    /// once: the recording has started and must not wait.
    pub(crate) fn begin(&self) {
        self.hub.begin(self.token);
        self.ops.select();
    }

    /// Where the live session sends its words.
    pub(crate) fn marker(&self) -> impl Fn(&LiveText) + Send + 'static {
        let (hub, token) = (self.hub.clone(), self.token);
        move |text| hub.mark(token, &format!("{}{}", text.settled, text.draft))
    }

    /// Insert `text` in place of the provisional words. Nothing is left marked.
    pub(crate) async fn commit(&self, text: &str) -> Commit {
        let started = std::time::Instant::now();
        let outcome = self.hub.commit(self.token, text, COMMIT_WAIT).await;
        tracing::info!(
            ?outcome,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "Live words commit"
        );
        outcome
    }
}

impl Drop for Dictation {
    fn drop(&mut self) {
        if self.hub.end(self.token) {
            self.ops.deselect();
        }
    }
}

/// The real path without an `AppHandle`, for the ignored real-path test: the
/// calling thread stands in for the main thread.
#[cfg(test)]
pub(crate) mod driver {
    use super::*;

    struct DirectOps;

    impl SourceOps for DirectOps {
        fn select(&self) {
            objc2::rc::autoreleasepool(|_| match tis::InputSource::find(BUNDLE_ID) {
                Some(source) => println!("select status {}", source.select()),
                None => println!("select: input method not registered"),
            });
        }
        fn deselect(&self) {
            objc2::rc::autoreleasepool(|_| {
                if let Some(source) = tis::InputSource::find(BUNDLE_ID) {
                    println!("deselect status {}", source.deselect());
                }
            });
        }
    }

    /// Install `bundle`, serve the socket, register and enable; the dictation
    /// selects and deselects on the calling thread.
    pub(crate) fn serve(bundle: &Path) -> Dictation {
        let home = dirs::home_dir().expect("home directory");
        let hub = Arc::new(
            Hub::bind(&socket_path(&home, bundle).expect("bundle declares a socket"))
                .expect("socket bound"),
        );
        let dir = home.join("Library/Input Methods");
        let outcome = install_bundle(bundle, &dir).expect("install");
        println!("install: {outcome:?}");
        let installed = dir.join(BUNDLE_NAME);
        objc2::rc::autoreleasepool(|_| {
            register_and_enable(&installed, outcome == Installed::Replaced)
        });
        Dictation::new(hub, Arc::new(DirectOps))
    }

    impl Dictation {
        /// The client bundle id the input method reports, read from any thread.
        pub(crate) fn client_probe(&self) -> impl Fn() -> Option<String> + Send + 'static {
            let hub = self.hub.clone();
            move || hub.active_client()
        }
    }

    /// (current keyboard layout id, whether the palette is selected, enabled).
    pub(crate) fn sources() -> (Option<String>, Option<bool>) {
        objc2::rc::autoreleasepool(|_| {
            (
                tis::current_keyboard_id(),
                tis::InputSource::find(BUNDLE_ID).map(|s| s.is_selected()),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bundle directory the way build-input-method.sh lays one out.
    fn bundle(root: &Path, version: &str) -> PathBuf {
        let app = root.join(BUNDLE_NAME);
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(app.join("Contents/MacOS/ThothLive"), version).unwrap();
        let mut info = plist::Dictionary::new();
        info.insert("CFBundleShortVersionString".into(), version.into());
        info.insert("ThothLiveSocket".into(), ".thoth/live-words.sock".into());
        plist::Value::Dictionary(info)
            .to_file_xml(app.join("Contents/Info.plist"))
            .unwrap();
        app
    }

    fn executable(dir: &Path) -> String {
        std::fs::read_to_string(dir.join(BUNDLE_NAME).join("Contents/MacOS/ThothLive")).unwrap()
    }

    #[test]
    fn install_copies_when_absent_replaces_when_different_and_leaves_the_same() {
        let shipped = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let dir = destination.path().join("Input Methods");

        let v1 = bundle(shipped.path(), "1");
        assert_eq!(install_bundle(&v1, &dir).unwrap(), Installed::Fresh);
        assert_eq!(executable(&dir), "1");
        assert_eq!(install_bundle(&v1, &dir).unwrap(), Installed::Unchanged);

        std::fs::remove_dir_all(&v1).unwrap();
        let v2 = bundle(shipped.path(), "2");
        assert_eq!(install_bundle(&v2, &dir).unwrap(), Installed::Replaced);
        assert_eq!(executable(&dir), "2");
        assert!(
            !dir.join(format!(".{BUNDLE_NAME}.new")).exists(),
            "no staging copy is left behind"
        );
    }

    #[test]
    fn the_same_version_signed_differently_is_replaced() {
        let shipped = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let dir = destination.path().join("Input Methods");
        let app = bundle(shipped.path(), "1");
        install_bundle(&app, &dir).unwrap();

        // A rebuild under another certificate changes the program, not the version.
        std::fs::write(app.join("Contents/MacOS/ThothLive"), "1, other signature").unwrap();
        assert_eq!(install_bundle(&app, &dir).unwrap(), Installed::Replaced);
        assert_eq!(executable(&dir), "1, other signature");

        // So does an Info.plist change with the same program.
        let mut info = plist::Dictionary::new();
        info.insert("CFBundleShortVersionString".into(), "1".into());
        info.insert("ThothLiveSocket".into(), ".thoth/other.sock".into());
        plist::Value::Dictionary(info)
            .to_file_xml(app.join("Contents/Info.plist"))
            .unwrap();
        assert_eq!(install_bundle(&app, &dir).unwrap(), Installed::Replaced);
        assert_eq!(install_bundle(&app, &dir).unwrap(), Installed::Unchanged);
    }

    #[test]
    fn the_socket_path_comes_from_the_bundle() {
        let shipped = tempfile::tempdir().unwrap();
        let app = bundle(shipped.path(), "1");
        assert_eq!(
            socket_path(Path::new("/home/x"), &app),
            Some(PathBuf::from("/home/x/.thoth/live-words.sock"))
        );
        assert_eq!(
            socket_path(Path::new("/home/x"), &shipped.path().join("none")),
            None
        );
    }

    #[derive(Default)]
    struct Recorded(Mutex<Vec<&'static str>>);

    impl SourceOps for Recorded {
        fn select(&self) {
            self.0.lock().push("select");
        }
        fn deselect(&self) {
            self.0.lock().push("deselect");
        }
    }

    fn served() -> (Arc<Hub>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        (
            Arc::new(Hub::bind(&dir.path().join("s.sock")).unwrap()),
            dir,
        )
    }

    #[test]
    fn a_dictation_selects_at_the_start_and_deselects_at_the_end() {
        let (hub, _dir) = served();
        let ops = Arc::new(Recorded::default());
        let dictation = Dictation::new(hub, ops.clone());
        assert!(ops.0.lock().is_empty(), "reserving selects nothing");
        dictation.begin();
        drop(dictation);
        assert_eq!(*ops.0.lock(), ["select", "deselect"]);
    }

    #[test]
    fn a_dictation_that_never_began_deselects_nothing() {
        let (hub, _dir) = served();
        let ops = Arc::new(Recorded::default());
        drop(Dictation::new(hub, ops.clone()));
        assert!(ops.0.lock().is_empty());
    }

    #[test]
    fn a_second_dictation_keeps_the_input_method_selected_when_the_first_ends() {
        let (hub, _dir) = served();
        let ops = Arc::new(Recorded::default());
        let first = Dictation::new(hub.clone(), ops.clone());
        let second = Dictation::new(hub, ops.clone());
        first.begin();
        second.begin();
        drop(first);
        assert_eq!(
            *ops.0.lock(),
            ["select", "select"],
            "the first's end deselects nothing"
        );
        drop(second);
        assert_eq!(*ops.0.lock(), ["select", "select", "deselect"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_first_dictation_commits_nothing_once_the_second_has_begun() {
        let (hub, _dir) = served();
        let ops = Arc::new(Recorded::default());
        let first = Dictation::new(hub.clone(), ops.clone());
        let second = Dictation::new(hub, ops);
        first.begin();
        second.begin();
        assert_eq!(first.commit("first final ").await, Commit::Refused);
    }
}
