//! Which connected devices are gamepads (issue #203).
//!
//! On Linux gilrs opens every event node udev tags `ID_INPUT_JOYSTICK` that
//! has a button and two axes. udev tags a node a joystick for joystick-only
//! codes alone, the d-pad keys (BTN_DPAD_*) among them, and many keyboards
//! declare a "System Control" or consumer-control collection whose usage range
//! covers the HID d-pad and hat usages. So a keyboard's System Control node
//! (and the like: media remotes, receivers, some mice) arrives as a gamepad
//! with no sticks and no face buttons. It took the pad slot and showed the
//! "no mapping" warning.
//!
//! A mapping line cannot tell us what a device is. gilrs reads a line's `aN`
//! and `bN` as indexes into the device's own axis and button lists, and on
//! Linux those lists hold hats, d-pad keys and keyboard keys too. So a plain
//! pad line set for the System Control node "resolves" a left stick (the hat)
//! and face buttons (the d-pad keys). And Linux GUIDs carry no node name, so a
//! DB line for a pad also lands on that pad's non-pad sibling nodes. A line
//! therefore only decides where the capabilities say nothing.
//!
//! The rule, first match wins:
//! 1. the OS's own gamepad class (Windows.Gaming.Input `Gamepad`) is a gamepad;
//! 2. where the device's evdev capabilities can be read (Linux), in order:
//!    - a motion sensor is not a gamepad;
//!    - a device with no gamepad or joystick button (BTN_0 to BTN_9,
//!      BTN_JOYSTICK to BTN_THUMBR, BTN_TRIGGER_HAPPY*) is not one, whatever
//!      a mapping line says: keyboards, remotes, consumer controls, mice;
//!    - an SDL mapping line (DB, `pads.txt` or `SDL_GAMECONTROLLERCONFIG`)
//!      that resolves the move stick and a face button makes it one;
//!    - so does a direction control: ABS_X and ABS_Y, a hat pair, any two
//!      stick, pedal or wheel axes, or the four d-pad keys;
//!    - so does a face button the input library resolved;
//! 3. otherwise (no capabilities: Windows' raw devices, macOS) such an SDL
//!    line, or a resolved move stick or face button, makes it a gamepad.
//!
//! Anything else is left out of the pad slots, the seats, the active pad and
//! the warnings, and the log says why.

use crate::PadKind;

/// ABS_X to ABS_HAT3Y: sticks, throttle, rudder, wheel, pedals, hats. The
/// pen, touch and multitouch codes start after.
const DIRECTION_AXES: std::ops::RangeInclusive<u16> = 0x00..=0x17;
/// ABS_HAT0X/Y to ABS_HAT3X/Y.
const HAT_PAIRS: [(u16, u16); 4] = [(0x10, 0x11), (0x12, 0x13), (0x14, 0x15), (0x16, 0x17)];
const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
/// BTN_MISC (BTN_0..BTN_9): joystick buttons to SDL and gilrs-core. BTN_MOUSE
/// (0x110) starts the mouse buttons.
const MISC_BUTTONS: std::ops::Range<u16> = 0x100..0x110;
/// BTN_JOYSTICK (BTN_TRIGGER) up to BTN_THUMBR: the joystick and gamepad
/// buttons. BTN_DIGI (0x140) starts the pen and touch codes.
const JOY_BUTTONS: std::ops::Range<u16> = 0x120..0x140;
/// BTN_TRIGGER_HAPPY1 to BTN_TRIGGER_HAPPY40.
const HAPPY_BUTTONS: std::ops::RangeInclusive<u16> = 0x2c0..=0x2e7;
/// BTN_DPAD_UP, DOWN, LEFT, RIGHT.
const DPAD_KEYS: [u16; 4] = [0x220, 0x221, 0x222, 0x223];
const INPUT_PROP_ACCELEROMETER: u16 = 0x06;

/// One event node's capability bits: its key codes, absolute axes and
/// input properties.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EvdevCaps {
    pub keys: Vec<u16>,
    pub abs: Vec<u16>,
    pub props: Vec<u16>,
}

impl EvdevCaps {
    fn key(&self, k: u16) -> bool {
        self.keys.contains(&k)
    }

    fn axis(&self, a: u16) -> bool {
        self.abs.contains(&a)
    }

    /// A gamepad or joystick button, not a keyboard key, a mouse button or a
    /// d-pad arm.
    pub fn has_gamepad_button(&self) -> bool {
        self.keys.iter().any(|k| {
            MISC_BUTTONS.contains(k) || JOY_BUTTONS.contains(k) || HAPPY_BUTTONS.contains(k)
        })
    }

    /// Something to move or steer with: a stick, a hat, any two stick, wheel
    /// or pedal axes, or the four d-pad keys.
    pub fn has_direction(&self) -> bool {
        (self.axis(ABS_X) && self.axis(ABS_Y))
            || HAT_PAIRS.iter().any(|&(x, y)| self.axis(x) && self.axis(y))
            || self
                .abs
                .iter()
                .filter(|a| DIRECTION_AXES.contains(a))
                .count()
                >= 2
            || DPAD_KEYS.iter().all(|&k| self.key(k))
    }
}

/// What the input library resolved on a device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resolved {
    /// Both left-stick axes.
    pub left_stick: bool,
    /// How many of South, East, West and North.
    pub face_buttons: u8,
}

/// What is known about one connected device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceDesc {
    pub kind: PadKind,
    pub resolved: Resolved,
    /// `None` where they cannot be read (not Linux, a sandbox).
    pub caps: Option<EvdevCaps>,
}

/// Why a device is or is not a gamepad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    OsGamepad,
    MappingLine,
    Capabilities,
    ResolvedControls,
    MotionSensor,
    NoGamepadButton,
    NoStickOrDpad,
    NothingResolved,
}

impl Reason {
    pub fn text(self) -> &'static str {
        match self {
            Reason::OsGamepad => "the OS's gamepad class",
            Reason::MappingLine => "an SDL mapping line maps its stick and buttons",
            Reason::Capabilities => "gamepad buttons and a stick, hat or d-pad",
            Reason::ResolvedControls => "a mapped stick or face button",
            Reason::MotionSensor => "a motion sensor",
            Reason::NoGamepadButton => "no gamepad or joystick button",
            Reason::NoStickOrDpad => "no stick, hat or d-pad",
            Reason::NothingResolved => "no stick or face button mapped",
        }
    }
}

/// A device's class and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Gamepad(Reason),
    NotGamepad(Reason),
}

impl Verdict {
    pub fn is_gamepad(self) -> bool {
        matches!(self, Verdict::Gamepad(_))
    }

    pub fn reason(self) -> Reason {
        match self {
            Verdict::Gamepad(r) | Verdict::NotGamepad(r) => r,
        }
    }
}

/// The rule the module header gives.
pub fn classify(d: &DeviceDesc) -> Verdict {
    use Verdict::{Gamepad, NotGamepad};
    if d.kind == PadKind::Unified {
        return Gamepad(Reason::OsGamepad);
    }
    let line = d.kind == PadKind::Sdl && d.resolved.left_stick && d.resolved.face_buttons > 0;
    if let Some(c) = &d.caps {
        return if c.props.contains(&INPUT_PROP_ACCELEROMETER) {
            NotGamepad(Reason::MotionSensor)
        } else if !c.has_gamepad_button() {
            NotGamepad(Reason::NoGamepadButton)
        } else if line {
            Gamepad(Reason::MappingLine)
        } else if c.has_direction() {
            Gamepad(Reason::Capabilities)
        } else if d.resolved.face_buttons > 0 {
            Gamepad(Reason::ResolvedControls)
        } else {
            NotGamepad(Reason::NoStickOrDpad)
        };
    }
    if line {
        Gamepad(Reason::MappingLine)
    } else if d.resolved.left_stick || d.resolved.face_buttons > 0 {
        Gamepad(Reason::ResolvedControls)
    } else {
        NotGamepad(Reason::NothingResolved)
    }
}

/// What gilrs resolved on a connected pad.
pub fn resolved(pad: &gilrs::Gamepad<'_>) -> Resolved {
    use gilrs::{Axis, Button};
    Resolved {
        left_stick: pad.axis_code(Axis::LeftStickX).is_some()
            && pad.axis_code(Axis::LeftStickY).is_some(),
        face_buttons: [Button::South, Button::East, Button::West, Button::North]
            .into_iter()
            .filter(|&b| pad.button_code(b).is_some())
            .count() as u8,
    }
}

/// [`Verdict`] of a connected pad, worked out once per device and mapping.
pub fn verdict(pad: &gilrs::Gamepad<'_>) -> Verdict {
    use std::hash::{Hash, Hasher};
    use std::sync::{Mutex, OnceLock};
    type Cache = std::collections::HashMap<gilrs::GamepadId, (u64, Verdict)>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    // What the verdict depends on, without allocating: a reused id, another
    // node or another mapping (a second Gilrs, a test) works it out again.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    pad.uuid().hash(&mut h);
    pad.os_name().hash(&mut h);
    pad.map_name().hash(&mut h);
    (pad.mapping_source() == gilrs::MappingSource::SdlMappings).hash(&mut h);
    #[cfg(target_os = "linux")]
    gilrs::LinuxGamepadExt::devpath(pad).hash(&mut h);
    let key = h.finish();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(&(k, v)) = cache.lock().ok().as_ref().and_then(|c| c.get(&pad.id())) {
        if k == key {
            return v;
        }
    }
    let kind = crate::pad_kind(pad);
    let caps = if kind == PadKind::Unified {
        None
    } else {
        caps_of(pad)
    };
    let v = classify(&DeviceDesc {
        kind,
        resolved: resolved(pad),
        caps,
    });
    if let Ok(mut c) = cache.lock() {
        c.insert(pad.id(), (key, v));
    }
    v
}

/// The capabilities of the event node gilrs opened for this pad.
#[cfg(target_os = "linux")]
fn caps_of(pad: &gilrs::Gamepad<'_>) -> Option<EvdevCaps> {
    evdev::caps(gilrs::LinuxGamepadExt::devpath(pad))
}

#[cfg(not(target_os = "linux"))]
fn caps_of(_: &gilrs::Gamepad<'_>) -> Option<EvdevCaps> {
    None
}

#[cfg(target_os = "linux")]
mod evdev {
    use super::EvdevCaps;

    /// `_IOC(_IOC_READ, 'E', nr, len)`.
    fn ioc_read(nr: u64, len: usize) -> u64 {
        (2 << 30) | ((len as u64) << 16) | (u64::from(b'E') << 8) | nr
    }

    fn bits(buf: &[u8]) -> Vec<u16> {
        (0..buf.len() * 8)
            .filter(|&i| buf[i / 8] & (1 << (i % 8)) != 0)
            .map(|i| i as u16)
            .collect()
    }

    /// EVIOCGBIT for EV_KEY and EV_ABS, and EVIOCGPROP, on one event node.
    pub fn caps(path: &std::path::Path) -> Option<EvdevCaps> {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        let fd = unsafe {
            libc::open(
                c.as_ptr(),
                libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return None;
        }
        // KEY_MAX 0x2ff, ABS_MAX 0x3f, INPUT_PROP_MAX 0x1f.
        let mut key = [0u8; 0x300 / 8];
        let mut abs = [0u8; 0x40 / 8];
        let mut prop = [0u8; 0x20 / 8];
        let ok = unsafe {
            libc::ioctl(fd, ioc_read(0x20 + 0x01, key.len()) as _, key.as_mut_ptr()) >= 0
                && libc::ioctl(fd, ioc_read(0x20 + 0x03, abs.len()) as _, abs.as_mut_ptr()) >= 0
        };
        // Old kernels lack EVIOCGPROP: no properties then.
        unsafe { libc::ioctl(fd, ioc_read(0x09, prop.len()) as _, prop.as_mut_ptr()) };
        unsafe { libc::close(fd) };
        ok.then(|| EvdevCaps {
            keys: bits(&key),
            abs: bits(&abs),
            props: bits(&prop),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PadKind::{Raw, Sdl, Unified};

    fn caps(keys: &[u16], abs: &[u16], props: &[u16]) -> Option<EvdevCaps> {
        Some(EvdevCaps {
            keys: keys.to_vec(),
            abs: abs.to_vec(),
            props: props.to_vec(),
        })
    }

    const NONE: Resolved = Resolved {
        left_stick: false,
        face_buttons: 0,
    };
    const FULL: Resolved = Resolved {
        left_stick: true,
        face_buttons: 4,
    };
    /// xpad's keys and axes (the Linux gamepad layout).
    const XPAD_KEYS: [u16; 11] = [
        0x130, 0x131, 0x133, 0x134, 0x136, 0x137, 0x13a, 0x13b, 0x13c, 0x13d, 0x13e,
    ];
    const XPAD_ABS: [u16; 8] = [0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x10, 0x11];

    /// One row per kind of device: how gilrs resolved it, its capabilities,
    /// and the verdict. Driver-layout devices come through as `Raw`.
    #[test]
    fn devices_are_classified_by_what_they_can_do() {
        use Reason as R;
        use Verdict::{Gamepad as G, NotGamepad as N};
        let rows: Vec<(&str, PadKind, Resolved, Option<EvdevCaps>, Verdict)> = vec![
            // #203: the keyboard's System Control node. KEY_POWER, KEY_SLEEP,
            // KEY_WAKEUP, the four BTN_DPAD keys and the hat (udev tags it a
            // joystick for the d-pad keys). gilrs resolves only its d-pad.
            (
                "Pi 500+ Keyboard System Control",
                Raw,
                NONE,
                caps(
                    &[0x74, 0x8e, 0x8f, 0x220, 0x221, 0x222, 0x223],
                    &[0x10, 0x11],
                    &[],
                ),
                N(R::NoGamepadButton),
            ),
            // The same node where capabilities cannot be read.
            (
                "System Control, no caps",
                Raw,
                NONE,
                None,
                N(R::NothingResolved),
            ),
            // A consumer-control node: media keys and a volume axis.
            (
                "Consumer Control",
                Raw,
                NONE,
                caps(&[0x71, 0x72, 0x73, 0xa3, 0xa4, 0xa5], &[0x20, 0x28], &[]),
                N(R::NoGamepadButton),
            ),
            // A mouse whose receiver also reports absolute X/Y.
            (
                "mouse with absolute axes",
                Raw,
                Resolved {
                    left_stick: true,
                    face_buttons: 0,
                },
                caps(&[0x110, 0x111, 0x112], &[0x00, 0x01], &[]),
                N(R::NoGamepadButton),
            ),
            // A pad's motion-sensor node.
            (
                "DS4 Motion Sensors",
                Raw,
                Resolved {
                    left_stick: true,
                    face_buttons: 0,
                },
                caps(&[], &[0, 1, 2, 3, 4, 5], &[INPUT_PROP_ACCELEROMETER]),
                N(R::MotionSensor),
            ),
            // A pad's touchpad node.
            (
                "DS4 Touchpad",
                Raw,
                Resolved {
                    left_stick: true,
                    face_buttons: 0,
                },
                caps(
                    &[0x110, 0x145, 0x14a],
                    &[0x00, 0x01, 0x2f, 0x35, 0x36, 0x39],
                    &[],
                ),
                N(R::NoGamepadButton),
            ),
            // A real pad with an SDL line.
            (
                "pad with an SDL line",
                Sdl,
                FULL,
                caps(&XPAD_KEYS, &XPAD_ABS, &[]),
                G(R::MappingLine),
            ),
            // The same pad, capabilities unreadable: the line still decides.
            (
                "pad with an SDL line, no caps",
                Sdl,
                FULL,
                None,
                G(R::MappingLine),
            ),
            // A real pad on the driver's layout only (xpad, no line).
            (
                "xpad, driver layout",
                Raw,
                FULL,
                caps(&XPAD_KEYS, &XPAD_ABS, &[]),
                G(R::Capabilities),
            ),
            // A generic HID pad: BTN_TRIGGER.. buttons that map to nothing,
            // sticks on X/Y and Z/Rz.
            (
                "generic HID pad, partly mapped",
                Raw,
                Resolved {
                    left_stick: true,
                    face_buttons: 0,
                },
                caps(
                    &(0x120..0x12c).collect::<Vec<_>>(),
                    &[0x00, 0x01, 0x02, 0x05, 0x10, 0x11],
                    &[],
                ),
                G(R::Capabilities),
            ),
            // An arcade stick: buttons and a hat, no analog stick.
            (
                "arcade stick",
                Raw,
                Resolved {
                    left_stick: false,
                    face_buttons: 4,
                },
                caps(
                    &[0x130, 0x131, 0x133, 0x134, 0x136, 0x137],
                    &[0x10, 0x11],
                    &[],
                ),
                G(R::Capabilities),
            ),
            // A partial SDL line (no stick): the capabilities decide.
            (
                "pad with a partial line",
                Sdl,
                Resolved {
                    left_stick: false,
                    face_buttons: 2,
                },
                caps(&XPAD_KEYS, &XPAD_ABS, &[]),
                G(R::Capabilities),
            ),
            // #203's node with a plain pad line set for its GUID (what the
            // old warning told the reporter to do): gilrs lands leftx on the
            // hat and a/b/x/y on the d-pad keys, so the line "resolves". The
            // node still has no gamepad button: not a pad.
            (
                "System Control with a pad line",
                Sdl,
                FULL,
                caps(
                    &[0x74, 0x8e, 0x8f, 0x220, 0x221, 0x222, 0x223],
                    &[0x10, 0x11],
                    &[],
                ),
                N(R::NoGamepadButton),
            ),
            // A DB line for a pad also lands on its sibling nodes (Linux
            // GUIDs carry no node name): the caps still decide.
            (
                "a pad's consumer-control sibling with the pad's DB line",
                Sdl,
                FULL,
                caps(&[0x71, 0x72, 0x73, 0xa3, 0xa4, 0xa5], &[0x20, 0x28], &[]),
                N(R::NoGamepadButton),
            ),
            (
                "a pad's motion sibling with the pad's DB line",
                Sdl,
                FULL,
                caps(&[], &[0, 1, 2, 3, 4, 5], &[INPUT_PROP_ACCELEROMETER]),
                N(R::MotionSensor),
            ),
            // A line rescues a joystick-buttoned device with no direction
            // control the caps rule knows.
            (
                "line on a buttons-only joystick",
                Sdl,
                FULL,
                caps(&(0x120..0x12c).collect::<Vec<_>>(), &[], &[]),
                G(R::MappingLine),
            ),
            // hid-wiimote's Classic Controller: BTN_A.., a KEY_* d-pad, the
            // sticks and triggers on ABS_HAT1X..ABS_HAT3Y.
            (
                "Wii Classic Controller",
                Raw,
                Resolved {
                    left_stick: false,
                    face_buttons: 4,
                },
                caps(
                    &[
                        0x67, 0x69, 0x6a, 0x6c, 0x130, 0x131, 0x133, 0x134, 0x136, 0x137,
                    ],
                    &[0x12, 0x13, 0x14, 0x15, 0x16, 0x17],
                    &[],
                ),
                G(R::Capabilities),
            ),
            // A multi-axis stick: BTN_0..BTN_7, X/Y/throttle and a hat.
            (
                "BTN_MISC joystick",
                Raw,
                NONE,
                caps(
                    &(0x100..0x108).collect::<Vec<_>>(),
                    &[0x00, 0x01, 0x06, 0x10, 0x11],
                    &[],
                ),
                G(R::Capabilities),
            ),
            // A wheel: X, Z and RZ, joystick buttons, no Y and no hat.
            (
                "wheel",
                Raw,
                NONE,
                caps(
                    &(0x120..0x12c).collect::<Vec<_>>(),
                    &[0x00, 0x02, 0x05],
                    &[],
                ),
                G(R::Capabilities),
            ),
            // Joystick buttons, nothing to move with, a face button mapped.
            (
                "buttons-only pad, a face button mapped",
                Raw,
                Resolved {
                    left_stick: false,
                    face_buttons: 1,
                },
                caps(&[0x130, 0x131], &[], &[]),
                G(R::ResolvedControls),
            ),
            (
                "buttons-only device, nothing mapped",
                Raw,
                NONE,
                caps(&[0x120, 0x121], &[], &[]),
                N(R::NoStickOrDpad),
            ),
            // Windows' gamepad class, whatever else is known.
            ("XInput pad", Unified, NONE, None, G(R::OsGamepad)),
            // Off Linux, a raw pad that maps a stick stays a pad.
            (
                "raw pad, no caps",
                Raw,
                Resolved {
                    left_stick: true,
                    face_buttons: 0,
                },
                None,
                G(R::ResolvedControls),
            ),
        ];
        for (name, kind, resolved, caps, want) in rows {
            let got = classify(&DeviceDesc {
                kind,
                resolved,
                caps,
            });
            assert_eq!(got, want, "{name}");
        }
    }
}
