// Copyright (c) the JPEG XL Project Authors. All rights reserved.
//
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

use std::fmt::Debug;
use std::marker::PhantomData;

use super::internal::RawImageBuffer;
use super::{RawImageRectMut, Rect};
use crate::image::ImageDataType;

/// Callback that transforms a horizontal span of `num_pixels` decoded pixels from planar `f32`
/// channel slices `src` into `dst`: `(x, y, src, dst)`, starting at output coordinates `(x, y)`.
///
/// Used when the channel's [`crate::api::JxlDataFormat`] is [`crate::api::JxlDataFormat::Custom`].
/// `src` contains one `&[f32]` slice of length `num_pixels` per channel (in
/// [`crate::api::JxlColorType`] order for the color buffer, or 1 slice for extra channels), and
/// `dst` has length `num_pixels * bytes_per_pixel`.
pub type JxlOutputTransform<'a> = dyn Fn(usize, usize, &[&[f32]], &mut [u8]) + Sync + 'a;

/// Receives a horizontal run of packed pixels at display coordinates `(x, y)`.
/// The bytes are valid only during the call. Calls can be concurrent and unordered.
/// A progressive flush may revisit pixels, as can successive animation frames.
pub type JxlPixelSink<'a> = dyn Fn(usize, usize, &[u8]) + Sync + 'a;

/// Receives completed rectangles in display pixels, relative to the output viewport.
pub type JxlRegionCallback<'a> = dyn Fn(Rect) + Sync + 'a;

#[derive(Clone, Copy)]
enum Target<'a> {
    Buffer(RawImageBuffer),
    Stream {
        size: (usize, usize),
        sink: &'a JxlPixelSink<'a>,
    },
}

pub struct JxlOutputBuffer<'a> {
    // Safety invariant: `self` has exclusive (write) access to the accessible bytes of a buffer target.
    inner: Target<'a>,
    region_callback: Option<&'a JxlRegionCallback<'a>>,
    transform: Option<&'a JxlOutputTransform<'a>>,
    _ph: PhantomData<&'a mut u8>,
}

impl Debug for JxlOutputBuffer<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JxlOutputBuffer")
            .field("byte_size", &self.byte_size())
            .field("streaming", &self.sink().is_some())
            .field("has_transform", &self.transform.is_some())
            .finish()
    }
}

impl<'a> JxlOutputBuffer<'a> {
    /// Creates a new JxlOutputBuffer from raw pointers.
    ///
    /// # Safety
    /// - `buf` must be valid for writes for all bytes in the range
    ///   `buf[i*bytes_between_rows..i*bytes_between_rows+bytes_per_row]` for all values of `i`
    ///   from `0` to `num_rows-1`.
    /// - `buf` must be initialized for all the bytes in these ranges.
    /// - The bytes in these ranges must not be accessed as long as the returned `Self` is in scope.
    /// - All the bytes in those ranges (and in between) must be part of the same allocated object.
    pub unsafe fn new_from_ptr(
        buf: *mut u8,
        num_rows: usize,
        bytes_per_row: usize,
        bytes_between_rows: usize,
    ) -> Self {
        JxlOutputBuffer {
            // SAFETY: the safety conditions on RawImageBuffer::new_from_ptr are strictly weaker.
            // We are promised write access to the underlying data, so our own safety invariant is
            // respected.
            inner: Target::Buffer(unsafe {
                RawImageBuffer::new_from_ptr(
                    buf.cast(),
                    num_rows,
                    bytes_per_row,
                    bytes_between_rows,
                )
            }),
            region_callback: None,
            transform: None,
            _ph: PhantomData,
        }
    }

    pub fn from_image_rect_mut(raw: RawImageRectMut<'a>) -> Self {
        Self {
            // Safety note: since `raw` has exclusive access to the data, we are just transferring
            // this access.
            inner: Target::Buffer(raw.data),
            region_callback: None,
            transform: None,
            _ph: PhantomData,
        }
    }

    pub fn new_with_stride(
        buf: &'a mut [u8],
        num_rows: usize,
        bytes_per_row: usize,
        byte_stride: usize,
    ) -> Self {
        assert_ne!(num_rows, 0);
        assert!(
            buf.len()
                >= byte_stride
                    .checked_mul(num_rows - 1)
                    .unwrap()
                    .checked_add(bytes_per_row)
                    .unwrap()
        );
        // SAFETY: The assert above guarantees that `buf` has enough space to satisfy the first
        // safety requirement, and the rest follow from borrowing from a &mut [].
        unsafe { Self::new_from_ptr(buf.as_mut_ptr(), num_rows, bytes_per_row, byte_stride) }
    }

    pub fn new(buf: &'a mut [u8], num_rows: usize, bytes_per_row: usize) -> Self {
        Self::new_with_stride(buf, num_rows, bytes_per_row, bytes_per_row)
    }

    /// Streams packed pixels without allocating a destination image. Use the same
    /// dimensions as [`Self::new`]. Each call delivers one or more pixels in the
    /// requested pixel format. Transposed orientations deliver one pixel at a time.
    /// The decoder still retains internal data required by the image and references.
    pub fn streaming(num_rows: usize, bytes_per_row: usize, sink: &'a JxlPixelSink<'a>) -> Self {
        Self {
            inner: Target::Stream {
                size: (bytes_per_row, num_rows),
                sink,
            },
            transform: None,
            region_callback: None,
            _ph: PhantomData,
        }
    }

    /// Reports completed output rectangles, including progressive updates.
    /// Calls may run concurrently. Collect coordinates here and access a borrowed
    /// destination only after processing has returned and the borrow has ended.
    pub fn with_region_callback(mut self, callback: &'a JxlRegionCallback<'a>) -> Self {
        self.region_callback = Some(callback);
        self
    }

    pub(crate) fn region_callback(&self) -> Option<&'a JxlRegionCallback<'a>> {
        self.region_callback
    }

    pub(crate) fn sink(&self) -> Option<&'a JxlPixelSink<'a>> {
        match self.inner {
            Target::Stream { sink, .. } => Some(sink),
            Target::Buffer(_) => None,
        }
    }

    /// Attaches a pixel transform to this [`JxlOutputBuffer`] for use with
    /// [`crate::api::JxlDataFormat::Custom`].
    pub fn with_transform(mut self, transform: &'a JxlOutputTransform<'a>) -> Self {
        self.transform = Some(transform);
        self
    }

    pub(crate) fn transform(&self) -> Option<&'a JxlOutputTransform<'a>> {
        self.transform
    }

    pub(crate) fn reborrow(lender: &'a mut JxlOutputBuffer<'_>) -> JxlOutputBuffer<'a> {
        // Safety note: this is effectively equivalent to a reborrow.
        Self {
            _ph: PhantomData,
            ..*lender
        }
    }

    pub(crate) fn typed_row_mut<T: ImageDataType>(&mut self, row: usize) -> &mut [T] {
        T::cast_slice_mut(self.row_mut(row))
    }

    pub(crate) fn row_mut(&mut self, row: usize) -> &mut [u8] {
        let Target::Buffer(inner) = &mut self.inner else {
            unreachable!("streaming writes use row scratch")
        };
        // SAFETY: we have write access to the data due to safety invariant.
        unsafe { inner.row_mut(row) }
    }

    pub fn byte_size(&self) -> (usize, usize) {
        match self.inner {
            Target::Buffer(inner) => inner.byte_size(),
            Target::Stream { size, .. } => size,
        }
    }

    /// # Safety
    /// The caller must guarantee that there are no outstanding lends
    /// of the provided `rect`.
    pub(crate) unsafe fn rect(&self, rect: Rect) -> JxlOutputBuffer<'_> {
        // Safety note: the return value borrows from `self`, so we are lending our memory to the
        // returned JxlOutputBuffer. The caller guarantees that the region identified by
        // `rect` does not overlap with other regions with outstanding borrows, so we have
        // exclusive access to that region.
        Self {
            inner: match self.inner {
                Target::Buffer(inner) => Target::Buffer(inner.rect(rect)),
                Target::Stream { size, sink } => {
                    rect.check_within(size);
                    Target::Stream {
                        size: rect.size,
                        sink,
                    }
                }
            },
            region_callback: self.region_callback,
            transform: self.transform,
            _ph: PhantomData,
        }
    }
}
