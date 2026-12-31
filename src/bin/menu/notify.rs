//! "Waiting for you" notifications.
//!
//! macOS: the system's own notifications (UserNotifications). The first
//! time, macOS asks whether Flockbar may send them; the answer can be
//! changed later in System Settings › Notifications › Flockbar. Clicking a
//! notification jumps to that session.
//!
//! Windows: a standard Windows notification (toast), shown through Windows
//! PowerShell. When install.ps1 has registered Flockbar's notification
//! identity (in the registry, and on its Start menu shortcut) and its
//! `flockbar:` link type, the toast is shown as
//! "Flockbar" and clicking it opens a session link, which jumps to that
//! session (see src/session_link.rs). Without them, or if the link starts
//! another copy of Flockbar (say, this one was unzipped by hand), it's
//! shown under Windows PowerShell's name and clicking it does nothing.
//!
//! Linux: the desktop's own notifications, through the standard
//! `notify-send` command (package libnotify-bin on Debian and Ubuntu,
//! libnotify elsewhere). If it isn't installed, notifications are off and
//! the menu says so. Clicking one doesn't jump to the session yet.
//!
//! The same notifications also say when jumping to a session didn't work
//! (for example "Install wmctrl ..." on Linux), while the Notify setting is
//! ticked; with it off, that message shows at the top of the menu instead.

use super::AppEvent;
use flockbar::Session;
use std::sync::{Mutex, OnceLock};
use tao::event_loop::EventLoopProxy;

/// Where clicked notifications are reported (the app's event loop).
static PROXY: OnceLock<Mutex<EventLoopProxy<AppEvent>>> = OnceLock::new();

pub fn set_proxy(p: EventLoopProxy<AppEvent>) {
    let _ = PROXY.set(Mutex::new(p));
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn clicked(pid: u32) {
    if let Some(p) = PROXY.get() {
        if let Ok(p) = p.lock() {
            let _ = p.send_event(AppEvent::NotificationClicked(pid));
        }
    }
}

// ---------------------------------------------------------------- macOS

#[cfg(target_os = "macos")]
// UserNotifications is an Objective-C framework: defining its delegate
// class and calling into it through objc2 needs `unsafe` (main.rs denies it
// elsewhere). Each block has a SAFETY comment.
#[allow(unsafe_code)]
mod mac {
    use block2::{DynBlock, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, AllocAnyThread};
    use objc2_foundation::{NSBundle, NSError, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
        UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
        UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and this
        // class has no fields and doesn't implement Drop.
        #[unsafe(super(NSObject))]
        #[name = "FlockbarNotificationDelegate"]
        struct Delegate;

        // SAFETY: NSObjectProtocol adds no requirements of its own; the
        // class inherits NSObject's implementation of every method in it.
        unsafe impl NSObjectProtocol for Delegate {}

        // SAFETY: every method of this protocol is optional, and the two
        // below are declared with exactly the argument and return types
        // Apple's UNUserNotificationCenterDelegate gives them, so macOS
        // calls them correctly.
        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            /// A notification was clicked: report which session.
            // SAFETY: the selector and signature match Apple's
            // userNotificationCenter:didReceiveNotificationResponse:
            // withCompletionHandler: (the handler takes no arguments).
            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                response: &UNNotificationResponse,
                completion: &DynBlock<dyn Fn()>,
            ) {
                let id = response.notification().request().identifier().to_string();
                // Ids look like "session:22572:3" (pid, then a counter).
                let pid = id
                    .strip_prefix("session:")
                    .and_then(|rest| rest.split(':').next())
                    .and_then(|p| p.parse().ok());
                if let Some(pid) = pid {
                    super::clicked(pid);
                }
                completion.call(());
            }

            /// Show notifications as banners even while Flockbar is the
            /// active app.
            // SAFETY: the selector and signature match Apple's
            // userNotificationCenter:willPresentNotification:
            // withCompletionHandler: (the handler takes the options).
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                completion: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                completion.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound,));
            }
        }
    );

    impl Delegate {
        fn new() -> Retained<Self> {
            let this = Self::alloc().set_ivars(());
            // SAFETY: NSObject's init, for a class with no fields.
            unsafe { msg_send![super(this), init] }
        }
    }

    pub struct Notifier {
        center: Retained<UNUserNotificationCenter>,
        // macOS only keeps a weak reference to the delegate, so it's
        // held here for as long as notifications are on.
        _delegate: Retained<Delegate>,
    }

    impl Notifier {
        /// Set up notifications (and ask permission the first time).
        /// Returns None when not running as the Flockbar app (e.g. a
        /// development build outside the .app), where macOS doesn't
        /// allow notifications.
        pub fn start() -> Option<Self> {
            NSBundle::mainBundle().bundleIdentifier()?;
            let center = UNUserNotificationCenter::currentNotificationCenter();
            let delegate = Delegate::new();
            center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            // Note the answer in the log (Console.app, search "Flockbar")
            // so a refusal can be diagnosed; the app works either way.
            let answered = RcBlock::new(|granted: Bool, error: *mut NSError| {
                if !granted.as_bool() {
                    // SAFETY: macOS passes either null or a valid NSError.
                    let why = unsafe { error.as_ref() }
                        .map(|e| e.localizedDescription().to_string())
                        .unwrap_or_else(|| "not allowed in System Settings".into());
                    eprintln!("Flockbar: notifications are off ({why})");
                }
            });
            center.requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                &answered,
            );
            Some(Notifier {
                center,
                _delegate: delegate,
            })
        }

        pub fn send(&self, title: &str, body: &str, pid: u32) {
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str(title));
            content.setBody(&NSString::from_str(body));
            content.setSound(Some(&UNNotificationSound::defaultSound()));
            // The id carries the session, for when it's clicked, plus a
            // counter. Each one must be new: macOS quietly swaps in a
            // notification that reuses an id still in Notification Centre,
            // with no banner, so a second finished turn would go unseen.
            static SENT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = SENT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let id = NSString::from_str(&format!("session:{pid}:{n}"));
            let request =
                UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
            let done = RcBlock::new(|error: *mut NSError| {
                // SAFETY: macOS passes either null or a valid NSError.
                if let Some(e) = unsafe { error.as_ref() } {
                    eprintln!(
                        "Flockbar: couldn't show a notification ({})",
                        e.localizedDescription()
                    );
                }
            });
            self.center
                .addNotificationRequest_withCompletionHandler(&request, Some(&done));
        }
    }
}

// -------------------------------------------------------------- Windows

#[cfg(windows)]
mod win {
    use flockbar::session_link;

    /// A Windows toast, built and shown by Windows PowerShell. The text,
    /// identity and link go in through environment variables (never into
    /// the script), and the script is passed encoded, so nothing in a
    /// session name can change what runs.
    ///
    /// FB_APP is the identity to show it under: Flockbar's own when it's
    /// registered, otherwise (empty) Windows PowerShell's, which every
    /// Windows 10 and 11 PC has. FB_LAUNCH, when set, is the session link
    /// opened when the toast is clicked ("protocol" activation: Windows
    /// opens it like any link).
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
$xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02)
$lines = $xml.GetElementsByTagName('text')
$lines.Item(0).AppendChild($xml.CreateTextNode($env:FB_TITLE)) | Out-Null
$lines.Item(1).AppendChild($xml.CreateTextNode($env:FB_BODY)) | Out-Null
if ($env:FB_LAUNCH) {
    $xml.DocumentElement.SetAttribute('launch', $env:FB_LAUNCH)
    $xml.DocumentElement.SetAttribute('activationType', 'protocol')
}
$toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
$app = $env:FB_APP
if (-not $app) { $app = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe' }
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($app).Show($toast)
"#;

    /// How long PowerShell may take to show a toast. Starting it and
    /// loading Windows' notification library can take a few seconds on
    /// a busy or slow computer, so this is longer than notify-send's.
    const TOAST_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

    pub struct Notifier {
        /// Whether install.ps1 registered Flockbar's notification identity
        /// and link type, so toasts can be shown as Flockbar and clicked.
        clickable: bool,
    }

    impl Notifier {
        pub fn start() -> Option<Self> {
            // Both must be there: a toast under an identity Windows doesn't
            // know may not show at all, and a link nobody handles does
            // nothing. The link must also start this same copy (another
            // install's could be registered instead). They're checked
            // once, when notifications start. (install.ps1 also puts the
            // identity on the Start menu shortcut, the older documented
            // way; that isn't checked here, since the registry entry is
            // enough on current Windows and a missing shortcut shouldn't
            // turn clicking off.)
            let app_id = format!(
                r"HKCU\Software\Classes\AppUserModelId\{}",
                session_link::APP_ID
            );
            let command = format!(
                r"HKCU\Software\Classes\{}\shell\open\command",
                session_link::SCHEME
            );
            let this_copy = std::env::current_exe()
                .ok()
                .map(|p| p.to_string_lossy().into_owned());
            let registered = crate::login::reg_output(&["query", &command, "/ve"]);
            let opens_here = match (registered, this_copy) {
                (Some(out), Some(exe)) => session_link::reg_default_value(&out)
                    .is_some_and(|cmd| session_link::opens_this_copy(cmd, &exe)),
                _ => false,
            };
            let clickable = opens_here && crate::login::reg(&["query", &app_id]);
            Some(Notifier { clickable })
        }

        pub fn send(&self, title: &str, body: &str, pid: u32) {
            let mut cmd =
                std::process::Command::new(flockbar::procs::system_tool("powershell.exe"));
            cmd.args([
                "-NoProfile",
                "-NonInteractive",
                "-EncodedCommand",
                &flockbar::procs::encode_powershell(SCRIPT),
            ])
            .env("FB_TITLE", title)
            .env("FB_BODY", body);
            // (procs::run_command_for hides the console window.)
            if self.clickable {
                cmd.env("FB_APP", session_link::APP_ID);
                // A note that isn't about a session (id 0) gets no link,
                // so clicking it does nothing.
                if pid != 0 {
                    cmd.env("FB_LAUNCH", session_link::link(pid));
                } else {
                    cmd.env_remove("FB_LAUNCH");
                }
            } else {
                // Not inherited from anywhere by accident.
                cmd.env_remove("FB_APP").env_remove("FB_LAUNCH");
            }
            // On a short-lived thread, so the menu never waits for it, and
            // with a time limit: PowerShell normally shows the toast and
            // exits within a second or two, but a stuck one is stopped
            // rather than left running with every notification.
            std::thread::spawn(move || {
                let _ = flockbar::procs::run_command_for(cmd, TOAST_LIMIT);
            });
        }
    }
}

// ------------------------------------------------------- Linux and others

// Built on every system (only used off macOS and Windows), so a Mac or
// Windows build still checks it compiles.
#[cfg_attr(any(target_os = "macos", windows), allow(dead_code))]
mod other {
    /// How long `notify-send` may take. It normally hands the message to
    /// the desktop's notification service and exits at once; if that
    /// service is stuck, it's stopped after this long, so a waiting
    /// program (and the thread waiting for it) can't pile up with every
    /// notification.
    const NOTIFY_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

    pub struct Notifier;

    impl Notifier {
        /// Returns None if `notify-send` isn't installed in a system
        /// folder (PATH is never searched; see procs::find_tool).
        pub fn start() -> Option<Self> {
            flockbar::procs::find_tool("notify-send").map(|_| Notifier)
        }

        pub fn send(&self, title: &str, body: &str, _pid: u32) {
            let (title, body) = (title.to_string(), body.to_string());
            // Run it on a short-lived thread that waits for it to finish
            // (on Linux a finished program that nobody waits for lingers in
            // the process list, a "zombie"), for at most NOTIFY_LIMIT
            // (procs::run_for stops it after that). It's found by name in
            // the system folders, like every other tool. The text goes in
            // as separate arguments, never through a shell, and after "--"
            // so a session name starting with "-" can't be read as an
            // option.
            std::thread::spawn(move || {
                let _ = flockbar::procs::run_for(
                    "notify-send",
                    &[
                        "--app-name=Flockbar",
                        "--icon=flockbar",
                        "--",
                        &title,
                        &body,
                    ],
                    NOTIFY_LIMIT,
                );
            });
        }
    }
}

#[cfg(target_os = "macos")]
use mac as imp;
#[cfg(not(any(target_os = "macos", windows)))]
use other as imp;
#[cfg(windows)]
use win as imp;

/// Sends "waiting for you" notifications on this system.
pub struct Notifier(imp::Notifier);

impl Notifier {
    pub fn start() -> Option<Self> {
        imp::Notifier::start().map(Notifier)
    }

    /// "Add login page is waiting for you" / "Claude Code in Ghostty · ~/code/app".
    pub fn send(&self, s: &Session) {
        let (title, body) = flockbar::waiting::message(s);
        self.0.send(&title, &body, s.pid);
    }

    /// Any other message, e.g. why jumping to a session didn't work. It
    /// isn't tied to a session (id 0), so clicking it does nothing.
    pub fn send_note(&self, title: &str, body: &str) {
        self.0.send(title, body, 0);
    }
}
