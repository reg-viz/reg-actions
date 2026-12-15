use image_diff_rs::{diff, DiffOption, DiffOutput, EncodeFormat};
use std::{cell::RefCell, io::Cursor};

// One instance per pair. The host only writes into the buffer returned by allocate.
thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[no_mangle]
pub extern "C" fn allocate(size: usize) -> *mut u8 {
    INPUT.with_borrow_mut(|bytes| {
        bytes.resize(size, 0);
        bytes.as_mut_ptr()
    })
}

fn oversized(bytes: &[u8]) -> bool {
    image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_dimensions().ok())
        .is_some_and(|(w, h)| w > 16383 || h > 16383)
}

#[no_mangle]
pub extern "C" fn needs_png() -> u32 {
    INPUT.with_borrow(|bytes| oversized(bytes) as u32)
}

#[no_mangle]
pub extern "C" fn compare(split: usize, threshold: f32, antialias: u32, png: u32) -> u64 {
    INPUT.with_borrow(|bytes| {
        let (a, b) = bytes.split_at(split);
        let format = if png != 0 {
            EncodeFormat::Png
        } else {
            EncodeFormat::Webp
        };
        let options = DiffOption {
            threshold: Some(threshold),
            include_anti_alias: Some(antialias != 0),
            encode_format: Some(format),
        };
        match diff(a, b, &options) {
            Err(_) => 0,
            Ok(DiffOutput::Eq) => 1,
            Ok(DiffOutput::NotEq {
                diff_count,
                width,
                height,
                diff_image,
            }) => {
                // Both buffers live until the host drops this instance.
                let data = diff_image.leak();
                let header = Box::leak(Box::new([
                    width,
                    height,
                    diff_count as u32,
                    data.as_ptr() as u32,
                    data.len() as u32,
                ]));
                header.as_ptr() as u64
            }
        }
    })
}
