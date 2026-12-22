use std::any::Any;
use std::sync::{Arc, Mutex};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput, AVCaptureMetadataOutput, AVCaptureMetadataOutputObjectsDelegate, AVCaptureSession, AVCaptureVideoPreviewLayer,
    AVLayerVideoGravityResizeAspectFill, AVMediaTypeVideo, AVMetadataMachineReadableCodeObject, AVMetadataObject, AVMetadataObjectTypeQRCode,
};
use objc2_foundation::NSArray;
use objc2_ui_kit::UIView;
use rune::NativeView;
use rune::raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::Seen;

const UNAVAILABLE: &str = "The camera isn't available. Allow it in iOS Settings, or paste the pairing link from your computer.";

define_class!(
    #[unsafe(super(UIView))]
    #[thread_kind = MainThreadOnly]
    #[name = "AgenthailCameraView"]
    struct Preview;

    impl Preview {
        #[unsafe(method(layerClass))]
        fn layer_class() -> &'static AnyClass {
            AVCaptureVideoPreviewLayer::class()
        }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = AnyThread]
    #[name = "AgenthailCodeReader"]
    #[ivars = Seen]
    struct Reader;

    unsafe impl NSObjectProtocol for Reader {}

    unsafe impl AVCaptureMetadataOutputObjectsDelegate for Reader {
        #[unsafe(method(captureOutput:didOutputMetadataObjects:fromConnection:))]
        fn read(&self, _: &AVCaptureMetadataOutput, found: &NSArray<AVMetadataObject>, _: &AVCaptureConnection) {
            let code = found.iter().find_map(|o| o.downcast::<AVMetadataMachineReadableCodeObject>().ok()).and_then(|code| unsafe { code.stringValue() });
            if let Some(code) = code {
                (self.ivars())(Ok(code.to_string()));
            }
        }
    }
);

struct Session {
    session: Retained<AVCaptureSession>,
    reader: Retained<Reader>,
    closed: Mutex<bool>,
}

// AVCaptureSession may be configured, started and stopped off the main thread; `closed` keeps those calls in turn.
unsafe impl Send for Session {}
unsafe impl Sync for Session {}

impl Session {
    fn start(&self) -> Option<()> {
        let closed = self.closed.lock().unwrap_or_else(|e| e.into_inner());
        if *closed {
            return Some(());
        }
        unsafe {
            let camera = AVCaptureDevice::defaultDeviceWithMediaType(AVMediaTypeVideo?)?;
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&camera).ok()?;
            let output = AVCaptureMetadataOutput::new();
            if !self.session.canAddInput(&input) || !self.session.canAddOutput(&output) {
                return None;
            }
            self.session.addInput(&input);
            self.session.addOutput(&output);
            let qr = AVMetadataObjectTypeQRCode;
            if !output.availableMetadataObjectTypes().containsObject(qr) {
                return None;
            }
            output.setMetadataObjectsDelegate_queue(Some(ProtocolObject::from_ref(&*self.reader)), Some(DispatchQueue::main()));
            output.setMetadataObjectTypes(Some(&NSArray::from_slice(&[qr])));
            self.session.startRunning();
        }
        Some(())
    }
}

struct Camera {
    view: Retained<Preview>,
    session: Arc<Session>,
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.view.removeFromSuperview();
        let session = self.session.clone();
        std::thread::spawn(move || {
            *session.closed.lock().unwrap_or_else(|e| e.into_inner()) = true;
            unsafe { session.session.stopRunning() };
        });
    }
}

pub fn camera(slot: &NativeView, seen: Seen) -> Option<Box<dyn Any>> {
    let main = MainThreadMarker::new()?;
    let RawWindowHandle::UiKit(handle) = slot.window_handle().ok()?.as_raw() else { return None };
    let container: &UIView = unsafe { handle.ui_view.cast().as_ref() };
    let view: Retained<Preview> = unsafe { msg_send![Preview::alloc(main), init] };
    let reader = Reader::alloc().set_ivars(seen.clone());
    let reader: Retained<Reader> = unsafe { msg_send![super(reader), init] };
    let session = Arc::new(Session { session: unsafe { AVCaptureSession::new() }, reader, closed: Mutex::new(false) });
    if let Ok(layer) = view.layer().downcast::<AVCaptureVideoPreviewLayer>() {
        unsafe {
            layer.setSession(Some(&session.session));
            if let Some(fill) = AVLayerVideoGravityResizeAspectFill {
                layer.setVideoGravity(fill);
            }
        }
    }
    container.addSubview(&view);
    let video = unsafe { AVMediaTypeVideo }?;
    let camera = Camera { view, session: session.clone() };
    let start = move |allowed: bool| {
        if !allowed || session.start().is_none() {
            seen(Err(UNAVAILABLE.into()));
        }
    };
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) } {
        AVAuthorizationStatus::NotDetermined => {
            let answered = RcBlock::new(move |allowed: Bool| start(allowed.as_bool()));
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &answered) };
        }
        status => {
            std::thread::spawn(move || start(status == AVAuthorizationStatus::Authorized));
        }
    }
    Some(Box::new(camera))
}
