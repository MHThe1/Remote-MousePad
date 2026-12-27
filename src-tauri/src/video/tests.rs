use super::*;

/// Both ends of a connection in memory: what the phone offers, and what we pick from it.
fn negotiate(offered: &[(u8, u32)]) -> Option<Profile> {
    let mut phone_config = RtcConfig::new().clear_codecs();
    for &(pt, profile) in offered {
        phone_config.codec_config().add_h264(pt.into(), Some((pt + 1).into()), true, profile);
    }
    let mut phone = phone_config.build(Instant::now());
    let mut changes = phone.sdp_api();
    let mid = changes.add_media(str0m::media::MediaKind::Video, Direction::RecvOnly, None, None, None);
    let (offer, _) = changes.apply().unwrap();

    let mut pc = configure(10_000_000).build(Instant::now());
    pc.sdp_api().accept_offer(offer).ok()?;
    choose_codec(&mut pc, mid).map(|(_, profile)| profile)
}

#[test]
fn the_best_profile_the_phone_can_play_is_used() {
    assert_eq!(negotiate(&[(96, 0x42e01f), (98, 0x64001f)]), Some(Profile::High), "Android");
    assert_eq!(negotiate(&[(96, 0x640c1f), (98, 0x42e01f)]), Some(Profile::High), "iPhone");
    assert_eq!(negotiate(&[(96, 0x42e01f)]), Some(Profile::Baseline));
    assert_eq!(negotiate(&[]), None, "no H.264 at all");
}

#[test]
fn higher_quality_settings_never_lower_a_limit() {
    let all = [StreamQuality::Saver, StreamQuality::Balanced, StreamQuality::Sharp].map(limits);
    for pair in all.windows(2) {
        assert!(pair[0].0 < pair[1].0 && pair[0].1 <= pair[1].1 && pair[0].2 < pair[1].2);
    }
}

#[test]
fn a_slow_connection_gets_a_smaller_picture_at_once_and_a_bigger_one_when_it_lasts() {
    let start = Instant::now();
    let at = |seconds: f32| start + Duration::from_secs_f32(seconds);
    let mut limit = WidthLimit::new(6_000_000);
    assert_eq!(limit.update(6_000_000, at(0.0)), usize::MAX);
    assert_eq!(limit.update(1_500_000, at(0.1)), 1280, "slower: smaller at once");
    assert_eq!(limit.update(700_000, at(0.2)), 960);

    assert_eq!(limit.update(6_000_000, at(1.0)), 960, "faster: not yet");
    assert_eq!(limit.update(900_000, at(3.0)), 960, "a dip starts the wait again");
    assert_eq!(limit.update(6_000_000, at(3.5)), 960);
    assert_eq!(limit.update(6_000_000, at(6.0)), 960);
    assert_eq!(limit.update(6_000_000, at(6.6)), usize::MAX);
}

#[test]
fn a_bitrate_around_a_step_does_not_flip_the_size() {
    let start = Instant::now();
    let mut limit = WidthLimit::new(1_900_000);
    for second in 0..60 {
        let bitrate = if second % 2 == 0 { 2_200_000 } else { 1_900_000 };
        assert_eq!(limit.update(bitrate, start + Duration::from_secs(second)), 1280);
    }
}

/// How long each step takes for this PC's own screen. Needs a screen that is changing, or it
/// only measures the first picture: `cargo test --release video_speed -- --ignored --nocapture`
#[test]
#[ignore = "a measurement, not a test"]
fn video_speed() {
    let monitor = xcap::Monitor::all().unwrap().into_iter().next().unwrap();
    let (width, height) = (monitor.width().unwrap(), monitor.height().unwrap());
    let rect = MonitorRect { x: monitor.x().unwrap(), y: monitor.y().unwrap(), width, height };
    let _mf = MediaFoundation::start().unwrap();
    let mut picture = Nv12::new(width as usize & !1, height as usize & !1);
    let mut source = ScreenSource::new(rect, 0);
    let mut encoder = Encoder::new(Settings {
        width: picture.width,
        height: picture.height,
        fps: 60,
        bitrate: 12_000_000,
        profile: Profile::High,
    })
    .unwrap();
    println!("{width}x{height}, {}", encoder.name);
    let started = Instant::now();
    let (mut grabs, mut encodes, mut sizes) = (Vec::new(), Vec::new(), Vec::new());
    while started.elapsed() < Duration::from_secs(4) {
        // Not waiting: a grab that finds a change then takes only as long as the work does.
        let before = Instant::now();
        let grab = source.grab(Duration::ZERO, &mut picture);
        if grab == Grab::New {
            grabs.push(before.elapsed());
        }
        let before = Instant::now();
        for out in encoder.encode(&picture, started.elapsed(), false).unwrap() {
            encodes.push(before.elapsed());
            sizes.push(out.len());
        }
        std::thread::sleep(Duration::from_millis(12));
    }
    let report = |name: &str, times: &mut Vec<Duration>| {
        times.sort();
        if let (Some(middle), Some(worst)) = (times.get(times.len() / 2), times.last()) {
            println!("{name}: {} times, median {middle:.1?}, worst {worst:.1?}", times.len());
        }
    };
    report("capture + convert", &mut grabs);
    report("encode", &mut encodes);
    println!("first picture {} KB, then {} KB on average", sizes[0] / 1024,
        sizes[1..].iter().sum::<usize>() / sizes.len() / 1024);
}
