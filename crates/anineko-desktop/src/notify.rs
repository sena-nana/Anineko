//! Best-effort Windows native Toast notification helper for RSS new-episode alerts.

#[cfg(windows)]
const APP_USER_MODEL_ID: &str = "moe.anineko.Anineko";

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

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok((key, _)) = hkcu.create_subkey(format!(
            r"Software\Classes\AppUserModelId\{APP_USER_MODEL_ID}"
        )) {
            let _ = key.set_value("DisplayName", &"Anineko");
        }
    });
}

/// Sends a Windows native Toast notification, failing silently if WinRT Toast is unavailable.
pub(crate) fn send_toast(title: &str, body: &str) {
    #[cfg(windows)]
    {
        use windows::Data::Xml::Dom::XmlDocument;
        use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
        use windows::core::HSTRING;

        ensure_aumid_registered();
        let xml = format!(
            r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual></toast>"#,
            xml_escape(title),
            xml_escape(body)
        );
        let Ok(doc) = XmlDocument::new() else {
            return;
        };
        if doc.LoadXml(&HSTRING::from(xml)).is_err() {
            return;
        }
        let Ok(toast) = ToastNotification::CreateToastNotification(&doc) else {
            return;
        };
        if let Ok(notifier) =
            ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_USER_MODEL_ID))
        {
            let _ = notifier.Show(&toast);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (title, body);
    }
}

#[cfg(test)]
mod tests {
    use super::xml_escape;

    #[test]
    fn xml_escape_escapes_entities_cleanly() {
        assert_eq!(
            xml_escape(r#"[LoliHouse] Fate & Night <1080p> "v2"'s"#),
            "[LoliHouse] Fate &amp; Night &lt;1080p&gt; &quot;v2&quot;&apos;s"
        );
    }
}
