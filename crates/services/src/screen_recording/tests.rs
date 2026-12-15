use super::*;

#[test]
fn paused_clock_removes_paused_duration_and_discards_buffered_frames() {
    let started = Instant::now();
    let mut clock = RecordingClock::new(started);
    clock.toggle_pause(started + Duration::from_secs(2));
    assert_eq!(
        clock.elapsed_at(started + Duration::from_secs(7)),
        Duration::from_secs(2)
    );
    assert_eq!(clock.video_timestamp(Duration::from_secs(5)), None);
    clock.toggle_pause(started + Duration::from_secs(7));
    assert_eq!(clock.video_timestamp(Duration::from_secs(6)), None);
    assert_eq!(
        clock.video_timestamp(Duration::from_secs(8)),
        Some(Duration::from_secs(3))
    );
    clock.toggle_pause(started + Duration::from_secs(9));
    clock.toggle_pause(started + Duration::from_secs(13));
    assert_eq!(
        clock.elapsed_at(started + Duration::from_secs(14)),
        Duration::from_secs(5)
    );
}
use pinray::{FrameData, PixelFormat, VideoFrame};
use std::fs;

#[test]
fn recording_settings_round_trip_and_preserve_unknown_values() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory
        .path()
        .join(tomato_core::screen_recording::FILE_NAME);
    fs::write(
        &path,
        br#"{"bitrate_kbps":2400,"future":{"mode":"custom"}}"#,
    )?;
    let before = repository::load(&path)?;
    let revision = before.revision;
    let mut settings = before.settings;
    let videos = directory.path().join("录制资料");
    settings.directory = videos.clone();
    settings.fps = 24;
    settings.resolution = tomato_core::screen_recording::Resolution::P720;
    repository::save(&path, settings.clone(), revision.as_deref())?;
    assert!(repository::save(&path, settings, revision.as_deref()).is_err());
    let saved = repository::load(&path)?.settings;
    assert_eq!(saved.directory, videos);
    assert_eq!(saved.fps, 24);
    assert_eq!(saved.bitrate_kbps, 2400);
    assert_eq!(saved.extra["future"]["mode"], "custom");
    Ok(())
}

#[tokio::test]
async fn command_requires_duration_for_headless_capture_and_cancel_creates_no_file() -> Result<()> {
    use crate::commands::{Command, CommandHandler, Engine, Output};
    let directory = tempfile::tempdir()?;
    let destination = directory.path().join("video");
    let request = Request::Record {
        target: Target::PrimaryDisplay,
        settings: Settings {
            directory: destination.clone(),
            ..Settings::default()
        },
        duration_seconds: None,
    };
    let mut engine = Engine::default();
    let command = Command::ScreenRecording {
        request: Box::new(request.clone()),
        control: None,
    };
    assert!(
        engine
            .execute(command)
            .await
            .unwrap_err()
            .to_string()
            .contains("duration_seconds")
    );
    let control = Control::new(|| {});
    control.stop();
    let cancelled = engine
        .execute(Command::ScreenRecording {
            request: Box::new(request),
            control: Some(control),
        })
        .await?;
    assert!(matches!(
        cancelled,
        Output::ScreenRecording(Reply::Cancelled)
    ));
    assert!(!destination.exists());
    Ok(())
}

#[test]
fn mp4_preserves_timing_and_adapts_to_padded_frames_and_window_resize() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let settings = Settings {
        bitrate_kbps: 1200,
        ..Settings::default()
    };
    let output = video::OutputFile::create(directory.path())?;
    let first = frame(101, 61, [240, 30, 15, 255]);
    let mut movie = video::Movie::new(output, &settings, &first)?;
    movie.frame(&first, 0)?;
    movie.frame(&frame(50, 100, [20, 30, 240, 255]), 90)?;
    movie.frame(&frame(101, 61, [30, 240, 20, 255]), 775)?;
    let recording = movie.finish(1400, None)?;
    assert_eq!((recording.width, recording.height), (100, 60));
    assert_eq!(recording.duration_ms, 1400);
    assert_eq!(fs::read_dir(directory.path())?.count(), 1);
    let file = fs::File::open(&recording.path)?;
    let bytes = file.metadata()?.len();
    let mut reader = mp4::Mp4Reader::read_header(file, bytes)?;
    let track = &reader.tracks()[&1];
    assert_eq!(reader.duration(), Duration::from_millis(1400));
    assert_eq!((track.width(), track.height()), (100, 60));
    assert!(track.sample_count() >= 2);
    let mut annex_b = Vec::new();
    for unit in [
        track.sequence_parameter_set()?,
        track.picture_parameter_set()?,
    ] {
        annex_b.extend_from_slice(&[0, 0, 0, 1]);
        annex_b.extend_from_slice(unit);
    }
    let sample = reader
        .read_sample(1, 1)?
        .context("missing first video sample")?;
    assert!(sample.is_sync);
    assert_eq!(sample.start_time, 0);
    let mut encoded = sample.bytes.as_ref();
    while !encoded.is_empty() {
        let length = u32::from_be_bytes(encoded[..4].try_into()?) as usize;
        let (unit, rest) = encoded[4..].split_at(length);
        annex_b.extend_from_slice(&[0, 0, 0, 1]);
        annex_b.extend_from_slice(unit);
        encoded = rest;
    }
    let mut decoder = openh264::decoder::Decoder::new()?;
    let picture = decoder
        .decode(&annex_b)?
        .context("first video sample is undecodable")?;
    use openh264::formats::YUVSource;
    assert_eq!(picture.dimensions(), (100, 60));
    Ok(())
}

fn frame(width: u32, height: u32, color: [u8; 4]) -> VideoFrame {
    let stride = width * 4 + 12;
    let mut bytes = Vec::with_capacity((stride * height) as usize);
    for _ in 0..height {
        for _ in 0..width {
            bytes.extend_from_slice(&color);
        }
        bytes.extend_from_slice(&[0xff; 12]);
    }
    VideoFrame {
        stream_time_ns: 0,
        sequence: 0,
        width,
        height,
        stride,
        pixel_format: PixelFormat::Bgra8888,
        color_space: None,
        data: FrameData::Host(bytes),
        damage: None,
    }
}
