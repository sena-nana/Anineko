//! Opt-in headless visual capture entry point (`--features visual-capture -- --visual-capture`).

use std::error::Error;
use std::path::PathBuf;

use nana_ui::runtime::{DocumentId, LayoutViewport, RuntimeDocument, Stack, Text};
use nana_ui::{NanaTextShaper, ThemeAppearance};
use nana_ui_devtools::offscreen::{OffscreenSnapshots, Size, write_png};

pub(crate) fn run() -> Result<(), Box<dyn Error>> {
    let out_dir = PathBuf::from("visual-captures");
    std::fs::create_dir_all(&out_dir)?;

    let doc_id = DocumentId::new(1).ok_or("invalid document id")?;
    let mut document = RuntimeDocument::new(doc_id);
    {
        let cx = document.context_mut();
        let root = cx.create_component(doc_id, Stack::fill_column(16.0))?;
        let title = cx.create_detached_component(doc_id, Text::new("Anineko M0 Foundation"))?;
        cx.append_child(root, title)?;
    }

    let mut shaper = NanaTextShaper::default();
    let mut snapshots = OffscreenSnapshots::new()?;
    let size = Size {
        width: 1280,
        height: 820,
    };
    let viewport = LayoutViewport::new(size.width as f32, size.height as f32);

    for (name, theme, clear) in [
        (
            "m0-light.png",
            ThemeAppearance::Light,
            [0.97, 0.97, 0.98, 1.0],
        ),
        (
            "m0-dark.png",
            ThemeAppearance::Dark,
            [0.09, 0.09, 0.11, 1.0],
        ),
    ] {
        document.context_mut().set_preset_theme(theme)?;
        document.flush(viewport, &mut shaper)?;
        let pixels = snapshots.paint_layers_scaled(
            &[(document.scene(), true)],
            size,
            1.0,
            clear,
            None,
            None,
        )?;
        write_png(&out_dir.join(name), size, &pixels)?;
    }

    Ok(())
}
