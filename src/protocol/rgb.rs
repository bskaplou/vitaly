use anyhow::{Result, anyhow};
use palette::rgb::Rgb;
use palette::{FromColor, Hsv, Srgb};
use std::cmp::min;
use std::fmt;

use crate::protocol::{
    CMD_VIA_LIGHTING_GET_VALUE, CMD_VIA_LIGHTING_SAVE, CMD_VIA_LIGHTING_SET_VALUE, MESSAGE_LENGTH,
    VIA_UNHANDLED, VIALRGB_DIRECT_FASTSET, VIALRGB_GET_INFO, VIALRGB_GET_MODE,
    VIALRGB_GET_NUMBER_LEDS, VIALRGB_GET_SUPPORTED, VIALRGB_SET_MODE, send_recv,
};
use hidapi::HidDevice;
use serde_json::Value;

pub fn rgb_to_hsv(color: &str, max_brightness: u8) -> Result<(u8, u8, u8)> {
    let rgb: Srgb<u8> = color.parse()?;
    let ru8: Srgb = Srgb::from(rgb);
    let hsv: Hsv = Hsv::from_color(ru8);
    let hu8: Hsv<_, u8> = hsv.into_format::<u8>();
    let (h, s, v) = hu8.into_components();
    let normal_brightness = ((v as f64) * (max_brightness as f64) / 255.0).round() as u8;
    Ok((h.into_inner(), s, normal_brightness))
}

pub fn hsv_to_rgb(h: u8, s: u8, v: u8, max_brightness: u8) -> String {
    let normal_brightness = ((v as f64) / (max_brightness as f64) * 255.0).round() as u8;
    let hsv8: Hsv<_, u8> = Hsv::<Srgb, u8>::from_components((h, s, normal_brightness));
    let hsv: Hsv<Rgb, f32> = hsv8.into_format();
    let rgb: Rgb<Rgb> = Rgb::from_color(hsv);
    let rgb8: Rgb<_, u8> = rgb.into_format::<u8>();
    let (r, g, b) = rgb8.into_components();
    format!("#{:02x}{:02x}{:02x}", r, g, b)
}

#[derive(Debug)]
pub struct RGBInfo {
    pub version: u16,
    pub effect: u16,
    pub effect_speed: u8,
    pub color_h: u8,
    pub color_s: u8,
    pub color_v: u8,
    pub max_brightness: u8,
    pub effects: Vec<u16>,
    pub leds_count: u16,
    /// VIA v3 lighting channel, used when the firmware has no VialRGB support
    pub via_channel: Option<u8>,
    /// VIA effect ids and names, empty when unknown
    pub via_effects: Vec<(u16, String)>,
    /// true when via_effects comes from the keyboard specification rather than a built-in guess
    pub via_effects_from_spec: bool,
}

// VIA v3 custom value channels and their value ids (same ids for rgblight and rgb_matrix)
const VIA_CHANNEL_RGBLIGHT: u8 = 2;
const VIA_CHANNEL_RGB_MATRIX: u8 = 3;
const VIA_LIGHTING_BRIGHTNESS: u8 = 1;
const VIA_LIGHTING_EFFECT: u8 = 2;
const VIA_LIGHTING_EFFECT_SPEED: u8 = 3;
const VIA_LIGHTING_COLOR: u8 = 4;

fn via_channel_name(channel: u8) -> &'static str {
    match channel {
        VIA_CHANNEL_RGBLIGHT => "rgblight",
        VIA_CHANNEL_RGB_MATRIX => "rgb_matrix",
        _ => "unknown",
    }
}

// Effect list of VIA's stock rgblight menus (qmk_rgblight, qmk_backlight_rgblight),
// index is the effect id. The firmware can't report which of them are compiled in.
const VIA_RGBLIGHT_EFFECTS: [&str; 43] = [
    "All Off",
    "Solid Color",
    "Breathing 1",
    "Breathing 2",
    "Breathing 3",
    "Breathing 4",
    "Rainbow Mood 1",
    "Rainbow Mood 2",
    "Rainbow Mood 3",
    "Rainbow Swirl 1",
    "Rainbow Swirl 2",
    "Rainbow Swirl 3",
    "Rainbow Swirl 4",
    "Rainbow Swirl 5",
    "Rainbow Swirl 6",
    "Snake 1",
    "Snake 2",
    "Snake 3",
    "Snake 4",
    "Snake 5",
    "Snake 6",
    "Knight 1",
    "Knight 2",
    "Knight 3",
    "Christmas",
    "Gradient 1",
    "Gradient 2",
    "Gradient 3",
    "Gradient 4",
    "Gradient 5",
    "Gradient 6",
    "Gradient 7",
    "Gradient 8",
    "Gradient 9",
    "Gradient 10",
    "RGB Test",
    "Alternating",
    "Twinkle 1",
    "Twinkle 2",
    "Twinkle 3",
    "Twinkle 4",
    "Twinkle 5",
    "Twinkle 6",
];

// Effect list of VIA's stock qmk_rgb_matrix menu, index is the effect id
const VIA_RGB_MATRIX_EFFECTS: [&str; 45] = [
    "All Off",
    "Solid Color",
    "Alphas Mods",
    "Gradient Up/Down",
    "Gradient Left/Right",
    "Breathing",
    "Band Sat.",
    "Band Val.",
    "Pinwheel Sat.",
    "Pinwheel Val.",
    "Spiral Sat.",
    "Spiral Val.",
    "Cycle All",
    "Cycle Left/Right",
    "Cycle Up/Down",
    "Rainbow Moving Chevron",
    "Cycle Out/In",
    "Cycle Out/In Dual",
    "Cycle Pinwheel",
    "Cycle Spiral",
    "Dual Beacon",
    "Rainbow Beacon",
    "Rainbow Pinwheels",
    "Raindrops",
    "Jellybean Raindrops",
    "Hue Breathing",
    "Hue Pendulum",
    "Hue Wave",
    "Pixel Rain",
    "Pixel Flow",
    "Pixel Fractal",
    "Typing Heatmap",
    "Digital Rain",
    "Solid Reactive Simple",
    "Solid Reactive",
    "Solid Reactive Wide",
    "Solid Reactive Multi Wide",
    "Solid Reactive Cross",
    "Solid Reactive Multi Cross",
    "Solid Reactive Nexus",
    "Solid Reactive Multi Nexus",
    "Splash",
    "Multi Splash",
    "Solid Splash",
    "Solid Multi Splash",
];

fn stock_effects(names: &[&str]) -> Vec<(u16, String)> {
    names
        .iter()
        .enumerate()
        .map(|(id, name)| (id as u16, name.to_string()))
        .collect()
}

/// Options of the dropdown bound to the effect value of `channel`, searched through
/// a custom menu of a VIA v3 keyboard specification.
/// An option is either a name, with its position as id, or a [name, id] pair.
fn effects_from_custom_menu(menu: &Value, channel: u8) -> Option<Vec<(u16, String)>> {
    match menu {
        Value::Object(item) => {
            let bound = item
                .get("content")
                .and_then(Value::as_array)
                .is_some_and(|c| {
                    c.len() >= 3
                        && c[1].as_u64() == Some(channel as u64)
                        && c[2].as_u64() == Some(VIA_LIGHTING_EFFECT as u64)
                });
            if bound && item.get("type").and_then(Value::as_str) == Some("dropdown") {
                let mut effects = Vec::new();
                for (pos, option) in item.get("options")?.as_array()?.iter().enumerate() {
                    let (id, name) = match option {
                        Value::String(name) => (pos as u64, name.as_str()),
                        Value::Array(pair) => (pair.get(1)?.as_u64()?, pair.first()?.as_str()?),
                        _ => return None,
                    };
                    effects.push((u16::try_from(id).ok()?, name.to_string()));
                }
                return Some(effects);
            }
            item.get("content")
                .and_then(|content| effects_from_custom_menu(content, channel))
        }
        Value::Array(items) => items
            .iter()
            .find_map(|item| effects_from_custom_menu(item, channel)),
        _ => None,
    }
}

/// Lighting effects of `channel` as described by the menus of a VIA v3 keyboard
/// specification, either a custom menu or a reference to one of VIA's stock menus.
pub fn via_effects_from_meta(meta: &Value, channel: u8) -> Option<Vec<(u16, String)>> {
    meta.get("menus")?
        .as_array()?
        .iter()
        .find_map(|menu| match (menu.as_str(), channel) {
            (Some("qmk_rgblight" | "qmk_backlight_rgblight"), VIA_CHANNEL_RGBLIGHT) => {
                Some(stock_effects(&VIA_RGBLIGHT_EFFECTS))
            }
            (Some("qmk_rgb_matrix"), VIA_CHANNEL_RGB_MATRIX) => {
                Some(stock_effects(&VIA_RGB_MATRIX_EFFECTS))
            }
            (Some(_), _) => None,
            (None, _) => effects_from_custom_menu(menu, channel),
        })
}

fn via_get_value(device: &HidDevice, channel: u8, value_id: u8) -> Result<Option<[u8; 2]>> {
    let data = send_recv(device, &[CMD_VIA_LIGHTING_GET_VALUE, channel, value_id])?;
    if data[0] == VIA_UNHANDLED {
        return Ok(None);
    }
    Ok(Some([data[3], data[4]]))
}

fn via_set_value(device: &HidDevice, channel: u8, value_id: u8, value: &[u8]) -> Result<()> {
    let mut msg = vec![CMD_VIA_LIGHTING_SET_VALUE, channel, value_id];
    msg.extend_from_slice(value);
    let data = send_recv(device, &msg)?;
    if data[0] == VIA_UNHANDLED {
        return Err(anyhow!(
            "keyboard rejected VIA lighting value {} on channel {}",
            value_id,
            channel
        ));
    }
    Ok(())
}

impl RGBInfo {
    pub fn effect_name(id: u16) -> Result<&'static str> {
        match id {
            0 => Ok("Disable"),
            1 => Ok("Direct Control"),
            2 => Ok("Solid Color"),
            3 => Ok("Alphas Mods"),
            4 => Ok("Gradient Up Down"),
            5 => Ok("Gradient Left Right"),
            6 => Ok("Breathing"),
            7 => Ok("Band Sat"),
            8 => Ok("Band Val"),
            9 => Ok("Band Pinwheel Sat"),
            10 => Ok("Band Pinwheel Val"),
            11 => Ok("Band Spiral Sat"),
            12 => Ok("Band Spiral Val"),
            13 => Ok("Cycle All"),
            14 => Ok("Cycle Left Right"),
            15 => Ok("Cycle Up Down"),
            16 => Ok("Rainbow Moving Chevron"),
            17 => Ok("Cycle Out In"),
            18 => Ok("Cycle Out In Dual"),
            19 => Ok("Cycle Pinwheel"),
            20 => Ok("Cycle Spiral"),
            21 => Ok("Dual Beacon"),
            22 => Ok("Rainbow Beacon"),
            23 => Ok("Rainbow Pinwheels"),
            24 => Ok("Raindrops"),
            25 => Ok("Jellybean Raindrops"),
            26 => Ok("Hue Breathing"),
            27 => Ok("Hue Pendulum"),
            28 => Ok("Hue Wave"),
            29 => Ok("Typing Heatmap"),
            30 => Ok("Digital Rain"),
            31 => Ok("Solid Reactive Simple"),
            32 => Ok("Solid Reactive"),
            33 => Ok("Solid Reactive Wide"),
            34 => Ok("Solid Reactive Multiwide"),
            35 => Ok("Solid Reactive Cross"),
            36 => Ok("Solid Reactive Multicross"),
            37 => Ok("Solid Reactive Nexus"),
            38 => Ok("Solid Reactive Multinexus"),
            39 => Ok("Splash"),
            40 => Ok("Multisplash"),
            41 => Ok("Solid Splash"),
            42 => Ok("Solid Multisplash"),
            43 => Ok("Pixel Rain"),
            44 => Ok("Pixel Fractal"),
            _ => Err(anyhow!("no such effect")),
        }
    }

    pub fn dump_supported_effects(&self) {
        if self.via_channel.is_some() {
            if self.via_effects.is_empty() {
                println!(
                    "supported_effects: unknown, VIA firmware doesn't report them and no keyboard specification describes them (0 = off, 1 = solid color, others are firmware specific)"
                );
                return;
            }
            if self.via_effects_from_spec {
                println!("supported_effects (from keyboard specification):");
            } else {
                println!(
                    "supported_effects (VIA rgblight list, firmware may not include all of them):"
                );
            }
            for (id, name) in &self.via_effects {
                println!("{}) {}", id, name);
            }
            return;
        }
        println!("supported_effects:");
        for effect in &self.effects {
            if let Ok(name) = RGBInfo::effect_name(*effect) {
                println!("{}) {}", effect, name);
            };
        }
    }

    /// Use the effect list of a VIA v3 keyboard specification, if it has one for our channel
    pub fn load_via_effects(&mut self, meta: &Value) -> bool {
        let Some(channel) = self.via_channel else {
            return false;
        };
        match via_effects_from_meta(meta, channel) {
            Some(effects) => {
                self.via_effects = effects;
                self.via_effects_from_spec = true;
                true
            }
            None => false,
        }
    }

    pub fn set_color(&mut self, color: &str) -> Result<()> {
        let (h, s, v) = rgb_to_hsv(color, self.max_brightness)?;
        self.color_h = h;
        self.color_s = s;
        self.color_v = v;
        Ok(())
    }
}

impl fmt::Display for RGBInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> Result<(), std::fmt::Error> {
        writeln!(
            f,
            "RGB verions: {}, leds_count: {}, max_brightness: {}",
            self.version, self.leds_count, self.max_brightness
        )?;
        if let Some(channel) = self.via_channel {
            writeln!(
                f,
                "no VialRGB, using VIA lighting channel {} ({})",
                channel,
                via_channel_name(channel)
            )?;
        }
        writeln!(f, "current settings:")?;
        if self.via_channel.is_some() {
            // VialRGB names don't apply to VIA effect ids
            match self.via_effects.iter().find(|(id, _)| *id == self.effect) {
                Some((_, name)) => writeln!(f, "\teffect: {} - {}", self.effect, name)?,
                None => writeln!(f, "\teffect: {}", self.effect)?,
            }
        } else if let Ok(name) = RGBInfo::effect_name(self.effect) {
            writeln!(f, "\teffect: {} - {}", self.effect, name)?;
        };
        writeln!(f, "\teffect_speed: {}", self.effect_speed)?;
        writeln!(
            f,
            "\tcolor: (h={}, s={}, v={}) - {}",
            self.color_h,
            self.color_s,
            self.color_v,
            hsv_to_rgb(
                self.color_h,
                self.color_s,
                self.color_v,
                self.max_brightness
            )
        )?;
        Ok(())
    }
}

pub fn load_rgb_info(device: &HidDevice) -> Result<RGBInfo> {
    let version: u16;
    let mut max_brightness: u8;
    let mut via_channel: Option<u8> = None;
    let mut effect: u16 = 0;
    let mut effect_speed: u8 = 0;
    let mut color_h: u8 = 0;
    let mut color_s: u8 = 0;
    let mut color_v: u8 = 0;
    let mut leds_count: u16 = 0;

    let mut effects: Vec<u16> = Vec::new();
    effects.push(0);

    match send_recv(device, &[CMD_VIA_LIGHTING_GET_VALUE, VIALRGB_GET_INFO]) {
        Ok(data) => {
            if data[0] != VIA_UNHANDLED {
                version = (data[2] as u16) + ((data[3] as u16) << 8);
                max_brightness = data[4];
                let mut effect: u16 = 0;
                'top: loop {
                    let e2 = (effect >> 8 & 0xFF) as u8;
                    let e1 = (effect & 0xFF) as u8;

                    match send_recv(
                        device,
                        &[CMD_VIA_LIGHTING_GET_VALUE, VIALRGB_GET_SUPPORTED, e1, e2],
                    ) {
                        Ok(data) => {
                            for i in 0..15 {
                                effect = (data[i * 2 + 2] as u16) + ((data[i * 2 + 3] as u16) << 8);
                                if effect == 0xFFFF {
                                    break 'top;
                                }
                                effects.push(effect);
                            }
                        }
                        Err(e) => return Err(e),
                    }
                }
            } else {
                version = 0;
                max_brightness = 0;
            }
        }
        Err(e) => return Err(e),
    }

    if version == 1 {
        match send_recv(device, &[CMD_VIA_LIGHTING_GET_VALUE, VIALRGB_GET_MODE]) {
            Ok(data) => {
                effect = (data[2] as u16) + ((data[3] as u16) << 8);
                effect_speed = data[4];
                color_h = data[5];
                color_s = data[6];
                color_v = data[7];
            }
            Err(e) => return Err(e),
        }
        match send_recv(
            device,
            &[CMD_VIA_LIGHTING_GET_VALUE, VIALRGB_GET_NUMBER_LEDS],
        ) {
            Ok(data) => {
                leds_count = (data[2] as u16) + ((data[3] as u16) << 8);
            }
            Err(e) => return Err(e),
        }
    }

    if version == 0 {
        // no VialRGB, look for stock VIA v3 lighting channels
        for channel in [VIA_CHANNEL_RGB_MATRIX, VIA_CHANNEL_RGBLIGHT] {
            let Some(brightness) = via_get_value(device, channel, VIA_LIGHTING_BRIGHTNESS)? else {
                continue;
            };
            via_channel = Some(channel);
            max_brightness = 255;
            color_v = brightness[0];
            if let Some(v) = via_get_value(device, channel, VIA_LIGHTING_EFFECT)? {
                effect = v[0] as u16;
            }
            if let Some(v) = via_get_value(device, channel, VIA_LIGHTING_EFFECT_SPEED)? {
                effect_speed = v[0];
            }
            if let Some(v) = via_get_value(device, channel, VIA_LIGHTING_COLOR)? {
                color_h = v[0];
                color_s = v[1];
            }
            break;
        }
    }

    // best guess until a keyboard specification says otherwise, rgb_matrix ids
    // depend on the effects built into the firmware so there is no safe guess
    let via_effects = match via_channel {
        Some(VIA_CHANNEL_RGBLIGHT) => stock_effects(&VIA_RGBLIGHT_EFFECTS),
        _ => Vec::new(),
    };

    Ok(RGBInfo {
        via_channel,
        via_effects,
        via_effects_from_spec: false,
        version,
        max_brightness,
        effects,
        effect,
        effect_speed,
        color_h,
        color_s,
        color_v,
        leds_count,
    })
}

pub fn set_rgb_mode(device: &HidDevice, rgb_info: &RGBInfo) -> Result<()> {
    if let Some(channel) = rgb_info.via_channel {
        if rgb_info.effect > 0xFF {
            return Err(anyhow!("VIA lighting effect id must be 0-255"));
        }
        via_set_value(
            device,
            channel,
            VIA_LIGHTING_EFFECT,
            &[rgb_info.effect as u8],
        )?;
        via_set_value(
            device,
            channel,
            VIA_LIGHTING_EFFECT_SPEED,
            &[rgb_info.effect_speed],
        )?;
        via_set_value(
            device,
            channel,
            VIA_LIGHTING_COLOR,
            &[rgb_info.color_h, rgb_info.color_s],
        )?;
        via_set_value(
            device,
            channel,
            VIA_LIGHTING_BRIGHTNESS,
            &[rgb_info.color_v],
        )?;
        return Ok(());
    }
    if rgb_info.version == 0 {
        return Err(anyhow!("keyboard has no VialRGB nor VIA lighting support"));
    }
    let e1 = (rgb_info.effect & 0xFF) as u8;
    let e2 = ((rgb_info.effect >> 8) & 0xFF) as u8;
    match send_recv(
        device,
        &[
            CMD_VIA_LIGHTING_SET_VALUE,
            VIALRGB_SET_MODE,
            e1,
            e2,
            rgb_info.effect_speed,
            rgb_info.color_h,
            rgb_info.color_s,
            rgb_info.color_v,
        ],
    ) {
        Ok(_) => {}
        Err(e) => return Err(e),
    }

    Ok(())
}

pub fn persist_rgb(device: &HidDevice, rgb_info: &RGBInfo) -> Result<()> {
    // VIA v3 saves per channel, VialRGB ignores the extra byte
    let channel = rgb_info.via_channel.unwrap_or(0);
    let data = send_recv(device, &[CMD_VIA_LIGHTING_SAVE, channel])?;
    if data[0] == VIA_UNHANDLED {
        return Err(anyhow!("keyboard rejected lighting save"));
    }

    Ok(())
}

const LEDS_PER_REQ: u16 = 8;

fn set_leds_range(
    device: &HidDevice,
    from: u16,
    to: u16,
    color: &str,
    max_brightness: u8,
) -> Result<()> {
    if to - from > LEDS_PER_REQ {
        let mut current_from = from;
        while current_from < to {
            set_leds_range(
                device,
                current_from,
                min(to, current_from + LEDS_PER_REQ),
                color,
                max_brightness,
            )?;
            current_from += LEDS_PER_REQ + 1;
        }
        return Ok(());
    }
    let (h, s, v) = rgb_to_hsv(color, max_brightness)?;
    let mut buff: [u8; MESSAGE_LENGTH] = [0u8; MESSAGE_LENGTH];
    buff[0] = CMD_VIA_LIGHTING_SET_VALUE;
    buff[1] = VIALRGB_DIRECT_FASTSET;
    buff[2] = (from & 0xFF) as u8;
    buff[3] = (from >> 8 & 0xFF) as u8;
    buff[4] = (to - from + 1) as u8;
    for i in 0..=(to - from) {
        let start = (5 + i * 3) as usize;
        buff[start] = h;
        buff[start + 1] = s;
        buff[start + 2] = v;
    }
    //println!("{:?}", buff);
    match send_recv(device, &buff) {
        Ok(_) => {
            //println!("{:?}", data);
        }
        Err(e) => return Err(e),
    }
    //println!("{}->{} = {} = {} {} {}", from, to, color, h, s, v);
    Ok(())
}

pub fn set_leds_direct(device: &HidDevice, command: &str, max_brightness: u8) -> Result<()> {
    let instructions = command.replace(" ", "");
    for instruction in instructions.split(";") {
        if let Some((leds, color)) = instruction.split_once("=") {
            for led in leds.split(",") {
                if let Some((led_from, led_to)) = led.split_once("-") {
                    set_leds_range(
                        device,
                        led_from.parse()?,
                        led_to.parse()?,
                        color,
                        max_brightness,
                    )?;
                } else {
                    let led_num: u16 = led.parse()?;
                    set_leds_range(device, led_num, led_num, color, max_brightness)?;
                }
            }
        } else {
            return Err(anyhow!("Bad instruction"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn names(effects: &[(u16, String)]) -> Vec<(u16, &str)> {
        effects
            .iter()
            .map(|(id, name)| (*id, name.as_str()))
            .collect()
    }

    #[test]
    fn custom_menu_with_plain_names_uses_position_as_id() {
        let meta = json!({"menus": [{"label": "Lighting", "content": [{"label": "Underglow", "content": [
            {"label": "Brightness", "type": "range", "options": [0, 255], "content": ["id_qmk_rgblight_brightness", 2, 1]},
            {"label": "Effect", "type": "dropdown", "content": ["id_qmk_rgblight_effect", 2, 2],
             "options": ["All Off", "Solid Color", "Breathing 1"]}
        ]}]}]});
        let effects = via_effects_from_meta(&meta, VIA_CHANNEL_RGBLIGHT).unwrap();
        assert_eq!(
            names(&effects),
            [(0, "All Off"), (1, "Solid Color"), (2, "Breathing 1")]
        );
    }

    #[test]
    fn custom_menu_with_pairs_uses_given_id() {
        let meta = json!({"menus": [{"label": "Lighting", "content": [{"label": "Backlight", "content": [
            {"label": "Effect", "type": "dropdown", "content": ["id_qmk_rgb_matrix_effect", 3, 2],
             "options": [["All Off", 0], ["Solid Color", 1], ["Cycle All", 13]]}
        ]}]}]});
        let effects = via_effects_from_meta(&meta, VIA_CHANNEL_RGB_MATRIX).unwrap();
        assert_eq!(
            names(&effects),
            [(0, "All Off"), (1, "Solid Color"), (13, "Cycle All")]
        );
    }

    #[test]
    fn dropdown_of_another_channel_or_value_is_ignored() {
        let meta = json!({"menus": [{"label": "Lighting", "content": [
            {"label": "Effect", "type": "dropdown", "content": ["id_qmk_rgb_matrix_effect", 3, 2], "options": ["All Off"]},
            {"label": "Mode", "type": "dropdown", "content": ["id_custom_mode", 2, 7], "options": ["A", "B"]}
        ]}]});
        assert!(via_effects_from_meta(&meta, VIA_CHANNEL_RGBLIGHT).is_none());
    }

    #[test]
    fn stock_menu_reference_gives_stock_list() {
        let meta = json!({"menus": ["qmk_backlight_rgblight"]});
        let effects = via_effects_from_meta(&meta, VIA_CHANNEL_RGBLIGHT).unwrap();
        assert_eq!(effects.len(), 43);
        assert_eq!(names(&effects)[42], (42, "Twinkle 6"));
        assert!(via_effects_from_meta(&meta, VIA_CHANNEL_RGB_MATRIX).is_none());

        let meta = json!({"menus": ["qmk_rgb_matrix"]});
        let effects = via_effects_from_meta(&meta, VIA_CHANNEL_RGB_MATRIX).unwrap();
        assert_eq!(names(&effects)[44], (44, "Solid Multi Splash"));
    }

    #[test]
    fn specification_without_menus_has_no_effects() {
        let meta = json!({"name": "old", "matrix": {"rows": 5, "cols": 15}});
        assert!(via_effects_from_meta(&meta, VIA_CHANNEL_RGBLIGHT).is_none());
    }
}
