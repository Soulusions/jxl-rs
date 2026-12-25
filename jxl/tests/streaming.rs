// Copyright (c) the JPEG XL Project Authors. All rights reserved.
//
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

#![cfg(not(any(feature = "shuttle", target_family = "wasm")))]

use jxl::api::*;
use jxl::image::Rect;
use std::sync::Mutex;

struct Workers;

impl JxlParallelRunner for Workers {
    fn num_threads(&self) -> usize {
        4
    }

    fn run(&mut self, n: usize, f: &JxlParallelRunnerFun<'_>) -> jxl::error::Result<()> {
        std::thread::scope(|scope| {
            let jobs: Vec<_> = (0..n).map(|i| scope.spawn(move || f(i))).collect();
            for job in jobs {
                job.join().unwrap()?;
            }
            Ok(())
        })
    }
}

fn compare(data: &[u8], chunk: usize, flush: bool, crop: bool, wide: bool) {
    let mut baseline = JxlDecoder::new(Default::default());
    let mut options = JxlDecoderOptions::default();
    options.parallel_group_batching = true;
    let mut streamed = JxlDecoder::new(options);
    let mut full = data;
    let mut end = chunk.min(data.len());
    let mut input = &data[..end];
    let mut updates = 0;
    let mut expected = Vec::new();
    let mut actual = Mutex::new(Vec::new());
    let mut spans = Mutex::new(Vec::<u8>::new());
    let mut regions = Mutex::new(Vec::<u8>::new());
    let (mut w, mut h) = (0, 0);
    let bpp = if wide { 8 } else { 4 };
    let mut active = false;
    loop {
        let sink = |x: usize, y: usize, bytes: &[u8]| {
            assert!(!bytes.is_empty());
            assert_eq!(bytes.len() % bpp, 0);
            let n = bytes.len() / bpp;
            assert!(x + n <= w && y < h);
            let i = y * w + x;
            actual.lock().unwrap()[i * bpp..(i + n) * bpp].copy_from_slice(bytes);
            for count in &mut spans.lock().unwrap()[i..i + n] {
                *count += 1;
            }
        };
        let report = |rect: Rect| {
            rect.check_within((w, h));
            let mut visits = regions.lock().unwrap();
            for y in rect.origin.1..rect.end().1 {
                for x in rect.origin.0..rect.end().0 {
                    visits[y * w + x] += 1;
                }
            }
        };
        let mut out = active
            .then(|| JxlOutputBuffer::streaming(h, w * bpp, &sink).with_region_callback(&report));
        let event = streamed
            .process(
                &mut input,
                out.as_mut().map(std::slice::from_mut),
                Some(&mut Workers),
            )
            .unwrap();
        if let Event::NeedMoreInput { .. } = event {
            if flush
                && let Some(buf) = &mut out
                && streamed
                    .flush_pixels(std::slice::from_mut(buf), Some(&mut Workers))
                    .unwrap()
            {
                updates += 1;
            }
            assert!(end < data.len());
            let start = end - input.len();
            end = (end + chunk).min(data.len());
            input = &data[start..end];
            continue;
        }
        let mut direct = active.then(|| JxlOutputBuffer::new(&mut expected, h, w * bpp));
        assert_eq!(
            baseline
                .process(&mut full, direct.as_mut().map(std::slice::from_mut), None)
                .unwrap(),
            event
        );
        match event {
            Event::BasicInfo => {
                for dec in [&mut baseline, &mut streamed] {
                    let ec = dec.basic_info().unwrap().extra_channels.len();
                    dec.set_pixel_format(if wide {
                        JxlPixelFormat::rgba16(ec)
                    } else {
                        JxlPixelFormat::rgba8(ec)
                    })
                    .unwrap();
                    if crop {
                        dec.set_downsampling_shift(1).unwrap();
                        dec.set_crop_region(Some(Rect {
                            origin: (2, 4),
                            size: (77, 51),
                        }))
                        .unwrap();
                    }
                }
                (w, h) = streamed.basic_info().unwrap().size;
            }
            Event::FrameHeader => {
                expected = vec![0; w * h * bpp];
                actual = Mutex::new(vec![0; w * h * bpp]);
                spans = Mutex::new(vec![0; w * h]);
                regions = Mutex::new(vec![0; w * h]);
                active = true;
            }
            Event::FrameComplete { has_more_frames } => {
                assert!(expected == *actual.lock().unwrap(), "pixel mismatch");
                let visits = spans.lock().unwrap();
                assert!(
                    visits.iter().all(|&n| n == 1 || (flush && n > 0)),
                    "incomplete or duplicate output"
                );
                assert!(
                    *visits == *regions.lock().unwrap(),
                    "region coverage differs from spans"
                );
                if !has_more_frames {
                    break;
                }
                active = false;
            }
            _ => panic!("unexpected {event:?}"),
        }
    }
    if flush {
        assert!(updates > 0);
    }
}

#[test]
fn orientations_and_alpha() {
    for name in [
        "orientation1_identity",
        "orientation2_flip_horizontal",
        "orientation3_rotate_180",
        "orientation4_flip_vertical",
        "orientation5_transpose",
        "orientation6_rotate_90_cw",
        "orientation7_anti_transpose",
        "orientation8_rotate_90_ccw",
        "3x3a_srgb_lossless",
        "gray_alpha_lossless",
        "cropped_traffic_light",
        "animation_seek_sprite_sheets",
    ] {
        let data = std::fs::read(format!("resources/test/{name}.jxl")).unwrap();
        compare(&data, 7, false, false, false);
        compare(&data, 13, false, false, true);
    }
}

#[test]
fn incremental_parallel() {
    let data = include_bytes!("../resources/test/green_queen_modular_e3.jxl");
    compare(data, 16384, false, false, false);
    compare(data, 8192, false, true, true);
}

#[test]
fn progressive_flush() {
    let data = include_bytes!("../resources/test/progressive_ac.jxl");
    compare(data, 32768, true, false, false);
}

#[test]
fn transformed_spans_and_buffer_regions() {
    // Encode display coordinates into a custom pixel so a transpose or
    // buffer offset error cannot hide behind solid-color input.
    for stream in [false, true] {
        let mut dec = JxlDecoder::new(Default::default());
        let mut input = &include_bytes!("../resources/test/orientation6_rotate_90_cw.jxl")[..];
        assert_eq!(
            dec.process(&mut input, None, None).unwrap(),
            Event::BasicInfo
        );
        let info = dec.basic_info().unwrap();
        let (w, h) = info.size;
        let mut format = JxlPixelFormat::rgba8(info.extra_channels.len());
        format.color_data_format = Some(JxlDataFormat::Custom { bytes_per_pixel: 2 });
        dec.set_pixel_format(format).unwrap();
        assert_eq!(
            dec.process(&mut input, None, None).unwrap(),
            Event::FrameHeader
        );
        let mut pixels = vec![0; 2 * w * h];
        let count = Mutex::new(0);
        let reported = Mutex::new(0);
        let validate = |x: usize, y: usize, bytes: &[u8]| {
            for (i, p) in bytes.as_chunks::<2>().0.iter().enumerate() {
                assert_eq!(*p, [(x + i) as u8, y as u8]);
            }
            *count.lock().unwrap() += bytes.len() / 2;
        };
        let report = |r: Rect| {
            r.check_within((w, h));
            *reported.lock().unwrap() += r.size.0 * r.size.1;
        };
        let out = if stream {
            JxlOutputBuffer::streaming(h, w * 2, &validate)
        } else {
            JxlOutputBuffer::new(&mut pixels, h, w * 2)
        }
        .with_region_callback(&report)
        .with_transform(&|x, y, _, dst| {
            for (i, p) in dst.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                *p = [(x + i) as u8, y as u8];
            }
        });
        assert_eq!(
            dec.process(&mut input, Some(&mut [out]), None).unwrap(),
            Event::FrameComplete {
                has_more_frames: false
            }
        );
        if !stream {
            for (y, row) in pixels.chunks_exact(2 * w).enumerate() {
                validate(0, y, row);
            }
        }
        assert_eq!(count.into_inner().unwrap(), w * h);
        assert_eq!(reported.into_inner().unwrap(), w * h);
    }
}

#[test]
fn fused_rgba_matches_separate_conversion_across_resets() {
    // BGRA uses a different channel order and therefore the unfused pipeline.
    let mut dec = JxlDecoder::new(Default::default());
    for name in [
        "3x3a_srgb_lossy",
        "green_queen_vardct_e3",
        "3x3_srgb_lossy",
        "progressive_ac",
    ] {
        let data = std::fs::read(format!("resources/test/{name}.jxl")).unwrap();
        let mut render = |order| {
            dec.reset();
            let mut input = data.as_slice();
            assert_eq!(
                dec.process(&mut input, None, None).unwrap(),
                Event::BasicInfo
            );
            let info = dec.basic_info().unwrap();
            let (w, h) = info.size;
            let mut format = JxlPixelFormat::rgba8(info.extra_channels.len());
            format.color_type = order;
            dec.set_pixel_format(format).unwrap();
            assert_eq!(
                dec.process(&mut input, None, None).unwrap(),
                Event::FrameHeader
            );
            let mut pixels = vec![0; w * h * 4];
            let out = JxlOutputBuffer::new(&mut pixels, h, w * 4);
            assert_eq!(
                dec.process(&mut input, Some(&mut [out]), Some(&mut Workers))
                    .unwrap(),
                Event::FrameComplete {
                    has_more_frames: false
                }
            );
            pixels
        };
        let rgba = render(JxlColorType::Rgba);
        let mut bgra = render(JxlColorType::Bgra);
        for p in bgra.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        assert!(rgba == bgra, "mismatched RGBA for {name}");
    }
}
