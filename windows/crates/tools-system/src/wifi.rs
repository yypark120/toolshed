//! Wi-Fi Password & QR: the networks Windows has saved, their passwords (the WLAN service's own
//! API, the same data `netsh wlan show profile key=clear` prints) and a QR code a phone can scan.

use crate::util::{arg_str, base64, from_wide, pcwstr, wide};
use toolshed_kit::{bail, json, Ctx, CustomUi, Result, Ui, Value};
use windows::core::{GUID, PWSTR};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE};
use windows::Win32::NetworkManagement::WiFi::{
    wlan_intf_opcode_current_connection, WlanCloseHandle, WlanEnumInterfaces, WlanFreeMemory, WlanGetProfile, WlanGetProfileList, WlanOpenHandle,
    WlanQueryInterface, WLAN_CONNECTION_ATTRIBUTES, WLAN_INTERFACE_INFO_LIST, WLAN_PROFILE_GET_PLAINTEXT_KEY, WLAN_PROFILE_INFO_LIST,
};

const NO_WIFI: &str = "Windows reports no Wi-Fi adapter on this PC, or the WLAN AutoConfig service is off.";

struct Client(HANDLE);

impl Client {
    fn open() -> Result<Client> {
        let (mut version, mut handle) = (0u32, HANDLE::default());
        if unsafe { WlanOpenHandle(2, None, &mut version, &mut handle) } != 0 {
            bail!("{NO_WIFI}");
        }
        Ok(Client(handle))
    }

    fn interfaces(&self) -> Vec<GUID> {
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        unsafe {
            if WlanEnumInterfaces(self.0, None, &mut list) != 0 || list.is_null() {
                return Vec::new();
            }
            let items = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), (*list).dwNumberOfItems as usize);
            let ids = items.iter().map(|i| i.InterfaceGuid).collect();
            WlanFreeMemory(list.cast());
            ids
        }
    }

    fn profiles(&self, interface: &GUID) -> Vec<String> {
        let mut list: *mut WLAN_PROFILE_INFO_LIST = std::ptr::null_mut();
        unsafe {
            if WlanGetProfileList(self.0, interface, None, &mut list) != 0 || list.is_null() {
                return Vec::new();
            }
            let items = std::slice::from_raw_parts((*list).ProfileInfo.as_ptr(), (*list).dwNumberOfItems as usize);
            let names = items.iter().map(|p| from_wide(&p.strProfileName)).collect();
            WlanFreeMemory(list.cast());
            names
        }
    }

    /// The profile's XML, with the key readable when Windows allows it.
    fn profile_xml(&self, interface: &GUID, name: &str) -> std::result::Result<String, u32> {
        let name = wide(name);
        let mut xml = PWSTR::null();
        let mut flags = WLAN_PROFILE_GET_PLAINTEXT_KEY;
        let code = unsafe { WlanGetProfile(self.0, interface, pcwstr(&name), None, &mut xml, Some(&mut flags), None) };
        if code != 0 || xml.is_null() {
            return Err(code);
        }
        let text = unsafe { xml.to_string() }.unwrap_or_default();
        unsafe { WlanFreeMemory(xml.0.cast()) };
        Ok(text)
    }

    /// The profile name of the network this adapter is connected to.
    fn connected(&self, interface: &GUID) -> Option<String> {
        let mut size = 0u32;
        let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
        unsafe {
            if WlanQueryInterface(self.0, interface, wlan_intf_opcode_current_connection, None, &mut size, &mut data, None) != 0 || data.is_null() {
                return None;
            }
            let info = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
            let name = (size as usize >= std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>()).then(|| from_wide(&info.strProfileName));
            WlanFreeMemory(data);
            name.filter(|n| !n.is_empty())
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.0, None);
        }
    }
}

/// What a saved profile says about its network.
#[derive(Debug, Default, PartialEq)]
pub struct Profile {
    pub ssid: String,
    pub authentication: String,
    pub password: Option<String>,
    /// The key came back encrypted (no permission to read it).
    pub encrypted: bool,
    pub hidden: bool,
}

fn unescape_xml(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';') else { break };
        let entity = &rest[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The text inside the first `<tag>…</tag>`.
fn element<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&format!("</{tag}>"))?;
    Some(&xml[start..start + end])
}

pub fn parse_profile(xml: &str) -> Profile {
    let ssid = element(xml, "SSIDConfig")
        .and_then(|c| element(c, "SSID"))
        .and_then(|s| element(s, "name"))
        .or_else(|| element(xml, "name"))
        .map(unescape_xml)
        .unwrap_or_default();
    let encrypted = element(xml, "protected") == Some("true");
    Profile {
        ssid,
        authentication: element(xml, "authentication").unwrap_or("").to_string(),
        password: element(xml, "keyMaterial").filter(|_| !encrypted).map(unescape_xml),
        encrypted: encrypted && element(xml, "keyMaterial").is_some(),
        hidden: element(xml, "nonBroadcast") == Some("true"),
    }
}

/// Backslash-escapes the characters the Wi-Fi QR format reserves.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | ';' | ',' | ':' | '"') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The text a phone camera reads to join.
pub fn qr_text(profile: &Profile) -> String {
    let auth = profile.authentication.to_uppercase();
    let kind = match () {
        _ if auth == "OPEN" && profile.password.is_none() => "nopass",
        _ if auth == "OPEN" || auth == "SHARED" => "WEP",
        _ => "WPA",
    };
    let mut text = format!("WIFI:T:{kind};S:{};", escape(&profile.ssid));
    if let Some(password) = &profile.password {
        text.push_str(&format!("P:{};", escape(password)));
    }
    if profile.hidden {
        text.push_str("H:true;");
    }
    text.push(';');
    text
}

/// A black-on-white PNG of a QR code (error correction "M", like the Mac), with its quiet zone.
pub fn qr_png(text: &str, scale: u32) -> Result<Vec<u8>> {
    use qrcodegen::{QrCode, QrCodeEcc};
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).map_err(|_| toolshed_kit::err!("That's too much text for a QR code."))?;
    let border = 4i32;
    let modules = code.size() + border * 2;
    let side = modules as u32 * scale;
    let mut pixels = vec![255u8; (side * side) as usize];
    for y in 0..side {
        for x in 0..side {
            if code.get_module((x / scale) as i32 - border, (y / scale) as i32 - border) {
                pixels[(y * side + x) as usize] = 0;
            }
        }
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, side, side);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&pixels)?;
    }
    Ok(out)
}

/// Saved networks as (name, adapter), each name once, and the one connected now.
fn networks() -> Result<(Vec<(String, GUID)>, Option<String>)> {
    let client = Client::open()?;
    let interfaces = client.interfaces();
    if interfaces.is_empty() {
        bail!("{NO_WIFI}");
    }
    let mut found: Vec<(String, GUID)> = Vec::new();
    let mut connected = None;
    for interface in &interfaces {
        connected = connected.or_else(|| client.connected(interface));
        for name in client.profiles(interface) {
            if !found.iter().any(|(n, _)| *n == name) {
                found.push((name, *interface));
            }
        }
    }
    Ok((found, connected))
}

fn read_profile(name: &str) -> Result<Profile> {
    let (found, _) = networks()?;
    let Some((_, interface)) = found.iter().find(|(n, _)| n == name) else {
        bail!("{name} isn't a saved network on this PC.");
    };
    let client = Client::open()?;
    match client.profile_xml(interface, name) {
        Ok(xml) => Ok(parse_profile(&xml)),
        Err(code) if code == ERROR_ACCESS_DENIED.0 => bail!("Windows won't reveal that password without administrator rights."),
        Err(code) => bail!("Couldn't read the profile for {name} (Windows error {code})."),
    }
}

pub(crate) fn ui() -> Ui {
    CustomUi::new("wifi-password").ui()
}

pub(crate) fn call(_ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "list" => {
            let (found, connected) = networks()?;
            let mut names: Vec<String> = found.into_iter().map(|(n, _)| n).collect();
            // The network you're on is the one you most likely want to share.
            if let Some(current) = &connected {
                names.sort_by_key(|n| n != current);
            }
            let note = names.is_empty().then_some("No saved Wi-Fi networks found.");
            Ok(json!({ "networks": names, "connected": connected, "note": note }))
        }
        "reveal" => {
            let name = arg_str(args, "name");
            if name.is_empty() {
                bail!("Pick a network first.");
            }
            let profile = read_profile(name)?;
            let open = profile.authentication.eq_ignore_ascii_case("open") && profile.password.is_none() && !profile.encrypted;
            if profile.encrypted {
                bail!("Windows won't reveal that password to this account. Run Toolshed as administrator, or open Settings → Network & internet → Wi-Fi → Manage known networks.");
            }
            if profile.password.is_none() && !open {
                bail!("{name} signs in with an account or certificate, so there's no shared password to show.");
            }
            let png = qr_png(&qr_text(&profile), 8)?;
            Ok(json!({
                "name": name,
                "ssid": profile.ssid,
                "password": profile.password,
                "security": profile.authentication,
                "open": open,
                "qr_png": base64(&png),
            }))
        }
        _ => bail!("Wi-Fi Password has no action called {action}."),
    }
}
