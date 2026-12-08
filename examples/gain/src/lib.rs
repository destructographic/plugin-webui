//! A stereo CLAP gain, −60 to +12 dB, whose editor is a page in the user's browser.

use std::num::NonZeroU32;
use std::sync::Arc;

use nih_plug::prelude::*;
use plugin_webui_nih::WebUiEditor;
use plugin_webui_nih::plugin_webui::{Asset, assets};

/// The editor's page, embedded.
pub static UI: &[Asset] = assets![
    "/index.html" => "../ui/index.html",
    "/style.css" => "../ui/style.css",
    "/app.js" => "../ui/app.js",
];

/// How long the gain takes to reach a new value (ms).
pub const SMOOTHING_MS: f32 = 20.0;

#[derive(Params)]
pub struct GainParams {
    /// dB. The ID is permanent: saved projects refer to it.
    #[id = "gain"]
    pub gain: FloatParam,
}

impl Default for GainParams {
    fn default() -> Self {
        Self {
            gain: FloatParam::new("Gain", 0.0, FloatRange::Linear { min: -60.0, max: 12.0 })
                .with_smoother(SmoothingStyle::Linear(SMOOTHING_MS))
                .with_step_size(0.1)
                .with_unit(" dB")
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
        }
    }
}

#[derive(Default)]
pub struct Gain {
    params: Arc<GainParams>,
}

/// Scales every channel by the smoothed gain, one step per sample frame. No allocation, no locks.
pub fn apply(gain_db: &Smoother<f32>, channels: &mut [&mut [f32]]) {
    let frames = channels.first().map_or(0, |c| c.len());
    for i in 0..frames {
        let g = util::db_to_gain(gain_db.next());
        for ch in channels.iter_mut() {
            ch[i] *= g;
        }
    }
}

impl Plugin for Gain {
    const NAME: &'static str = "plugin-webui Gain";
    const VENDOR: &'static str = "plugin-webui";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout { main_input_channels: NonZeroU32::new(2), main_output_channels: NonZeroU32::new(2), ..AudioIOLayout::const_default() }];

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        Some(Box::new(WebUiEditor::new(self.params.clone(), UI)))
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, _context: &mut impl ProcessContext<Self>) -> ProcessStatus {
        apply(&self.params.gain.smoothed, buffer.as_slice());
        ProcessStatus::Normal
    }
}

impl ClapPlugin for Gain {
    const CLAP_ID: &'static str = "dev.plugin-webui.gain";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Stereo gain with a browser editor");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Utility];
}

nih_export_clap!(Gain);
