//! Reading and exporting real files through FFmpeg.

mod common;

use common::{folder, media, tools};
use quickcut::export::{Export, Outcome};
use quickcut::ffmpeg::{Pixels, read_peaks, write_wav};
use quickcut::job::{Failure, Job, Phase};
use quickcut::model::{Aspect, Backdrop, Content, Edge, Fps, Kind, Project, Target, TextStyle};
use quickcut::player::Player;
use quickcut::render::{self, Scene, Studio};
use quickcut::speech::{Speech, Spoken, Task};
use quickcut::voice::{self, NATURAL, Script, Speaker, Voices};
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
    assert_eq!(t.probe(&m.song).unwrap().kind, Kind::Sound);
    let logo = t.probe(&m.logo).unwrap();
    assert_eq!((logo.kind, logo.width, logo.height), (Kind::Image, 400, 300));
    let photo = t.probe(&m.photo).unwrap();
    assert_eq!((photo.kind, photo.width, photo.height), (Kind::Image, 800, 1200), "held upright");
    assert!(t.probe(&m.not_a_video).is_none());
    assert!(t.probe(Path::new("does-not-exist.mp4")).is_none());
}

#[test]
fn exporting_a_mix_of_everything() {
    let m = media();
    let mut p = project(&[&m.wide, &m.phone, &m.silent, &m.hdr]);
    p.aspect = Aspect::Wide;
    let first = p.main[0].id;
    p.split(first, 2.5).unwrap();
    p.trim(first, Edge::Start, 0.7);
    p.move_clip(first, Target::Main(3));
    p.set_speed(first, 1.5);
    p.main[2].blend = 0.5;
    p.main[1].fade_in = 0.5;
    p.append(tools().probe(&m.photo).unwrap());
    p.add_over(Content::Media(tools().probe(&m.logo).unwrap().into()), 1.0);
    p.add_over(Content::Text(TextStyle::new("Title")), 2.0);
    p.add_sound(tools().probe(&m.song).unwrap(), 0.0);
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
    let (mut flashes, mut beeps) = (Vec::new(), Vec::new());
    let mut lit = false;
    render::video(&tools(), &p, fps, (32, 18), Pixels::Rgba, 0, |n, frame| {
        let now = frame[frame.len() / 2] > 128;
        if now && !lit {
            flashes.push(n as f64 / fps.value());
        }
        lit = now;
        true
    });
    let (mut at, mut last_loud) = (0usize, None::<usize>);
    render::audio(&tools(), &p, fps, 48000, 0, |block| {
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
        let id = p.main[i].id;
        p.trim(id, Edge::Start, start);
        p.trim(id, Edge::End, end);
    }
    let expected: Vec<f64> =
        (0..3).map(|i| p.main_start(i) + 2.0 - p.main[i].start).collect();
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
        p.main[0].volume = volume;
        let mut peak = 0f32;
        render::audio(&tools(), &p, Fps::PREVIEW, 48000, 0, |b| {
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
    let mut frames = 0;
    render::video(&tools(), &p, Fps::PREVIEW, (64, 36), Pixels::Rgba, 0, |_, frame| {
        frames += 1;
        let max = frame.as_chunks::<4>().0.iter().map(|p| p[0].max(p[1]).max(p[2])).max().unwrap();
        assert!(max > 100, "picture should not be black");
        true
    });
    assert_eq!(frames, 90);
}

/// One moment of a project as RGB, addressed from 0 to 1 in both directions.
fn moment(p: &Project, time: f64) -> impl Fn(f32, f32) -> [u8; 3] {
    let (width, height) = (320, 180);
    let canvas = Studio::new(tools()).draw(&Scene::at(p, time), (width, height));
    move |x, y| {
        let column = (x * width as f32) as usize;
        let row = (y * height as f32) as usize;
        let at = (row * width as usize + column) * 4;
        canvas.data[at..at + 3].try_into().unwrap()
    }
}

fn near(a: [u8; 3], b: [u8; 3], slack: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= slack)
}

#[test]
fn several_pictures_share_one_frame() {
    let m = media();
    // Black below. A red photo in the left half, a see-through logo upper right.
    let mut p = project(&[&m.flash]);
    let photo = p.add_over(Content::Media(tools().probe(&m.photo).unwrap().into()), 0.0);
    p.get_mut(photo).unwrap().look.fill([0.0, 0.0, 0.5, 1.0], 800.0 / 1200.0, 16.0 / 9.0);
    let logo = p.add_over(Content::Media(tools().probe(&m.logo).unwrap().into()), 0.0);
    p.get_mut(logo).unwrap().look.corner(1.0, -1.0, 4.0 / 3.0, 16.0 / 9.0);
    let at = moment(&p, 0.5);
    assert!(near(at(0.02, 0.05), [254, 0, 0], 6) && near(at(0.48, 0.95), [254, 0, 0], 6));
    assert!(near(at(0.55, 0.9), [0, 0, 0], 6), "{:?}", at(0.55, 0.9));
    // Logo: 27% wide, against the right side. Its left half is green, the rest see-through.
    assert!(near(at(0.75, 0.2), [0, 255, 0], 6), "{:?}", at(0.75, 0.2));
    assert!(near(at(0.93, 0.2), [0, 0, 0], 6), "{:?}", at(0.93, 0.2));
    drop(at);
    // Once the photo is over, only the main clip is left there.
    p.trim(photo, Edge::End, 2.0);
    assert!(near(moment(&p, 1.9)(0.1, 0.5), [254, 0, 0], 6));
    assert!(near(moment(&p, 3.0)(0.1, 0.5), [0, 0, 0], 6));
}

#[test]
fn the_export_looks_like_the_preview() {
    let m = media();
    let mut p = project(&[&m.wide, &m.phone]);
    p.backdrop = Backdrop::Blur;
    let id = p.add_over(Content::Media(tools().probe(&m.silent).unwrap().into()), 1.0);
    let look = &mut p.get_mut(id).unwrap().look;
    (look.rotation, look.opacity, look.scale) = (20.0, 0.8, 0.5);
    p.main[1].look.saturation = -1.0;
    p.main[1].blend = 1.0;
    let out = folder("same").join("out.mp4");
    let export = Export::start(tools(), p.clone(), (640, 360), out.clone());
    assert_eq!(wait(&export), Outcome::Done);
    let made = project(&[&out]);
    // Plain, with something on top, while dissolving, and with a blurred backdrop.
    for time in [0.5, 2.0, 6.5, 8.0] {
        let (preview, exported) = (moment(&p, time), moment(&made, time));
        let mut total = 0u32;
        for i in 0..400 {
            let (x, y) = ((i % 20) as f32 / 20.0 + 0.025, (i / 20) as f32 / 20.0 + 0.025);
            total += preview(x, y).iter().zip(exported(x, y)).map(|(a, b)| a.abs_diff(b) as u32).sum::<u32>();
        }
        let average = total as f32 / 1200.0;
        assert!(average < 9.0, "at {time} s the average difference is {average}");
    }
}

#[test]
fn speed_changes_picture_and_sound_together() {
    let mut p = project(&[&media().flash]);
    p.set_speed(1, 2.0);
    let out = folder("speed").join("out.mp4");
    let export = Export::start(tools(), p.clone(), (320, 180), out.clone());
    assert_eq!(wait(&export), Outcome::Done);
    let (flashes, beeps) = flash_and_beep(&out);
    assert_eq!((flashes.len(), beeps.len()), (1, 1), "{flashes:?} {beeps:?}");
    assert!((flashes[0] - 1.0).abs() < 0.05, "{flashes:?}");
    assert!((beeps[0] - 1.0).abs() < 0.08, "{beeps:?}");
}

/// Loudness of a stretch of the mix.
fn loudness(p: &Project, from: f64, to: f64) -> f32 {
    let (mut at, mut sum, mut count) = (0u64, 0f64, 0u64);
    render::audio(&tools(), p, Fps::PREVIEW, 48000, 0, |block| {
        for pair in block.as_chunks::<2>().0 {
            let time = at as f64 / 48000.0;
            if (from..to).contains(&time) {
                sum += (pair[0] as f64).powi(2);
                count += 1;
            }
            at += 1;
        }
        true
    });
    (sum / count.max(1) as f64).sqrt() as f32
}

#[test]
fn music_mixes_in_fades_and_stops_with_the_picture() {
    let m = media();
    let mut p = project(&[&m.silent]);
    let song = p.add_sound(tools().probe(&m.song).unwrap(), 1.0);
    assert_eq!(render::sample_count(&p, Fps::PREVIEW, 48000), 3 * 48000);
    assert_eq!(loudness(&p, 0.0, 0.98), 0.0);
    let full = loudness(&p, 1.2, 2.9);
    assert!(full > 0.05);
    let clip = p.get_mut(song).unwrap();
    (clip.fade_in, clip.fade_out) = (1.0, 1.0);
    // The fade out happens at the end of the movie, although the song is much longer.
    assert!(loudness(&p, 1.0, 1.2) < full * 0.3);
    assert!(loudness(&p, 2.8, 3.0) < full * 0.3);
    assert!(loudness(&p, 1.9, 2.1) > full * 0.8);
}

#[test]
fn playback_can_start_anywhere() {
    let m = media();
    let mut p = project(&[&m.wide, &m.phone]);
    p.add_over(Content::Media(tools().probe(&m.silent).unwrap().into()), 1.0);
    let fps = Fps::PREVIEW;
    // Frame 75 must be the same whether or not everything before it was shown.
    let frame = |from: u64| {
        let mut found = Vec::new();
        render::video(&tools(), &p, fps, (320, 180), Pixels::Rgba, from, |number, data| {
            assert!(number >= from);
            if number == 75 {
                found = data.to_vec();
            }
            number < 75
        });
        found
    };
    let (a, b) = (frame(0), frame(70));
    assert_eq!(a.len(), 320 * 180 * 4);
    let average = a.iter().zip(&b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len() as f64;
    assert!(average < 1.0, "{average}");
}

/// Needs a real sound device, so it only runs when asked for:
/// `cargo test --release --test engine -- --ignored --nocapture`
/// Set QUICKCUT_SAMPLE to try another video.
#[test]
#[ignore]
fn the_sound_card_keeps_time() {
    let sample = std::env::var_os("QUICKCUT_SAMPLE").map(std::path::PathBuf::from);
    let mut p = project(&[sample.as_deref().unwrap_or(&media().wide)]);
    p.split(1, 1.5).unwrap();
    // A busy movie: three videos at once, a title and music.
    for _ in 0..2 {
        let video = tools().probe(&media().wide).unwrap();
        p.add_over(Content::Media(video.into()), 0.5);
    }
    p.over[0][0].look.rotation = 10.0;
    p.add_over(Content::Text(TextStyle::new("Title")), 0.5);
    p.add_sound(tools().probe(&media().song).unwrap(), 0.0);
    for lane in p.over.iter_mut().chain(&mut p.sound).chain([&mut p.main]) {
        lane.iter_mut().for_each(|clip| clip.volume = 0.005);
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

/// Prints how fast exporting is. Run like the test above.
#[test]
#[ignore]
fn export_speed() {
    let m = media();
    let plain = project(&[&m.wide, &m.wide, &m.wide]);
    let mut busy = plain.clone();
    for at in [0.0, 0.0, 6.0] {
        busy.add_over(Content::Media(tools().probe(&m.wide).unwrap().into()), at);
    }
    busy.add_over(Content::Text(TextStyle::new("Title")), 0.0);
    for (name, p) in [("plain", plain), ("busy", busy)] {
        let started = Instant::now();
        let export = Export::start(tools(), p.clone(), p.canvas(), folder("fast").join("out.mp4"));
        assert_eq!(wait(&export), Outcome::Done);
        let spent = started.elapsed().as_secs_f64();
        println!("{name}: {:.0} s of 1080p in {spent:.1} s, {:.1}x", p.total(), p.total() / spent);
    }
}

fn wait_for<T: Send + 'static>(job: &Job<T>) -> Result<T, Failure> {
    let start = Instant::now();
    loop {
        if let Some(outcome) = job.take_outcome() {
            return outcome;
        }
        assert!(start.elapsed() < Duration::from_secs(300), "the job hangs");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Has a Windows voice say two sentences with a long silence in between, and reads them back.
/// Downloads the speech model if it is not there yet.
#[test]
#[ignore]
fn speech_becomes_subtitles() {
    let dir = folder("speech");
    let recording = dir.join("speech.wav");
    let script = format!(
        "Add-Type -AssemblyName System.Speech; \
         $v = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $v.SelectVoiceByHints('NotSet', 'NotSet', 0, [Globalization.CultureInfo]'en-US'); \
         $v.SetOutputToWaveFile('{}'); \
         $p = New-Object System.Speech.Synthesis.PromptBuilder; \
         $p.AppendText('Welcome to my kitchen.'); \
         $p.AppendBreak([TimeSpan]::FromSeconds(5)); \
         $p.AppendText('First, boil the water.'); $v.Speak($p); $v.Dispose()",
        recording.display()
    );
    let status =
        std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).status();
    assert!(status.unwrap().success());
    let media = std::sync::Arc::new(tools().probe(&recording).unwrap());
    let speech = Speech::new(Speech::default_dir().unwrap());
    let task = |spoken| Task {
        media: media.clone(),
        start: 0.5,
        end: media.duration,
        spoken,
        traditional: true,
    };

    let started = Instant::now();
    let job = speech.start(tools(), task(Spoken::Auto));
    let lines = wait_for(&job).unwrap();
    println!("{:.1} s of sound took {:.1} s", media.duration, started.elapsed().as_secs_f64());
    println!("{lines:#?}");
    assert_eq!(job.phase(), Phase::Working);
    assert_eq!(lines.len(), 2);
    assert!(lines[0].text.to_lowercase().contains("kitchen"));
    assert!(lines[1].text.to_lowercase().contains("boil the water"));
    // The second sentence starts after the silence and not in it.
    assert!(lines[0].end < 3.0 && lines[1].start > 5.5, "{lines:?}");

    // Stopping is quick and leaves no files behind.
    let job = speech.start(tools(), task(Spoken::English));
    std::thread::sleep(Duration::from_millis(1500));
    let stopped = Instant::now();
    job.cancel();
    assert_eq!(wait_for(&job), Err(Failure::Cancelled));
    assert!(stopped.elapsed() < Duration::from_secs(1));
    let left = files_in(&Speech::default_dir().unwrap());
    assert!(!left.iter().any(|name| name.starts_with("work-")), "{left:?}");
}

fn script(speaker: Speaker, texts: &[&str], speed: f32, folder: &Path) -> Script {
    let texts = texts.iter().map(|text| text.to_string()).collect();
    Script { texts, speaker, speed, folder: folder.to_owned() }
}

/// Needs a Windows voice for English, which every Windows has in some language.
#[test]
fn windows_reads_text() {
    let offers = voice::windows_voices();
    let Some(offer) = offers.iter().find(|offer| offer.language.starts_with("en")) else { return };
    let dir = folder("windows-voice");
    let voices = Voices::new(dir.join("not-installed"));
    let texts = ["Hello there, how are you today?", "...", "Fine."];
    let say = |speed| {
        let job = voices.start(script(offer.speaker.clone(), &texts, speed, &dir));
        assert_eq!(job.phase(), Phase::Working);
        wait_for(&job).unwrap()
    };
    let sounds = say(1.0);
    // Texts without words are left out, and the rest keep their places.
    assert!(sounds[0].is_some() && sounds[1].is_none() && sounds[2].is_some());
    let media = sounds[0].clone().unwrap();
    assert!((1.0..4.0).contains(&media.duration), "{media:?}");
    // What was written down about the file is what FFmpeg finds in it.
    let found = tools().probe(&media.path).unwrap();
    assert!((found.duration - media.duration).abs() < 0.01);
    assert_eq!((found.kind, found.has_audio), (media.kind, media.has_audio));
    // It is as loud as other sound, and does not begin with silence.
    let mut loudest = 0.0f32;
    read_peaks(&tools(), &media, |peaks| {
        loudest = peaks.iter().fold(loudest, |a, b| a.max(*b));
        true
    });
    assert!((0.7..0.95).contains(&loudest), "{loudest}");
    let fast = say(2.0)[0].clone().unwrap();
    assert!(fast.duration < media.duration * 0.7, "{} {}", fast.duration, media.duration);
    let nothing = voices.start(script(offer.speaker.clone(), &["?!"], 1.0, &dir));
    assert_eq!(wait_for(&nothing), Err(Failure::NoSpeech));
}

/// Needs a sound device. Plays silence.
#[test]
#[ignore]
fn voices_can_be_played() {
    let path = folder("play-\u{8A9E}\u{97F3}").join("silence.wav");
    write_wav(&path, &[0; 8000], 16000).unwrap();
    assert!(voice::play(Some(&path)));
    assert!(voice::play(None));
}

/// Lets the natural voices speak, and writes down again what they say. Downloads the voices
/// and the speech model if they are not there yet.
#[test]
#[ignore]
fn natural_voices_can_be_understood() {
    let dir = folder("natural-voice");
    let voices = Voices::new(Voices::default_dir().unwrap());
    let speech = Speech::new(Speech::default_dir().unwrap());
    // "Today we go to Taipei, and it is eighteen degrees." Traditional characters, a number,
    // and an English word that is in no dictionary.
    let chinese = "\u{4ECA}\u{5929}\u{6211}\u{5011}\u{53BB}\u{53F0}\u{5317}\u{FF0C}\u{6C23}\u{6EAB}18\u{5EA6}\u{3002}\
                   \u{6253}\u{958B}QuickCut\u{3002}";
    let english = "Open QuickCut and press 3 buttons.";
    for (number, language, ..) in NATURAL {
        let is_chinese = language.starts_with("zh");
        let text = if is_chinese { chinese } else { english };
        let started = Instant::now();
        let job = voices.start(script(Speaker::Natural(number), &[text], 1.0, &dir));
        let media = wait_for(&job).unwrap().remove(0).unwrap();
        let spent = started.elapsed().as_secs_f64();
        let task = Task {
            end: media.duration,
            media: media.clone().into(),
            start: 0.0,
            spoken: if is_chinese { Spoken::ChineseTraditional } else { Spoken::English },
            traditional: true,
        };
        let lines = wait_for(&speech.start(tools(), task)).unwrap();
        let heard: String = lines.iter().map(|line| line.text.as_str()).collect::<Vec<_>>().join(" ");
        println!("voice {number}: {:.1} s in {spent:.1} s: {heard}", media.duration);
        let expected: &[&str] = if is_chinese {
            &["\u{4ECA}\u{5929}\u{6211}\u{5011}\u{53BB}\u{53F0}\u{5317}", "18"]
        } else {
            &["and press"]
        };
        assert!(expected.iter().all(|part| heard.contains(part)), "{heard}");
    }

    // Stopping does not wait for the end of a long text.
    let long = [chinese; 20].concat();
    let job = voices.start(script(Speaker::Natural(14), &[&long], 1.0, &dir));
    std::thread::sleep(Duration::from_millis(1500));
    job.cancel();
    let stopped = Instant::now();
    assert_eq!(wait_for(&job), Err(Failure::Cancelled));
    println!("stopped after {:.1} s", stopped.elapsed().as_secs_f64());
    assert!(stopped.elapsed() < Duration::from_secs(12));
}
