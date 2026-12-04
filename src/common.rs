use crate::keycodes;
use crate::keymap;
use crate::protocol;
use anyhow::{Result, anyhow};
use hidapi::HidDevice;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use thiserror::Error;

#[allow(dead_code)]
#[derive(Error, Debug)]
#[error("{0}")]
pub struct CommandError(pub String);

const VIA_KEYBOARDS_URL: &str =
    "https://raw.githubusercontent.com/the-via/keyboards/refs/heads/master/";
// First VIA protocol version described by the definitions in the v3 directory
const VIA_PROTOCOL_V3: u8 = 12;

fn lookup_via_meta_ref(
    refs_json: &str,
    dir: &str,
    vendor_id: u16,
    product_id: u16,
) -> Result<Option<String>> {
    let refs: Value = serde_json::from_str(refs_json)?;
    let key = format!("{:#06x}_{:#06x}", vendor_id, product_id);
    match refs
        .as_object()
        .ok_or(anyhow!("bad meta-dict file"))?
        .get(&key)
    {
        Some(path) => Ok(Some(format!(
            "{VIA_KEYBOARDS_URL}{dir}/{}",
            path.as_str().ok_or(anyhow!("bad meta-dict format"))?
        ))),
        None => Ok(None),
    }
}

/// the-via/keyboards holds two sets of definitions: src for protocol versions
/// before 12 and v3 for the later ones. Prefer the set matching the firmware,
/// fall back to the other one since layout and matrix are described the same way.
fn load_via_meta_ref(vendor_id: u16, product_id: u16, via_version: u8) -> Result<Option<String>> {
    let v2 = ("src", include_str!("via_meta_refs.json"));
    let v3 = ("v3", include_str!("via_v3_meta_refs.json"));
    let order = if via_version >= VIA_PROTOCOL_V3 {
        [v3, v2]
    } else {
        [v2, v3]
    };
    for (dir, refs_json) in order {
        if let Some(url) = lookup_via_meta_ref(refs_json, dir, vendor_id, product_id)? {
            return Ok(Some(url));
        }
    }
    Ok(None)
}

fn load_via_meta(dev: &HidDevice, via_version: u8) -> Result<String> {
    let di = dev.get_device_info()?;
    let url = load_via_meta_ref(di.vendor_id(), di.product_id(), via_version)?;
    if let Some(url) = url {
        println!("Using default keyboard specification file {}", url);
        let meta_str = ureq::get(url).call()?.body_mut().read_to_string()?;
        Ok(meta_str.to_string())
    } else {
        Err(anyhow!(
            "failed to find external meta file, please find metadata file and pass it with -m argument"
        ))
    }
}

pub fn load_meta(
    dev: &HidDevice,
    capabilities: &protocol::Capabilities,
    meta_file: &Option<String>,
) -> Result<Value> {
    match meta_file {
        Some(meta_file) => {
            //println!("loading meta from file {:?}", &meta_file);
            let meta_str = fs::read_to_string(meta_file)?;
            Ok(serde_json::from_str(&meta_str)?)
        }
        None => {
            if capabilities.vial_version == 0 {
                let meta_str = load_via_meta(dev, capabilities.via_version)?;
                let meta: Value = serde_json::from_str(&meta_str)?;
                Ok(meta)
            } else {
                let meta_data = match protocol::load_vial_meta(dev) {
                    Ok(meta_data) => meta_data,
                    Err(e) => {
                        return Err(CommandError(
                            format!("failed to load vial meta {:?}", e).to_string(),
                        )
                        .into());
                    }
                };
                Ok(meta_data)
            }
        }
    }
}

pub fn render_layer(
    keys: &protocol::Keymap,
    encoders: &Vec<protocol::Encoder>,
    buttons: &Vec<keymap::Button>,
    layer_number: u8,
    vial_version: u32,
    custom_keycodes: &Option<&Value>,
) -> Result<()> {
    let mut button_labels = HashMap::new();

    let custom = if let Some(custom) = custom_keycodes {
        match custom {
            Value::Array(custom) => {
                let mut result: Vec<String> = Vec::new();
                for (idx, code) in custom.iter().enumerate() {
                    let custom_keycode = code
                        .as_object()
                        .ok_or(anyhow!("customKeycode elements should be objects"))?;
                    let mut name = custom_keycode.get("shortName");
                    if name.is_none() {
                        name = custom_keycode.get("name");
                    }
                    let name = name
                        .ok_or(anyhow!("shortName or name should be defined"))?
                        .as_str()
                        .ok_or(anyhow!("shortName/name should be a string"))?
                        .replace('\n', " ");
                    result.push(format!("QK_KB_{} - {}", idx, name));
                }
                result
            }
            // badly formatted json is ignored silently
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };

    // keys wire positons might appear more then once in layout we process them strictly once here
    let mut processed = HashMap::new();
    let mut fat_labels = Vec::new();
    for button in buttons {
        if !button.encoder {
            let wkey = (button.wire_x, button.wire_y);
            if let std::collections::hash_map::Entry::Vacant(e) = processed.entry(wkey) {
                e.insert(true);
                let mut label =
                    keys.get_short(layer_number, button.wire_x, button.wire_y, vial_version)?;
                if let Some(custom_index) = keycodes::is_custom(
                    keys.get(layer_number, button.wire_x, button.wire_y),
                    vial_version,
                ) && custom.len() > custom_index.into()
                {
                    label = custom[custom_index as usize].to_string();
                }
                let mut slim_label = true;
                for (idx, part) in label.split(',').enumerate() {
                    if part.chars().count() > 3 || idx > 1 {
                        slim_label &= false;
                    }
                }
                if !slim_label {
                    match fat_labels.iter().position(|e| *e == label) {
                        None => {
                            fat_labels.push(label);
                            button_labels.insert(
                                (button.wire_x, button.wire_y),
                                format!("*{}", fat_labels.len()),
                            );
                        }
                        Some(pos) => {
                            //println!(
                            //    "{:?} , {:?} at {} {}",
                            //    fat_labels, label, button.wire_x, button.wire_y
                            //);
                            button_labels
                                .insert((button.wire_x, button.wire_y), format!("*{}", pos + 1));
                        }
                    }
                } else {
                    button_labels.insert((button.wire_x, button.wire_y), label.to_string());
                }
            }
        }
    }
    println!("Layer: {}", layer_number);
    keymap::render_and_dump(buttons, Some(button_labels));
    for (idx, fat) in fat_labels.into_iter().enumerate() {
        println!("*{} - {}", idx + 1, fat);
    }
    for e in encoders {
        println!(
            "{0}↺ - {1}\n{0}↻ - {2}",
            e.index,
            keycodes::qid_to_name(e.ccw, vial_version),
            keycodes::qid_to_name(e.cw, vial_version),
        );
    }
    println!();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // 0x4d4c/0x6505 (Mechlovin Zed65 Rev1) is only published in v3,
    // 0x4d4c/0x6500 (Mechlovin Hannah65) in both sets.

    #[test]
    fn v3_only_keyboard_is_found() {
        let url = load_via_meta_ref(0x4d4c, 0x6505, 12).unwrap().unwrap();
        assert!(
            url.ends_with("/v3/mechlovin/zed65/zed65-rev1.json"),
            "{url}"
        );
    }

    #[test]
    fn definition_set_follows_protocol_version() {
        let v3 = load_via_meta_ref(0x4d4c, 0x6500, 12).unwrap().unwrap();
        assert!(v3.contains("/master/v3/"), "{v3}");
        let v2 = load_via_meta_ref(0x4d4c, 0x6500, 9).unwrap().unwrap();
        assert!(v2.contains("/master/src/"), "{v2}");
    }

    #[test]
    fn old_firmware_falls_back_to_v3_definition() {
        let url = load_via_meta_ref(0x4d4c, 0x6505, 9).unwrap().unwrap();
        assert!(url.contains("/master/v3/"), "{url}");
    }

    #[test]
    fn unknown_keyboard_has_no_definition() {
        assert!(load_via_meta_ref(0x0001, 0x0001, 12).unwrap().is_none());
    }
}
