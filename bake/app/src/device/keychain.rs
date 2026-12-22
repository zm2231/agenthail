use feed::computers::{Computer, Keep};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSData, NSDictionary, NSNumber, NSString};

const SERVICE: &str = "com.agenthail.ios";
const MISSING: i32 = -25300;

type Attributes = NSDictionary<NSString, AnyObject>;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecClass: &'static NSString;
    static kSecClassGenericPassword: &'static NSString;
    static kSecAttrService: &'static NSString;
    static kSecAttrAccount: &'static NSString;
    static kSecAttrAccessible: &'static NSString;
    static kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly: &'static NSString;
    static kSecValueData: &'static NSString;
    static kSecReturnData: &'static NSString;
    static kSecMatchLimit: &'static NSString;
    static kSecMatchLimitAll: &'static NSString;

    fn SecItemAdd(attributes: &Attributes, result: *mut *mut AnyObject) -> i32;
    fn SecItemUpdate(query: &Attributes, changes: &Attributes) -> i32;
    fn SecItemCopyMatching(query: &Attributes, result: *mut *mut AnyObject) -> i32;
    fn SecItemDelete(query: &Attributes) -> i32;
}

pub struct Keychain;

fn attributes(pairs: &[(&NSString, &AnyObject)]) -> Retained<Attributes> {
    let (keys, values): (Vec<&NSString>, Vec<&AnyObject>) = pairs.iter().copied().unzip();
    NSDictionary::from_slices(&keys, &values)
}

fn done(status: i32) -> Result<(), String> {
    if status == 0 { Ok(()) } else { Err(format!("the Keychain refused ({status})")) }
}

fn account(host_id: &str) -> Retained<NSString> {
    NSString::from_str(&format!("host:{host_id}"))
}

fn one(account: &NSString) -> Retained<Attributes> {
    let service = NSString::from_str(SERVICE);
    unsafe { attributes(&[(kSecClass, kSecClassGenericPassword), (kSecAttrService, &service), (kSecAttrAccount, account)]) }
}

impl Keep for Keychain {
    fn all(&self) -> Result<Vec<Computer>, String> {
        let (service, yes) = (NSString::from_str(SERVICE), NSNumber::new_bool(true));
        let mut found = std::ptr::null_mut();
        let status = unsafe {
            let query = attributes(&[(kSecClass, kSecClassGenericPassword), (kSecAttrService, &service), (kSecReturnData, &yes), (kSecMatchLimit, kSecMatchLimitAll)]);
            SecItemCopyMatching(&query, &mut found)
        };
        if status == MISSING {
            return Ok(Vec::new());
        }
        done(status)?;
        let kept = unsafe { Retained::from_raw(found.cast::<NSArray<NSData>>()) }.ok_or("the Keychain returned nothing")?;
        Ok(kept.iter().filter_map(|data| serde_json::from_slice(&data.to_vec()).ok()).collect())
    }

    fn put(&self, computer: &Computer) -> Result<(), String> {
        let secret = NSData::with_bytes(&serde_json::to_vec(computer).map_err(|_| "its details can't be saved")?);
        let (service, account) = (NSString::from_str(SERVICE), account(&computer.host_id));
        let status = unsafe {
            let changes = attributes(&[(kSecValueData, &secret), (kSecAttrAccessible, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly)]);
            match SecItemUpdate(&one(&account), &changes) {
                MISSING => {
                    let item = attributes(&[
                        (kSecClass, kSecClassGenericPassword),
                        (kSecAttrService, &service),
                        (kSecAttrAccount, &account),
                        (kSecValueData, &secret),
                        (kSecAttrAccessible, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly),
                    ]);
                    SecItemAdd(&item, std::ptr::null_mut())
                }
                status => status,
            }
        };
        done(status)
    }

    fn remove(&self, host_id: &str) -> Result<(), String> {
        match unsafe { SecItemDelete(&one(&account(host_id))) } {
            MISSING => Ok(()),
            status => done(status),
        }
    }
}
