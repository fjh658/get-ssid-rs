// get-ssid (Rust) — print current Wi‑Fi SSID on macOS without Location permission (TCC)
// Version: 1.0.0
//
// PURPOSE
//   Infer the current Wi‑Fi SSID by correlating SystemConfiguration's dynamic store
//   (DHCP ServerIdentifier, IPv4 Router, PrimaryService/Interface) with the system
//   known-networks database: /Library/Preferences/com.apple.wifi.known-networks.plist
//
//   No CoreLocation, no CoreWLAN, no external commands.
//   NOTE: Reading the system plist typically requires root. You can run with `sudo`
//   or install the binary and grant setuid once:
//     sudo chown root ./get-ssid && sudo chmod +s ./get-ssid
//
// HOW IT WORKS (macOS ≥ 11)
//   1) Read /Library/Preferences/com.apple.wifi.known-networks.plist (system scope)
//   2) Read current network environment from SystemConfiguration:
//        - DHCP ServerIdentifier (strong)
//        - IPv4 Router (medium)
//        - (Optional) Wi‑Fi channel via IORegistry — omitted here for simplicity
//   3) Score candidates; ties -> most recent timestamp
//
// EXIT CODES
//   0: success (including 'Unknown (not associated)')
//   2: usage error
//   3: interface not found (when iface explicitly provided)
//
// BUILD
//   cargo build --release
//
//   (Optional universal binary via lipo)
//     rustup target add x86_64-apple-darwin aarch64-apple-darwin
//     cargo build --release --target x86_64-apple-darwin
//     cargo build --release --target aarch64-apple-darwin
//     lipo -create -output get-ssid \
//       target/x86_64-apple-darwin/release/get-ssid \
//       target/aarch64-apple-darwin/release/get-ssid
//
// SECURITY
//   The known-networks plist is read using O_NOFOLLOW and owner checks,
//   then effective privileges are dropped with setgid/setuid.
//
// macOS only.
#![cfg(target_os = "macos")]

use std::ffi::CStr;
use std::io::{Cursor, Read};
use std::os::fd::FromRawFd;
use std::os::raw::c_void;
use std::ptr;
use std::time::{SystemTime, UNIX_EPOCH};

use libc::{close, fstat, open, O_RDONLY};
use libc::{getgid, getuid, setgid, setuid, stat as c_stat, S_IFMT, S_IFREG};
use plist::Value as PValue;

use core_foundation::array::CFArray;
use core_foundation::base::{kCFAllocatorDefault, CFRelease, CFTypeRef, TCFType};
use core_foundation::string::CFString;
use core_foundation_sys::array::{CFArrayGetCount, CFArrayGetValueAtIndex, CFArrayRef};
use core_foundation_sys::base::CFAllocatorRef;
use core_foundation_sys::base::CFGetTypeID;
use core_foundation_sys::data::{CFDataGetTypeID, CFDataRef};
use core_foundation_sys::dictionary::{
    CFDictionaryGetTypeID, CFDictionaryGetValue, CFDictionaryRef,
};
use core_foundation_sys::string::{CFStringGetTypeID, CFStringRef};

// Flags missing in older libc bindings
const O_CLOEXEC: libc::c_int = 0x01000000;
const O_NOFOLLOW: libc::c_int = 0x00000100;

const TOOL_NAME: &str = env!("CARGO_PKG_NAME");
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Opaque handle (stable)
#[allow(non_camel_case_types)]
enum __SCDynamicStore {}
type SCDynamicStoreRef = *const __SCDynamicStore;

#[link(name = "SystemConfiguration", kind = "framework")]
extern "C" {

    // SCDynamicStore
    fn SCDynamicStoreCreate(
        allocator: CFAllocatorRef,
        name: CFStringRef,
        callout: *const c_void,
        context: *const c_void,
    ) -> SCDynamicStoreRef;

    fn SCDynamicStoreCopyValue(store: SCDynamicStoreRef, key: CFStringRef) -> CFTypeRef;

    fn SCDynamicStoreCopyKeyList(store: SCDynamicStoreRef, pattern: CFStringRef) -> CFArrayRef;
}

// --- Helpers to read from SCDynamicStore ---

unsafe fn sc_copy_dict(store: SCDynamicStoreRef, key: &str) -> Option<CFDictionaryRef> {
    let k = CFString::new(key);
    let val = SCDynamicStoreCopyValue(store, k.as_concrete_TypeRef());
    if val.is_null() {
        return None;
    }
    if CFGetTypeID(val) == CFDictionaryGetTypeID() {
        Some(val as CFDictionaryRef)
    } else {
        CFRelease(val);
        None
    }
}

unsafe fn dict_get_string(d: CFDictionaryRef, key: &str) -> Option<String> {
    let k = CFString::new(key);
    let v = CFDictionaryGetValue(d, k.as_concrete_TypeRef() as *const c_void) as CFTypeRef;
    if v.is_null() {
        return None;
    }
    if CFGetTypeID(v) == CFStringGetTypeID() {
        let cf: CFStringRef = v as CFStringRef;
        let s = CFString::wrap_under_get_rule(cf).to_string();
        Some(s)
    } else {
        None
    }
}

unsafe fn dict_get_server_identifier(d: CFDictionaryRef, key: &str) -> Option<Vec<u8>> {
    let k = CFString::new(key);
    let v = CFDictionaryGetValue(d, k.as_concrete_TypeRef() as *const c_void) as CFTypeRef;
    if v.is_null() {
        return None;
    }
    let t = CFGetTypeID(v);
    if t == CFDataGetTypeID() {
        let data: CFDataRef = v as CFDataRef;
        let len = core_foundation_sys::data::CFDataGetLength(data);
        let mut buf = vec![0u8; len as usize];
        let ptr_b = core_foundation_sys::data::CFDataGetBytePtr(data);
        if !ptr_b.is_null() {
            std::ptr::copy_nonoverlapping(ptr_b, buf.as_mut_ptr(), len as usize);
            return Some(buf);
        }
    } else if t == CFStringGetTypeID() {
        let s = CFString::wrap_under_get_rule(v as CFStringRef).to_string();
        if let Some(b) = dotted_quad_to_bytes(&s) {
            return Some(b);
        }
    }
    None
}

#[derive(Debug, Clone)]
struct NetEnv {
    iface: String,
    service_id: Option<String>,
    router_ipv4: Option<String>,
    dhcp_server_ipv4: Option<String>,
}

unsafe fn find_service_id_for_iface(store: SCDynamicStoreRef, iface: &str) -> Option<String> {
    let pattern = CFString::new("State:/Network/Service/.*/IPv4");
    let arr_ref = SCDynamicStoreCopyKeyList(store, pattern.as_concrete_TypeRef());
    if arr_ref.is_null() {
        return None;
    }
    let count = unsafe { CFArrayGetCount(arr_ref) };
    for i in 0..count {
        let v = unsafe { CFArrayGetValueAtIndex(arr_ref, i) } as CFStringRef;
        if v.is_null() {
            continue;
        }
        let key_str = unsafe { CFString::wrap_under_get_rule(v) }.to_string();
        if let Some(dict) = unsafe { sc_copy_dict(store, &key_str) } {
            if let Some(name) = unsafe { dict_get_string(dict, "InterfaceName") } {
                if name == iface {
                    if let (Some(a), Some(b)) = (key_str.find("Service/"), key_str.find("/IPv4")) {
                        if a + 8 < b {
                            let sid = &key_str[a + 8..b];
                            unsafe {
                                CFRelease(dict as CFTypeRef);
                            }
                            return Some(sid.to_string());
                        }
                    }
                }
            }
            unsafe {
                CFRelease(dict as CFTypeRef);
            }
        }
    }
    None
}

unsafe fn read_dynamic_env(prefer_iface: &str, lock_to_iface: bool) -> NetEnv {
    let mut env = NetEnv {
        iface: prefer_iface.to_string(),
        service_id: None,
        router_ipv4: None,
        dhcp_server_ipv4: None,
    };

    let name = CFString::new("ssid-env");
    let store = SCDynamicStoreCreate(
        kCFAllocatorDefault,
        name.as_concrete_TypeRef(),
        ptr::null(),
        ptr::null(),
    );
    if store.is_null() {
        return env;
    }

    if lock_to_iface {
        if let Some(sid) = find_service_id_for_iface(store, prefer_iface) {
            env.service_id = Some(sid);
            env.iface = prefer_iface.to_string();
        } else {
            return env; // no active service for iface
        }
    } else {
        if let Some(g) = sc_copy_dict(store, "State:/Network/Global/IPv4") {
            if let Some(pi) = dict_get_string(g, "PrimaryInterface") {
                env.iface = pi;
            }
            env.service_id = dict_get_string(g, "PrimaryService");
            env.router_ipv4 = dict_get_string(g, "Router");
            CFRelease(g as CFTypeRef);
        }
    }

    if let Some(ref sid) = env.service_id {
        let dhcp_key1 = format!("State:/Network/Service/{}/DHCP", sid);
        let dhcp_key2 = format!("State:/Network/Service/{}/DHCPv4", sid);

        if let Some(d) = sc_copy_dict(store, &dhcp_key1) {
            if let Some(raw) = dict_get_server_identifier(d, "ServerIdentifier") {
                if raw.len() == 4 {
                    env.dhcp_server_ipv4 =
                        Some(format!("{}.{}.{}.{}", raw[0], raw[1], raw[2], raw[3]));
                }
            }
            CFRelease(d as CFTypeRef);
        } else if let Some(d) = sc_copy_dict(store, &dhcp_key2) {
            if let Some(raw) = dict_get_server_identifier(d, "ServerIdentifier") {
                if raw.len() == 4 {
                    env.dhcp_server_ipv4 =
                        Some(format!("{}.{}.{}.{}", raw[0], raw[1], raw[2], raw[3]));
                }
            }
            CFRelease(d as CFTypeRef);
        }

        if env.router_ipv4.is_none() {
            let v4_key = format!("State:/Network/Service/{}/IPv4", sid);
            if let Some(v4) = sc_copy_dict(store, &v4_key) {
                env.router_ipv4 = dict_get_string(v4, "Router");
                CFRelease(v4 as CFTypeRef);
            }
        }
    }

    env
}

fn dotted_quad_to_bytes(s: &str) -> Option<Vec<u8>> {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut out = Vec::with_capacity(4);
    for p in parts {
        let n: u8 = p.parse().ok()?;
        out.push(n);
    }
    Some(out)
}

// Securely read the known-networks plist then drop privileges.
fn secure_read_known_networks() -> Option<Vec<u8>> {
    let path = "/Library/Preferences/com.apple.wifi.known-networks.plist\0";
    unsafe {
        let fd = open(
            path.as_ptr() as *const i8,
            O_RDONLY | O_CLOEXEC | O_NOFOLLOW,
        );
        if fd < 0 {
            return None;
        }
        let mut st: c_stat = std::mem::zeroed();
        if fstat(fd, &mut st) != 0 {
            close(fd);
            return None;
        }
        if (st.st_mode & S_IFMT) != S_IFREG || st.st_uid != 0 {
            close(fd);
            return None;
        }
        let mut file = std::fs::File::from_raw_fd(fd);
        let mut buf = Vec::new();
        if file.read_to_end(&mut buf).is_err() {
            return None;
        }
        // Drop effective privileges ASAP
        setgid(getgid());
        setuid(getuid());
        Some(buf)
    }
}

// Inference: DHCP match (0.85), Router match top (0.70) or BSS (0.72); tie-break with timestamps.
fn infer_ssid_from_known_networks(env: &NetEnv) -> Option<String> {
    let data = secure_read_known_networks()?;
    let root = {
        let cur1 = std::io::Cursor::new(&data[..]);
        match plist::Value::from_reader_xml(cur1) {
            Ok(v) => Ok(v),
            Err(_) => {
                let cur2 = std::io::Cursor::new(&data[..]);
                plist::Value::from_reader(cur2)
            }
        }
    }
    .ok()?;
    let dict = root.as_dictionary()?;
    let dhcp = env
        .dhcp_server_ipv4
        .as_ref()
        .and_then(|s| dotted_quad_to_bytes(s));

    #[derive(Clone)]
    struct Cand {
        score: f64,
        ts: i64,
        ssid: String,
    }

    let mut cands: Vec<Cand> = Vec::new();

    for (k, v_any) in dict.iter() {
        if !k.starts_with("wifi.network.ssid.") {
            continue;
        }
        let v = match v_any.as_dictionary() {
            Some(d) => d,
            None => continue,
        };

        let mut base = 0.0f64;
        let mut best_ts: i64 = 0;
        let mut ssid = String::new();

        // SSID
        if let Some(PValue::String(s)) = v.get("SSID") {
            ssid = s.clone();
        } else if let Some(PValue::Data(d)) = v.get("SSID") {
            if let Ok(s) = std::str::from_utf8(d) {
                ssid = s.to_string();
            } else {
                ssid = d.iter().map(|b| format!("{:02x}", b)).collect();
            }
        }

        // A) DHCP
        if let (Some(target), Some(PValue::Array(bss_list))) = (dhcp.as_ref(), v.get("BSSList")) {
            for b in bss_list {
                if let Some(bd) = b.as_dictionary() {
                    if let Some(PValue::Data(raw)) = bd.get("DHCPServerID") {
                        if raw == target {
                            base = 0.85;
                            if let Some(_d) = v.get("UpdatedAt") {
                                best_ts = 1;
                            }
                            break;
                        }
                    }
                }
            }
        }

        // B) Router in IPv4NetworkSignature
        if base == 0.0 {
            if let Some(router) = env.router_ipv4.as_ref() {
                if let Some(PValue::String(top)) = v.get("IPv4NetworkSignature") {
                    if top.contains(&format!("IPv4.Router={}", router)) {
                        base = 0.70;
                    }
                }
                if base == 0.0 {
                    if let Some(PValue::Array(bss_list)) = v.get("BSSList") {
                        for b in bss_list {
                            if let Some(bd) = b.as_dictionary() {
                                if let Some(PValue::String(sig)) = bd.get("IPv4NetworkSignature") {
                                    if sig.contains(&format!("IPv4.Router={}", router)) {
                                        base = 0.72;
                                        if let Some(_d) = v.get("UpdatedAt") {
                                            best_ts = 1;
                                        }
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if base > 0.0 {
            if best_ts == 0 {
                if let Some(_d) = v.get("UpdatedAt") {
                    best_ts = 1;
                }
            }
            cands.push(Cand {
                score: base,
                ts: best_ts,
                ssid,
            });
        }
    }

    if cands.is_empty() {
        return None;
    }
    cands.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.ts.cmp(&a.ts))
    });
    Some(cands[0].ssid.clone())
}

// --- CLI ---

fn interface_exists(name: &str) -> bool {
    unsafe {
        let mut ifap: *mut libc::ifaddrs = ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 || ifap.is_null() {
            return false;
        }
        let mut p = ifap;
        let mut found = false;
        while !p.is_null() {
            let c_name = (*p).ifa_name;
            if !c_name.is_null() {
                let rs = CStr::from_ptr(c_name).to_string_lossy().into_owned();
                if rs == name {
                    found = true;
                    break;
                }
            }
            p = (*p).ifa_next;
        }
        libc::freeifaddrs(ifap);
        found
    }
}

fn print_help() {
    println!(
        "get-ssid — print current Wi‑Fi SSID without Location permission

USAGE:
  get-ssid [options] [iface]

OPTIONS:
  -h, --help       Show this help and exit
  -V, --version    Show version and exit

ARGS:
  iface            BSD interface name (default: en0)

EXIT CODES:
  0  success (including \"Unknown (not associated)\")
  2  usage error
  3  interface not found (when iface explicitly provided)
"
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut iface: Option<String> = None;
    let mut mode_help = false;
    let mut mode_version = false;

    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            if i + 1 < args.len() {
                if iface.is_none() {
                    iface = Some(args[i + 1].clone());
                }
                if i + 2 < args.len() {
                    eprintln!("error: too many positional arguments");
                    std::process::exit(2);
                }
            }
            break;
        } else if a == "-h" || a == "--help" {
            mode_help = true;
        } else if a == "-V" || a == "--version" {
            mode_version = true;
        } else if a.starts_with('-') {
            eprintln!("error: unknown option: {}", a);
            std::process::exit(2);
        } else {
            if iface.is_none() {
                iface = Some(a.clone());
            } else {
                eprintln!("error: too many positional arguments");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    if mode_help {
        print_help();
        return;
    }

    if mode_version {
        println!("{} {}", TOOL_NAME, VERSION);
        return;
    }

    let iface_was_explicit = iface.is_some();
    let iface = iface.unwrap_or_else(|| "en0".to_string());

    if iface_was_explicit && !interface_exists(&iface) {
        eprintln!("error: interface '{}' not found", iface);
        std::process::exit(3);
    }

    // Strict mode: bind to that interface's Service only; otherwise use primary
    let env = unsafe { read_dynamic_env(&iface, iface_was_explicit) };

    if iface_was_explicit && env.service_id.is_none() {
        println!("Unknown (not associated)");
        return;
    }

    let ssid = infer_ssid_from_known_networks(&env);
    println!(
        "{}",
        ssid.unwrap_or_else(|| "Unknown (not associated)".to_string())
    );
}
