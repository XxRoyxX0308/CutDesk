//! Reading and exporting real files through FFmpeg.

mod common;

use common::{folder, media, tools};
use cutdesk::export::{Export, Outcome};
use cutdesk::ffmpeg::{FrameSpec, Pixels};
use cutdesk::model::{Aspect, Edge, Fps, Project};
use cutdesk::player::Player;
use cutdesk::render;
use std::path::Path;
use std::time::{Duration, Instant};

fn project(paths: &[&Path]) -> Project {
    let mut project = Project::default();
    for path in paths {
        project.append(tools().probe(path).expect("probe"));
    }
    project
}

fn wait(export: &Export) -> Outcome {
    let start = Instant::now();
    loop {
        if let Some(outcome) = export.outcome() {
            return outcome;
        }
        assert!(start.elapsed() < Duration::from_secs(50), "export hangs");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn probing_real_files() {
    let (m, t) = (media(), tools());
    let wide = t.probe(&m.wide).unwrap();
    assert_eq!((wide.width, wide.height, wide.fps), (1920, 1080, Fps { num: 30, den: 1 }));
    assert!(wide.has_audio && !wide.hdr);
    assert!((wide.duration - 6.0).abs() < 0.05);

    let phone = t.probe(&m.phone).unwrap();
    assert_eq!((phone.width, phone.height), (720, 1280), "rotation counts");
    assert_eq!(phone.fps, Fps { num: 24000, den: 1001 });

    assert!(!t.probe(&m.silent).unwrap().has_audio);
    assert!(t.probe(&m.hdr).unwrap().hdr);
    assert!(t.probe(&m.not_a_video).is_none());
    assert!(t.probe(Path::new("does-not-exist.mp4")).is_none());
}

#[test]
fn exporting_a_mix_of_everything() {
    let m = media();
    let mut p = project(&[&m.wide, &m.phone, &m.silent, &m.hdr]);
    p.aspect = Aspect::Wide;
    p.split(2.5).unwrap();
    let first = p.clips[0].id;
    p.trim(first, Edge::Start, 0.7);
    p.move_clip(0, 3);
    let dir = folder("mix");
    let out = dir.join("out.mp4");
    let export = Export::start(tools(), p.clone(), (640, 360), out.clone());
    assert_eq!(wait(&export), Outcome::Done);
    assert_eq!(export.progress(), 1.0);

    let made = tools().probe(&out).unwrap();
    assert_eq!((made.width, made.height, made.fps), (640, 360, Fps { num: 60, den: 1 }));
    assert!(made.has_audio && !made.hdr && !made.untagged_color);
    assert!((made.duration - p.total()).abs() < 0.03, "{} vs {}", made.duration, p.total());
    assert_eq!(files_in(&dir), ["out.mp4"], "no temporary files left");
}

/// Finds when the picture turns white and when the beep starts, in seconds.
fn flash_and_beep(path: &Path) -> (Vec<f64>, Vec<f64>) {
    let p = project(&[path]);
    let fps = Fps { num: 30, den: 1 };
    let spec = FrameSpec { width: 32, height: 18, pixels: Pixels::Rgba };
    let (mut flashes, mut beeps) = (Vec::new(), Vec::new());
    let mut lit = false;
    render::video(&tools(), &p.clips, fps, spec, |n, frame| {
        let now = frame[frame.len() / 2] > 128;
        if now && !lit {
            flashes.push(n as f64 / fps.value());
        }
        lit = now;
        true
    });
    let (mut at, mut last_loud) = (0usize, None::<usize>);
    render::audio(&tools(), &p.clips, fps, 48000, |block| {
        for pair in block.as_chunks::<2>().0 {
            if pair[0].abs() > 0.03 {
                if last_loud.is_none_or(|l| at - l > 4800) {
                    beeps.push(at as f64 / 48000.0);
                }
                last_loud = Some(at);
            }
            at += 1;
        }
        true
    });
    (flashes, beeps)
}

#[test]
fn picture_and_sound_stay_in_step_after_cuts() {
    let m = media();
    let mut p = project(&[&m.flash, &m.flash, &m.flash]);
    // Awkward cut points on purpose. Each clip holds one flash at source time 2.0.
    for (i, (start, end)) in [(0.517, 3.203), (1.111, 2.977), (1.739, 3.9)].into_iter().enumerate() {
        let id = p.clips[i].id;
        p.trim(id, Edge::Start, start);
        p.trim(id, Edge::End, end);
    }
    let expected: Vec<f64> =
        (0..3).map(|i| p.start_of(i) + 2.0 - p.clips[i].start).collect();
    let out = folder("sync").join("out.mp4");
    let export = Export::start(tools(), p, (320, 180), out.clone());
    assert_eq!(wait(&export), Outcome::Done);

    let (flashes, beeps) = flash_and_beep(&out);
    assert_eq!((flashes.len(), beeps.len()), (3, 3), "{flashes:?} {beeps:?}");
    for i in 0..3 {
        assert!((flashes[i] - expected[i]).abs() < 0.05, "flash {} vs {}", flashes[i], expected[i]);
        assert!((beeps[i] - expected[i]).abs() < 0.05, "beep {} vs {}", beeps[i], expected[i]);
    }
}

#[test]
fn volume_and_mute_reach_the_export() {
    let m = media();
    let loudest = |volume: f32| {
        let mut p = project(&[&m.flash]);
        p.clips[0].volume = volume;
        let mut peak = 0f32;
        render::audio(&tools(), &p.clips, Fps::PREVIEW, 48000, |b| {
            peak = b.iter().fold(peak, |a, s| a.max(s.abs()));
            true
        });
        peak
    };
    let (normal, half) = (loudest(1.0), loudest(0.5));
    assert!(normal > 0.05);
    assert!((half / normal - 0.5).abs() < 0.02);
    assert_eq!(loudest(0.0), 0.0);
}

#[test]
fn cancelling_keeps_the_old_file_and_leaves_nothing_behind() {
    let dir = folder("cancel");
    let out = dir.join("movie.mp4");
    std::fs::write(&out, "older export").unwrap();
    let p = project(&[&media().wide, &media().wide, &media().wide]);
    let export = Export::start(tools(), p, (1920, 1080), out.clone());
    let start = Instant::now();
    while export.progress() < 0.1 && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(5));
    }
    export.cancel();
    assert_eq!(wait(&export), Outcome::Cancelled);
    drop(export);
    assert_eq!(files_in(&dir), ["movie.mp4"]);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "older export");
}

#[test]
fn a_folder_that_cannot_be_written_gives_an_error() {
    let p = project(&[&media().flash]);
    let out = folder("bad").join("missing-folder").join("out.mp4");
    let export = Export::start(tools(), p, (320, 180), out);
    let Outcome::Failed(message) = wait(&export) else { panic!("should fail") };
    assert!(!message.is_empty());
}

#[test]
fn hdr_is_brought_into_normal_range() {
    let p = project(&[&media().hdr]);
    let spec = FrameSpec { width: 64, height: 36, pixels: Pixels::Rgba };
    let mut frames = 0;
    render::video(&tools(), &p.clips, Fps::PREVIEW, spec, |_, frame| {
        frames += 1;
        let max = frame.as_chunks::<4>().0.iter().map(|p| p[0].max(p[1]).max(p[2])).max().unwrap();
        assert!(max > 100, "picture should not be black");
        true
    });
    assert_eq!(frames, 90);
}

/// Needs a real sound device, so it only runs when asked for:
/// `cargo test --release --test engine -- --ignored --nocapture`
/// Set CUTDESK_SAMPLE to try another video.
#[test]
#[ignore]
fn the_sound_card_keeps_time() {
    let sample = std::env::var_os("CUTDESK_SAMPLE").map(std::path::PathBuf::from);
    let mut p = project(&[sample.as_deref().unwrap_or(&media().wide)]);
    p.split(1.5).unwrap();
    for clip in &mut p.clips {
        clip.volume = 0.01;
    }
    let ctx = eframe::egui::Context::default();
    let mut player = Player::new(&ctx, Some(tools()), true);

    let pressed = Instant::now();
    player.play(&p);
    while player.position() == 0.0 {
        assert!(pressed.elapsed() < Duration::from_secs(10), "never started");
        player.update(&ctx);
        std::thread::sleep(Duration::from_millis(2));
    }
    println!("starts after {} ms", pressed.elapsed().as_millis());
    let (start, from) = (Instant::now(), player.position());
    let mut worst = 0f64;
    while start.elapsed() < Duration::from_secs(3) {
        player.update(&ctx);
        let behind = start.elapsed().as_secs_f64() - (player.position() - from);
        worst = worst.max(behind.abs());
        std::thread::sleep(Duration::from_millis(4));
    }
    println!("largest difference from real time: {:.0} ms", worst * 1000.0);
    assert!(player.is_playing());
    assert!(worst < 0.1, "{worst}");
    player.pause();

    for time in [0.4, 2.9, 1.2, 2.2] {
        let asked = Instant::now();
        player.seek(&p, time);
        while !player.is_idle() {
            std::thread::sleep(Duration::from_millis(1));
        }
        println!("frame at {time} s after {} ms", asked.elapsed().as_millis());
    }
}
