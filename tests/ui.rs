//! Drives the real window contents with simulated mouse and keyboard, off screen.
//! Set QUICKCUT_SHOTS to a folder to also save screenshots.

mod common;

use common::{folder, media, tools};
use quickcut::app::{QuickCut, Place};
use quickcut::job::Failure;
use quickcut::lang::Lang;
use quickcut::model::{Backdrop, Clip, Project};
use quickcut::speech::Line;
use quickcut::store::Store;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Role, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, Queryable};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const SIZE: Vec2 = vec2(1320.0, 840.0);
/// The test window has an empty margin around its contents.
const MARGIN: f32 = 8.0;
const TIMELINE: f32 = SIZE.x - MARGIN * 2.0 - quickcut::inspector::WIDTH;

struct Window {
    harness: Harness<'static, Option<QuickCut>>,
    dir: PathBuf,
    /// Timeline points per second, fixed at the last import.
    zoom: f32,
}

impl Window {
    fn open(name: &str) -> Window {
        Window::open_in(folder(name), true)
    }

    fn open_in(dir: PathBuf, with_ffmpeg: bool) -> Window {
        let store_dir = dir.clone();
        let mut harness = Harness::builder().with_size(SIZE).wgpu().build_ui_state(
            move |ui, app: &mut Option<QuickCut>| match app {
                Some(app) => app.draw(ui),
                // Fonts take effect on the next frame, so draw nothing on the first one.
                None => {
                    let store = Store::new(store_dir.clone());
                    let tools = with_ffmpeg.then(tools);
                    *app = Some(QuickCut::new(ui.ctx(), tools, Some(store), false));
                }
            },
            None,
        );
        harness.run_steps(3);
        let mut window = Window { harness, dir, zoom: 1.0 };
        window.measure();
        window
    }

    fn with_clips(name: &str, paths: &[&Path]) -> Window {
        let mut window = Window::open(name);
        window.import(paths, Place::Main);
        window
    }

    fn measure(&mut self) {
        let total = self.project().total().max(1.0) as f32;
        self.zoom = ((TIMELINE - 60.0) / total).min(120.0);
    }

    fn app(&mut self) -> &mut QuickCut {
        self.harness.state_mut().as_mut().unwrap()
    }

    fn project(&mut self) -> &Project {
        self.app().project()
    }

    fn import(&mut self, paths: &[&Path], place: Place) {
        let before = self.project().clips().count();
        let paths = paths.iter().map(|p| p.to_path_buf()).collect();
        self.app().import(paths, place);
        self.wait_for("import", |w| w.project().clips().count() > before);
        if place == Place::Main {
            self.measure();
        }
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

    /// Lengths of the clips on the main lane.
    fn lengths(&mut self) -> Vec<f64> {
        let round = |v: f64| (v * 100.0).round() / 100.0;
        self.project().main.iter().map(|c| round(c.len())).collect()
    }

    fn selected(&mut self) -> Clip {
        let id = self.app().selected().expect("something is selected");
        self.project().get(id).unwrap().clone()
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

    /// Clicks into a number, types a new one and confirms it.
    fn type_number(&mut self, name: &str, number: &str) {
        // Behind an open window, the panel at the right can have a number with the same name.
        let fields = self.harness.get_all_by_role_and_label(Role::SpinButton, name);
        let fields = fields.map(|field| field.rect().center());
        let field = fields.min_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        self.click_at(field);
        self.harness.event(Event::Text(number.to_owned()));
        self.harness.step();
        self.key(Modifiers::NONE, Key::Enter);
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

    /// Middle of a lane on screen: 0 is the main lane, 1 the first one above it, -1 the first
    /// sound lane. One more than there are is the empty lane at that side.
    fn lane_y(&mut self, lane: i32) -> f32 {
        let sounds = self.project().sound.len() as f32;
        // From the bottom: scroll bar, empty sound lane, sound lanes, main lane.
        let main_bottom = SIZE.y - MARGIN - 15.0 - 33.0 - sounds * 43.0 - 5.0;
        match lane {
            0 => main_bottom - 40.0,
            1.. => main_bottom - 80.0 - 5.0 - 19.0 - (lane - 1) as f32 * 43.0,
            _ => main_bottom + 5.0 + 19.0 + (-lane - 1) as f32 * 43.0,
        }
    }

    /// The screen position of a time on a lane.
    fn on(&mut self, lane: i32, time: f64) -> Pos2 {
        pos2(MARGIN + 20.0 + time as f32 * self.zoom, self.lane_y(lane))
    }

    fn at(&mut self, time: f64) -> Pos2 {
        self.on(0, time)
    }

    /// A point in the picture, from 0 to 1 in both directions.
    fn in_picture(&mut self, x: f32, y: f32) -> Pos2 {
        let frame = self.app().frame();
        frame.min + vec2(x, y) * frame.size()
    }

    fn shot(&mut self, name: &str) {
        let Some(dir) = std::env::var_os("QUICKCUT_SHOTS") else { return };
        self.settle();
        let image = self.harness.render().expect("render");
        image.save(Path::new(&dir).join(format!("{name}.png"))).unwrap();
    }
}

fn close(a: f32, b: f32, slack: f32) {
    assert!((a - b).abs() < slack, "{a} is not {b}");
}

#[test]
fn first_screen_and_language() {
    let chinese = Lang::TraditionalChinese.text();
    let mut w = Window::open("welcome");
    w.harness.get_by_label_contains("Choose videos");
    w.harness.get_by_role(Role::ComboBox).click();
    w.harness.run_steps(3);
    w.click(Lang::TraditionalChinese.name());
    w.harness.get_by_label_contains(chinese.choose_videos);
    w.shot("01-welcome");
    // The choice is remembered.
    let again = Window::open_in(w.dir.clone(), true);
    again.harness.get_by_label_contains(chinese.choose_videos);
}

#[test]
fn cut_copy_delete_undo_redo() {
    let m = media();
    let mut w = Window::with_clips("cut", &[&m.wide, &m.phone, &m.silent]);
    assert_eq!(w.lengths(), [6.0, 4.0, 3.0]);
    let at = w.at(2.0);
    w.click_at(at);
    assert!((w.position() - 2.0).abs() < 0.03, "{}", w.position());
    w.key(Modifiers::NONE, Key::S);
    assert_eq!(w.lengths(), [2.0, 4.0, 4.0, 3.0]);
    w.key(Modifiers::NONE, Key::Delete);
    assert_eq!(w.lengths(), [2.0, 4.0, 3.0]);
    w.key(Modifiers::COMMAND, Key::Z);
    w.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(w.lengths(), [6.0, 4.0, 3.0]);
    w.key(Modifiers::COMMAND, Key::Y);
    assert_eq!(w.lengths(), [2.0, 4.0, 4.0, 3.0]);
    let at = w.at(1.0);
    w.click_at(at);
    w.key(Modifiers::COMMAND, Key::D);
    assert_eq!(w.lengths(), [2.0, 2.0, 4.0, 4.0, 3.0]);

    // Reopening brings everything back.
    let mut again = Window::open_in(w.dir.clone(), true);
    assert_eq!(again.lengths(), [2.0, 2.0, 4.0, 4.0, 3.0]);
}

#[test]
fn dragging_edges_and_clips() {
    let m = media();
    let mut w = Window::with_clips("drag", &[&m.wide, &m.phone, &m.silent]);
    // Pull the end of the first clip from 6 s to 4 s, too far at first.
    let (from, far, to) = (w.at(5.97), w.at(2.0), w.at(3.97));
    w.hold(from, far);
    w.harness.event(Event::PointerMoved(to));
    w.harness.step();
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
    w.drag(from, to);
    assert_eq!(w.lengths(), [4.0, 6.0, 3.0]);
}

#[test]
fn putting_a_clip_on_top_and_sharing_the_frame() {
    let m = media();
    let mut w = Window::with_clips("on-top", &[&m.wide, &m.silent]);
    // Carry the second clip up to the empty lane, over the first one.
    let (from, to) = (w.at(7.5), w.on(1, 2.5));
    w.hold(from, to);
    w.shot("02-carrying-up");
    w.button(to, false);
    w.harness.run_steps(3);
    assert_eq!(w.lengths(), [6.0]);
    let clip = w.selected();
    assert!((clip.at - 1.0).abs() < 0.1, "{}", clip.at);
    assert!(clip.look.scale < 0.5);

    let at = w.on(1, 2.0);
    w.click_at(at);
    w.shot("03-picture-in-picture");
    w.click("Side by side");
    assert_eq!((w.project().main[0].look.x, w.selected().look.x), (-0.25, 0.25));
    w.shot("04-side-by-side");
    w.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(w.project().main[0].look.x, 0.0);
    // Back down again.
    let (from, to) = (w.on(1, 2.0), w.at(5.5));
    w.drag(from, to);
    assert_eq!(w.lengths(), [6.0, 3.0]);
    assert!(w.project().over.is_empty());
}

#[test]
fn moving_resizing_and_turning_in_the_picture() {
    let m = media();
    let mut w = Window::with_clips("stage", &[&m.wide]);
    w.import(&[&m.silent], Place::OnTop);
    let before = w.selected().look;
    // It starts in the lower right corner. Pull it to the left.
    let (from, to) = (w.in_picture(0.8, 0.8), w.in_picture(0.4, 0.6));
    w.drag(from, to);
    let look = w.selected().look;
    close(look.x, before.x - 0.4, 0.01);
    close(look.y, before.y - 0.2, 0.02);
    // Near the middle it snaps exactly to the middle.
    let center = w.in_picture(0.5 + look.x, 0.5 + look.y);
    let to = w.in_picture(0.505, 0.495);
    w.drag(center, to);
    assert_eq!((w.selected().look.x, w.selected().look.y), (0.0, 0.0));
    // Pull a corner away from the middle to twice the distance.
    let half = before.scale / 2.0;
    let (from, to) = (w.in_picture(0.5 + half, 0.5 + half), w.in_picture(0.5 + half * 2.0, 0.5 + half * 2.0));
    w.drag(from, to);
    close(w.selected().look.scale, before.scale * 2.0, 0.02);
    // Take the round handle above it a quarter of the way around.
    let center = w.in_picture(0.5, 0.5);
    let frame = w.app().frame();
    let reach = frame.height() * before.scale + 28.0;
    w.drag(center - vec2(0.0, reach), center + vec2(reach, 4.0));
    assert_eq!(w.selected().look.rotation, 90.0);
    w.shot("05-turned");
    // Four drags, four undo steps.
    for _ in 0..4 {
        w.key(Modifiers::COMMAND, Key::Z);
    }
    assert_eq!(w.project().over[0][0].look, before);
    // A click next to it picks the main clip, a click beside the picture picks nothing.
    let at = w.in_picture(0.1, 0.1);
    w.click_at(at);
    let main = w.project().main[0].id;
    assert_eq!(w.app().selected(), Some(main));
}

#[test]
fn settings_panel() {
    let m = media();
    let mut w = Window::with_clips("panel", &[&m.wide, &m.phone]);
    let at = w.at(8.0);
    w.click_at(at);
    // The phone video leaves room at the sides.
    w.click("Movie settings");
    assert_eq!(w.app().selected(), None);
    w.click("Blurred copy");
    assert_eq!(w.project().backdrop, Backdrop::Blur);
    w.shot("06-movie-settings");
    let at = w.at(8.0);
    w.click_at(at);
    w.click("Color");
    w.click("Vivid");
    assert!(w.selected().look.saturation > 0.0);
    w.shot("07-color");
    w.click("Speed & sound");
    w.click("2x");
    assert_eq!(w.lengths(), [6.0, 2.0]);
    let slider = w.harness.get_by_role_and_label(Role::Slider, "Blend in").rect();
    w.click_at(slider.center());
    assert!(w.selected().blend > 0.5, "{}", w.selected().blend);
    // A slider drag is one undo step.
    let knob = w.harness.get_by_role_and_label(Role::Slider, "Volume").rect().center();
    w.drag(knob, knob - vec2(30.0, 0.0));
    let volume = w.selected().volume;
    assert!(volume > 0.1 && volume < 0.9, "{volume}");
    w.shot("08-speed-and-sound");
    w.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(w.selected().volume, 1.0);
    w.click("Place");
    w.click("Upper left quarter");
    close(w.selected().look.x, -0.25, 1e-4);
    w.click("Speed & sound");
    w.click("Separate the sound");
    assert_eq!((w.selected().volume, w.project().sound.len()), (0.0, 1));
}

#[test]
fn numbers_can_be_typed() {
    let m = media();
    let mut w = Window::with_clips("numbers", &[&m.wide]);
    w.import(&[&m.silent], Place::OnTop);
    let before = w.selected().look;
    w.type_number("Size", "55");
    close(w.selected().look.scale, 0.55, 1e-4);
    w.type_number("Angle", "-12.5");
    close(w.selected().look.rotation, -12.5, 1e-4);
    // Units and the wide digits of a Chinese keyboard are fine as well.
    w.type_number("Left / right", "10 %");
    close(w.selected().look.x, 0.1, 1e-4);
    w.type_number("Opacity", "\u{FF18}\u{FF10}");
    close(w.selected().look.opacity, 0.8, 1e-4);
    // Too much becomes the most that is possible, and nonsense changes nothing.
    w.type_number("Opacity", "250");
    close(w.selected().look.opacity, 1.0, 1e-4);
    w.type_number("Size", "abc");
    close(w.selected().look.scale, 0.55, 1e-4);
    w.shot("14-numbers");
    // Every number is one undo step. Typing digits did not trigger any shortcut.
    for _ in 0..5 {
        w.key(Modifiers::COMMAND, Key::Z);
    }
    assert_eq!(w.selected().look, before);

    w.click("Speed & sound");
    w.type_number("Speed", "1.25");
    assert_eq!(w.selected().speed, 1.25);
    w.type_number("Length", "1.5");
    assert!((w.selected().len() - 1.5).abs() < 1e-6, "{}", w.selected().len());
    w.type_number("Starts at", "2.75");
    assert_eq!(w.selected().at, 2.75);
}

#[test]
fn subtitles_in_the_window() {
    let m = media();
    let mut w = Window::with_clips("subtitles", &[&m.wide, &m.phone]);
    let at = w.at(1.0);
    w.click_at(at);
    w.click("Subtitles");
    w.harness.get_by_label_contains("Make subtitles");
    w.shot("15-subtitle-setup");
    w.click("Cancel");
    let speaker = w.selected().id;
    let line = |start: f64, end: f64, text: &str| Line { start, end, text: text.to_owned() };
    let lines = [
        line(0.5, 2.0, "Welcome back to the channel."),
        line(2.2, 4.0, "Today we are going to cook"),
        line(4.4, 5.8, "\u{5927}\u{5BB6}\u{597D}\u{FF0C}\u{4ECA}\u{5929}\u{526A}\u{5F71}\u{7247}"),
    ];
    w.app().finish_subtitles(speaker, Ok(lines.to_vec()));
    w.harness.run_steps(3);
    w.harness.get_by_label_contains("3 subtitles added");
    assert_eq!(w.project().over[0].len(), 3);
    assert_eq!(w.selected().text().unwrap().text, "Welcome back to the channel.");
    w.shot("16-subtitles");
    // Changing the style of one changes all of them, but not the words.
    w.click("Box");
    w.type_number("Size", "70");
    let looks: Vec<f32> = w.project().over[0].iter().map(|c| c.look.scale).collect();
    assert_eq!(looks, [0.7, 0.7, 0.7]);
    assert_eq!(w.project().over[0][1].text().unwrap().text, "Today we are going to cook");
    // Correct a word in the list without leaving it.
    let field = By::new().role(Role::TextInput).value("Today we are going to cook");
    let field = w.harness.get(field).rect();
    w.click_at(field.right_center() - vec2(4.0, 0.0));
    w.harness.event(Event::Text("!".to_owned()));
    w.harness.run_steps(2);
    assert_eq!(w.project().over[0][1].text().unwrap().text, "Today we are going to cook!");
    // The subtitles go with the clip.
    let at = w.at(1.0);
    w.click_at(at);
    w.key(Modifiers::NONE, Key::Delete);
    assert!(w.project().over.is_empty());

    let left = w.project().main[0].id;
    w.app().finish_subtitles(left, Err(Failure::NoSpeech));
    w.harness.run_steps(2);
    w.harness.get_by_label_contains("Nobody seems to speak");
}

#[test]
fn writing_text() {
    let m = media();
    let mut w = Window::with_clips("text", &[&m.wide]);
    let at = w.at(1.0);
    w.click_at(at);
    w.key(Modifiers::NONE, Key::T);
    // The example text is selected, so typing replaces it. Letters are not shortcuts now.
    w.harness.event(Event::Text("Sunday best".to_owned()));
    w.harness.run_steps(3);
    w.key(Modifiers::NONE, Key::S);
    let text = |w: &mut Window| w.project().over[0][0].text().unwrap().text.clone();
    assert_eq!(text(&mut w), "Sunday best");
    assert_eq!(w.lengths(), [6.0]);
    w.shot("09-text");
    w.click("Box");
    // Leaving the text box and coming back to the timeline works as usual.
    let at = w.on(1, 2.0);
    w.click_at(at);
    w.key(Modifiers::NONE, Key::S);
    assert_eq!(w.project().over[0].len(), 2);
}

#[test]
fn many_things_at_once() {
    let m = media();
    let mut w = Window::with_clips("many", &[&m.wide, &m.phone]);
    w.app().set_language(Lang::TraditionalChinese);
    w.import(&[&m.song], Place::Main);
    assert_eq!(w.project().sound.len(), 1);
    assert_eq!(w.lengths(), [6.0, 4.0]);
    let at = w.at(1.0);
    w.click_at(at);
    w.import(&[&m.photo], Place::OnTop);
    w.import(&[&m.logo], Place::OnTop);
    assert_eq!(w.project().over.len(), 2);
    w.key(Modifiers::NONE, Key::T);
    w.harness.event(Event::Text("Hello \u{4F60}\u{597D}".to_owned()));
    w.harness.run_steps(3);
    let at = w.on(-1, 5.0);
    w.click_at(at);
    assert!(w.selected().is_sound());
    let at = w.at(2.0);
    w.click_at(at);
    w.shot("10-many");
    // Everything plays, and the movie ends with the picture.
    w.key(Modifiers::NONE, Key::Space);
    w.wait_for("playback", |w| w.position() > 3.0);
    w.key(Modifiers::NONE, Key::Space);
    assert!(!w.app().player().is_playing());
    assert!((w.project().total() - 10.0).abs() < 0.05);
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
    let chinese = Lang::TraditionalChinese.text();
    let mut w = Window::with_clips("export", &[&m.wide, &m.phone]);
    w.app().set_language(Lang::TraditionalChinese);
    w.harness.run_steps(3);
    w.key(Modifiers::COMMAND, Key::E);
    w.harness.get_by_label_contains(chinese.export_title);
    w.shot("11-export-setup");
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
}

#[test]
fn bad_and_missing_files() {
    let m = media();
    let mut w = Window::with_clips("bad", &[&m.not_a_video, &m.wide]);
    assert_eq!(w.lengths(), [6.0]);
    w.harness.get_by_label_contains("notes.txt");

    // A video that disappears later is kept on the timeline and marked.
    let copy = w.dir.join("copy.mp4");
    std::fs::copy(&m.silent, &copy).unwrap();
    w.import(&[&copy], Place::Main);
    std::fs::remove_file(&copy).unwrap();
    let mut again = Window::open_in(w.dir.clone(), true);
    assert_eq!(again.lengths(), [6.0, 3.0]);
    let at = again.at(7.5);
    again.click_at(at);
    again.key(Modifiers::COMMAND, Key::E);
    again.harness.get_by_label_contains("moved or deleted");
    again.shot("12-missing-file");
}

#[test]
fn without_ffmpeg() {
    let w = Window::open_in(folder("no-ffmpeg"), false);
    w.harness.get_by_label_contains("One more thing to install");
}

/// Runs until something in the background is done.
#[track_caller]
fn wait_until(w: &mut Window, is_done: impl Fn(&Project) -> bool) {
    let start = Instant::now();
    while !is_done(w.project()) {
        w.harness.step();
        if start.elapsed() > Duration::from_secs(20) {
            w.shot("99-stuck");
            panic!("nothing happens");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    w.harness.run_steps(3);
}

fn voice_files(w: &Window) -> usize {
    std::fs::read_dir(w.dir.join("voices")).map_or(0, Iterator::count)
}

/// Uses the English voice that comes with Windows, so nothing is downloaded.
#[test]
fn text_to_speech() {
    if !quickcut::voice::windows_voices().iter().any(|offer| offer.language.starts_with("en")) {
        return;
    }
    let m = media();
    let mut w = Window::with_clips("voice", &[&m.wide]);
    let at = w.at(1.5);
    w.click_at(at);
    let at = w.position();
    w.click("Voice");
    w.shot("17-voice");
    w.harness.event(Event::Text("Welcome to my kitchen.".to_owned()));
    w.harness.run_steps(2);
    // Listening makes a sound, but does not add it yet.
    w.click("Listen");
    let start = Instant::now();
    while w.harness.query_by_label_contains("Listen").is_none() {
        assert!(start.elapsed() < Duration::from_secs(20), "it never gets ready");
        w.harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(w.project().sound.is_empty());
    assert_eq!(voice_files(&w), 1);
    w.click("Add to the movie");
    wait_until(&mut w, |p| !p.sound.is_empty());
    let clip = w.selected();
    assert_eq!(clip.voice.as_ref().unwrap().text, "Welcome to my kitchen.");
    assert_eq!(clip.at, at);
    assert!((0.8..3.0).contains(&clip.len()), "{}", clip.len());
    w.shot("18-voice-added");

    // Other words, twice as fast, in the same place.
    w.click("Change words or voice");
    w.harness.event(Event::Text(" Come in and sit down!".to_owned()));
    w.type_number("Speed", "2");
    w.click("Replace");
    let old = clip.media().unwrap().path.clone();
    wait_until(&mut w, |p| p.sound[0][0].media().unwrap().path != old);
    let voice = w.selected().voice.unwrap();
    assert_eq!(voice.text, "Welcome to my kitchen. Come in and sit down!");
    assert_eq!((voice.speed, w.selected().at), (2.0, at));
    w.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(w.selected(), clip);

    // What was typed is not lost by a click beside the window.
    w.click("Voice");
    w.harness.event(Event::Text("Hello".to_owned()));
    w.harness.run_steps(2);
    w.click_at(pos2(20.0, 300.0));
    w.harness.get_by_label_contains("Add to the movie");
    w.click("Cancel");
    assert!(w.harness.query_by_label_contains("Add to the movie").is_none());

    // The next time, the voice is still there, and the ones that are not used are gone.
    assert_eq!(voice_files(&w), 3);
    let dir = w.dir.clone();
    drop(w);
    let mut w = Window::open_in(dir, true);
    assert_eq!(voice_files(&w), 1);
    assert_eq!(w.project().sound[0][0].media().unwrap().path, old);
    assert!(old.is_file());
}

#[test]
fn subtitles_are_read_aloud() {
    if !quickcut::voice::windows_voices().iter().any(|offer| offer.language.starts_with("en")) {
        return;
    }
    let m = media();
    let mut w = Window::with_clips("read-aloud", &[&m.wide]);
    let speaker = w.project().main[0].id;
    let line = |start: f64, end: f64, text: &str| Line { start, end, text: text.to_owned() };
    let lines =
        [line(0.5, 2.0, "Welcome back."), line(2.5, 3.5, "Cook with me."), line(4.0, 5.0, "Enjoy!")];
    w.app().finish_subtitles(speaker, Ok(lines.to_vec()));
    w.harness.run_steps(3);
    w.click("Read aloud");
    w.harness.get_by_label_contains("Read all 3 subtitles");
    w.shot("19-read-aloud");
    w.click("Add to the movie");
    wait_until(&mut w, |p| !p.sound.is_empty());
    let found: Vec<(f64, String)> = w.project().sound[0]
        .iter()
        .map(|c| (c.at, c.voice.as_ref().unwrap().text.clone()))
        .collect();
    let expected = [(0.5, "Welcome back."), (2.5, "Cook with me."), (4.0, "Enjoy!")];
    assert_eq!(found, expected.map(|(at, text)| (at, text.to_owned())));
    w.shot("20-read-aloud-done");
}

#[test]
fn text_to_speech_in_chinese() {
    let m = media();
    let mut w = Window::with_clips("voice-chinese", &[&m.wide]);
    w.app().set_language(Lang::TraditionalChinese);
    w.harness.run_steps(2);
    let t = Lang::TraditionalChinese.text();
    w.click(t.voice);
    w.harness.event(Event::Text("\u{5927}\u{5BB6}\u{597D}".to_owned()));
    w.harness.run_steps(2);
    // The language menu at the top is one as well.
    let lists = w.harness.get_all_by_role(Role::ComboBox).map(|list| list.rect().center());
    let list = lists.max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
    w.click_at(list);
    w.harness.run_steps(3);
    w.shot("21-voices-chinese");
    // Every natural voice is listed, and choosing one that is not there yet offers to load it.
    let natural = quickcut::voice::natural_voices();
    let one = t.voice_name(&natural[0]);
    for offer in &natural {
        w.harness.get_by_label(&t.voice_name(offer));
    }
    let one = w.harness.get_by_label(&one).rect().center();
    w.click_at(one);
    w.harness.run_steps(3);
    w.shot("22-natural-voice-chinese");
}
