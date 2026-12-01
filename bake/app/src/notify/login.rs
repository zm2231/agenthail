use feed::notify::{LoginStep, Service, login_status_name, login_step};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};

#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

fn main_app() -> *mut AnyObject {
    unsafe { msg_send![class!(SMAppService), mainAppService] }
}

fn status(service: *mut AnyObject) -> isize {
    unsafe { msg_send![service, status] }
}

fn change(service: *mut AnyObject, step: LoginStep) -> Result<(), String> {
    let mut error: *mut AnyObject = std::ptr::null_mut();
    let done: Bool = match step {
        LoginStep::Register => unsafe { msg_send![service, registerAndReturnError: &mut error] },
        LoginStep::Unregister => unsafe { msg_send![service, unregisterAndReturnError: &mut error] },
        LoginStep::OpenSettings => {
            let _: () = unsafe { msg_send![class!(SMAppService), openSystemSettingsLoginItems] };
            Bool::YES
        }
        LoginStep::Nothing => Bool::YES,
    };
    if done.as_bool() { Ok(()) } else { Err(unsafe { super::center::described(error) }) }
}

pub fn run(action: Service) -> i32 {
    let service = main_app();
    match change(service, login_step(action, status(service))) {
        Ok(()) => {
            println!("{}", login_status_name(status(service)));
            0
        }
        Err(error) => super::failed(error),
    }
}
