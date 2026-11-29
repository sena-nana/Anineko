#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(feature = "visual-capture")]
mod visual_capture;

use anineko_app::AppState;
use nana_ui::runtime::{DocumentId, FrameworkError, RuntimeDocument, Stack, Text};
use nana_ui::{
    MaterialEffect, RuntimeProgram, RuntimeProgramContext, RuntimeProgramUpdate, ThemeAppearance,
    WindowDescriptor,
};
use nana_ui_platform::WindowId;

const APP_ICON_PNG: &[u8] =
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/app-icon.png"));

#[derive(Debug, Clone)]
enum Msg {
    Initialized,
}

struct AninekoShell {
    state: AppState,
    document: RuntimeDocument,
}

impl RuntimeProgram for AninekoShell {
    type Message = Msg;
    type Error = FrameworkError;

    fn initialize(
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<(Self, Vec<Msg>), Self::Error> {
        let state = AppState::default();
        let doc_id = DocumentId::new(1).expect("non-zero document id");
        let mut document = RuntimeDocument::new(doc_id);
        {
            let cx = document.context_mut();
            let root = cx.create_component(doc_id, Stack::fill_column(12.0))?;
            let headline = cx.create_detached_component(
                doc_id,
                Text::new(format!(
                    "Anineko — {} subjects loaded",
                    state.catalog.subjects.len()
                )),
            )?;
            cx.append_child(root, headline)?;
        }
        Ok((Self { state, document }, vec![Msg::Initialized]))
    }

    fn with_document<R>(
        &self,
        id: WindowId,
        f: impl FnOnce(&RuntimeDocument) -> R,
    ) -> Result<Option<R>, nana_ui::DocumentAccessError> {
        Ok((id == WindowId::PRIMARY).then(|| f(&self.document)))
    }

    fn with_document_mut<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&mut RuntimeDocument) -> R,
    ) -> Result<Option<R>, nana_ui::DocumentAccessError> {
        Ok((id == WindowId::PRIMARY).then(|| f(&mut self.document)))
    }

    fn update(
        &mut self,
        message: Self::Message,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        match message {
            Msg::Initialized => {
                let _ = self.state.route;
                RuntimeProgramUpdate::default()
            }
        }
    }

    fn theme_mode(&self) -> ThemeAppearance {
        ThemeAppearance::Dark
    }

    fn window_material_mode(&self) -> MaterialEffect {
        MaterialEffect::Mica
    }
}

fn main() -> Result<(), nana_ui::HostedRunError> {
    #[cfg(feature = "visual-capture")]
    if std::env::args().any(|arg| arg == "--visual-capture") {
        if let Err(err) = visual_capture::run() {
            eprintln!("Visual capture failed: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let settings = anineko_core::AppSettings::default();
    let window = WindowDescriptor::new("Anineko")
        .initial_size(settings.window_width, settings.window_height)
        .minimum_size(960.0, 640.0)
        .icon(
            nana_ui::window_icon_from_png(APP_ICON_PNG)
                .expect("built-in application icon is a valid PNG"),
        );

    nana_ui::run_runtime::<AninekoShell>(window)
}
