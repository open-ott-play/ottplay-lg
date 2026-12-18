//! Linux/glibc resolver ABI is selected at runtime: old webOS exposes
//! __res_query in libresolv; newer webOS exposes res_query from libc.
//! No new DT_NEEDED entry or assumed resolver-state struct layout.
use super::{Error, wire};
use std::io::Read;
const MAX_CONFIG_BYTES: u64 = 65536;

pub(super) fn domains() -> Vec<String> {
    for path in ["/etc/resolv.conf", "/var/run/resolv.conf", "/var/run/connman/resolv.conf"] {
        if let Ok(file) = std::fs::File::open(path) {
            let mut bytes = Vec::new();
            if file.take(MAX_CONFIG_BYTES + 1).read_to_end(&mut bytes).is_ok()
                && bytes.len() <= MAX_CONFIG_BYTES as usize
            {
                if let Ok(text) = std::str::from_utf8(&bytes) {
                    let domains = parse_domains(text);
                    if !domains.is_empty() { return domains; }
                }
            }
        }
    }
    // A webOS app jail has no resolv.conf but the network suffix is still
    // observable through the default gateway's reverse name.
    gateway_domains()
}

#[cfg(target_os = "linux")]
fn gateway_domains() -> Vec<String> {
    let route = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    let Some(ip) = route_gateway(&route) else { return Vec::new(); };
    linux::ptr_name(ip).and_then(|name| domain_from_ptr(&name)).into_iter().collect()
}
#[cfg(not(target_os = "linux"))]
fn gateway_domains() -> Vec<String> { Vec::new() }

#[cfg(any(target_os = "linux", test))]
fn route_gateway(route: &str) -> Option<[u8; 4]> {
    for line in route.lines().skip(1) {
        let mut parts = line.split_whitespace();
        let _iface = parts.next()?;
        let destination = parts.next()?;
        let gateway = parts.next()?;
        if destination != "00000000" || gateway == "00000000" { continue; }
        let raw = u32::from_str_radix(gateway, 16).ok()?;
        return Some([
            (raw & 0xff) as u8,
            ((raw >> 8) & 0xff) as u8,
            ((raw >> 16) & 0xff) as u8,
            ((raw >> 24) & 0xff) as u8,
        ]);
    }
    None
}
#[cfg(any(target_os = "linux", test))]
fn domain_from_ptr(name: &str) -> Option<String> {
    let host = super::canonical_host(name.trim_end_matches('.'))?;
    let (_, suffix) = host.split_once('.')?;
    super::canonical_host(suffix)
}
fn parse_domains(text: &str) -> Vec<String> {
    let mut result = Vec::new();
    for line in text.lines() {
        let mut parts = line.split(['#',';']).next().unwrap_or("").split_whitespace();
        match parts.next() {
            Some("search") => result = parts.map(str::to_owned).collect(),
            Some("domain") => result = parts.next().map(str::to_owned).into_iter().collect(),
            _ => {}
        }
    }
    result
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{ffi::CString, os::raw::{c_char,c_int,c_uchar,c_void}, sync::OnceLock};
    use ott_base::dynlib::Handle;
    type Query = unsafe extern "C" fn(*const c_char,c_int,c_int,*mut c_uchar,c_int)->c_int;
    #[derive(Clone, Copy)]
    struct Api { query: Query, search: Query }
    static API: OnceLock<Option<Api>> = OnceLock::new();
    fn api() -> Option<Api> {
        *API.get_or_init(|| {
            let names = ["libresolv.so.2", "libc.so.6"];
            let symbol = |candidates: &[&str]| {
                names.iter().filter_map(|name| Handle::open(&[*name]).map(|v|v.0))
                    .chain(std::iter::once(Handle::self_handle()))
                    .find_map(|handle| candidates.iter().find_map(|s|handle.sym(s).filter(|p| !p.is_null())))
            };
            let query = symbol(&["__res_query","res_query"])?;
            let search = symbol(&["__res_search","res_search"])?;
            // SAFETY: both symbol families have the five-argument resolver ABI
            // verified in the pinned ARM SDK and all 14 firmware inventories.
            // Handle never dlcloses, so these pointers remain valid process-wide.
            Some(Api { query: unsafe { std::mem::transmute::<*mut c_void, Query>(query) },
                search: unsafe { std::mem::transmute::<*mut c_void, Query>(search) } })
        })
    }
    pub(super) fn query(name: &str, kind: u16, search: bool) -> Result<wire::Answer, Error> {
        let api = api().ok_or(Error::Unsupported)?;
        let cname = CString::new(name).map_err(|_|Error::Malformed)?;
        // DNS TCP message size. One allocation and no retry on truncation.
        let mut bytes = vec![0;65535];
        // SAFETY: CString and initialized output live through this blocking call;
        // the exact allocation length fits c_int on ARM32 and the host.
        let length = unsafe { (if search { api.search } else { api.query })(
            cname.as_ptr(),1,c_int::from(kind),bytes.as_mut_ptr(),65535) };
        if length < 0 { return wire::negative(&bytes[..12],name); }
        let length=usize::try_from(length).map_err(|_|Error::Malformed)?;
        if length >= bytes.len() { return Err(Error::TooLarge); }
        wire::parse(&bytes[..length],name,kind,search)
    }
    pub(super) fn ptr_name(ip: [u8; 4]) -> Option<String> {
        let name = format!("{}.{}.{}.{}.in-addr.arpa.", ip[3], ip[2], ip[1], ip[0]);
        let answer = query(&name, 12, false).ok()?;
        let record = answer.records.first()?;
        super::super::wire_name(&record.data)
    }
}
pub(super) fn query(name: &str, kind: u16, search: bool) -> Result<wire::Answer, Error> {
    #[cfg(target_os = "linux")]
    { linux::query(name,kind,search) }
    #[cfg(not(target_os = "linux"))]
    { let _=(name,kind,search); Err(Error::Unsupported) }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolver_search_precedence_and_comments() {
        assert_eq!(parse_domains("search first second # ignore\ndomain final;ignore"),vec!["final"]);
        assert_eq!(parse_domains("domain first\nsearch lan.example local"),vec!["lan.example","local"]);
    }
    #[test]
    fn route_gateway_and_reverse_name_supply_the_network_suffix() {
        let route = "Iface\tDestination\tGateway\tFlags\neth0\t00000000\t01A0A8C0\t0003\n";
        assert_eq!(route_gateway(route), Some([192, 168, 160, 1]));
        assert_eq!(route_gateway("Iface\tDestination\tGateway\nwlan0\t00000000\t00000000\n"), None);
        assert_eq!(domain_from_ptr("Heaven.alvit.cf."), Some("alvit.cf".into()));
        assert_eq!(domain_from_ptr("lg.alvit.cf."), Some("alvit.cf".into()));
        assert_eq!(domain_from_ptr("router"), None);
    }
}
