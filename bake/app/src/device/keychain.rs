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

fn add(account: &NSString, secret: &NSData) -> i32 {
    let service = NSString::from_str(SERVICE);
    let item = |group: Option<&NSString>| unsafe {
        let mut pairs: Vec<(&NSString, &AnyObject)> = vec![
            (kSecClass, kSecClassGenericPassword),
            (kSecAttrService, &service),
            (kSecAttrAccount, account),
            (kSecValueData, secret),
            (kSecAttrAccessible, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly),
        ];
        pairs.extend(group.map(|group| (kSecAttrAccessGroup, group as &AnyObject)));
        SecItemAdd(&attributes(&pairs), std::ptr::null_mut())
    };
    match shared_group().map(|group| item(Some(&group))) {
        None | Some(NOT_ENTITLED) => item(None),
        Some(status) => status,
    }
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
        let account = account(&computer.host_id);
        let status = unsafe {
            let changes = attributes(&[(kSecValueData, &secret), (kSecAttrAccessible, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly)]);
            SecItemUpdate(&one(&account), &changes)
        };
        done(if status == MISSING { add(&account, &secret) } else { status })
    }

    fn remove(&self, host_id: &str) -> Result<(), String> {
        match unsafe { SecItemDelete(&one(&account(host_id))) } {
            MISSING => Ok(()),
            status => done(status),
        }
    }
}
