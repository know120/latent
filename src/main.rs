mod ai;
mod audio_linux;
mod model;
mod screen_linux;
mod secrets;
mod storage;
mod view;

use model::LatentState;
use rune::{App, AppHandle, AppSpec, Key, KeyEvent, Tx, Waker, WindowOptions};
use std::sync::OnceLock;

static APP_HANDLE: OnceLock<AppHandle<LatentState>> = OnceLock::new();

fn toggle_window(s: &mut LatentState, _tx: &mut Tx) {
    if let Some(h) = APP_HANDLE.get() {
        if s.window_visible {
            s.window_visible = false;
            h.hide();
        } else {
            s.window_visible = true;
            h.open();
        }
    }
}

fn setup(s: &mut LatentState, waker: Waker) {
    s.backend.set_waker(waker);
}

fn poll(s: &mut LatentState, _clock: f64, tx: &mut Tx) -> bool {
    s.drain_events(tx)
}

fn on_key(s: &mut LatentState, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if ev.key == Key::Escape {
        if s.open_menu.is_some() {
            s.open_menu = None;
            return true;
        }
        if s.settings_open {
            s.settings_open = false;
            return true;
        }
        if s.is_streaming() {
            s.stop_stream();
            return true;
        }
    }
    false
}

fn main() {
    let initial = LatentState::new();
    let always_on_top = initial.config.always_on_top;
    let recorder_for_exit = initial.backend.audio_recorder.clone();

    let spec = AppSpec::<LatentState> {
        min_size: Some((480.0, 460.0)),
        scenes: &[
            ("active", LatentState::apply_scene_active),
            ("settings", LatentState::apply_scene_settings),
        ],
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::without_init("Latent — Meeting Assistant", (1080.0, 720.0), view::view)
    };

    let mut win_opts = WindowOptions::default();
    win_opts.always_on_top = always_on_top;

    let app = App::new_with(spec, move || initial)
        .app_id("com.latent.app")
        .window_options(win_opts)
        .global_shortcut_named(
            "ctrl+shift+h",
            "toggle-latent",
            "Toggle Latent meeting assistant",
            toggle_window,
        )
        .on_close(|s: &mut LatentState, tx: &mut Tx| {
            s.backend.audio_recorder.kill_all_sync();
            s.save_sessions_quiet();
            tx.quit();
        });

    let _ = APP_HANDLE.set(app.handle());
    app.run();
    recorder_for_exit.kill_all_sync();
}
