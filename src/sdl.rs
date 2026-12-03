//! A few SDL2 calls, loaded at runtime with dlopen, so one build works with
//! whatever libSDL2 the machine has and needs no SDL at build time. Gamepads go
//! through SDL's game controller API, which knows most pads; `controls.txt` can
//! describe one it doesn't.

use libloading::Library;
use crate::controls::{button, Controls, Input, Stick};
use std::ffi::{c_char, c_int, c_void, CStr, CString};

const INIT_VIDEO: u32 = 0x20;
/// Brings the joystick subsystem with it.
const INIT_GAMECONTROLLER: u32 = 0x2000;
const INIT_EVENTS: u32 = 0x4000;
const WINDOWPOS_CENTERED: c_int = 0x2FFF_0000;
const WINDOW_SHOWN: u32 = 0x4;
const WINDOW_FULLSCREEN_DESKTOP: u32 = 0x1001;
const WINDOW_ALLOW_HIGHDPI: u32 = 0x2000;
const RENDERER_ACCELERATED: u32 = 0x2;
const RENDERER_PRESENTVSYNC: u32 = 0x4;
/// SDL_PIXELFORMAT_RGB888 (XRGB8888): the high byte is ignored, no blending.
const PIXELFORMAT_RGB888: u32 = 0x1616_1804;
const TEXTUREACCESS_STREAMING: c_int = 1;

const EV_QUIT: u32 = 0x100;
const EV_KEYDOWN: u32 = 0x300;
const EV_KEYUP: u32 = 0x301;
const EV_JOYBUTTONDOWN: u32 = 0x603;
const EV_JOYDEVICEADDED: u32 = 0x605;
const EV_PADAXIS: u32 = 0x650;
const EV_PADBUTTONDOWN: u32 = 0x651;
const EV_PADBUTTONUP: u32 = 0x652;
/// SDL_SCANCODE_POWER: on a handheld the power button can arrive as this key.
const SCANCODE_POWER: i32 = 102;

type Ptr = *mut c_void;

#[repr(C)]
struct DisplayMode {
    format: u32,
    w: c_int,
    h: c_int,
    refresh_rate: c_int,
    driverdata: Ptr,
}

pub struct Sdl {
    /// The size frames are drawn at: the screen's own when fullscreen.
    pub w: usize,
    pub h: usize,
    controls: Controls,
    stick: Stick,
    pads: Pads,
    _lib: Library,
    window: Ptr,
    renderer: Ptr,
    texture: Ptr,
    update_texture: unsafe extern "C" fn(Ptr, *const c_void, *const c_void, c_int) -> c_int,
    render_clear: unsafe extern "C" fn(Ptr) -> c_int,
    render_copy: unsafe extern "C" fn(Ptr, Ptr, *const c_void, *const c_void) -> c_int,
    render_present: unsafe extern "C" fn(Ptr),
    poll_event: unsafe extern "C" fn(*mut u8) -> c_int,
    quit: unsafe extern "C" fn(),
    destroy_window: unsafe extern "C" fn(Ptr),
}

/// The calls that open a gamepad when one appears.
struct Pads {
    name: unsafe extern "C" fn(c_int) -> *const c_char,
    guid: unsafe extern "C" fn(c_int) -> Guid,
    guid_text: unsafe extern "C" fn(Guid, *mut c_char, c_int),
    add_mapping: unsafe extern "C" fn(*const c_char) -> c_int,
    known: unsafe extern "C" fn(c_int) -> c_int,
    open: unsafe extern "C" fn(c_int) -> Ptr,
    open_raw: unsafe extern "C" fn(c_int) -> Ptr,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid([u8; 16]);

impl Pads {
    /// Open the pad at this device index, with the mapping from controls.txt if
    /// there is one.
    fn connect(&self, index: c_int, mapping: Option<&str>) {
        unsafe {
            let name = (self.name)(index);
            let name = if name.is_null() { "gamepad".into() } else { CStr::from_ptr(name).to_string_lossy().into_owned() };
            if let Some(map) = mapping {
                let mut text: [c_char; 33] = [0; 33];
                (self.guid_text)((self.guid)(index), text.as_mut_ptr(), 33);
                let guid = CStr::from_ptr(text.as_ptr()).to_string_lossy().into_owned();
                let line = CString::new(format!("{guid},{},{map},", name.replace(',', " ")));
                if line.is_ok_and(|l| (self.add_mapping)(l.as_ptr()) < 0) {
                    eprintln!("foldback: SDL did not accept the pad line in controls.txt");
                }
            }
            if (self.known)(index) != 0 {
                (self.open)(index);
                eprintln!("foldback: gamepad {name}");
            } else {
                // Its buttons still say someone is there.
                (self.open_raw)(index);
                eprintln!("foldback: SDL has no mapping for gamepad {name}; add a pad line to controls.txt to use it");
            }
        }
    }
}

fn candidates() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &["/opt/homebrew/lib/libSDL2-2.0.0.dylib", "/usr/local/lib/libSDL2-2.0.0.dylib", "libSDL2-2.0.0.dylib"]
    } else {
        &["libSDL2-2.0.so.0", "/usr/lib/libSDL2-2.0.so.0", "libSDL2.so"]
    }
}

impl Sdl {
    /// Opens a window. With `size` None and `fullscreen`, frames are drawn at
    /// the screen's own resolution; otherwise at `size`, or DEFAULT_SIZE.
    pub fn open(size: Option<(usize, usize)>, fullscreen: bool, controls: Controls) -> Result<Sdl, String> {
        let lib = candidates()
            .iter()
            .find_map(|p| unsafe { Library::new(*p) }.ok())
            .ok_or("could not load libSDL2 (looked for libSDL2-2.0)")?;
        unsafe {
            macro_rules! sym {
                ($name:literal, $t:ty) => {
                    *lib.get::<$t>(concat!($name, "\0").as_bytes()).map_err(|e| format!("{}: {e}", $name))?
                };
            }
            let init = sym!("SDL_Init", unsafe extern "C" fn(u32) -> c_int);
            let get_error = sym!("SDL_GetError", unsafe extern "C" fn() -> *const c_char);
            let create_window = sym!("SDL_CreateWindow", unsafe extern "C" fn(*const c_char, c_int, c_int, c_int, c_int, u32) -> Ptr);
            let create_renderer = sym!("SDL_CreateRenderer", unsafe extern "C" fn(Ptr, c_int, u32) -> Ptr);
            let create_texture = sym!("SDL_CreateTexture", unsafe extern "C" fn(Ptr, u32, c_int, c_int, c_int) -> Ptr);
            let logical = sym!("SDL_RenderSetLogicalSize", unsafe extern "C" fn(Ptr, c_int, c_int) -> c_int);
            let show_cursor = sym!("SDL_ShowCursor", unsafe extern "C" fn(c_int) -> c_int);
            let desktop_mode = sym!("SDL_GetDesktopDisplayMode", unsafe extern "C" fn(c_int, *mut DisplayMode) -> c_int);
            let err = || CStr::from_ptr(get_error()).to_string_lossy().into_owned();

            if init(INIT_VIDEO | INIT_GAMECONTROLLER | INIT_EVENTS) != 0 {
                return Err(format!("SDL_Init: {}", err()));
            }
            let (w, h) = match size {
                Some(s) => s,
                None if fullscreen => {
                    let mut m = DisplayMode { format: 0, w: 0, h: 0, refresh_rate: 0, driverdata: std::ptr::null_mut() };
                    if desktop_mode(0, &mut m) == 0 && m.w > 0 && m.h > 0 {
                        // A portrait panel turned to landscape still draws landscape.
                        let (a, b) = (m.w.max(m.h) as usize, m.w.min(m.h) as usize);
                        (a, b)
                    } else {
                        crate::render::DEFAULT_SIZE
                    }
                }
                None => crate::render::DEFAULT_SIZE,
            };
            let flags = WINDOW_SHOWN | WINDOW_ALLOW_HIGHDPI | if fullscreen { WINDOW_FULLSCREEN_DESKTOP } else { 0 };
            let window = create_window(c"foldback".as_ptr(), WINDOWPOS_CENTERED, WINDOWPOS_CENTERED, w as c_int, h as c_int, flags);
            if window.is_null() {
                return Err(format!("SDL_CreateWindow: {}", err()));
            }
            let mut renderer = create_renderer(window, -1, RENDERER_ACCELERATED | RENDERER_PRESENTVSYNC);
            if renderer.is_null() {
                renderer = create_renderer(window, -1, 0);
            }
            if renderer.is_null() {
                return Err(format!("SDL_CreateRenderer: {}", err()));
            }
            logical(renderer, w as c_int, h as c_int);
            let texture = create_texture(renderer, PIXELFORMAT_RGB888, TEXTUREACCESS_STREAMING, w as c_int, h as c_int);
            if texture.is_null() {
                return Err(format!("SDL_CreateTexture: {}", err()));
            }
            if fullscreen {
                show_cursor(0);
            }
            Ok(Sdl {
                w,
                h,
                controls,
                stick: Stick::default(),
                pads: Pads {
                    name: sym!("SDL_JoystickNameForIndex", unsafe extern "C" fn(c_int) -> *const c_char),
                    guid: sym!("SDL_JoystickGetDeviceGUID", unsafe extern "C" fn(c_int) -> Guid),
                    guid_text: sym!("SDL_JoystickGetGUIDString", unsafe extern "C" fn(Guid, *mut c_char, c_int)),
                    add_mapping: sym!("SDL_GameControllerAddMapping", unsafe extern "C" fn(*const c_char) -> c_int),
                    known: sym!("SDL_IsGameController", unsafe extern "C" fn(c_int) -> c_int),
                    open: sym!("SDL_GameControllerOpen", unsafe extern "C" fn(c_int) -> Ptr),
                    open_raw: sym!("SDL_JoystickOpen", unsafe extern "C" fn(c_int) -> Ptr),
                },
                window,
                renderer,
                texture,
                update_texture: sym!("SDL_UpdateTexture", unsafe extern "C" fn(Ptr, *const c_void, *const c_void, c_int) -> c_int),
                render_clear: sym!("SDL_RenderClear", unsafe extern "C" fn(Ptr) -> c_int),
                render_copy: sym!("SDL_RenderCopy", unsafe extern "C" fn(Ptr, Ptr, *const c_void, *const c_void) -> c_int),
                render_present: sym!("SDL_RenderPresent", unsafe extern "C" fn(Ptr)),
                poll_event: sym!("SDL_PollEvent", unsafe extern "C" fn(*mut u8) -> c_int),
                quit: sym!("SDL_Quit", unsafe extern "C" fn()),
                destroy_window: sym!("SDL_DestroyWindow", unsafe extern "C" fn(Ptr)),
                _lib: lib,
            })
        }
    }

    pub fn present(&mut self, px: &[u32], w: usize) {
        unsafe {
            (self.update_texture)(self.texture, std::ptr::null(), px.as_ptr() as *const c_void, (w * 4) as c_int);
            (self.render_clear)(self.renderer);
            (self.render_copy)(self.renderer, self.texture, std::ptr::null(), std::ptr::null());
            (self.render_present)(self.renderer);
        }
    }

    pub fn events(&mut self) -> Vec<Input> {
        let mut out = Vec::new();
        // SDL_Event is a 56-byte union; 64 with room to spare, 8-aligned.
        let mut ev = [0u64; 8];
        while unsafe { (self.poll_event)(ev.as_mut_ptr() as *mut u8) } != 0 {
            let b: &[u8; 64] = unsafe { &*(ev.as_ptr() as *const [u8; 64]) };
            // Sent for each pad there at startup, too.
            if u32::from_ne_bytes([b[0], b[1], b[2], b[3]]) == EV_JOYDEVICEADDED {
                let index = i32::from_ne_bytes([b[8], b[9], b[10], b[11]]);
                self.pads.connect(index, self.controls.pad.as_deref());
            }
            out.extend(decode(b, &self.controls, &mut self.stick));
        }
        out
    }
}

/// One SDL_Event (as raw bytes) to an input, if it is one. Offsets follow
/// SDL2's structs: type at 0; for keys, repeat at 13, scancode at 16, keycode
/// at 20; for buttons the button at 12; for axes the axis at 12 and an i16
/// value at 16.
fn decode(b: &[u8; 64], controls: &Controls, stick: &mut Stick) -> Option<Input> {
    let typ = u32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
    match typ {
        EV_QUIT => Some(Input::Quit),
        EV_KEYDOWN | EV_KEYUP => {
            let down = typ == EV_KEYDOWN;
            let repeat = b[13] != 0;
            let scancode = i32::from_ne_bytes([b[16], b[17], b[18], b[19]]);
            let sym = i32::from_ne_bytes([b[20], b[21], b[22], b[23]]);
            if scancode == SCANCODE_POWER {
                return (down && !repeat).then_some(Input::Power);
            }
            controls.key(sym, down).filter(|_| !repeat)
        }
        EV_PADBUTTONDOWN | EV_PADBUTTONUP => button(b[12], typ == EV_PADBUTTONDOWN),
        EV_PADAXIS => stick.axis(b[12], i16::from_ne_bytes([b[16], b[17]])),
        // Any pad's raw button, mapped or not: someone is there.
        EV_JOYBUTTONDOWN => Some(Input::Other),
        _ => None,
    }
}

impl Drop for Sdl {
    fn drop(&mut self) {
        unsafe {
            (self.destroy_window)(self.window);
            (self.quit)();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(typ: u32, set: &[(usize, &[u8])]) -> [u8; 64] {
        let mut b = [0u8; 64];
        b[..4].copy_from_slice(&typ.to_ne_bytes());
        for (at, v) in set {
            b[*at..at + v.len()].copy_from_slice(v);
        }
        b
    }

    fn key(down: bool, scancode: i32, sym: i32, repeat: bool) -> [u8; 64] {
        let typ = if down { EV_KEYDOWN } else { EV_KEYUP };
        event(typ, &[(13, &[repeat as u8]), (16, &scancode.to_ne_bytes()), (20, &sym.to_ne_bytes())])
    }

    fn read(b: [u8; 64]) -> Option<Input> {
        decode(&b, &Controls::default(), &mut Stick::default())
    }

    #[test]
    fn keys() {
        assert_eq!(read(key(true, 44, 0x20, false)), Some(Input::Advance));
        assert_eq!(read(key(true, 44, 0x20, true)), None, "key repeat is ignored");
        assert_eq!(read(key(false, 17, 0x6e, false)), Some(Input::NewUp));
        let (c, _) = Controls::parse("key j advance");
        assert_eq!(decode(&key(true, 13, 0x6a, false), &c, &mut Stick::default()), Some(Input::Advance));
    }

    #[test]
    fn power_button_is_scancode_102_whatever_the_keycode() {
        assert_eq!(read(key(true, SCANCODE_POWER, 0x4000_0066, false)), Some(Input::Power));
        assert_eq!(read(key(true, SCANCODE_POWER, 0, false)), Some(Input::Power));
        assert_eq!(read(key(false, SCANCODE_POWER, 0x4000_0066, false)), None, "only on press");
    }

    #[test]
    fn gamepads() {
        assert_eq!(read(event(EV_PADBUTTONDOWN, &[(12, &[0])])), Some(Input::Advance));
        assert_eq!(read(event(EV_PADBUTTONUP, &[(12, &[3])])), Some(Input::NewUp));
        assert_eq!(read(event(EV_PADAXIS, &[(12, &[0]), (16, &(-32768i16).to_ne_bytes())])), Some(Input::Left));
    }

    #[test]
    fn unmapped_pads_never_quit() {
        for n in 0..16 {
            assert_eq!(read(event(EV_JOYBUTTONDOWN, &[(12, &[n])])), Some(Input::Other), "button {n}");
        }
    }
}
