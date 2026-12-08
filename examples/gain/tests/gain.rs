use nih_plug::prelude::*;
use plugin_webui_gain::{GainParams, SMOOTHING_MS, UI, apply};

#[test]
fn gain_runs_from_minus_60_to_plus_12_db_from_0() {
    let p = GainParams::default();
    assert_eq!(p.gain.default_plain_value(), 0.0);
    assert_eq!(p.gain.preview_plain(0.0), -60.0);
    assert_eq!(p.gain.preview_plain(1.0), 12.0);
    assert!((p.gain.default_normalized_value() - 60.0 / 72.0).abs() < 1e-6);
    assert_eq!(p.gain.normalized_value_to_string(p.gain.default_normalized_value(), true), "0.0 dB");
    assert_eq!(p.gain.normalized_value_to_string(0.0, true), "-60.0 dB");
}

#[test]
fn both_channels_get_the_same_gain_and_0_db_is_unity() {
    let p = GainParams::default();
    p.gain.smoothed.reset(0.0);
    let (mut l, mut r) = (vec![0.5f32; 64], vec![-0.25f32; 64]);
    apply(&p.gain.smoothed, &mut [&mut l, &mut r]);
    assert!(l.iter().all(|&x| x == 0.5) && r.iter().all(|&x| x == -0.25));

    p.gain.smoothed.reset(-6.0);
    let (mut l, mut r) = (vec![1.0f32; 8], vec![1.0f32; 8]);
    apply(&p.gain.smoothed, &mut [&mut l, &mut r]);
    assert_eq!(l, r);
    assert!((l[0] - util::db_to_gain(-6.0)).abs() < 1e-6);
}

#[test]
fn a_jump_in_gain_is_smoothed_over_20_ms() {
    let rate = 48_000.0;
    let p = GainParams::default();
    p.gain.smoothed.reset(0.0);
    // the host moves it from 0 dB to the bottom at once
    p.gain.smoothed.set_target(rate, -60.0);
    let n = (rate * SMOOTHING_MS / 1000.0) as usize;
    let mut out = vec![1.0f32; n + 100];
    apply(&p.gain.smoothed, &mut [&mut out]);
    // no step larger than a smooth ramp's, and there by the end of it
    let biggest = out.windows(2).map(|w| (w[0] - w[1]).abs()).fold(0.0, f32::max);
    assert!(biggest < 0.01, "largest step {biggest}");
    assert!(out.windows(2).all(|w| w[1] <= w[0]));
    assert!((out[n + 99] - util::db_to_gain(-60.0)).abs() < 1e-6);
    assert!(out[n / 2] > util::db_to_gain(-60.0) * 2.0);
}

#[test]
fn the_page_is_embedded_and_needs_nothing_from_outside() {
    let paths: Vec<_> = UI.iter().map(|a| a.path).collect();
    assert_eq!(paths, ["/index.html", "/style.css", "/app.js"]);
    for a in UI {
        let text = std::str::from_utf8(a.bytes).unwrap();
        assert!(!text.contains("http://") && !text.contains("https://") && !text.contains("//cdn"), "{} reaches outside", a.path);
    }
    let html = std::str::from_utf8(UI[0].bytes).unwrap();
    assert!(html.contains(r#"<script src="/__webui/client.js"></script>"#));
    // the CSP refuses inline code: scripts and styles come from files only
    assert_eq!(html.matches("<script").count(), html.matches("<script src=").count());
    assert!(!html.contains("<style") && !html.contains("style=") && !html.contains(" on"), "inline style or handler");
}
