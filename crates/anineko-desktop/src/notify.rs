//! Windows native Toast notification helper supporting AUMID icon, cover thumbnail,
//! `launch` deep-link payloads, and WinRT `Activated` callbacks.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

#[cfg(windows)]
const APP_USER_MODEL_ID: &str = "moe.anineko.Anineko";

/// In-app navigation intent produced when a user clicks an interactive Windows Toast notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToastNavEvent {
    OpenDetail(u64),
    PlayEpisode { subject_id: u64, episode_id: u64 },
    OpenCache,
    ShowApp,
}

/// Parameters for constructing and dispatching a rich Windows Toast notification.
#[derive(Debug, Clone, Copy)]
pub struct ToastRequest<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub launch_args: Option<&'a str>,
    pub image_path: Option<&'a Path>,
}

type WakeCallback = std::sync::Arc<dyn Fn() + Send + Sync>;

static TOAST_NAV_QUEUE: OnceLock<Mutex<VecDeque<ToastNavEvent>>> = OnceLock::new();
static TOAST_WAKE_CALLBACK: OnceLock<Mutex<Option<WakeCallback>>> = OnceLock::new();

/// Registers a wake callback invoked whenever a Toast `Activated` callback queues navigation.
pub(crate) fn set_toast_wake_callback(cb: WakeCallback) {
    let lock = TOAST_WAKE_CALLBACK.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = lock.lock() {
        *guard = Some(cb);
    }
}

/// Drains all queued Toast activation navigation events in FIFO order.
#[must_use]
pub fn drain_toast_nav_events() -> Vec<ToastNavEvent> {
    let Some(lock) = TOAST_NAV_QUEUE.get() else {
        return Vec::new();
    };
    let Ok(mut guard) = lock.lock() else {
        return Vec::new();
    };
    guard.drain(..).collect()
}

pub(crate) fn push_toast_nav_event(ev: ToastNavEvent) {
    let lock = TOAST_NAV_QUEUE.get_or_init(|| Mutex::new(VecDeque::new()));
    if let Ok(mut guard) = lock.lock() {
        guard.push_back(ev);
    }
    if let Some(wake_lock) = TOAST_WAKE_CALLBACK.get()
        && let Ok(guard) = wake_lock.lock()
        && let Some(cb) = guard.as_ref()
    {
        cb();
    }
}

/// Parses `launch` XML attribute payloads (e.g. `action=open_detail&subject_id=123`).
#[must_use]
pub fn parse_toast_launch_args(args: &str) -> ToastNavEvent {
    let mut action = "";
    let mut subject_id: Option<u64> = None;
    let mut episode_id: Option<u64> = None;
    for pair in args.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            match k.trim() {
                "action" => action = v.trim(),
                "subject_id" => subject_id = v.trim().parse::<u64>().ok(),
                "episode_id" => episode_id = v.trim().parse::<u64>().ok(),
                _ => {}
            }
        }
    }
    match action {
        "play" => match (subject_id, episode_id) {
            (Some(subject_id), Some(episode_id)) => ToastNavEvent::PlayEpisode {
                subject_id,
                episode_id,
            },
            (Some(subject_id), None) => ToastNavEvent::OpenDetail(subject_id),
            _ => ToastNavEvent::ShowApp,
        },
        "open_detail" => subject_id.map_or(ToastNavEvent::ShowApp, ToastNavEvent::OpenDetail),
        "open_cache" => ToastNavEvent::OpenCache,
        _ => ToastNavEvent::ShowApp,
    }
}

/// Builds Windows Toast XML with optional `launch` payload and `appLogoOverride` image.
#[must_use]
pub fn build_toast_xml(req: &ToastRequest<'_>) -> String {
    let launch_attr = req
        .launch_args
        .filter(|s| !s.trim().is_empty())
        .map(|args| format!(r#" launch="{}""#, xml_escape(args)))
        .unwrap_or_default();
    let image_elem = req
        .image_path
        .map(|p| {
            let normalized = p.to_string_lossy().replace('\\', "/");
            let url = if normalized.starts_with("file:///") {
                normalized
            } else {
                format!("file:///{normalized}")
            };
            format!(
                r#"<image placement="appLogoOverride" src="{}"/>"#,
                xml_escape(&url)
            )
        })
        .unwrap_or_default();
    format!(
        r#"<toast{launch_attr}><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text>{image_elem}</binding></visual></toast>"#,
        xml_escape(req.title),
        xml_escape(req.body)
    )
}

/// Escapes XML special characters so arbitrary anime/release titles cannot break Toast XML.
#[must_use]
pub(crate) fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(windows)]
fn ensure_aumid_registered() {
    use std::sync::Once;
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;

        let icon_file = anineko_core::AppPaths::resolve()
            .data_dir
            .join("app-icon.png");
        if let Some(parent) = icon_file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if !icon_file.exists() {
            let _ = std::fs::write(&icon_file, crate::APP_ICON_PNG);
        }

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok((key, _)) = hkcu.create_subkey(format!(
            r"Software\Classes\AppUserModelId\{APP_USER_MODEL_ID}"
        )) {
            let _ = key.set_value("DisplayName", &"Anineko");
            let icon_str = icon_file.to_string_lossy().into_owned();
            let _ = key.set_value("IconUri", &icon_str);
        }
    });
}

/// Sends a Windows native Toast notification with optional cover image & deep-link click payload.
pub fn send_toast_rich(req: &ToastRequest<'_>) {
    #[cfg(windows)]
    {
        use windows::Data::Xml::Dom::XmlDocument;
        use windows::Foundation::TypedEventHandler;
        use windows::UI::Notifications::{
            ToastActivatedEventArgs, ToastNotification, ToastNotificationManager,
        };
        use windows::core::{HSTRING, IInspectable, Interface};

        ensure_aumid_registered();
        let xml = build_toast_xml(req);
        let Ok(doc) = XmlDocument::new() else {
            return;
        };
        if doc.LoadXml(&HSTRING::from(xml)).is_err() {
            return;
        }
        let Ok(toast) = ToastNotification::CreateToastNotification(&doc) else {
            return;
        };
        let handler = TypedEventHandler::<ToastNotification, IInspectable>::new(|_, args| {
            let nav = args
                .as_ref()
                .and_then(|insp| insp.cast::<ToastActivatedEventArgs>().ok())
                .and_then(|activated| activated.Arguments().ok())
                .map(|raw| parse_toast_launch_args(&raw.to_string_lossy()))
                .unwrap_or(ToastNavEvent::ShowApp);
            push_toast_nav_event(nav);
            Ok(())
        });
        let _ = toast.Activated(&handler);
        if let Ok(notifier) =
            ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_USER_MODEL_ID))
        {
            let _ = notifier.Show(&toast);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = req;
    }
}

/// Sends a Windows native Toast notification, failing silently if WinRT Toast is unavailable.
#[allow(dead_code)]
pub(crate) fn send_toast(title: &str, body: &str) {
    send_toast_rich(&ToastRequest {
        title,
        body,
        launch_args: None,
        image_path: None,
    });
}

#[cfg(test)]
mod tests {
    use super::{
        ToastNavEvent, ToastRequest, build_toast_xml, parse_toast_launch_args, xml_escape,
    };
    use std::path::Path;

    #[test]
    fn xml_escape_escapes_entities_cleanly() {
        assert_eq!(
            xml_escape(r#"[LoliHouse] Fate & Night <1080p> "v2"'s"#),
            "[LoliHouse] Fate &amp; Night &lt;1080p&gt; &quot;v2&quot;&apos;s"
        );
    }

    #[test]
    fn builds_rich_toast_xml_and_parses_launch_payloads() {
        let req = ToastRequest {
            title: "新番更新",
            body: "葬送的芙莉莲 第 12 话",
            launch_args: Some("action=open_detail&subject_id=400602"),
            image_path: Some(Path::new(r"C:\Cache\cover\400602.jpg")),
        };
        let xml = build_toast_xml(&req);
        assert!(xml.contains(r#"launch="action=open_detail&amp;subject_id=400602""#));
        assert!(xml.contains(r#"placement="appLogoOverride""#));
        assert!(xml.contains(r#"src="file:///C:/Cache/cover/400602.jpg""#));

        assert_eq!(
            parse_toast_launch_args("action=open_detail&subject_id=400602"),
            ToastNavEvent::OpenDetail(400_602)
        );
        assert_eq!(
            parse_toast_launch_args("action=play&subject_id=400602&episode_id=7"),
            ToastNavEvent::PlayEpisode {
                subject_id: 400_602,
                episode_id: 7
            }
        );
        assert_eq!(
            parse_toast_launch_args("action=play&subject_id=400602"),
            ToastNavEvent::OpenDetail(400_602)
        );
        assert_eq!(
            parse_toast_launch_args("action=open_cache"),
            ToastNavEvent::OpenCache
        );
        assert_eq!(parse_toast_launch_args(""), ToastNavEvent::ShowApp);
    }
}
