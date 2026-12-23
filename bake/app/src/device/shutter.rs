use std::cell::RefCell;

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool, NSObject};
use objc2::{AnyThread, DefinedClass, class, define_class, msg_send};
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeVideo};
use objc2_foundation::{NSData, NSDictionary, NSString};

use super::{Photo, Taken};

const CAMERA: isize = 1;
const FULL_SCREEN: isize = 0;
const QUALITY: f64 = 0.9;
const REFUSED: &str = "Agenthail can't use the camera. Allow it in iOS Settings, under Agenthail.";
const UNSHOWN: &str = "The camera couldn't be opened. Try again.";

#[link(name = "UIKit", kind = "framework")]
unsafe extern "C" {
    static UIImagePickerControllerOriginalImage: &'static NSString;
    fn UIImageJPEGRepresentation(image: &AnyObject, quality: f64) -> *mut NSData;
}

struct Open {
    screen: Retained<AnyObject>,
    _answers: Retained<Answers>,
    taken: Taken,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = AnyThread]
    #[name = "AgenthailPhotoTaker"]
    #[ivars = ()]
    struct Answers;

    impl Answers {
        #[unsafe(method(imagePickerController:didFinishPickingMediaWithInfo:))]
        fn took(&self, _: &AnyObject, info: &NSDictionary<NSString, AnyObject>) {
            let () = self.ivars();
            close(info.objectForKey(unsafe { UIImagePickerControllerOriginalImage }));
        }

        #[unsafe(method(imagePickerControllerDidCancel:))]
        fn cancelled(&self, _: &AnyObject) {
            close(None);
        }
    }
);

struct Picture(Retained<AnyObject>);

// A UIImage never changes once made, and UIKit allows encoding one off the main thread.
unsafe impl Send for Picture {}

impl Picture {
    fn jpeg(self) -> Option<Vec<u8>> {
        autoreleasepool(|_| unsafe { Retained::retain(UIImageJPEGRepresentation(&self.0, QUALITY)) }.map(|data| data.to_vec()))
    }
}

pub fn takes_photos() -> bool {
    unsafe { msg_send![class!(UIImagePickerController), isSourceTypeAvailable: CAMERA] }
}

pub fn take_photo(taken: Taken) {
    let Some(video) = (unsafe { AVMediaTypeVideo }) else { return tell(taken, Err(UNSHOWN.into())) };
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) } {
        AVAuthorizationStatus::Authorized => show(taken),
        AVAuthorizationStatus::NotDetermined => {
            let waiting = std::sync::Mutex::new(Some(taken));
            let answered = RcBlock::new(move |allowed: Bool| {
                let Some(taken) = waiting.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
                DispatchQueue::main().exec_async(move || if allowed.as_bool() { show(taken) } else { tell(taken, Err(REFUSED.into())) });
            });
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &answered) };
        }
        _ => tell(taken, Err(REFUSED.into())),
    }
}

fn show(taken: Taken) {
    let Some(root) = super::fold::controller() else { return tell(taken, Err(UNSHOWN.into())) };
    unsafe {
        let covered: Option<Retained<AnyObject>> = msg_send![&*root, presentedViewController];
        if covered.is_some() {
            return tell(taken, Err(UNSHOWN.into()));
        }
        let answers: Retained<Answers> = msg_send![super(Answers::alloc().set_ivars(())), init];
        let screen: Retained<AnyObject> = msg_send![class!(UIImagePickerController), new];
        let _: () = msg_send![&*screen, setSourceType: CAMERA];
        let _: () = msg_send![&*screen, setDelegate: &*answers];
        let _: () = msg_send![&*screen, setModalPresentationStyle: FULL_SCREEN];
        OPEN.set(Some(Open { screen: screen.clone(), _answers: answers, taken }));
        let done: Option<&block2::Block<dyn Fn()>> = None;
        let _: () = msg_send![&*root, presentViewController: &*screen, animated: true, completion: done];
    }
}

fn close(picture: Option<Retained<AnyObject>>) {
    let Some(open) = OPEN.take() else { return };
    let done: Option<&block2::Block<dyn Fn()>> = None;
    let _: () = unsafe { msg_send![&*open.screen, dismissViewControllerAnimated: true, completion: done] };
    if let Some(picture) = picture.map(Picture) {
        let photo: Photo = Box::new(move || picture.jpeg());
        tell(open.taken, Ok(photo));
    }
}

fn tell(taken: Taken, answer: Result<Photo, String>) {
    super::phone::update(move |s, _| taken(s, answer));
}
