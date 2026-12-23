use feed::computers::{Computer, Keep};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSBundle, NSData, NSDictionary, NSNumber, NSString};

const SERVICE: &str = "com.agenthail.ios";
const GROUP_KEY: &str = "AgenthailKeychainGroup";
const MISSING: i32 = -25300;
const NOT_ENTITLED: i32 = -34018;

type Attributes = NSDictionary<NSString, AnyObject>;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecClass: &'static NSString;
    static kSecClassGenericPassword: &'static NSString;
    static kSecAttrService: &'static NSString;
    static kSecAttrAccount: &'static NSString;
    static kSecAttrAccessGroup: &'static NSString;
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

fn found(status: i32, value: *mut AnyObject) -> Result<Option<Retained<AnyObject>>, String> {
    if status == MISSING {
        return Ok(None);
    }
    done(status)?;
    Ok(unsafe { Retained::from_raw(value) })
}

pub fn read(account: &str) -> Result<Option<String>, String> {
    let (service, account, yes) = (NSString::from_str(SERVICE), NSString::from_str(account), NSNumber::new_bool(true));
    let mut value = std::ptr::null_mut();
    let status = unsafe {
        let query = attributes(&[(kSecClass, kSecClassGenericPassword), (kSecAttrService, &service), (kSecAttrAccount, &account), (kSecReturnData, &yes)]);
        SecItemCopyMatching(&query, &mut value)
    };
    let data = found(status, value)?.and_then(|v| v.downcast::<NSData>().ok());
    Ok(data.and_then(|d| String::from_utf8(d.to_vec()).ok()))
}

pub fn write(account: &str, value: &str) -> Result<(), String> {
    let (account, secret) = (NSString::from_str(account), NSData::with_bytes(value.as_bytes()));
    done(match update(&account, &secret) {
        MISSING => add(&account, &secret, None),
        status => status,
    })
}

pub fn delete(account: &str) -> Result<(), String> {
    match unsafe { SecItemDelete(&one(&NSString::from_str(account))) } {
        MISSING => Ok(()),
        status => done(status),
    }
}

fn update(account: &NSString, secret: &NSData) -> i32 {
    unsafe {
        let changes = attributes(&[(kSecValueData, secret), (kSecAttrAccessible, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly)]);
        SecItemUpdate(&one(account), &changes)
    }
}

fn account(host_id: &str) -> Retained<NSString> {
    NSString::from_str(&format!("host:{host_id}"))
}

fn one(account: &NSString) -> Retained<Attributes> {
    let service = NSString::from_str(SERVICE);
    unsafe { attributes(&[(kSecClass, kSecClassGenericPassword), (kSecAttrService, &service), (kSecAttrAccount, account)]) }
}

fn shared_group() -> Option<Retained<NSString>> {
    let group = NSBundle::mainBundle().objectForInfoDictionaryKey(&NSString::from_str(GROUP_KEY))?;
    group.downcast::<NSString>().ok()
}

fn add(account: &NSString, secret: &NSData, group: Option<&NSString>) -> i32 {
    let service = NSString::from_str(SERVICE);
    unsafe {
        let mut pairs: Vec<(&NSString, &AnyObject)> = vec![
            (kSecClass, kSecClassGenericPassword),
            (kSecAttrService, &service),
            (kSecAttrAccount, account),
            (kSecValueData, secret),
            (kSecAttrAccessible, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly),
        ];
        pairs.extend(group.map(|group| (kSecAttrAccessGroup, group as &AnyObject)));
        SecItemAdd(&attributes(&pairs), std::ptr::null_mut())
    }
}

fn share(account: &NSString, secret: &NSData) -> i32 {
    match shared_group().map(|group| add(account, secret, Some(&group))) {
        None | Some(NOT_ENTITLED) => add(account, secret, None),
        Some(status) => status,
    }
}

pub fn values() -> Result<Vec<Vec<u8>>, String> {
        let (service, yes) = (NSString::from_str(SERVICE), NSNumber::new_bool(true));
        let mut value = std::ptr::null_mut();
        let status = unsafe {
            let query = attributes(&[(kSecClass, kSecClassGenericPassword), (kSecAttrService, &service), (kSecReturnData, &yes), (kSecMatchLimit, kSecMatchLimitAll)]);
            SecItemCopyMatching(&query, &mut value)
        };
        if status == MISSING {
            return Ok(Vec::new());
        }
        done(status)?;
        let kept = unsafe { Retained::from_raw(value.cast::<NSArray<NSData>>()) }.ok_or("the Keychain returned nothing")?;
        Ok(kept.iter().map(|data| data.to_vec()).collect())
}

impl Keep for Keychain {
    fn all(&self) -> Result<Vec<Computer>, String> {
        Ok(values()?.iter().filter_map(|value| serde_json::from_slice(value).ok()).collect())
    }

    fn put(&self, computer: &Computer) -> Result<(), String> {
        let secret = NSData::with_bytes(&serde_json::to_vec(computer).map_err(|_| "its details can't be saved")?);
        let account = account(&computer.host_id);
        done(match update(&account, &secret) {
            MISSING => share(&account, &secret),
            status => status,
        })
    }

    fn remove(&self, host_id: &str) -> Result<(), String> {
        match unsafe { SecItemDelete(&one(&account(host_id))) } {
            MISSING => Ok(()),
            status => done(status),
        }
    }
}
