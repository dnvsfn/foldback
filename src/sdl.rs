//! A dozen SDL2 calls, loaded at runtime with dlopen. The Brick's NextUI draws
//! through the system libSDL2 (GLES underneath) and reads buttons through
//! SDL's joystick API, so foldback does the same and needs no SDL at build
//! time. On a Mac the same code opens a window through Homebrew's SDL2.

use libloading::Library;
use std::ffi::{c_char, c_int, c_void, CStr};

const INIT_VIDEO: u32 = 0x20;
const INIT_JOYSTICK: u32 = 0x200;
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
const EV_JOYBUTTONUP: u32 = 0x604;
const EV_JOYHATMOTION: u32 = 0x602;
const EV_JOYAXISMOTION: u32 = 0x600;
/// SDL_SCANCODE_POWER. NextUI's tg5040 platform.h has CODE_POWER = 102: the
/// Brick's power button arrives as this key.
const SCANCODE_POWER: i32 = 102;

// NextUI's tg5040 joystick button numbers (workspace/tg5040/platform/platform.h).
const JOY_B: u8 = 0;
const JOY_A: u8 = 1;
const JOY_Y: u8 = 2;
const JOY_X: u8 = 3;
const JOY_L1: u8 = 4;
const JOY_R1: u8 = 5;
const JOY_START: u8 = 7;
const JOY_MENU: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Input {
    /// A / space: get on with it.
    Advance,
    /// X / d: hold the diagram view.
    Diagram,
    /// Start / p.
    Pause,
    /// Y / n held down, and let go: hold it to start a new sheet.
    NewDown,
    NewUp,
    /// L1 / s: save the crease drawing as it is now.
    SaveDrawing,
    /// R1 / f: save the frame on screen.
    SaveFrame,
    /// The power button: save and get out of the way so the device can sleep.
    Power,
    /// B / Menu / Esc / q.
    Quit,
    /// D-pad or arrow keys: choose among offered folds.
    Left,
    Right,
    Up,
    Down,
    /// Any other key or button: counts as someone being there.
    Other,
}

/// Whose button numbering the gamepad uses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pad {
    /// Unknown pad: buttons only count as activity.
    Other,
    /// The Brick under NextUI (FOLDBACK_PAD=nextui, set by its launcher).
    NextUi,
    /// The uConsole's built-in pad in game mode, found by its name. From
    /// clockworkpi/uConsole keymaps.ino: HID buttons A=2 B=3 X=1 Y=4
    /// select=9 start=10 (SDL counts from 0), D-pad on the X/Y axes.
    UConsole,
}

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
    /// Which numbering the gamepad uses. NextUI's is only used when the
    /// Brick's launcher asks: in it button 0 means quit, which on another pad
    /// could be anything.
    pub pad: Pad,
    /// Last D-pad direction seen on each analog axis (-1, 0, 1), so a held
    /// direction counts once.
    axes: [i8; 2],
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

fn candidates() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &["/opt/homebrew/lib/libSDL2-2.0.0.dylib", "/usr/local/lib/libSDL2-2.0.0.dylib", "libSDL2-2.0.0.dylib"]
    } else {
        &["libSDL2-2.0.so.0", "/usr/lib/libSDL2-2.0.so.0", "libSDL2.so"]
    }
}

impl Sdl {
    /// Opens a window. With `size` None and `fullscreen`, frames are drawn at
    /// the screen's own resolution (1024x768 on the Brick, 1280x720 on the
    /// uConsole); otherwise at `size`, or the Brick's size by default.
    pub fn open(size: Option<(usize, usize)>, fullscreen: bool) -> Result<Sdl, String> {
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
            let num_joy = sym!("SDL_NumJoysticks", unsafe extern "C" fn() -> c_int);
            let open_joy = sym!("SDL_JoystickOpen", unsafe extern "C" fn(c_int) -> Ptr);
            let show_cursor = sym!("SDL_ShowCursor", unsafe extern "C" fn(c_int) -> c_int);
            let desktop_mode = sym!("SDL_GetDesktopDisplayMode", unsafe extern "C" fn(c_int, *mut DisplayMode) -> c_int);
            let joy_name = sym!("SDL_JoystickName", unsafe extern "C" fn(Ptr) -> *const c_char);
            let err = || CStr::from_ptr(get_error()).to_string_lossy().into_owned();

            if init(INIT_VIDEO | INIT_JOYSTICK | INIT_EVENTS) != 0 {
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
            let mut pad = if std::env::var("FOLDBACK_PAD").is_ok_and(|v| v == "nextui") { Pad::NextUi } else { Pad::Other };
            for i in 0..num_joy() {
                let j = open_joy(i);
                if !j.is_null() && pad == Pad::Other {
                    let name = joy_name(j);
                    if !name.is_null() && CStr::from_ptr(name).to_string_lossy().contains("uConsole") {
                        pad = Pad::UConsole;
                    }
                }
            }
            if fullscreen {
                show_cursor(0);
            }
            Ok(Sdl {
                w,
                h,
                pad,
                axes: [0, 0],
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
            out.extend(decode(b, self.pad, &mut self.axes));
        }
        out
    }
}

/// One SDL_Event (as raw bytes) to an input, if it is one. Offsets follow
/// SDL2's structs: type at 0; for keys, repeat at 13, scancode at 16, keycode
/// at 20; for joystick buttons the button at 12; for hats the value at 13;
/// for axes the axis at 12 and an i16 value at 16.
fn decode(b: &[u8; 64], pad: Pad, axes: &mut [i8; 2]) -> Option<Input> {
    let typ = u32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
    match typ {
        EV_QUIT => Some(Input::Quit),
        EV_KEYDOWN | EV_KEYUP => {
            let repeat = b[13] != 0;
            let scancode = i32::from_ne_bytes([b[16], b[17], b[18], b[19]]);
            let sym = i32::from_ne_bytes([b[20], b[21], b[22], b[23]]);
            let down = typ == EV_KEYDOWN;
            // The uConsole pad in keyboard mode types j/k/u/i for A/B/X/Y,
            // space for select and Return for start.
            let i = match (sym, down) {
                _ if scancode == SCANCODE_POWER => down.then_some(Input::Power),
                (0x1b | 0x71 | 0x6b, true) => Some(Input::Quit), // Esc, q, k (B)
                (0x20 | 0x6a, true) => Some(Input::Advance),     // space, j (A)
                (0x64 | 0x75, true) => Some(Input::Diagram),     // d, u (X)
                (0x70 | 0x0d, true) => Some(Input::Pause),       // p, Return (start)
                (0x6e | 0x69, true) => Some(Input::NewDown),     // n, i (Y)
                (0x6e | 0x69, false) => Some(Input::NewUp),
                (0x73, true) => Some(Input::SaveDrawing), // s
                (0x66, true) => Some(Input::SaveFrame),   // f
                (0x4000_0050, true) => Some(Input::Left),
                (0x4000_004F, true) => Some(Input::Right),
                (0x4000_0052, true) => Some(Input::Up),
                (0x4000_0051, true) => Some(Input::Down),
                (_, true) => Some(Input::Other),
                _ => None,
            };
            i.filter(|_| !repeat)
        }
        EV_JOYBUTTONDOWN | EV_JOYBUTTONUP => {
            let down = typ == EV_JOYBUTTONDOWN;
            let named = match pad {
                Pad::NextUi => match (b[12], down) {
                    (JOY_A, true) => Some(Input::Advance),
                    (JOY_X, true) => Some(Input::Diagram),
                    (JOY_START, true) => Some(Input::Pause),
                    (JOY_Y, true) => Some(Input::NewDown),
                    (JOY_Y, false) => Some(Input::NewUp),
                    (JOY_B | JOY_MENU, true) => Some(Input::Quit),
                    (JOY_L1, true) => Some(Input::SaveDrawing),
                    (JOY_R1, true) => Some(Input::SaveFrame),
                    _ => None,
                },
                Pad::UConsole => match (b[12], down) {
                    (1, true) => Some(Input::Advance),     // A
                    (2, true) => Some(Input::Quit),        // B
                    (0, true) => Some(Input::Diagram),     // X
                    (3, true) => Some(Input::NewDown),     // Y
                    (3, false) => Some(Input::NewUp),
                    (8, true) => Some(Input::SaveDrawing), // select
                    (9, true) => Some(Input::Pause),       // start
                    _ => None,
                },
                Pad::Other => None,
            };
            // Anything else pressed still says someone is there.
            named.or(down.then_some(Input::Other))
        }
        EV_JOYHATMOTION => match b[13] {
            1 => Some(Input::Up),
            2 => Some(Input::Right),
            4 => Some(Input::Down),
            8 => Some(Input::Left),
            _ => None,
        },
        EV_JOYAXISMOTION if pad == Pad::UConsole && b[12] < 2 => {
            let axis = b[12] as usize;
            let v = i16::from_ne_bytes([b[16], b[17]]);
            let dir: i8 = if v < -16000 { -1 } else if v > 16000 { 1 } else { 0 };
            if dir == axes[axis] {
                return None;
            }
            axes[axis] = dir;
            match (axis, dir) {
                (0, -1) => Some(Input::Left),
                (0, 1) => Some(Input::Right),
                (1, -1) => Some(Input::Up),
                (1, 1) => Some(Input::Down),
                _ => None,
            }
        }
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

    fn key(down: bool, scancode: i32, sym: i32, repeat: bool) -> [u8; 64] {
        let mut b = [0u8; 64];
        b[..4].copy_from_slice(&(if down { EV_KEYDOWN } else { EV_KEYUP }).to_ne_bytes());
        b[13] = repeat as u8;
        b[16..20].copy_from_slice(&scancode.to_ne_bytes());
        b[20..24].copy_from_slice(&sym.to_ne_bytes());
        b
    }

    fn button(down: bool, n: u8) -> [u8; 64] {
        let mut b = [0u8; 64];
        b[..4].copy_from_slice(&(if down { EV_JOYBUTTONDOWN } else { EV_JOYBUTTONUP }).to_ne_bytes());
        b[12] = n;
        b
    }

    #[test]
    fn keyboard() {
        assert_eq!(decode(&key(true, 44, 0x20, false), Pad::Other, &mut [0; 2]), Some(Input::Advance));
        assert_eq!(decode(&key(true, 44, 0x20, true), Pad::Other, &mut [0; 2]), None, "key repeat is ignored");
        assert_eq!(decode(&key(true, 22, 0x73, false), Pad::Other, &mut [0; 2]), Some(Input::SaveDrawing));
        assert_eq!(decode(&key(false, 17, 0x6e, false), Pad::Other, &mut [0; 2]), Some(Input::NewUp));
        assert_eq!(decode(&key(true, 4, 0x61, false), Pad::Other, &mut [0; 2]), Some(Input::Other), "an unmapped key still counts");
        assert_eq!(decode(&key(false, 4, 0x61, false), Pad::Other, &mut [0; 2]), None);
    }

    #[test]
    fn power_button_is_scancode_102_whatever_the_keycode() {
        assert_eq!(decode(&key(true, SCANCODE_POWER, 0x4000_0066, false), Pad::NextUi, &mut [0; 2]), Some(Input::Power));
        assert_eq!(decode(&key(true, SCANCODE_POWER, 0, false), Pad::Other, &mut [0; 2]), Some(Input::Power));
        assert_eq!(decode(&key(false, SCANCODE_POWER, 0x4000_0066, false), Pad::NextUi, &mut [0; 2]), None, "only on press");
    }

    #[test]
    fn nextui_buttons() {
        assert_eq!(decode(&button(true, JOY_A), Pad::NextUi, &mut [0; 2]), Some(Input::Advance));
        assert_eq!(decode(&button(true, JOY_B), Pad::NextUi, &mut [0; 2]), Some(Input::Quit));
        assert_eq!(decode(&button(true, JOY_MENU), Pad::NextUi, &mut [0; 2]), Some(Input::Quit));
        assert_eq!(decode(&button(true, JOY_L1), Pad::NextUi, &mut [0; 2]), Some(Input::SaveDrawing));
        assert_eq!(decode(&button(true, JOY_R1), Pad::NextUi, &mut [0; 2]), Some(Input::SaveFrame));
        assert_eq!(decode(&button(false, JOY_Y), Pad::NextUi, &mut [0; 2]), Some(Input::NewUp));
    }

    fn axis(n: u8, v: i16) -> [u8; 64] {
        let mut b = [0u8; 64];
        b[..4].copy_from_slice(&EV_JOYAXISMOTION.to_ne_bytes());
        b[12] = n;
        b[16..18].copy_from_slice(&v.to_ne_bytes());
        b
    }

    fn hat(v: u8) -> [u8; 64] {
        let mut b = [0u8; 64];
        b[..4].copy_from_slice(&EV_JOYHATMOTION.to_ne_bytes());
        b[13] = v;
        b
    }

    #[test]
    fn uconsole_game_mode_buttons_and_dpad() {
        let mut ax = [0i8; 2];
        let u = Pad::UConsole;
        assert_eq!(decode(&button(true, 1), u, &mut ax), Some(Input::Advance), "A");
        assert_eq!(decode(&button(true, 2), u, &mut ax), Some(Input::Quit), "B");
        assert_eq!(decode(&button(true, 0), u, &mut ax), Some(Input::Diagram), "X");
        assert_eq!(decode(&button(true, 9), u, &mut ax), Some(Input::Pause), "start");
        assert_eq!(decode(&button(true, 15), u, &mut ax), Some(Input::Other));
        // D-pad: the firmware sends 0 / 511 / 1023, which SDL scales to about -32768 / 0 / 32767.
        assert_eq!(decode(&axis(0, -32768), u, &mut ax), Some(Input::Left));
        assert_eq!(decode(&axis(0, -32000), u, &mut ax), None, "held left counts once");
        assert_eq!(decode(&axis(0, 0), u, &mut ax), None, "back to centre is not a press");
        assert_eq!(decode(&axis(0, 32767), u, &mut ax), Some(Input::Right));
        assert_eq!(decode(&axis(1, 32767), u, &mut ax), Some(Input::Down));
        assert_eq!(decode(&axis(3, 32767), u, &mut ax), None, "other axes are ignored");
        assert_eq!(decode(&axis(0, -32768), Pad::Other, &mut [0; 2]), None, "unknown pads' axes are ignored");
    }

    #[test]
    fn uconsole_keyboard_mode_and_arrows() {
        let k = |sym| decode(&key(true, 0, sym, false), Pad::Other, &mut [0; 2]);
        assert_eq!(k(0x6a), Some(Input::Advance), "j = A");
        assert_eq!(k(0x6b), Some(Input::Quit), "k = B");
        assert_eq!(k(0x75), Some(Input::Diagram), "u = X");
        assert_eq!(k(0x69), Some(Input::NewDown), "i = Y");
        assert_eq!(k(0x0d), Some(Input::Pause), "Return = start");
        assert_eq!(k(0x4000_0050), Some(Input::Left));
        assert_eq!(k(0x4000_0051), Some(Input::Down));
    }

    #[test]
    fn brick_dpad_hat() {
        assert_eq!(decode(&hat(8), Pad::NextUi, &mut [0; 2]), Some(Input::Left));
        assert_eq!(decode(&hat(2), Pad::NextUi, &mut [0; 2]), Some(Input::Right));
        assert_eq!(decode(&hat(0), Pad::NextUi, &mut [0; 2]), None, "centred");
    }

    #[test]
    fn other_pads_never_quit() {
        // Without NextUI's numbering, button 0 (NextUI's B = quit) is just activity.
        for n in 0..16 {
            assert_eq!(decode(&button(true, n), Pad::Other, &mut [0; 2]), Some(Input::Other), "button {n}");
            assert_eq!(decode(&button(false, n), Pad::Other, &mut [0; 2]), None);
        }
    }
}
