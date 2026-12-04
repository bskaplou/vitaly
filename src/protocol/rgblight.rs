use anyhow::{Result, anyhow};
use std::fmt;

use crate::protocol::rgb::{hsv_to_rgb, rgb_to_hsv};
use crate::protocol::{
    CMD_VIA_LIGHTING_GET_VALUE, CMD_VIA_LIGHTING_SAVE, CMD_VIA_LIGHTING_SET_VALUE, VIA_UNHANDLED,
    send_recv,
};
use hidapi::HidDevice;

// VIA value ids for QMK rgblight (underglow), see quantum/via.h
const QMK_RGBLIGHT_BRIGHTNESS: u8 = 0x80;
const QMK_RGBLIGHT_EFFECT: u8 = 0x81;
const QMK_RGBLIGHT_EFFECT_SPEED: u8 = 0x82;
const QMK_RGBLIGHT_COLOR: u8 = 0x83;

// rgblight mode numbers when every animation is compiled in, in QMK's
// rgblight_modes.h order. Keyboards that disable some animations shift the
// numbering, and the firmware gives no way to query which ones are present.
const EFFECTS: [&str; 43] = [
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

#[derive(Debug)]
pub struct RgblightInfo {
    pub effect: u8,
    pub effect_speed: u8,
    pub color_h: u8,
    pub color_s: u8,
    pub color_v: u8,
}

impl RgblightInfo {
    pub fn effect_name(id: u8) -> Option<&'static str> {
        EFFECTS.get(id as usize).copied()
    }

    pub fn dump_supported_effects() {
        println!("rgblight effects (numbering assumes all animations are compiled in):");
        for (id, name) in EFFECTS.iter().enumerate() {
            println!("{}) {}", id, name);
        }
    }

    pub fn set_color(&mut self, color: &str) -> Result<()> {
        let (h, s, v) = rgb_to_hsv(color, u8::MAX)?;
        self.color_h = h;
        self.color_s = s;
        self.color_v = v;
        Ok(())
    }
}

impl fmt::Display for RgblightInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> Result<(), std::fmt::Error> {
        writeln!(f, "QMK rgblight (underglow)")?;
        writeln!(f, "current settings:")?;
        match RgblightInfo::effect_name(self.effect) {
            Some(name) => writeln!(f, "\teffect: {} - {}", self.effect, name)?,
            None => writeln!(f, "\teffect: {}", self.effect)?,
        }
        writeln!(f, "\teffect_speed: {}", self.effect_speed)?;
        writeln!(f, "\tbrightness: {}", self.color_v)?;
        writeln!(
            f,
            "\tcolor: (h={}, s={}) - {}",
            self.color_h,
            self.color_s,
            hsv_to_rgb(self.color_h, self.color_s, u8::MAX, u8::MAX)
        )
    }
}

fn get_value(device: &HidDevice, value_id: u8) -> Result<[u8; 2]> {
    let data = send_recv(device, &[CMD_VIA_LIGHTING_GET_VALUE, value_id])?;
    if data[0] == VIA_UNHANDLED {
        return Err(anyhow!("keyboard does not handle rgblight value {:#04x}", value_id));
    }
    Ok([data[2], data[3]])
}

fn set_value(device: &HidDevice, value_id: u8, value: &[u8]) -> Result<()> {
    let mut buff = vec![CMD_VIA_LIGHTING_SET_VALUE, value_id];
    buff.extend_from_slice(value);
    let data = send_recv(device, &buff)?;
    if data[0] == VIA_UNHANDLED {
        return Err(anyhow!("keyboard does not handle rgblight value {:#04x}", value_id));
    }
    Ok(())
}

pub fn load_rgblight_info(device: &HidDevice) -> Result<RgblightInfo> {
    let [color_v, _] = get_value(device, QMK_RGBLIGHT_BRIGHTNESS)?;
    let [effect, _] = get_value(device, QMK_RGBLIGHT_EFFECT)?;
    let [effect_speed, _] = get_value(device, QMK_RGBLIGHT_EFFECT_SPEED)?;
    let [color_h, color_s] = get_value(device, QMK_RGBLIGHT_COLOR)?;
    Ok(RgblightInfo {
        effect,
        effect_speed,
        color_h,
        color_s,
        color_v,
    })
}

pub fn set_rgblight(device: &HidDevice, info: &RgblightInfo) -> Result<()> {
    // Order matters: the firmware's color setter keeps the current brightness
    // and the brightness setter keeps the current hue/saturation.
    set_value(device, QMK_RGBLIGHT_EFFECT, &[info.effect])?;
    set_value(device, QMK_RGBLIGHT_EFFECT_SPEED, &[info.effect_speed])?;
    set_value(device, QMK_RGBLIGHT_COLOR, &[info.color_h, info.color_s])?;
    set_value(device, QMK_RGBLIGHT_BRIGHTNESS, &[info.color_v])?;
    Ok(())
}

pub fn persist_rgblight(device: &HidDevice) -> Result<()> {
    send_recv(device, &[CMD_VIA_LIGHTING_SAVE])?;
    Ok(())
}
