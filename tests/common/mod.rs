//! Makes small test videos once per test program.
#![allow(dead_code)]

use quickcut::ffmpeg::Tools;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub fn tools() -> Tools {
    Tools::find().expect("FFmpeg is needed to run these tests")
}

/// An empty folder for one test. The place is always the same, so old files do not pile up.
pub fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("quickcut-test").join(env!("CARGO_CRATE_NAME")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub struct Media {
    /// 1920x1080, 30 fps, 6 s, with sound.
    pub wide: PathBuf,
    /// Recorded sideways like a phone: shown as 720x1280, 23.976 fps, 4 s, mono 44.1 kHz.
    pub phone: PathBuf,
    /// 1280x720, 60 fps, 3 s, no sound.
    pub silent: PathBuf,
    /// 10-bit HDR, 3 s, no sound.
    pub hdr: PathBuf,
    /// Black and quiet, except for a white flash with a beep from 2.0 to 2.2 s.
    pub flash: PathBuf,
    /// A song: 20 s of a 600 Hz tone.
    pub song: PathBuf,
    /// 400x300, green, with the right half see-through.
    pub logo: PathBuf,
    /// 1200x800 on disk, but marked as held upright: shown as 800x1200.
    pub photo: PathBuf,
    pub not_a_video: PathBuf,
}

pub fn media() -> &'static Media {
    static MEDIA: OnceLock<Media> = OnceLock::new();
    MEDIA.get_or_init(|| {
        let dir = folder("media");
        // A name with spaces, Chinese and symbols, since real files have them.
        let media = Media {
            wide: dir.join("\u{6d77}\u{908a} day 1 & 2 (wide).mp4"),
            phone: dir.join("phone.mp4"),
            silent: dir.join("silent.mp4"),
            hdr: dir.join("hdr.mp4"),
            flash: dir.join("flash.mp4"),
            song: dir.join("song.mp3"),
            logo: dir.join("logo.png"),
            photo: dir.join("photo.jpg"),
            not_a_video: dir.join("notes.txt"),
        };
        std::fs::write(&media.not_a_video, "hello").unwrap();
        let raw = dir.join("raw.mp4");
        std::thread::scope(|s| {
            s.spawn(|| {
                make(&["-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=30:d=6", "-f", "lavfi", "-i",
                    "sine=440:r=48000:d=6", "-af", "volume='0.1+0.9*abs(sin(t*2))':eval=frame",
                    "-preset", "ultrafast", "-pix_fmt", "yuv420p"], &media.wide)
            });
            s.spawn(|| {
                make(&["-f", "lavfi", "-i", "smptehdbars=s=1280x720:r=24000/1001:d=4", "-f", "lavfi",
                    "-i", "sine=880:r=44100:d=4", "-ac", "1", "-preset", "ultrafast", "-pix_fmt",
                    "yuv420p"], &raw);
                make(&["-display_rotation", "90", "-i", raw.to_str().unwrap(), "-c", "copy"],
                    &media.phone);
            });
            s.spawn(|| {
                make(&["-f", "lavfi", "-i", "testsrc=s=1280x720:r=60:d=3", "-preset", "ultrafast",
                    "-pix_fmt", "yuv420p"], &media.silent)
            });
            s.spawn(|| {
                make(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=3", "-vf",
                    "format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=arib-std-b67:colorspace=bt2020nc",
                    "-c:v", "libx265", "-preset", "ultrafast", "-x265-params",
                    "log-level=error:colorprim=bt2020:transfer=arib-std-b67:colormatrix=bt2020nc"],
                    &media.hdr)
            });
            s.spawn(|| {
                make(&["-f", "lavfi", "-i", "color=black:s=320x180:r=30:d=4", "-f", "lavfi", "-i",
                    "sine=1000:r=48000:d=4", "-vf",
                    "drawbox=c=white:t=fill:enable='between(t,1.99,2.19)'", "-af",
                    "volume=0:enable='not(between(t,2,2.2))'", "-pix_fmt", "yuv420p"], &media.flash)
            });
        });
        make(&["-f", "lavfi", "-i", "sine=600:r=44100:d=20"], &media.song);
        make(&["-f", "lavfi", "-i", "color=0x00FF00:s=400x300", "-frames:v", "1", "-vf",
            "format=rgba,geq=r=0:g=255:b=0:a='if(lt(X,200),255,0)'"], &media.logo);
        let flat = dir.join("flat.jpg");
        make(&["-f", "lavfi", "-i", "color=red:s=1200x800", "-frames:v", "1", "-pix_fmt",
            "yuvj420p"], &flat);
        std::fs::write(&media.photo, held_upright(&std::fs::read(flat).unwrap())).unwrap();
        media
    })
}

fn make(args: &[&str], to: &Path) {
    let status = tools().ffmpeg().arg("-y").args(args).arg(to).status().unwrap();
    assert!(status.success(), "could not make {}", to.display());
}

/// Adds the note that cameras write into a JPEG when they are held upright.
fn held_upright(jpeg: &[u8]) -> Vec<u8> {
    let mut exif = b"Exif\0\0MM\0*\0\0\0\x08\0\x01".to_vec();
    // One entry: tag 0x0112 (orientation), type SHORT, one value, 6 = turn right.
    exif.extend(b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
    let length = (exif.len() as u16 + 2).to_be_bytes();
    [&jpeg[..2], b"\xFF\xE1", &length, &exif, &jpeg[2..]].concat()
}
