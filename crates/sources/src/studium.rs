//! The exact routes of the reading-room seat server (`Access::Studium`).
use url::Url;

pub const STATUS_URL: &str = "https://libseat.sogang.ac.kr:444/SEAT/domian5.asp";

/// The fixed room IDs a detail request may name. The app's room catalog
/// (names, capacities) must list exactly these.
pub const ROOM_IDS: [&str; 7] = ["19", "5", "6", "11", "15", "16", "18"];

/// The only TLS 1.2 suites the seat server accepts (`certificates/README.md`),
/// as IANA code and Schannel name: ECDHE-RSA-AES128-SHA, AES128-SHA and
/// AES256-SHA.
pub const SERVER_SUITES: [(u16, &str); 3] = [
    (0xc013, "TLS_ECDHE_RSA_WITH_AES_128_CBC_SHA"),
    (0x002f, "TLS_RSA_WITH_AES_128_CBC_SHA"),
    (0x0035, "TLS_RSA_WITH_AES_256_CBC_SHA"),
];

/// Whether Schannel's cipher-suite list (the one it offers, from the system
/// default or a policy) holds any of `SERVER_SUITES`; `None` when Windows
/// cannot list it. Without them no seat connection can work (#661).
#[cfg(windows)]
pub fn schannel_offers_server_suites() -> Option<bool> {
    use windows::{
        core::w,
        Win32::Security::Cryptography::{
            BCryptEnumContextFunctions, BCryptFreeBuffer, CRYPT_CONTEXT_FUNCTIONS, CRYPT_LOCAL,
            NCRYPT_SCHANNEL_INTERFACE,
        },
    };
    let mut size = 0;
    let mut list: *mut CRYPT_CONTEXT_FUNCTIONS = std::ptr::null_mut();
    // SAFETY: a null `list` makes the function allocate the list, which is
    // freed below with `BCryptFreeBuffer`.
    let status = unsafe {
        BCryptEnumContextFunctions(
            CRYPT_LOCAL,
            w!("SSL"),
            NCRYPT_SCHANNEL_INTERFACE,
            &mut size,
            Some(&mut list),
        )
    };
    if status.is_err() || list.is_null() {
        return None;
    }
    // SAFETY: on success `list` holds `cFunctions` valid wide strings.
    unsafe {
        let functions = &*list;
        let offered = functions.cFunctions > 0
            && std::slice::from_raw_parts(functions.rgpszFunctions, functions.cFunctions as usize)
                .iter()
                .any(|name| {
                    name.to_string()
                        .is_ok_and(|name| SERVER_SUITES.iter().any(|(_, suite)| name == *suite))
                });
        BCryptFreeBuffer(list.cast());
        Some(offered)
    }
}

pub fn validate_url(url: &Url) -> Result<(), String> {
    let denied = || "허용된 열람실 조회 주소가 아닙니다.".to_string();
    if url.scheme() != "https"
        || url.host_str() != Some("libseat.sogang.ac.kr")
        || url.port_or_known_default() != Some(444)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(denied());
    }
    match url.path() {
        "/robots.txt" | "/SEAT/domian5.asp" if url.query().is_none() => Ok(()),
        "/SEAT/roomview5.asp" => {
            let query = url.query().ok_or_else(denied)?;
            let id = query.strip_prefix("room_no=").ok_or_else(denied)?;
            ROOM_IDS.contains(&id).then_some(()).ok_or_else(denied)
        }
        _ => Err(denied()),
    }
}
