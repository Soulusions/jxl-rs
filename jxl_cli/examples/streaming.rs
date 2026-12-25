// Copyright (c) the JPEG XL Project Authors. All rights reserved.
//
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

// Validate packed RGBA8 spans against direct output, then compare four-worker
// decoding modes with 64 KiB input chunks. No I/O or validation in the timer.
use jxl::api as rs;
use rayon::prelude::*;
use std::{fs, time::Instant};

struct Runner(rayon::ThreadPool);

impl rs::JxlParallelRunner for Runner {
    fn run(&mut self, n: usize, f: &rs::JxlParallelRunnerFun<'_>) -> jxl::error::Result<()> {
        self.0.install(|| (0..n).into_par_iter().try_for_each(f))
    }
    fn num_threads(&self) -> usize {
        self.0.current_num_threads()
    }
}

const CHUNK: usize = 65536;

fn rust_decode(
    data: &[u8],
    pool: &mut Runner,
    sink: Option<&rs::JxlPixelSink>,
    batch: bool,
) -> Vec<u8> {
    let mut opt = rs::JxlDecoderOptions::default();
    opt.parallel_group_batching = batch;
    let mut dec = rs::JxlDecoder::new(opt);
    let mut end = CHUNK.min(data.len());
    let mut input = &data[..end];
    let mut pixels = Vec::new();
    let mut output = None;
    loop {
        match dec
            .process(
                &mut input,
                output.as_mut().map(std::slice::from_mut),
                Some(pool),
            )
            .unwrap()
        {
            rs::Event::BasicInfo => {
                let info = dec.basic_info().unwrap();
                let (w, h) = info.size;
                dec.set_pixel_format(rs::JxlPixelFormat::rgba8(info.extra_channels.len()))
                    .unwrap();
                output = Some(if let Some(sink) = sink {
                    rs::JxlOutputBuffer::streaming(h, w * 4, sink)
                } else {
                    pixels = vec![0; w * h * 4];
                    rs::JxlOutputBuffer::new(&mut pixels, h, w * 4)
                });
            }
            rs::Event::NeedMoreInput { .. } => {
                assert!(end < data.len(), "truncated input");
                let consumed = end - input.len();
                end = (end + CHUNK).min(data.len());
                input = &data[consumed..end];
            }
            rs::Event::FrameHeader => {}
            rs::Event::FrameComplete {
                has_more_frames: false,
            } => return pixels,
            other => panic!("expected a still image, got {other:?}"),
        }
    }
}

fn main() {
    let mut pool = Runner(
        rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap(),
    );
    let mut paths: Vec<_> = fs::read_dir(
        std::env::args_os()
            .nth(1)
            .expect("directory containing JPEG XL stills"),
    )
    .unwrap()
    .map(|p| p.unwrap().path())
    .filter(|p| p.extension().is_some_and(|s| s == "jxl"))
    .collect();
    assert!(!paths.is_empty(), "expected .jxl still images");
    paths.sort();
    println!("image,bytes,eager_ms,batched_ms,sink_ms");
    for (i, path) in paths.iter().enumerate() {
        let data = fs::read(path).unwrap();
        let reference = rust_decode(&data, &mut pool, None, false);
        assert!(reference == rust_decode(&data, &mut pool, None, true));
        let mut dec = rs::JxlDecoder::new(Default::default());
        assert_eq!(
            dec.process(&mut &data[..], None, None).unwrap(),
            rs::Event::BasicInfo
        );
        let (w, h) = dec.basic_info().unwrap().size;
        let visits = std::sync::Mutex::new(vec![false; w * h]);
        let check = |x: usize, y: usize, bytes: &[u8]| {
            assert_eq!(bytes.len() % 4, 0);
            let n = bytes.len() / 4;
            assert!(n > 0 && x + n <= w && y < h);
            let start = y * w + x;
            assert!(bytes == &reference[start * 4..(start + n) * 4]);
            for pixel in &mut visits.lock().unwrap()[start..start + n] {
                assert!(!*pixel);
                *pixel = true;
            }
        };
        rust_decode(&data, &mut pool, Some(&check), true);
        assert!(visits.into_inner().unwrap().iter().all(|v| *v));
        if data.len() <= CHUNK {
            continue;
        }
        let discard = |x: usize, y: usize, b: &[u8]| {
            std::hint::black_box((x, y, b));
        };
        let mut ms = [[0.; 5]; 3];
        for round in 0..6 {
            for j in 0..3 {
                let mode = (i + j + round) % 3;
                let start = Instant::now();
                let out = rust_decode(
                    &data,
                    &mut pool,
                    if mode == 2 { Some(&discard) } else { None },
                    mode != 0,
                );
                let elapsed = start.elapsed().as_secs_f64() * 1000.;
                if round > 0 {
                    ms[mode][round - 1] = elapsed;
                }
                std::hint::black_box(out);
            }
        }
        print!(
            "{},{}",
            path.file_stem().unwrap().to_string_lossy(),
            data.len()
        );
        for mut samples in ms {
            samples.sort_by(f64::total_cmp);
            print!(",{:.4}", samples[2]);
        }
        println!();
    }
}
