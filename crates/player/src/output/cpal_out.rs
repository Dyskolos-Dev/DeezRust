//! The real output, through cpal (WASAPI shared mode on Windows).
//!
//! The device's own mix format (rate, channels, sample type) is used; the engine resamples to
//! that rate. Exclusive mode is not available: cpal does not expose WASAPI exclusive streams,
//! so `Audio::exclusive_mode` is ignored.
use super::{Backend, OutputEvent, OutputParams, Sink};
use crate::error::{PlayerError, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample, StreamConfig, I24};
use crossbeam_channel::Sender;

/// An output device, as listed for the settings page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputDevice {
    /// The name to store in `Audio::output_device`.
    pub name: String,
    pub is_default: bool,
}

fn device_name(device: &cpal::Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_string())
}

/// The output devices available now.
pub fn output_devices() -> Result<Vec<OutputDevice>> {
    let host = cpal::default_host();
    let default = host.default_output_device().and_then(|d| device_name(&d));
    let devices = host
        .output_devices()
        .map_err(|e| PlayerError::Output(e.to_string()))?;
    Ok(devices
        .filter_map(|d| device_name(&d))
        .map(|name| OutputDevice {
            is_default: default.as_deref() == Some(name.as_str()),
            name,
        })
        .collect())
}

pub(crate) struct CpalOutput {
    host: cpal::Host,
    prepared: Option<(cpal::Device, cpal::SupportedStreamConfig)>,
    stream: Option<cpal::Stream>,
}

impl CpalOutput {
    pub(crate) fn new() -> Self {
        Self {
            host: cpal::default_host(),
            prepared: None,
            stream: None,
        }
    }

    fn find(&self, name: &str) -> Option<cpal::Device> {
        self.host
            .output_devices()
            .ok()?
            .find(|d| device_name(d).as_deref() == Some(name))
    }
}

impl Backend for CpalOutput {
    fn prepare(&mut self, device: Option<&str>) -> Result<OutputParams> {
        self.close();
        let dev = match device {
            Some(name) => self
                .find(name)
                .ok_or_else(|| PlayerError::Output(format!("device \"{name}\" not found")))?,
            None => self
                .host
                .default_output_device()
                .ok_or_else(|| PlayerError::Output("no output device".into()))?,
        };
        let config = dev
            .default_output_config()
            .map_err(|e| PlayerError::Output(e.to_string()))?;
        let params = OutputParams {
            sample_rate: config.sample_rate(),
            device_name: device_name(&dev).unwrap_or_else(|| "Unknown device".into()),
        };
        self.prepared = Some((dev, config));
        Ok(params)
    }

    fn start(&mut self, sink: Sink, events: Sender<OutputEvent>) -> Result<()> {
        let (dev, supported) = self
            .prepared
            .take()
            .ok_or_else(|| PlayerError::Output("no device prepared".into()))?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let stream = match format {
            SampleFormat::F32 => build::<f32>(&dev, config, sink, events),
            SampleFormat::F64 => build::<f64>(&dev, config, sink, events),
            SampleFormat::I16 => build::<i16>(&dev, config, sink, events),
            SampleFormat::I24 => build::<I24>(&dev, config, sink, events),
            SampleFormat::I32 => build::<i32>(&dev, config, sink, events),
            SampleFormat::I64 => build::<i64>(&dev, config, sink, events),
            SampleFormat::I8 => build::<i8>(&dev, config, sink, events),
            SampleFormat::U8 => build::<u8>(&dev, config, sink, events),
            SampleFormat::U16 => build::<u16>(&dev, config, sink, events),
            SampleFormat::U32 => build::<u32>(&dev, config, sink, events),
            SampleFormat::U64 => build::<u64>(&dev, config, sink, events),
            other => Err(PlayerError::Output(format!(
                "unsupported sample format {other}"
            ))),
        }?;
        stream
            .play()
            .map_err(|e| PlayerError::Output(e.to_string()))?;
        self.stream = Some(stream);
        Ok(())
    }

    fn close(&mut self) {
        self.stream = None;
        self.prepared = None;
    }

    fn device_exists(&self, name: &str) -> bool {
        self.find(name).is_some()
    }
}

fn build<T>(
    device: &cpal::Device,
    config: StreamConfig,
    mut sink: Sink,
    events: Sender<OutputEvent>,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels.max(1) as usize;
    let mut scratch = vec![0f32; 2 * 8192];
    let data = move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
        let frames = data.len() / channels;
        if scratch.len() < frames * 2 {
            scratch.resize(frames * 2, 0.0);
        }
        let stereo = &mut scratch[..frames * 2];
        sink.render(stereo);
        for (out, st) in data
            .chunks_exact_mut(channels)
            .zip(stereo.as_chunks::<2>().0.iter())
        {
            if channels == 1 {
                out[0] = T::from_sample((st[0] + st[1]) * 0.5);
            } else {
                out[0] = T::from_sample(st[0]);
                out[1] = T::from_sample(st[1]);
                for s in &mut out[2..] {
                    *s = T::EQUILIBRIUM;
                }
            }
        }
    };
    let error = move |err: cpal::Error| {
        let event = match err.kind() {
            ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated => {
                OutputEvent::Lost(err.to_string())
            }
            ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {
                tracing::debug!("audio output: {err}");
                return;
            }
            _ => OutputEvent::Error(err.to_string()),
        };
        let _ = events.send(event);
    };
    device
        .build_output_stream::<T, _, _>(config, data, error, None)
        .map_err(|e| PlayerError::Output(e.to_string()))
}
