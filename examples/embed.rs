//! Embedding the viewer in a host application.
//!
//! The host owns a [`Viewer`], forwards its messages, and puts the viewer’s
//! view wherever it likes — here, to the right of a side panel of its own.
//!
//! ```text
//! cargo run --example embed
//! ```

use iced::widget::{button, column, container, row, text};
use iced::{Element, Length, Subscription, Task};
use qs_viewer::viewer::{self, Viewer};

/// The host’s own messages, plus the viewer’s, wrapped.
#[derive(Debug, Clone)]
enum Msg {
    Viewer(viewer::Message),
    LoadEmbedded(&'static str, &'static [u8]),
}

struct Host {
    viewer: Viewer,
    notes: String,
}

static APPENDIX_A: &[u8] = include_bytes!("../samples/appendix_a.qsch");
static TRANSISTOR: &[u8] = include_bytes!("../samples/transistor.qsym");
static SHOWCASE: &[u8] = include_bytes!("../samples/showcase.qsch");

fn update(host: &mut Host, msg: Msg) -> Task<Msg> {
    match msg {
        // Everything the viewer does goes through its own `update`.
        Msg::Viewer(m) => host.viewer.update(m).map(Msg::Viewer),
        // Files can also come from anywhere else, as bytes.
        Msg::LoadEmbedded(name, bytes) => {
            host.notes = match host.viewer.load_bytes(name, bytes) {
                Ok(()) => format!("loaded {name}"),
                Err(e) => format!("could not load {name}: {e}"),
            };
            Task::none()
        }
    }
}

fn view(host: &Host) -> Element<'_, Msg> {
    let side = column![
        text("Host application").size(18),
        button("Voltage divider").on_press(Msg::LoadEmbedded("appendix_a.qsch", APPENDIX_A)),
        button("NPN symbol").on_press(Msg::LoadEmbedded("transistor.qsym", TRANSISTOR)),
        button("Showcase").on_press(Msg::LoadEmbedded("showcase.qsch", SHOWCASE)),
        text(host.notes.as_str()).size(13),
    ]
    .spacing(10)
    .padding(12)
    .width(200);

    // The complete viewer (toolbar, canvas, status bar) …
    let viewer_ui = host.viewer.view().map(Msg::Viewer);
    // … or, for a host with its own toolbar, only the drawing surface:
    // let viewer_ui = host.viewer.canvas().map(Msg::Viewer);

    row![
        container(side)
            .height(Length::Fill)
            .style(container::bordered_box),
        viewer_ui
    ]
    .into()
}

fn subscription(_: &Host) -> Subscription<Msg> {
    // File drops and keyboard shortcuts.
    Viewer::subscription().map(Msg::Viewer)
}

fn main() -> iced::Result {
    iced::application(
        || {
            let mut viewer = Viewer::new();
            let _ = viewer.load_bytes("appendix_a.qsch", APPENDIX_A);
            (
                Host {
                    viewer,
                    notes: String::new(),
                },
                Task::none(),
            )
        },
        update,
        view,
    )
    .title("Embedding qs-viewer")
    .subscription(subscription)
    .theme(|_: &Host| iced::Theme::Light)
    .window_size((1000.0, 680.0))
    .antialiasing(true)
    .run()
}
