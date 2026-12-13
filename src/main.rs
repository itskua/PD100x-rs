#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

mod device;
mod dsp;
mod protocol;
mod ui;

use gpui::{
    App, Bounds, KeyBinding, SharedString, TitlebarOptions, WindowBounds, WindowOptions, actions,
    prelude::*, px, size,
};
use gpui_platform::application;
use ui::Pd100xApp;

actions!(pd100x, [Quit]);

fn main() {
    application().run(|cx: &mut App| {
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([
            KeyBinding::new("ctrl-q", Quit, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() { cx.quit(); }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(980.0), px(732.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(880.0), px(640.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some(SharedString::from("PD100x-rs")),
                    ..Default::default()
                }),
                app_id: Some("com.pd100x.rs".into()),
                ..Default::default()
            },
            |_, cx| cx.new(Pd100xApp::new),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
