use super::{Recording, Settings, prepare_output_directory};
use anyhow::{Context, Result, ensure};
use image::{ImageBuffer, Rgba, imageops::FilterType};
use mp4::{AvcConfig, MediaConfig, Mp4Config, Mp4Sample, Mp4Writer, TrackConfig, TrackType};
use openh264::{
    OpenH264API, Timestamp,
    encoder::{
        BitRate, Complexity, Encoder, EncoderConfig, FrameRate, IntraFramePeriod, RateControlMode,
        UsageType,
    },
    formats::{BgraSliceU8, YUVBuffer},
};
use pinray::{FrameData, PixelFormat, VideoFrame};
use std::{
    fs,
    io::BufWriter,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const TIMESCALE: u32 = 1000;

pub(super) struct OutputFile {
    temporary: NamedTempFile,
    path: PathBuf,
}

impl OutputFile {
    pub(super) fn create(directory: &Path) -> Result<Self> {
        let directory = prepare_output_directory(directory)?;
        let temporary = tempfile::Builder::new()
            .prefix(".tomato-recording-")
            .suffix(".part")
            .tempfile_in(&directory)
            .context("无法在该目录中创建录制文件")?;
        let timestamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let id = uuid::Uuid::new_v4().simple().to_string();
        let path = directory.join(format!("Tomato-{timestamp}-{}.mp4", &id[..8]));
        Ok(Self { temporary, path })
    }
}

pub(super) struct Movie {
    file: OutputFile,
    writer: Mp4Writer<BufWriter<fs::File>>,
    encoder: Encoder,
    pixels: Pixels,
    pending: Option<Mp4Sample>,
    track_added: bool,
}

impl Movie {
    pub(super) fn new(file: OutputFile, settings: &Settings, first: &VideoFrame) -> Result<Self> {
        ensure!(first.width >= 2 && first.height >= 2, "录制来源尺寸过小");
        let bounds = settings.resolution.dimensions().unwrap_or((3840, 2160));
        let bounds = if first.width < first.height {
            (bounds.1, bounds.0)
        } else {
            bounds
        };
        let dimensions = fit((first.width, first.height), bounds);
        let config = EncoderConfig::new()
            .bitrate(BitRate::from_bps(settings.bitrate_kbps * 1000))
            .max_frame_rate(FrameRate::from_hz(settings.fps as f32))
            .usage_type(UsageType::ScreenContentRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .complexity(Complexity::Low)
            .adaptive_quantization(false)
            .background_detection(false)
            .intra_frame_period(IntraFramePeriod::from_num_frames(settings.fps * 2))
            .skip_frames(true);
        let encoder = Encoder::with_api_config(OpenH264API::from_source(), config)
            .context("初始化 H.264 编码器失败")?;
        let writer = Mp4Writer::write_start(
            BufWriter::new(file.temporary.reopen()?),
            &Mp4Config {
                major_brand: "isom".parse()?,
                minor_version: 512,
                compatible_brands: vec![
                    "isom".parse()?,
                    "iso2".parse()?,
                    "avc1".parse()?,
                    "mp41".parse()?,
                ],
                timescale: TIMESCALE,
            },
        )?;
        Ok(Self {
            file,
            writer,
            encoder,
            pixels: Pixels::new(dimensions),
            pending: None,
            track_added: false,
        })
    }

    pub(super) fn frame(&mut self, frame: &VideoFrame, millis: u64) -> Result<()> {
        if self
            .pending
            .as_ref()
            .is_some_and(|sample| millis <= sample.start_time)
        {
            return Ok(());
        }
        let picture = self.pixels.convert(frame)?;
        let stream = self
            .encoder
            .encode_at(picture, Timestamp::from_millis(millis))
            .context("编码录制画面失败")?;
        let mut sample = Vec::new();
        let (mut sps, mut pps) = (None, None);
        let mut key_frame = false;
        let mut has_picture = false;
        for index in 0..stream.num_layers() {
            let Some(layer) = stream.layer(index) else {
                continue;
            };
            for index in 0..layer.nal_count() {
                let Some(unit) = layer.nal_unit(index).and_then(nal_payload) else {
                    continue;
                };
                match unit[0] & 31 {
                    7 => {
                        if !self.track_added {
                            sps = Some(unit.to_vec());
                        }
                        continue;
                    }
                    8 => {
                        if !self.track_added {
                            pps = Some(unit.to_vec());
                        }
                        continue;
                    }
                    1..=5 => {
                        key_frame |= unit[0] & 31 == 5;
                        has_picture = true;
                    }
                    _ => {}
                }
                sample.extend_from_slice(&(unit.len() as u32).to_be_bytes());
                sample.extend_from_slice(unit);
            }
        }
        if !has_picture {
            return Ok(());
        }
        if !self.track_added {
            let (width, height) = self.pixels.dimensions;
            let config = AvcConfig {
                width: width as u16,
                height: height as u16,
                seq_param_set: sps.context("H.264 编码器未返回 SPS")?,
                pic_param_set: pps.context("H.264 编码器未返回 PPS")?,
            };
            self.writer.add_track(&TrackConfig {
                track_type: TrackType::Video,
                timescale: TIMESCALE,
                language: "und".into(),
                media_conf: MediaConfig::AvcConfig(config),
            })?;
            self.track_added = true;
        }
        self.write_pending(millis)?;
        self.pending = Some(Mp4Sample {
            start_time: millis,
            duration: 0,
            rendering_offset: 0,
            is_sync: key_frame,
            bytes: sample.into(),
        });
        Ok(())
    }

    fn write_pending(&mut self, next: u64) -> Result<()> {
        if let Some(mut sample) = self.pending.take() {
            sample.duration = next
                .saturating_sub(sample.start_time)
                .clamp(1, u64::from(u32::MAX)) as u32;
            self.writer
                .write_sample(1, &sample)
                .context("写入录制文件失败")?;
        }
        Ok(())
    }

    pub(super) fn finish(mut self, duration: u64, warning: Option<String>) -> Result<Recording> {
        let sample = self.pending.as_ref().context("录制没有生成有效视频帧")?;
        let duration_ms = duration.max(sample.start_time + 1);
        self.write_pending(duration_ms)?;
        self.writer.write_end().context("完成 MP4 封装失败")?;
        self.writer
            .into_writer()
            .into_inner()
            .context("写入录制文件失败")?
            .sync_all()?;
        let (width, height) = self.pixels.dimensions;
        self.file
            .temporary
            .persist_noclobber(&self.file.path)
            .map_err(|error| error.error)
            .context("保存录制文件失败")?;
        Ok(Recording {
            path: self.file.path,
            width,
            height,
            duration_ms,
            warning,
        })
    }
}

fn nal_payload(bytes: &[u8]) -> Option<&[u8]> {
    bytes
        .strip_prefix(&[0, 0, 0, 1])
        .or_else(|| bytes.strip_prefix(&[0, 0, 1]))
        .filter(|unit| !unit.is_empty())
}

fn fit((width, height): (u32, u32), (max_width, max_height): (u32, u32)) -> (u32, u32) {
    let scale = 1.0_f64
        .min(f64::from(max_width) / f64::from(width))
        .min(f64::from(max_height) / f64::from(height));
    let even = |size| ((f64::from(size) * scale) as u32 & !1).max(2);
    (even(width), even(height))
}

struct Pixels {
    dimensions: (u32, u32),
    yuv: YUVBuffer,
    packed: Vec<u8>,
    canvas: Vec<u8>,
}

impl Pixels {
    fn new(dimensions: (u32, u32)) -> Self {
        Self {
            dimensions,
            yuv: YUVBuffer::new(dimensions.0 as usize, dimensions.1 as usize),
            packed: Vec::new(),
            canvas: Vec::new(),
        }
    }

    fn convert(&mut self, frame: &VideoFrame) -> Result<&YUVBuffer> {
        let FrameData::Host(bytes) = &frame.data else {
            anyhow::bail!("无法访问录制画面数据")
        };
        let (width, height) = (frame.width as usize, frame.height as usize);
        let stride = frame.stride as usize;
        let row_bytes = width * 4;
        ensure!(
            frame.pixel_format == PixelFormat::Bgra8888
                && width >= 2
                && height >= 2
                && stride >= row_bytes
                && stride
                    .checked_mul(height - 1)
                    .and_then(|size| size.checked_add(row_bytes))
                    .is_some_and(|size| size <= bytes.len()),
            "录制画面格式或尺寸无效"
        );
        let tight = if stride == row_bytes {
            &bytes[..row_bytes * height]
        } else {
            self.packed.clear();
            self.packed.reserve(row_bytes * height);
            for row in 0..height {
                let start = row * stride;
                self.packed
                    .extend_from_slice(&bytes[start..start + row_bytes]);
            }
            &self.packed
        };
        let (out_width, out_height) = self.dimensions;
        let out = (out_width as usize, out_height as usize);
        if self.dimensions == (frame.width, frame.height) {
            self.yuv.read_bgra8(BgraSliceU8::new(tight, out));
            return Ok(&self.yuv);
        }
        let source = ImageBuffer::<Rgba<u8>, _>::from_raw(frame.width, frame.height, tight)
            .context("录制画面数据不完整")?;
        let (width, height) = fit((frame.width, frame.height), self.dimensions);
        let resized = image::imageops::resize(&source, width, height, FilterType::Triangle);
        let data = if (width, height) == self.dimensions {
            resized.as_raw()
        } else {
            self.canvas.resize(out.0 * out.1 * 4, 0);
            self.canvas.fill(0);
            let x = ((out_width - width) / 2) as usize;
            let y = ((out_height - height) / 2) as usize;
            for (row, pixels) in resized
                .as_raw()
                .chunks_exact(width as usize * 4)
                .enumerate()
            {
                let start = ((row + y) * out.0 + x) * 4;
                self.canvas[start..start + pixels.len()].copy_from_slice(pixels);
            }
            &self.canvas
        };
        self.yuv.read_bgra8(BgraSliceU8::new(data, out));
        Ok(&self.yuv)
    }
}
