use std::ffi::c_void;
use std::path::Path;
use std::ptr::NonNull;

use feed::platform::Convert;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_foundation::{NSData, NSDictionary, NSMutableData, NSNumber, NSString};

const UNREADABLE: &str = "This picture's format can't be read on the phone.";
const PNG_EDGE: u32 = 4096;

type Options = NSDictionary<NSString, AnyObject>;

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    static kCGImageSourceCreateThumbnailFromImageAlways: &'static NSString;
    static kCGImageSourceCreateThumbnailWithTransform: &'static NSString;
    static kCGImageSourceThumbnailMaxPixelSize: &'static NSString;
    static kCGImageDestinationLossyCompressionQuality: &'static NSString;

    fn CGImageSourceCreateWithData(data: &NSData, options: Option<&Options>) -> *mut c_void;
    fn CGImageSourceGetPrimaryImageIndex(source: *const c_void) -> usize;
    fn CGImageSourceCreateThumbnailAtIndex(source: *const c_void, index: usize, options: &Options) -> *mut c_void;
    fn CGImageDestinationCreateWithData(data: &NSMutableData, kind: &NSString, count: usize, options: Option<&Options>) -> *mut c_void;
    fn CGImageDestinationAddImage(destination: *const c_void, image: *const c_void, options: &Options);
    fn CGImageDestinationFinalize(destination: *const c_void) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: *const c_void);
}

struct Owned(NonNull<c_void>);

impl Owned {
    fn new(value: *mut c_void) -> Result<Owned, String> {
        NonNull::new(value).map(Owned).ok_or_else(|| UNREADABLE.into())
    }

    fn get(&self) -> *const c_void {
        self.0.as_ptr()
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.get()) };
    }
}

fn options(pairs: &[(&NSString, &AnyObject)]) -> Retained<Options> {
    let (keys, values): (Vec<&NSString>, Vec<&AnyObject>) = pairs.iter().copied().unzip();
    NSDictionary::from_slices(&keys, &values)
}

pub fn convert(input: &Path, to: Convert) -> Result<Vec<u8>, String> {
    let data = std::fs::read(input).map_err(|e| e.to_string())?;
    let (kind, edge, quality) = match to {
        Convert::Jpeg { quality, max_edge } => ("public.jpeg", max_edge, f64::from(quality) / 100.0),
        Convert::Png => ("public.png", PNG_EDGE, 1.0),
    };
    autoreleasepool(|_| unsafe {
        let (yes, edge, quality) = (NSNumber::new_bool(true), NSNumber::new_u32(edge), NSNumber::new_f64(quality));
        let upright = options(&[
            (kCGImageSourceCreateThumbnailFromImageAlways, &yes),
            (kCGImageSourceCreateThumbnailWithTransform, &yes),
            (kCGImageSourceThumbnailMaxPixelSize, &edge),
        ]);
        let source = Owned::new(CGImageSourceCreateWithData(&NSData::with_bytes(&data), None))?;
        let picture = Owned::new(CGImageSourceCreateThumbnailAtIndex(source.get(), CGImageSourceGetPrimaryImageIndex(source.get()), &upright))?;
        let out = NSMutableData::new();
        let written = Owned::new(CGImageDestinationCreateWithData(&out, &NSString::from_str(kind), 1, None))?;
        CGImageDestinationAddImage(written.get(), picture.get(), &options(&[(kCGImageDestinationLossyCompressionQuality, &quality)]));
        if CGImageDestinationFinalize(written.get()) { Ok(out.to_vec()) } else { Err(UNREADABLE.into()) }
    })
}
