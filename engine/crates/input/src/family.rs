//! Controller hardware family detection (USB vendor/product IDs and names).
//!
//! Public USB IDs are drawn from the Linux USB ID repository (usb.ids), the
//! Linux kernel hid-nintendo driver, and SDL GameControllerDB public tables.

use crate::{pad_kind, PadKind};

/// Which pad a controller is, as far as the input library can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadFamily {
    /// DualShock 2 or 3, through an adapter or natively.
    Ds2,
    Ds4,
    Ds5,
    XboxOriginal,
    /// Xbox One, Series and 360: the same buttons, the XInput class. Also any
    /// pad nothing identifies, as most third-party pads copy this layout.
    XboxOne,
    /// Nintendo Switch Pro Controller, Joy-Con, and Switch-layout third-party
    /// controllers (A right, B bottom, X top, Y left).
    SwitchPro,
}

const SONY: u16 = 0x054c;
const MICROSOFT: u16 = 0x045e;
/// GameSir's USB vendor ID: its G7 Pro is 3537:1022.
const GAMESIR: u16 = 0x3537;
/// Nintendo's USB vendor ID (usb.ids 057e).
const NINTENDO: u16 = 0x057e;
/// HORI's USB vendor ID (usb.ids 0f0d).
const HORI: u16 = 0x0f0d;
/// PowerA / Bensussen Deutsch & Associates USB vendor ID (usb.ids 20d6).
const POWERA: u16 = 0x20d6;
/// Performance Designed Products (PDP) USB vendor ID (usb.ids 0e6f).
const PDP: u16 = 0x0e6f;

const SONY_DS3: [u16; 1] = [0x0268];
const SONY_DS4: [u16; 3] = [0x05c4, 0x09cc, 0x0ba0];
const SONY_DS5: [u16; 2] = [0x0ce6, 0x0df2];
const MS_DUKE: [u16; 5] = [0x0202, 0x0285, 0x0287, 0x0288, 0x0289];
const MS_XINPUT: [u16; 14] = [
    0x028e, 0x028f, 0x0291, 0x02a1, 0x0719, 0x02d1, 0x02dd, 0x02e3, 0x02ea, 0x02fd, 0x0b00, 0x0b05,
    0x0b12, 0x0b13,
];
// Nintendo Switch controllers from Linux hid-nintendo and public usb.ids:
// 2006 Joy-Con (L), 2007 Joy-Con (R), 2009 Switch Pro Controller (also spoofed
// by 8BitDo and other clones in Switch mode), 200e Joy-Con Charging Grip,
// 2017 NSO SNES Controller.
const NINTENDO_SWITCH: [u16; 5] = [0x2006, 0x2007, 0x2009, 0x200e, 0x2017];
// HORI Switch controllers (usb.ids / SDL GameControllerDB names):
// 0092 Pokken Tournament DX Pro, 00aa Real Arcade Pro for Switch,
// 00c1 HORIPAD for Nintendo Switch, 00f6 Horipad Switch Controller,
// 0185 Switch Split Pad Pro. Other HORI pads use Xbox or PS layouts.
const HORI_SWITCH: [u16; 5] = [0x0092, 0x00aa, 0x00c1, 0x00f6, 0x0185];
// PowerA Switch controllers (public usb.ids / SDL GameControllerDB):
// a711 Wired Switch, a712 Fusion FightPad, a713 Enhanced Wired Switch.
const POWERA_SWITCH: [u16; 3] = [0xa711, 0xa712, 0xa713];
// PDP Switch Faceoff / Afterglow controllers (public usb.ids / SDL GameControllerDB).
const PDP_SWITCH: [u16; 6] = [0x0180, 0x0181, 0x0184, 0x0185, 0x0187, 0x0188];

/// PadFamily from what the OS reports: the USB IDs first, then the name,
/// then what is left of a Sony ID. Anything else is PadFamily::XboxOne, the
/// layout most third-party pads copy; a wrong guess only changes prompts.
pub fn family_of(name: &str, hw: Option<HwId>, kind: PadKind) -> PadFamily {
    match hw {
        Some((SONY, p)) if SONY_DS3.contains(&p) => return PadFamily::Ds2,
        Some((SONY, p)) if SONY_DS4.contains(&p) => return PadFamily::Ds4,
        Some((SONY, p)) if SONY_DS5.contains(&p) => return PadFamily::Ds5,
        Some((MICROSOFT, p)) if MS_DUKE.contains(&p) => return PadFamily::XboxOriginal,
        Some((MICROSOFT, p)) if MS_XINPUT.contains(&p) => return PadFamily::XboxOne,
        Some((GAMESIR, _)) => return PadFamily::XboxOne,
        Some((NINTENDO, p)) if NINTENDO_SWITCH.contains(&p) => return PadFamily::SwitchPro,
        Some((HORI, p)) if HORI_SWITCH.contains(&p) => return PadFamily::SwitchPro,
        Some((POWERA, p)) if POWERA_SWITCH.contains(&p) => return PadFamily::SwitchPro,
        Some((PDP, p)) if PDP_SWITCH.contains(&p) => return PadFamily::SwitchPro,
        _ => {}
    }
    let name = name.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    if has(&["gamesir"]) {
        PadFamily::XboxOne
    } else if has(&["dualsense", "ps5"]) {
        PadFamily::Ds5
    } else if has(&[
        "dualshock 4",
        "dualshock4",
        "ps4",
        // The kernel's name for the first DS4 alone.
        "sony computer entertainment",
    ]) {
        PadFamily::Ds4
    } else if has(&[
        "dualshock",
        "playstation",
        "ps2",
        "ps3",
        "sony interactive entertainment wireless",
    ]) {
        // The kernel names a DS4 and a DS5 alike; their IDs were read above.
        PadFamily::Ds2
    } else if has(&[
        "xbox one",
        "xbox series",
        "xbox 360",
        "x-box 360",
        "x-box one",
        // The Linux xpad driver's name for a modern pad not in its table.
        "generic x-box pad",
    ]) || has(&["xbox wireless", "xinput"])
    {
        PadFamily::XboxOne
    } else if has(&["x-box", "xbox"]) {
        // Windows' own name for its XInput class says Xbox and nothing more.
        if kind == PadKind::Unified {
            PadFamily::XboxOne
        } else {
            PadFamily::XboxOriginal
        }
    } else if has(&[
        "nintendo switch",
        "switch pro",
        // The Switch Pro's own USB name. Checked after Xbox, so a pad
        // named Xbox and Pro Controller stays Xbox.
        "pro controller",
        "joy-con",
        "joycon",
    ]) {
        PadFamily::SwitchPro
    } else if matches!(hw, Some((SONY, _))) {
        // A Sony pad newer than the IDs above: still PlayStation symbols.
        PadFamily::Ds4
    } else {
        PadFamily::XboxOne
    }
}

/// PadFamily of a connected pad.
pub fn pad_family(pad: &gilrs::Gamepad<'_>) -> PadFamily {
    family_of(pad.name(), hw_id(pad), pad_kind(pad))
}

/// A pad's hardware identity: its USB vendor and product IDs, when the OS
/// reports both.
pub type HwId = (u16, u16);

/// HwId of a connected pad.
pub fn hw_id(pad: &gilrs::Gamepad<'_>) -> Option<HwId> {
    Some((pad.vendor_id()?, pad.product_id()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The USB IDs decide first; the name only when they say nothing.
    #[test]
    fn pads_are_named_by_id_then_by_name() {
        use PadFamily as F;
        use PadKind::{Raw, Sdl, Unified};
        for (hw, family) in [
            ((0x054c, 0x05c4), F::Ds4),
            ((0x054c, 0x09cc), F::Ds4),
            ((0x054c, 0x0ce6), F::Ds5),
            ((0x054c, 0x0df2), F::Ds5),
            ((0x054c, 0x0268), F::Ds2),
            ((0x045e, 0x0202), F::XboxOriginal),
            ((0x045e, 0x0289), F::XboxOriginal),
            ((0x045e, 0x02ea), F::XboxOne),
            ((0x045e, 0x0b12), F::XboxOne),
            ((0x045e, 0x028e), F::XboxOne),
            // The maintainer's GameSir G7 Pro, and any other GameSir ID.
            ((0x3537, 0x1022), F::XboxOne),
            ((0x3537, 0x0001), F::XboxOne),
            // Nintendo Switch Pro, Joy-Con, and common Switch-layout clones.
            ((0x057e, 0x2009), F::SwitchPro),
            ((0x057e, 0x2006), F::SwitchPro),
            ((0x057e, 0x2007), F::SwitchPro),
            ((0x057e, 0x200e), F::SwitchPro),
            ((0x0f0d, 0x00c1), F::SwitchPro),
            ((0x0f0d, 0x00f6), F::SwitchPro),
            ((0x0f0d, 0x0185), F::SwitchPro),
            ((0x0e6f, 0x0180), F::SwitchPro),
            // HORIPAD ONE and PDP Xbox pads share those vendors.
            ((0x0f0d, 0x0067), F::XboxOne),
            ((0x0e6f, 0x02a4), F::XboxOne),
            ((0x20d6, 0xa711), F::SwitchPro),
            ((0x20d6, 0xa713), F::SwitchPro),
            ((0x0e6f, 0x0185), F::SwitchPro),
            // A Sony ID not listed stays PlayStation.
            ((0x054c, 0x0fff), F::Ds4),
            // Vendors nothing names (e.g. 8BitDo in XInput mode): Xbox fallback.
            ((0x2dc8, 0x3106), F::XboxOne),
        ] {
            assert_eq!(family_of("pad", Some(hw), Sdl), family, "{hw:04x?}");
        }
        // The kernel's name for a DS4 and a DS5 alike: the ID tells them apart.
        let kernel = "Sony Interactive Entertainment Wireless Controller";
        assert_eq!(family_of(kernel, Some((0x054c, 0x0ce6)), Sdl), F::Ds5);
        assert_eq!(family_of(kernel, Some((0x054c, 0x09cc)), Sdl), F::Ds4);
        for (name, kind, family) in [
            ("DualSense Wireless Controller", Sdl, F::Ds5),
            ("PS4 Controller", Sdl, F::Ds4),
            ("Sony DualShock 4", Sdl, F::Ds4),
            ("PS2 to USB adapter", Raw, F::Ds2),
            ("Nintendo Switch Pro Controller", Sdl, F::SwitchPro),
            ("Pro Controller", Sdl, F::SwitchPro),
            ("Nintendo Switch Joy-Con (L/R)", Sdl, F::SwitchPro),
            ("HORIPAD for Nintendo Switch", Sdl, F::SwitchPro),
            // HORI's Xbox and PS pads keep their own layouts.
            ("HORIPAD ONE", Sdl, F::XboxOne),
            ("Horipad Steam", Sdl, F::XboxOne),
            ("PowerA Xbox Series Pro Controller", Sdl, F::XboxOne),
            ("Microsoft X-Box pad v1 (US)", Sdl, F::XboxOriginal),
            ("Microsoft X-Box 360 pad", Sdl, F::XboxOne),
            ("Microsoft X-Box One pad", Sdl, F::XboxOne),
            ("Xbox Series X Controller", Sdl, F::XboxOne),
            ("Xbox Controller", Unified, F::XboxOne),
            ("Controller (GameSir G7 Pro)", Unified, F::XboxOne),
            ("GameSir G7 Pro", Sdl, F::XboxOne),
            ("GameSir-T4 PS4 mode", Raw, F::XboxOne),
            ("Generic X-Box pad", Sdl, F::XboxOne),
            (
                "Sony Computer Entertainment Wireless Controller",
                Sdl,
                F::Ds4,
            ),
            ("Sony PLAYSTATION(R)3 Controller", Sdl, F::Ds2),
            ("Twin USB Joystick", Raw, F::XboxOne),
            ("", Raw, F::XboxOne),
        ] {
            assert_eq!(family_of(name, None, kind), family, "{name}");
        }
    }
}
