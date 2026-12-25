# JPEG XL in Rust (`jxl-rs`)

[![CI](https://github.com/libjxl/jxl-rs/actions/workflows/post_merge.yml/badge.svg)](https://github.com/libjxl/jxl-rs/actions/workflows/post_merge.yml)
[![Crates.io](https://img.shields.io/crates/v/jxl.svg)](https://crates.io/crates/jxl)
[![Docs.rs](https://docs.rs/jxl/badge.svg)](https://docs.rs/jxl)
[![Discord](https://img.shields.io/discord/794206087879852103?label=Discord&logo=discord)](https://discord.gg/DqkQgDRTFu)

<img src="https://raw.githubusercontent.com/libjxl/libjxl/main/doc/jxl.svg" width="100" align="right" alt="JXL logo">

`jxl-rs` is a high-performance, conforming, and memory-safe JPEG XL decoder
written in Rust.

It is the JPEG XL decoder implementation used in **Google Chrome / Chromium**
and **Mozilla Firefox**.

JPEG XL was standardized in 2022 as [ISO/IEC 18181](https://jpeg.org/jpegxl/workplan.html).
While [`libjxl`](https://github.com/libjxl/libjxl) (C++) is the official ISO/IEC
18181-4 reference software, `jxl-rs` is a pure-Rust implementation
developed within the JPEG XL project. It is not (yet) an official reference
implementation, it aims for full specification conformance, memory safety, and
high decoding performance across diverse hardware architectures.

The performance of `jxl-rs` closely matches (and sometimes exceeds) the C++ reference
implementation, while having improved support for progressive rendering and lower
memory requirements.

## Safety

The vast majority of the code uses safe Rust. Where `unsafe` is needed for
performance benefits (including SIMD), we require unsafe code to have extensive
safety comments and to be reviewed by a non-author Unsafe Rust expert.

## Workspace Crates

- [`jxl`](jxl/): Core JPEG XL decoder library.
- [`jxl-gainmap`](jxl-gainmap/): Parser helpers for HDR gain map boxes.
- [`jxl-image-rs-integration`](jxl-image-rs-integration/): Integration for the `image` crate.
- [`jxl_cli`](jxl_cli/): CLI decoding and benchmarking tool.
- [`jxl_cms`](jxl_cms/), [`jxl_simd`](jxl_simd/), [`jxl_transforms`](jxl_transforms/), [`jxl_macros`](jxl_macros/): Internal crates for color management, SIMD acceleration, transforms, and macros.

## Usage

```bash
# Build
cargo build --release --bin jxl_cli

# Decode an image (PNG, PPM, PGM, APNG, EXR)
target/release/jxl_cli input.jxl output.png

# Print image metadata
target/release/jxl_cli input.jxl --info

# Benchmark decoding speed
target/release/jxl_cli input.jxl --speedtest --num-reps 10
```

The `jxl` crate is also available on [crates.io](https://crates.io/crates/jxl)
for use as a library.

### Streaming output in this fork

After `Event::BasicInfo`, select a pixel format. At `Event::FrameHeader`,
create a streaming target using the output height and packed bytes per row.
Pass it to each subsequent `process` or `flush_pixels` call for that frame.
For example, with `JxlPixelFormat::rgba8` selected,

```rust
use jxl::api::JxlOutputBuffer;

fn rgba_target<'a>(
    width: usize,
    height: usize,
    write: &'a (dyn Fn(usize, usize, &[u8]) + Sync),
) -> JxlOutputBuffer<'a> {
    JxlOutputBuffer::streaming(height, width * 4, write)
}
```

The callback receives `(x, y, bytes)` for a horizontal span in display
coordinates relative to the cropped output. Each span contains whole pixels.
Transposed orientations deliver one pixel at a time. Consume the bytes during
the call or copy them before returning. Workers may call the sink concurrently
and in any order. Progressive flushes can overwrite earlier results.
Scratch storage scales with the packed row width of each active region.
Decoder state, reference frames and blending can still require image-sized storage.

For applications that keep a framebuffer, attach
`with_region_callback(&report)` to a regular output buffer. The callback
receives a `jxl::image::Rect` after a region is written. Collect the rectangles
and read the pixels after the decoder returns and the mutable borrow ends.
This also works on streaming targets.

For throughput with a parallel runner and small input chunks, set
`JxlDecoderOptions::parallel_group_batching = true` before creating the decoder.
The default is eager decoding. Batching may delay the first pixels until
more groups arrive. It releases pending work on explicit flush or frame
completion, and stops waiting at two groups per worker (up to 32 groups)
or 1 MiB of newly completed high-frequency sections. While work is deferred,
`bytes_needed_for_status` can return `Unknown`.

The [streaming example](jxl_cli/examples/streaming.rs) verifies span coverage
and pixels against ordinary RGBA8 output on a directory of stills, then times
files larger than 64 KiB. It uses four workers, one warm-up and five timed
runs per mode. The timed sink consumes spans without storing them.

```bash
cargo run --release -p jxl_cli --example streaming -- path/to/stills
cargo test --release -p jxl --test streaming
```

### `image` crate integration

Add the integration crate and register the JPEG XL decoder before using
`image`'s format-agnostic loading APIs:

```toml
[dependencies]
image = "0.25"
jxl-image-rs-integration = "0.9"
```

```rust
jxl_image_rs_integration::register_image_decoding_hook();

let decoded = image::open("input.jxl")?;
# Ok::<(), image::ImageError>(())
```

Registration enables both `.jxl` extension handling and automatic detection
of bare codestreams and JPEG XL containers.

### HDR gain map boxes

Use [`jxl-gainmap`](jxl-gainmap/) and its `JxlGainMap` type to parse a captured
`jhgm` payload. See the crate README for usage.

## Testing

```bash
# Run workspace tests
cargo test --release --all

# Run Shuttle concurrency tests
cargo test --release --features shuttle shuttle
```

To run property-based tests with extended budget:
```bash
ARBTEST_BUDGET_MS=10000 cargo test --release --all
SHUTTLE_ITERATIONS=100 cargo nextest run --features shuttle -- shuttle
```

## Conformance & Bug Reports

We strive to decode all conformant JPEG XL bitstreams correctly. If
you encounter an image that decodes with the reference implementation
`djxl` (from [`libjxl`](https://github.com/libjxl/libjxl)) but
fails or renders incorrectly with `jxl-rs`, please [open an
issue](https://github.com/libjxl/jxl-rs/issues/new).

## Community & Contact

- **Main C++ Repository**: [libjxl/libjxl](https://github.com/libjxl/libjxl)
- **Discord**: Join the [JPEG XL Discord Server](https://discord.gg/DqkQgDRTFu)
- **JPEG XL Website**: [jpeg.org/jpegxl](https://jpeg.org/jpegxl) & [jpegxl.info](https://jpegxl.info)
- **Contributing**: Please see [CONTRIBUTING.md](CONTRIBUTING.md) for contribution guidelines and CLA requirements.
