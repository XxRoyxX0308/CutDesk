//! Drives the real window contents with simulated mouse and keyboard, off screen.
//! Set CUTDESK_SHOTS to a folder to also save screenshots.

mod common;

use common::{folder, media, tools};
use cutdesk::app::CutDesk;
use cutdesk::lang::Lang;
use cutdesk::store::Store;
use eframe::egui::{Event, Role, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct Window {
    harness: Harness<'static, Option<CutDesk>>,
    dir: PathBuf,
}

impl Window {
    fn open(name: &str) -> Window {
        Window::open_in(folder(name), true)
    }

    fn open_in(dir: PathBuf, with_ffmpeg: bool) -> Window {
        let store_dir = dir.clone();
        let mut harness = Harness::builder().with_size([1180.0, 760.0]).wgpu().build_ui_state(
            move |ui, app: &mut Option<CutDesk>| match app {
                Some(app) => app.draw(ui),
                // Fonts take effect on the next frame, so draw nothing on the first one.
                None => {
                    let store = Store::new(store_dir.clone());
                    let tools = with_ffmpeg.then(tools);
                    *app = Some(CutDesk::new(ui.ctx(), tools, Some(store), false));
                }
            },
            None,
        );
        harness.run_steps(3);
        Window { harness, dir }
    }

    fn with_clips(name: &str, paths: &[&Path]) -> Window {
        let mut window = Window::open(name);
        window.import(paths);
        window
    }

    fn app(&mut self) -> &mut CutDesk {
        self.harness.state_mut().as_mut().unwrap()
    }

    fn import(&mut self, paths: &[&Path]) {
        let before = self.lengths().len();
        let paths = paths.iter().map(|p| p.to_path_buf()).collect();
        self.app().import(paths);
        self.wait_for("import", |w| w.lengths().len() > before);
    }

    fn wait_for(&mut self, what: &str, mut done: impl FnMut(&mut Window) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < Duration::from_secs(50), "waited too long: {what}");
            std::thread::sleep(Duration::from_millis(10));
            self.harness.step();
        }
        self.harness.run_steps(2);
    }

    /// Lets background work such as thumbnails finish.
    fn settle(&mut self) {
        self.harness.run_steps(2);
        self.wait_for("pictures", |w| w.app().is_idle());
    }

    fn lengths(&mut self) -> Vec<f64> {
        let round = |v: f64| (v * 100.0).round() / 100.0;
        self.app().project().clips.iter().map(|c| round(c.len())).collect()
    }

    fn position(&mut self) -> f64 {
        self.app().player().position()
    }

    fn key(&mut self, modifiers: Modifiers, key: Key) {
        self.harness.key_press_modifiers(modifiers, key);
        self.harness.run_steps(3);
    }

    fn click(&mut self, name: &str) {
        self.harness.get_by_label_contains(name).click();
        self.harness.run_steps(3);
    }

    fn button(&mut self, pos: Pos2, pressed: bool) {
        let modifiers = Modifiers::NONE;
        let button = PointerButton::Primary;
        self.harness.event(Event::PointerButton { pos, button, pressed, modifiers });
        self.harness.step();
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.hold(from, to);
        self.button(to, false);
        self.harness.run_steps(3);
    }

    fn hold(&mut self, from: Pos2, to: Pos2) {
        self.harness.event(Event::PointerMoved(from));
        self.harness.step();
        self.button(from, true);
        for i in 1..=8 {
            self.harness.event(Event::PointerMoved(from + (to - from) * (i as f32 / 8.0)));
            self.harness.step();
        }
    }

    fn click_at(&mut self, pos: Pos2) {
        self.harness.event(Event::PointerMoved(pos));
        self.harness.step();
        self.button(pos, true);
        self.button(pos, false);
        self.harness.run_steps(3);
    }

    /// The screen position of a time on the timeline, when everything is shown.
    fn at(&mut self, time: f64) -> Pos2 {
        let total = self.app().project().total() as f32;
        // The test window has a margin of 8 on each side.
        let zoom = ((1164.0 - 60.0) / total).min(120.0);
        pos2(28.0 + time as f32 * zoom, 690.0)
    }

    fn shot(&mut self, name: &str) {
        let Some(dir) = std::env::var_os("CUTDESK_SHOTS") else { return };
        self.settle();
        let image = self.harness.render().expect("render");
        image.save(Path::new(&dir).join(format!("{name}.png"))).unwrap();
    }
}

#[test]
fn first_screen_and_language() {
    let chinese = Lang::TraditionalChinese.text();
    let mut w = Window::open("welcome");
    w.harness.get_by_label_contains("Choose videos");
    w.shot("01-welcome-en");
    w.harness.get_by_role(Role::ComboBox).click();
    w.harness.run_steps(3);
    w.click(Lang::TraditionalChinese.name());
    w.harness.get_by_label_contains(chinese.choose_videos);
    w.shot("02-welcome-zh");
    // The choice is remembered.
    let mut again = Window::open_in(w.dir.clone(), true);
    again.harness.get_by_label_contains(chinese.choose_videos);
    again.app().set_language(Lang::English);
}

#[test]
fn cut_delete_undo_redo() {
    let m = media();
    let mut w = Window::with_clips("cut", &[&m.wide, &m.phone, &m.silent]);
    assert_eq!(w.lengths(), [6.0, 4.0, 3.0]);
    let at = w.at(2.0);
    w.click_at(at);
    assert!((w.position() - 2.0).abs() < 0.03, "{}", w.position());
    w.shot("03-editor-en");
    w.key(Modifiers::NONE, Key::S);
    assert_eq!(w.lengths(), [2.0, 4.0, 4.0, 3.0]);
    w.key(Modifiers::NONE, Key::Delete);
    assert_eq!(w.lengths(), [2.0, 4.0, 3.0]);
    w.key(Modifiers::COMMAND, Key::Z);
    w.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(w.lengths(), [6.0, 4.0, 3.0]);
    w.key(Modifiers::COMMAND, Key::Y);
    assert_eq!(w.lengths(), [2.0, 4.0, 4.0, 3.0]);

    // Reopening brings everything back.
    let mut again = Window::open_in(w.dir.clone(), true);
    assert_eq!(again.lengths(), [2.0, 4.0, 4.0, 3.0]);
}

#[test]
fn dragging_edges_and_clips() {
    let m = media();
    let mut w = Window::with_clips("drag", &[&m.wide, &m.phone, &m.silent]);
    // Pull the end of the first clip from 6 s to 4 s.
    let (from, to) = (w.at(5.97), w.at(3.97));
    w.hold(from, to);
    w.shot("04-trimming");
    w.button(to, false);
    w.harness.run_steps(3);
    assert!((w.lengths()[0] - 4.0).abs() < 0.05, "{:?}", w.lengths());
    // One undo step for the whole drag.
    w.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(w.lengths(), [6.0, 4.0, 3.0]);
    // Move the start of the second clip from 6 s to 7 s.
    let (from, to) = (w.at(6.03), w.at(7.03));
    w.drag(from, to);
    assert!((w.lengths()[1] - 3.0).abs() < 0.05, "{:?}", w.lengths());
    w.key(Modifiers::COMMAND, Key::Z);
    // Carry the first clip behind the second.
    let (from, to) = (w.at(3.0), w.at(9.5));
    w.hold(from, to);
    w.shot("05-reordering");
    w.button(to, false);
    w.harness.run_steps(3);
    assert_eq!(w.lengths(), [4.0, 6.0, 3.0]);
}

#[test]
fn volume_is_one_undo_step_and_mute_toggles() {
    let mut w = Window::with_clips("volume", &[&media().wide]);
    let at = w.at(1.0);
    w.click_at(at);
    let knob = w.harness.get_by_role(Role::Slider).rect().center();
    w.drag(knob, knob - vec2(25.0, 0.0));
    let volume = |w: &mut Window| w.app().project().clips[0].volume;
    let lowered = volume(&mut w);
    assert!(lowered > 0.2 && lowered < 0.8, "{lowered}");
    w.click("Mute this clip");
    assert_eq!(volume(&mut w), 0.0);
    w.shot("13-muted");
    w.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(volume(&mut w), lowered);
    w.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(volume(&mut w), 1.0);
}

#[test]
fn playing_and_pausing() {
    let m = media();
    let mut w = Window::with_clips("play", &[&m.phone, &m.wide]);
    let start = w.at(3.5);
    w.click_at(start);
    w.key(Modifiers::NONE, Key::Space);
    assert!(w.app().player().is_playing());
    // Plays across the cut at 4 s.
    w.wait_for("playback to pass the cut", |w| w.position() > 4.6);
    w.shot("06-playing");
    w.key(Modifiers::NONE, Key::Space);
    assert!(!w.app().player().is_playing());
    let stopped = w.position();
    w.harness.run_steps(5);
    assert_eq!(w.position(), stopped);
    // Playback ends by itself at the end.
    let end = w.at(9.6);
    w.click_at(end);
    w.key(Modifiers::NONE, Key::Space);
    w.wait_for("the end", |w| !w.app().player().is_playing());
    assert!((w.position() - 10.0).abs() < 0.05, "{}", w.position());
}

#[test]
fn exporting_from_the_window() {
    let m = media();
    let mut w = Window::with_clips("export", &[&m.wide, &m.phone]);
    let chinese = Lang::TraditionalChinese.text();
    w.app().set_language(Lang::TraditionalChinese);
    w.harness.run_steps(3);
    let at = w.at(8.0);
    w.click_at(at);
    w.shot("07-editor-zh");
    w.key(Modifiers::COMMAND, Key::E);
    w.harness.get_by_label_contains(chinese.export_title);
    w.shot("08-export-setup");
    w.click(chinese.cancel);
    // Refuses to overwrite a source video.
    let before = std::fs::metadata(&m.wide).unwrap().len();
    w.app().export_to(m.wide.clone(), (640, 360));
    w.harness.run_steps(2);
    w.harness.get_by_label_contains(chinese.cannot_replace_source);
    assert_eq!(std::fs::metadata(&m.wide).unwrap().len(), before);
    // The .mp4 ending is added when it was left out.
    let out = w.dir.join("result");
    w.app().export_to(out.clone(), (1920, 1080));
    w.harness.run_steps(2);
    w.wait_for("the export", |w| w.harness.query_by_label_contains(chinese.export_done).is_some());
    assert!(out.with_extension("mp4").is_file());
    w.shot("09-export-done");
}

#[test]
fn bad_and_missing_files() {
    let m = media();
    let mut w = Window::with_clips("bad", &[&m.not_a_video, &m.wide]);
    assert_eq!(w.lengths(), [6.0]);
    w.harness.get_by_label_contains("notes.txt");
    w.shot("10-not-a-video");

    // A video that disappears later is kept on the timeline and marked.
    let copy = w.dir.join("copy.mp4");
    std::fs::copy(&m.silent, &copy).unwrap();
    w.import(&[&copy]);
    std::fs::remove_file(&copy).unwrap();
    let mut again = Window::open_in(w.dir.clone(), true);
    assert_eq!(again.lengths(), [6.0, 3.0]);
    let at = again.at(7.5);
    again.click_at(at);
    again.key(Modifiers::COMMAND, Key::E);
    again.harness.get_by_label_contains("moved or deleted");
    again.shot("11-missing-file");
}

#[test]
fn without_ffmpeg() {
    let mut w = Window::open_in(folder("no-ffmpeg"), false);
    w.harness.get_by_label_contains("One more thing to install");
    w.shot("12-no-ffmpeg");
}
