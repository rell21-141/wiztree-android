// ============================================================
// WizTree Android — NativeActivity (pure Rust, no dex/java code)
// ============================================================

#![allow(non_snake_case, non_camel_case_types)]

use std::os::raw::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const OP_NONE: u8 = 0;
const OP_TRASH: u8 = 1;
const OP_RESTORE: u8 = 2;
const OP_PERM_DELETE: u8 = 3;
const OP_EMPTY_TRASH: u8 = 4;

static BUSY_OP: AtomicU8 = AtomicU8::new(OP_NONE);
static OP_DONE: AtomicUsize = AtomicUsize::new(0);
static OP_TOTAL: AtomicUsize = AtomicUsize::new(0);
static SCAN_COUNT: AtomicUsize = AtomicUsize::new(0);

mod font;
mod trash;

// ============================================================
// PLATFORM FFI
// ============================================================

pub type JNIEnv = *mut JNINativeInterface;
#[repr(C)]
pub struct JNINativeInterface { _opaque: [u8; 0] }
pub type JavaVM = *const JNIInvokeInterface;
#[repr(C)]
pub struct JNIInvokeInterface { _opaque: [u8; 0] }

#[inline(always)]
unsafe fn jni_ptr(env: *mut JNIEnv, idx: usize) -> usize {
    let table = *(env as *mut *const c_void);
    (table as *const c_void).byte_add(idx * 8) as usize
}

#[inline(always)]
unsafe fn jcast<T: Copy>(addr: usize) -> T {
    std::ptr::read(addr as *const T)
}

// JNI function table indices (verified from $PREFIX/include/jni.h)
const IDX_FIND_CLASS: usize = 6;
const IDX_NEW_GLOBAL_REF: usize = 21;
const IDX_NEW_OBJECT: usize = 28;
const IDX_GET_OBJECT_CLASS: usize = 31;
const IDX_GET_METHOD_ID: usize = 33;
const IDX_CALL_VOID_METHOD: usize = 61;
const IDX_GET_STATIC_METHOD_ID: usize = 113;
const IDX_CALL_STATIC_BOOLEAN_METHOD: usize = 117;
const IDX_NEW_STRING_UTF: usize = 167;
const IDX_EXCEPTION_CHECK: usize = 228;

type Fn_FindClass = unsafe extern "C" fn(*mut JNIEnv, *const c_char) -> *mut c_void;
type Fn_GetMethodID = unsafe extern "C" fn(*mut JNIEnv, *mut c_void, *const c_char, *const c_char) -> *mut c_void;
type Fn_CallStaticBooleanMethod = unsafe extern "C" fn(*mut JNIEnv, *mut c_void, *mut c_void, u32) -> u8;
type Fn_CallVoidMethod = unsafe extern "C" fn(*mut JNIEnv, *mut c_void, *mut c_void, u64);
type Fn_NewGlobalRef = unsafe extern "C" fn(*mut JNIEnv, *mut c_void) -> *mut c_void;
type Fn_NewStringUTF = unsafe extern "C" fn(*mut JNIEnv, *const c_char) -> *mut c_void;
type Fn_NewObject1 = unsafe extern "C" fn(*mut JNIEnv, *mut c_void, *mut c_void, *mut c_void) -> *mut c_void;
type Fn_GetObjectClass = unsafe extern "C" fn(*mut JNIEnv, *mut c_void) -> *mut c_void;
type Fn_ExceptionCheck = unsafe extern "C" fn(*mut JNIEnv) -> u8;

// ---------------- native_activity ----------------

#[repr(C)]
pub struct ANativeActivity {
    pub callbacks: *mut ANativeActivityCallbacks,
    pub vm: *mut JavaVM,
    pub env: *mut JNIEnv,
    pub clazz: *mut c_void,
    pub internalDataPath: *const c_char,
    pub externalDataPath: *const c_char,
    pub sdkVersion: c_int,
    pub instance: *mut c_void,
    pub assetManager: *mut c_void,
    pub obbPath: *const c_char,
}

#[repr(C)]
pub struct ANativeActivityCallbacks {
    pub onStart: Option<unsafe extern "C" fn(*mut ANativeActivity)>,
    pub onResume: Option<unsafe extern "C" fn(*mut ANativeActivity)>,
    pub onSaveInstanceState: Option<unsafe extern "C" fn(*mut ANativeActivity, *mut usize) -> *mut c_void>,
    pub onPause: Option<unsafe extern "C" fn(*mut ANativeActivity)>,
    pub onStop: Option<unsafe extern "C" fn(*mut ANativeActivity)>,
    pub onDestroy: Option<unsafe extern "C" fn(*mut ANativeActivity)>,
    pub onWindowFocusChanged: Option<unsafe extern "C" fn(*mut ANativeActivity, c_int)>,
    pub onNativeWindowCreated: Option<unsafe extern "C" fn(*mut ANativeActivity, *mut ANativeWindow)>,
    pub onNativeWindowResized: Option<unsafe extern "C" fn(*mut ANativeActivity, *mut ANativeWindow)>,
    pub onNativeWindowRedrawNeeded: Option<unsafe extern "C" fn(*mut ANativeActivity, *mut ANativeWindow)>,
    pub onNativeWindowDestroyed: Option<unsafe extern "C" fn(*mut ANativeActivity, *mut ANativeWindow)>,
    pub onInputQueueCreated: Option<unsafe extern "C" fn(*mut ANativeActivity, *mut AInputQueue)>,
    pub onInputQueueDestroyed: Option<unsafe extern "C" fn(*mut ANativeActivity, *mut AInputQueue)>,
    pub onContentRectChanged: Option<unsafe extern "C" fn(*mut ANativeActivity, *const ARect)>,
    pub onConfigurationChanged: Option<unsafe extern "C" fn(*mut ANativeActivity)>,
    pub onLowMemory: Option<unsafe extern "C" fn(*mut ANativeActivity)>,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ARect { left: i32, top: i32, right: i32, bottom: i32 }

#[repr(C)]
pub struct ANativeWindow { _p: [u8; 0] }
#[repr(C)]
pub struct AInputQueue { _p: [u8; 0] }
#[repr(C)]
pub struct AInputEvent { _p: [u8; 0] }

const WINDOW_FORMAT_RGBA_8888: i32 = 1;

extern "C" {
    fn ANativeWindow_acquire(w: *mut ANativeWindow);
    fn ANativeWindow_release(w: *mut ANativeWindow);
    fn ANativeWindow_lock(w: *mut ANativeWindow, buf: *mut ANativeWindow_Buffer, dirty: *mut ARect) -> c_int;
    fn ANativeWindow_unlockAndPost(w: *mut ANativeWindow) -> c_int;
    fn ANativeWindow_setBuffersGeometry(w: *mut ANativeWindow, width: i32, height: i32, format: i32) -> c_int;
    fn ANativeWindow_getWidth(w: *const ANativeWindow) -> i32;
    fn ANativeWindow_getHeight(w: *const ANativeWindow) -> i32;
}

#[repr(C)]
pub struct ANativeWindow_Buffer {
    width: i32,
    height: i32,
    stride: i32,
    format: i32,
    bits: *mut c_void,
    reserved: [u32; 6],
}

// ---------------- input ----------------

const AINPUT_EVENT_TYPE_MOTION: i32 = 2;
const AMOTION_ACTION_DOWN: i32 = 0;
const AMOTION_ACTION_UP: i32 = 1;
const AMOTION_ACTION_MOVE: i32 = 2;
const AMOTION_ACTION_CANCEL: i32 = 3;
const AMOTION_ACTION_POINTER_DOWN: i32 = 5;
const AMOTION_ACTION_POINTER_UP: i32 = 6;

extern "C" {
    fn AInputQueue_getEvent(q: *mut AInputQueue, ev: *mut *mut AInputEvent) -> i32;
    fn AInputQueue_finishEvent(q: *mut AInputQueue, ev: *mut AInputEvent, handled: i32);
    fn AInputEvent_getType(ev: *const AInputEvent) -> i32;
    fn AMotionEvent_getAction(ev: *const AInputEvent) -> i32;
    fn AMotionEvent_getPointerCount(ev: *const AInputEvent) -> usize;
    fn AMotionEvent_getX(ev: *const AInputEvent, p: usize) -> f32;
    fn AMotionEvent_getY(ev: *const AInputEvent, p: usize) -> f32;
}

// ============================================================
// DEBUG LOG -> file
// ============================================================

static LOG_N: AtomicU64 = AtomicU64::new(0);

pub fn log(msg: &str) {
    use std::io::Write;
    let n = LOG_N.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let line = format!("[{}] ms=#{} {}\n", t, n, msg);
    for path in ["/storage/emulated/0/wiztree-debug.log", "/sdcard/wiztree-debug.log"] {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            if f.write_all(line.as_bytes()).is_ok() { break; }
        }
    }
}

// ============================================================
// SCANNER — flat tree + string pool
// ============================================================

const NOPARENT: u32 = u32::MAX;

#[derive(Clone, Copy, Default)]
struct Node {
    parent: u32,
    name_off: u32,
    name_len: u16,
    size: u64,
    first_child: u32,
    next_sibling: u32,
    is_dir: bool,
}

struct ScanData {
    nodes: Vec<Node>,
    names: Vec<u8>,
}

impl ScanData {
    fn name(&self, n: &Node) -> &str {
        let a = n.name_off as usize;
        let b = a + n.name_len as usize;
        std::str::from_utf8(&self.names[a..b]).unwrap_or("?")
    }
    fn node(&self, i: u32) -> &Node { &self.nodes[i as usize] }

    /// Unlinks `target` from its parent's child list and subtracts its size
    /// up all ancestor directories to root. Returns true if unlinked.
    fn remove_node(&mut self, target: u32) -> bool {
        let idx = target as usize;
        if idx >= self.nodes.len() { return false; }
        let parent = self.nodes[idx].parent;
        if parent == NOPARENT { return false; }
        let removed_size = self.nodes[idx].size;
        let next_sib = self.nodes[idx].next_sibling;

        let mut unlinked = false;
        if self.nodes[parent as usize].first_child == target {
            self.nodes[parent as usize].first_child = next_sib;
            unlinked = true;
        } else {
            let mut prev = self.nodes[parent as usize].first_child;
            while prev != NOPARENT {
                let nxt = self.nodes[prev as usize].next_sibling;
                if nxt == target {
                    self.nodes[prev as usize].next_sibling = next_sib;
                    unlinked = true;
                    break;
                }
                prev = nxt;
            }
        }
        if !unlinked { return false; }

        self.nodes[idx].parent = NOPARENT;
        self.nodes[idx].next_sibling = NOPARENT;
        self.nodes[idx].size = 0;

        let mut anc = parent;
        while anc != NOPARENT {
            let n = &mut self.nodes[anc as usize];
            n.size = n.size.saturating_sub(removed_size);
            anc = n.parent;
        }
        true
    }
}

fn scan_dir(dir: &std::path::Path, parent: u32, sc: &mut ScanData) -> (u64, u32) {
    let my_idx = sc.nodes.len() as u32;
    let name = if parent == NOPARENT {
        "INTERNAL".to_string()
    } else {
        dir.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| dir.to_string_lossy().into_owned())
    };
    let (off, len) = push_name(sc, &name);
    sc.nodes.push(Node {
        parent,
        name_off: off,
        name_len: len,
        size: 0,
        first_child: NOPARENT,
        next_sibling: NOPARENT,
        is_dir: true,
    });

    let mut total = 0u64;
    let mut last_child = NOPARENT;

    match std::fs::read_dir(dir) {
        Err(_) => {
            sc.nodes[my_idx as usize].size = 0;
            return (0, my_idx);
        }
        Ok(rd) => {
            for e in rd.flatten() {
                if parent == NOPARENT && e.file_name() == trash::TRASH_DIR_NAME {
                    continue;
                }
                let ft = match e.file_type() { Ok(t) => t, Err(_) => continue };
                if ft.is_dir() {
                    let (sz, cidx) = scan_dir(&e.path(), my_idx, sc);
                    total += sz;
                    if last_child == NOPARENT { sc.nodes[my_idx as usize].first_child = cidx; }
                    else { sc.nodes[last_child as usize].next_sibling = cidx; }
                    last_child = cidx;
                } else if ft.is_file() {
                    let sz = e.metadata().map(|m| m.len()).unwrap_or(0);
                    total += sz;
                    let idx = sc.nodes.len() as u32;
                    let nm = e.file_name().to_string_lossy().into_owned();
                    let (off, len) = push_name(sc, &nm);
                    sc.nodes.push(Node {
                        parent: my_idx,
                        name_off: off,
                        name_len: len,
                        size: sz,
                        first_child: NOPARENT,
                        next_sibling: NOPARENT,
                        is_dir: false,
                    });
                    if last_child == NOPARENT { sc.nodes[my_idx as usize].first_child = idx; }
                    else { sc.nodes[last_child as usize].next_sibling = idx; }
                    last_child = idx;
                    SCAN_COUNT.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }

    SCAN_COUNT.fetch_add(1, Ordering::Relaxed);
    sc.nodes[my_idx as usize].size = total;
    (total, my_idx)
}

fn push_name(sc: &mut ScanData, name: &str) -> (u32, u16) {
    let off = sc.names.len() as u32;
    let bytes = name.as_bytes();
    let len = bytes.len().min(u16::MAX as usize);
    sc.names.extend_from_slice(&bytes[..len]);
    (off, len as u16)
}

// ============================================================
// TREEMAP squarified
// ============================================================

#[derive(Clone, Copy)]
struct Rect { x: f32, y: f32, w: f32, h: f32 }

#[derive(Clone, Copy)]
struct Tile { node: u32, rect: Rect, heat: f32 }

fn squarify(children: &[(u32, f64)], bounds: Rect, out: &mut Vec<Tile>) {
    let total: f64 = children.iter().map(|c| c.1).sum();
    if total <= 0.0 || bounds.w < 2.0 || bounds.h < 2.0 { return; }
    let area = bounds.w as f64 * bounds.h as f64;
    let max_sz = children.iter().map(|c| c.1).fold(0.0f64, f64::max).max(1.0);
    let min_sz = children.iter().map(|c| c.1).fold(f64::MAX, f64::min).max(1.0);
    let log_min = min_sz.ln();
    let log_span = (max_sz.ln() - log_min).max(0.0);

    let mut i = 0;
    let mut rx = bounds.x;
    let mut ry = bounds.y;
    let mut rw = bounds.w;
    let mut rh = bounds.h;

    while i < children.len() {
        let horizontal = rw < rh;
        let side = (if horizontal { rw } else { rh }) as f64;
        if side <= 0.0 { break; }

        let mut row: Vec<usize> = Vec::new();
        let mut row_area = 0f64;
        let mut best = f64::MAX;
        let mut j = i;
        while j < children.len() {
            let a = children[j].1 / total * area;
            let ra = row_area + a;
            let th = ra / side;
            if th <= 0.0 { break; }
            let mut worst = 0f64;
            for k in row.iter().copied().chain(std::iter::once(j)) {
                let ai = children[k].1 / total * area;
                let len = ai / th;
                let ratio = if len >= th { len / th } else { th / len };
                if ratio > worst { worst = ratio; }
            }
            if !row.is_empty() && worst > best { break; }
            best = worst;
            row.push(j);
            row_area = ra;
            j += 1;
        }
        if row.is_empty() { break; }

        let th = (row_area / side) as f32;
        let mut off = 0f32;
        for &k in &row {
            let sz = children[k].1;
            let ai = (sz / total * area) as f32;
            let len = if th > 0.0 { ai / th } else { 0.0 };
            let r = if horizontal {
                Rect { x: rx + off, y: ry, w: len, h: th }
            } else {
                Rect { x: rx, y: ry + off, w: th, h: len }
            };
            let heat = if log_span > 1e-6 {
                ((sz.max(1.0).ln() - log_min) / log_span).clamp(0.0, 1.0) as f32
            } else {
                0.5
            };
            out.push(Tile { node: children[k].0, rect: r, heat });
            off += len;
        }
        if horizontal { ry += th; rh -= th; } else { rx += th; rw -= th; }
        i += row.len();
    }
}

// ============================================================
// DESIGN TOKENS + LAYOUT (docs/DESIGN.md)
// ============================================================

const COL_BG: u32 = 0xFF14161A;         // latar treemap
const COL_SURFACE: u32 = 0xFF1E2228;    // header, card, tombol zoom
const COL_BTN_DIM: u32 = 0xFF2A2F37;    // tombol sekunder / nonaktif
const COL_BTN_BORDER: u32 = 0xFF3E4652; // border tombol kontrol floating
const COL_ACCENT: u32 = 0xFFFF8C42;     // tombol UP aktif, progress, garis aksen
const COL_SEL: u32 = 0xFFF2F4F6;        // tile terpilih
const COL_TXT: u32 = 0xFFF2F4F6;        // teks utama terang
const COL_TXT_DIM: u32 = 0xFF9AA3AD;    // teks sekunder terang
const COL_TXT_DARK: u32 = 0xFF14161A;   // teks gelap (di atas tile / accent)
const COL_TILE_SUB: u32 = 0xFF232830;   // ukuran di dalam tile
const COL_SHADOW: u32 = 0xFF0B0D10;     // shadow teks header
const COL_DANGER: u32 = 0xFFE5484D;     // tombol hapus permanen
const COL_DANGER_BG: u32 = 0xFF3A1D1F;  // latar info bar hapus
const COL_RESTORE: u32 = 0xFF3BA56D;    // tombol pulihkan (restore)

const DP_HEADER: f32 = 64.0;
const DP_INFOBAR: f32 = 76.0;
const DP_TRASH_BAR: f32 = 48.0;
const DP_TRASH_CARD: f32 = 90.0;
const DP_LIST_ROW: f32 = 64.0;
const DP_BOTTOM_INSET: f32 = 24.0;
const DP_PAD: f32 = 8.0;
const DP_UP_BTN: f32 = 44.0;
const DP_HDR_ICON: f32 = 40.0;
const DP_ZOOM_BTN: f32 = 40.0;
const ZOOM_MIN: f32 = 1.0;
const ZOOM_MAX: f32 = 12.0;
const ZOOM_STEP: f32 = 1.6;

#[inline]
fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8
}

#[inline]
fn lerp_color(c0: u32, c1: u32, t: f32) -> u32 {
    let r = lerp_u8(((c0 >> 16) & 0xFF) as u8, ((c1 >> 16) & 0xFF) as u8, t);
    let g = lerp_u8(((c0 >> 8) & 0xFF) as u8, ((c1 >> 8) & 0xFF) as u8, t);
    let b = lerp_u8((c0 & 0xFF) as u8, (c1 & 0xFF) as u8, t);
    0xFF000000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

/// Thermal heatmap ramp: 0.0 (cool/small) -> 1.0 (hot/large)
fn heatmap_color(t: f32) -> u32 {
    const STOPS: [u32; 5] = [
        0xFF4EA8DE, // 0.00 cool sky blue
        0xFF4CC9B0, // 0.25 cool teal
        0xFFF4D35E, // 0.50 warm amber
        0xFFF78C4A, // 0.75 hot orange
        0xFFE85D5A, // 1.00 hottest coral-red
    ];
    let t = t.clamp(0.0, 1.0);
    let scaled = t * (STOPS.len() - 1) as f32;
    let idx = (scaled.floor() as usize).min(STOPS.len() - 2);
    let frac = scaled - idx as f32;
    lerp_color(STOPS[idx], STOPS[idx + 1], frac)
}

#[derive(Clone, Copy)]
struct IRect {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl IRect {
    fn contains(&self, x: f32, y: f32) -> bool {
        let (xi, yi) = (x as i32, y as i32);
        xi >= self.x0 && xi < self.x1 && yi >= self.y0 && yi < self.y1
    }
    fn width(&self) -> i32 { (self.x1 - self.x0).max(0) }
    fn height(&self) -> i32 { (self.y1 - self.y0).max(0) }
}

struct Layout {
    w: i32,
    h: i32,
    sc: f32,
    pad: i32,
    accent_h: i32,
    hh: i32,
    ibh: i32,
    tree_y: i32,
    tree_h: i32,
    up_btn: IRect,
    mode_btn: IRect,
    trash_btn: IRect,
    del_btn: IRect,
    cancel_btn: IRect,
    list_del_btn: IRect,
    list_all_btn: IRect,
    list_cancel_btn: IRect,
    zoom_in_btn: IRect,
    zoom_out_btn: IRect,
    zoom_reset_btn: IRect,
    trash_bar_h: i32,
    trash_list_y: i32,
    trash_list_h: i32,
    empty_btn: IRect,
    empty_yes_btn: IRect,
    empty_no_btn: IRect,
}

fn font_small(sc: f32) -> i32 { (1.5 * sc).round().max(2.0) as i32 }
fn font_big(sc: f32) -> i32 { (2.0 * sc).round().max(2.0) as i32 }

impl Layout {
    fn compute(w: i32, h: i32, show_infobar: bool, show_trash_bar: bool) -> Self {
        let sc = (w as f32 / 360.0).clamp(1.0, 3.0);
        let pad = (DP_PAD * sc).round().max(4.0) as i32;
        let accent_h = (2.0 * sc).round().max(2.0) as i32;
        let hh = ((DP_HEADER * sc).round() as i32).min(h);
        let up_sz = (DP_UP_BTN * sc).round().max(32.0) as i32;
        let up_y0 = ((hh - up_sz) / 2).max(2);
        let up_btn = IRect { x0: pad, y0: up_y0, x1: pad + up_sz, y1: up_y0 + up_sz };
        let hdr_sz = (DP_HDR_ICON * sc).round().max(32.0) as i32;
        let hdr_y0 = ((hh - hdr_sz) / 2).max(2);
        let hdr_gap = (6.0 * sc).round().max(4.0) as i32;
        let trash_btn = IRect {
            x0: (w - pad - hdr_sz).max(up_btn.x1 + pad),
            y0: hdr_y0,
            x1: (w - pad).max(hdr_sz),
            y1: hdr_y0 + hdr_sz,
        };
        let mode_btn = IRect {
            x0: (trash_btn.x0 - hdr_gap - hdr_sz).max(up_btn.x1 + pad),
            y0: hdr_y0,
            x1: (trash_btn.x0 - hdr_gap).max(up_btn.x1 + pad),
            y1: hdr_y0 + hdr_sz,
        };

        let ib_y0 = hh + accent_h;
        let ibh = if show_infobar {
            ((DP_INFOBAR * sc).round() as i32).min((h - ib_y0).max(0))
        } else {
            0
        };

        let btn_y0 = ib_y0 + (32.0 * sc).round() as i32;
        let btn_y1 = (ib_y0 + ibh - pad).max(btn_y0);
        let mid_x = w / 2;
        let del_btn = IRect { x0: pad, y0: btn_y0, x1: (mid_x - pad / 2).max(pad), y1: btn_y1 };
        let cancel_btn = IRect { x0: mid_x + pad / 2, y0: btn_y0, x1: (w - pad).max(mid_x + pad / 2), y1: btn_y1 };

        // List multi-select action bar: [TO TRASH (44%)] [ALL/NONE (24%)] [CANCEL (32%)]
        let avail_w = (w - 4 * pad).max(3);
        let ld_w = (avail_w * 44) / 100;
        let la_w = (avail_w * 24) / 100;
        let list_del_btn = IRect { x0: pad, y0: btn_y0, x1: pad + ld_w, y1: btn_y1 };
        let list_all_btn = IRect { x0: list_del_btn.x1 + pad, y0: btn_y0, x1: list_del_btn.x1 + pad + la_w, y1: btn_y1 };
        let list_cancel_btn = IRect {
            x0: list_all_btn.x1 + pad,
            y0: btn_y0,
            x1: (w - pad).max(list_all_btn.x1 + pad),
            y1: btn_y1,
        };

        let bottom = (DP_BOTTOM_INSET * sc).round() as i32;
        let tree_y = ib_y0 + ibh;
        let tree_h = (h - tree_y - bottom).max(0);

        // Trash action bar & list bounds
        let trash_bar_h = if show_trash_bar {
            ((DP_TRASH_BAR * sc).round() as i32).min((h - ib_y0 - bottom).max(0))
        } else {
            0
        };
        let trash_list_y = ib_y0 + trash_bar_h;
        let trash_list_h = (h - trash_list_y - bottom).max(0);
        let tb_y0 = ib_y0 + pad / 2;
        let tb_y1 = (ib_y0 + trash_bar_h - pad / 2).max(tb_y0);
        let empty_w = (116.0 * sc).round() as i32;
        let empty_btn = IRect { x0: (w - pad - empty_w).max(pad), y0: tb_y0, x1: (w - pad).max(pad), y1: tb_y1 };
        let empty_no_w = (76.0 * sc).round() as i32;
        let empty_yes_w = (96.0 * sc).round() as i32;
        let empty_no_btn = IRect { x0: (w - pad - empty_no_w).max(pad), y0: tb_y0, x1: (w - pad).max(pad), y1: tb_y1 };
        let empty_yes_btn = IRect {
            x0: (empty_no_btn.x0 - pad - empty_yes_w).max(pad),
            y0: tb_y0,
            x1: (empty_no_btn.x0 - pad).max(pad),
            y1: tb_y1,
        };

        // Floating Google Maps-style zoom controls (bottom-right of treemap)
        let z_sz = (DP_ZOOM_BTN * sc).round().max(32.0) as i32;
        let z_gap = (6.0 * sc).round().max(4.0) as i32;
        let z_x1 = (w - pad).max(z_sz);
        let z_x0 = z_x1 - z_sz;
        let z_bot = tree_y + tree_h - pad;
        let zoom_out_btn = IRect { x0: z_x0, y0: z_bot - z_sz, x1: z_x1, y1: z_bot };
        let zoom_in_btn = IRect {
            x0: z_x0,
            y0: zoom_out_btn.y0 - z_gap - z_sz,
            x1: z_x1,
            y1: zoom_out_btn.y0 - z_gap,
        };
        let zoom_reset_btn = IRect {
            x0: z_x0,
            y0: zoom_in_btn.y0 - z_gap - z_sz,
            x1: z_x1,
            y1: zoom_in_btn.y0 - z_gap,
        };

        Layout {
            w, h, sc, pad, accent_h, hh, ibh, tree_y, tree_h,
            up_btn, mode_btn, trash_btn, del_btn, cancel_btn,
            list_del_btn, list_all_btn, list_cancel_btn,
            zoom_in_btn, zoom_out_btn, zoom_reset_btn,
            trash_bar_h, trash_list_y, trash_list_h,
            empty_btn, empty_yes_btn, empty_no_btn,
        }
    }
}

fn list_row_rect(l: &Layout, idx: usize, scroll: f32) -> IRect {
    let row_h = (DP_LIST_ROW * l.sc).round() as i32;
    let gap = (6.0 * l.sc).round().max(4.0) as i32;
    let y0 = l.tree_y + gap + idx as i32 * (row_h + gap) - scroll.round() as i32;
    IRect { x0: l.pad, y0, x1: (l.w - l.pad).max(l.pad), y1: y0 + row_h }
}

fn clamp_list_scroll(st: &mut AppState, l: &Layout) {
    let row_h = (DP_LIST_ROW * l.sc).round() as i32;
    let gap = (6.0 * l.sc).round().max(4.0) as i32;
    let total_h = gap + st.list_entries.len() as i32 * (row_h + gap);
    let max_s = (total_h - l.tree_h).max(0) as f32;
    st.list_scroll = st.list_scroll.clamp(0.0, max_s);
}

fn trash_card_rects(l: &Layout, idx: usize, scroll: f32) -> (IRect, IRect, IRect) {
    let card_h = (DP_TRASH_CARD * l.sc).round() as i32;
    let gap = l.pad;
    let y0 = l.trash_list_y + gap + idx as i32 * (card_h + gap) - scroll.round() as i32;
    let card = IRect { x0: l.pad, y0, x1: (l.w - l.pad).max(l.pad), y1: y0 + card_h };
    let btn_h = (30.0 * l.sc).round().max(24.0) as i32;
    let by1 = card.y1 - l.pad;
    let by0 = (by1 - btn_h).max(card.y0);
    let inner_x0 = card.x0 + l.pad + (4.0 * l.sc).round() as i32;
    let inner_x1 = (card.x1 - l.pad).max(inner_x0);
    let mid = (inner_x0 + inner_x1) / 2;
    let restore_btn = IRect { x0: inner_x0, y0: by0, x1: (mid - l.pad / 2).max(inner_x0), y1: by1 };
    let perm_btn = IRect { x0: (mid + l.pad / 2).min(inner_x1), y0: by0, x1: inner_x1, y1: by1 };
    (card, restore_btn, perm_btn)
}

fn clamp_trash_scroll(st: &mut AppState, l: &Layout) {
    let card_h = (DP_TRASH_CARD * l.sc).round() as i32;
    let gap = l.pad;
    let total_h = gap + st.trash_items.len() as i32 * (card_h + gap);
    let max_s = (total_h - l.trash_list_h).max(0) as f32;
    st.trash_scroll = st.trash_scroll.clamp(0.0, max_s);
}

fn list_badge_hit_x(l: &Layout, row: IRect) -> f32 {
    let strip_w = (6.0 * l.sc).round().max(4.0) as i32;
    let badge_sz = (34.0 * l.sc).round().max(24.0) as i32;
    (row.x0 + strip_w + l.pad + badge_sz + l.pad) as f32
}

unsafe fn current_layout(st: &AppState) -> Layout {
    let (w, h) = if st.has_window && !st.window.is_null() {
        (ANativeWindow_getWidth(st.window).max(1), ANativeWindow_getHeight(st.window).max(1))
    } else {
        (720, 1504)
    };
    let show_ib = (st.view_mode == ViewMode::Treemap && st.sel.is_some() && st.sel_acked)
        || (st.view_mode == ViewMode::List && !st.list_sel.is_empty());
    let show_tb = st.view_mode == ViewMode::Trash && !st.trash_items.is_empty();
    Layout::compute(w, h, show_ib, show_tb)
}

fn fmt_share(share: f32) -> String {
    let pct = share * 100.0;
    if pct >= 10.0 { format!("{:.0}%", pct) }
    else if pct >= 0.1 { format!("{:.1}%", pct) }
    else if pct > 0.0 { "<0.1%".to_string() }
    else { "0%".to_string() }
}

fn file_ext_badge(name: &str) -> String {
    if let Some(dot) = name.rfind('.') {
        let ext = &name[dot + 1..];
        if !ext.is_empty() && ext.len() <= 5 {
            let clean: String = ext
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .take(3)
                .collect::<String>()
                .to_uppercase();
            if !clean.is_empty() {
                return clean;
            }
        }
    }
    "FIL".to_string()
}

fn fmt_size(b: u64) -> String {
    let kb = b as f64 / 1024.0;
    let mb = kb / 1024.0;
    let gb = mb / 1024.0;
    if gb >= 1.0 { format!("{:.1}GB", gb) }
    else if mb >= 1.0 { format!("{:.0}MB", mb) }
    else if kb >= 1.0 { format!("{:.0}KB", kb) }
    else { format!("{}B", b) }
}

fn trunc_end(s: &str, max_ch: usize) -> String {
    if max_ch == 0 { return String::new(); }
    let count = s.chars().count();
    if count <= max_ch { return s.to_string(); }
    if max_ch <= 2 { return s.chars().take(max_ch).collect(); }
    let mut out: String = s.chars().take(max_ch - 2).collect();
    out.push_str("..");
    out
}

fn trunc_front(s: &str, max_ch: usize) -> String {
    if max_ch == 0 { return String::new(); }
    let count = s.chars().count();
    if count <= max_ch { return s.to_string(); }
    if max_ch <= 2 { return s.chars().skip(count - max_ch).collect(); }
    let mut out = String::from("..");
    out.extend(s.chars().skip(count - (max_ch - 2)));
    out
}

// ============================================================
// STATE
// ============================================================

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Treemap,
    List,
    Trash,
}

#[derive(Clone, Copy)]
struct ListEntry {
    node: u32,
    size: u64,
    heat: f32,
    share: f32,
    child_count: u32,
}

struct AppState {
    window: *mut ANativeWindow,
    has_window: bool,
    scanning: bool,
    scanned: bool,
    root_size: u64,
    env: *mut JNIEnv,
    activity: *mut c_void,
    storage_granted: bool,

    data: Option<Box<ScanData>>,
    path_stack: Vec<u32>,
    tiles: Vec<Tile>,
    list_entries: Vec<ListEntry>,
    list_scroll: f32,
    list_vel: f32,
    list_sel: Vec<u32>,
    sel: Option<u32>,
    sel_acked: bool,
    redraw: bool,

    // Cached window buffer geometry (avoid setBuffersGeometry every frame)
    buf_w: i32,
    buf_h: i32,

    // Active view mode & Safety Net (Trash / Recycle Bin)
    view_mode: ViewMode,
    prev_mode: ViewMode,
    trash_items: Vec<trash::TrashItem>,
    trash_scroll: f32,
    trash_vel: f32,
    confirm_empty_trash: bool,
    trash_dirty_scan: bool,

    // Viewport (treemap zoom & pan)
    zoom: f32,
    pan_x: f32,
    pan_y: f32,

    // Touch & gesture state
    touch: Option<(f32, f32)>,
    last_touch: Option<(f32, f32)>,
    last_move_t: Option<Instant>,
    moved: bool,
    swipe_back: bool,
    pinching: bool,
    pinch_dist: f32,
    pinch_mid: (f32, f32),
    quit: bool,
}

fn reset_viewport(st: &mut AppState) {
    st.zoom = ZOOM_MIN;
    st.pan_x = 0.0;
    st.pan_y = 0.0;
}

fn clamp_viewport(st: &mut AppState, l: &Layout) {
    st.zoom = st.zoom.clamp(ZOOM_MIN, ZOOM_MAX);
    if st.zoom <= 1.01 {
        reset_viewport(st);
        return;
    }
    let max_px = (l.w as f32 * (st.zoom - 1.0)).max(0.0);
    let max_py = (l.tree_h as f32 * (st.zoom - 1.0)).max(0.0);
    st.pan_x = st.pan_x.clamp(0.0, max_px);
    st.pan_y = st.pan_y.clamp(0.0, max_py);
}

fn zoom_at(st: &mut AppState, l: &Layout, new_zoom: f32, anchor_x: f32, anchor_y: f32) {
    let rel_y = (anchor_y - l.tree_y as f32).clamp(0.0, l.tree_h as f32);
    let world_x = (anchor_x + st.pan_x) / st.zoom;
    let world_y = (rel_y + st.pan_y) / st.zoom;
    let nz = new_zoom.clamp(ZOOM_MIN, ZOOM_MAX);
    st.zoom = if nz <= 1.02 { ZOOM_MIN } else { nz };
    st.pan_x = world_x * st.zoom - anchor_x;
    st.pan_y = world_y * st.zoom - rel_y;
    clamp_viewport(st, l);
    st.redraw = true;
}

unsafe impl Send for AppState {}

static STATE: AtomicPtr<AppState> = AtomicPtr::new(std::ptr::null_mut());
static STATE_LOCK: Mutex<()> = Mutex::new(());

#[inline]
fn with_state<R>(f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
    let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let ptr = STATE.load(Ordering::Acquire);
    if ptr.is_null() {
        None
    } else {
        Some(f(unsafe { &mut *ptr }))
    }
}

fn rebuild_tiles(st: &mut AppState) {
    unsafe { rebuild_inner(st, None) }
}

fn rebuild_tiles_keep_sel(st: &mut AppState, keep: u32) {
    unsafe { rebuild_inner(st, Some(keep)) }
}

unsafe fn rebuild_inner(st: &mut AppState, keep_sel: Option<u32>) {
    st.tiles.clear();
    st.list_entries.clear();
    st.list_sel.clear();
    st.sel = keep_sel;
    if keep_sel.is_none() { st.sel_acked = false; }
    let data = match &st.data { Some(d) => d, None => return };
    let cur = match st.path_stack.last() { Some(&n) => n, None => return };

    let mut kids: Vec<(u32, f64)> = Vec::new();
    let mut all_kids: Vec<(u32, u64)> = Vec::new();
    let mut c = data.node(cur).first_child;
    while c != NOPARENT {
        let n = data.node(c);
        all_kids.push((c, n.size));
        if n.size > 0 { kids.push((c, n.size as f64)); }
        c = n.next_sibling;
    }
    kids.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    all_kids.sort_by(|a, b| b.1.cmp(&a.1));

    // Build sorted list entries (largest first) with same logarithmic thermal heat as treemap
    let total_sz: u64 = all_kids.iter().map(|k| k.1).sum();
    let max_sz = kids.iter().map(|k| k.1).fold(0.0f64, f64::max).max(1.0);
    let min_sz = kids.iter().map(|k| k.1).fold(f64::MAX, f64::min).max(1.0);
    let log_min = min_sz.ln();
    let log_span = (max_sz.ln() - log_min).max(0.0);

    for (idx, sz) in all_kids {
        let n = data.node(idx);
        let heat = if sz == 0 {
            0.0
        } else if log_span > 1e-6 {
            (((sz as f64).max(1.0).ln() - log_min) / log_span).clamp(0.0, 1.0) as f32
        } else {
            0.5
        };
        let share = if total_sz > 0 {
            (sz as f64 / total_sz as f64).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let mut child_count = 0u32;
        if n.is_dir {
            let mut ch = n.first_child;
            while ch != NOPARENT {
                child_count += 1;
                ch = data.node(ch).next_sibling;
            }
        }
        st.list_entries.push(ListEntry { node: idx, size: sz, heat, share, child_count });
    }

    if !st.has_window || st.window.is_null() {
        st.redraw = true;
        return;
    }

    let l = current_layout(st);
    clamp_viewport(st, &l);
    clamp_list_scroll(st, &l);
    let g_outer = (2.0 * l.sc).round().max(2.0);
    let bounds = Rect {
        x: g_outer,
        y: g_outer,
        w: (l.w as f32 - 2.0 * g_outer).max(4.0),
        h: (l.tree_h as f32 - 2.0 * g_outer).max(4.0),
    };
    squarify(&kids, bounds, &mut st.tiles);
    st.redraw = true;
}

// ============================================================
// JNI GLUE
// ============================================================

unsafe fn check_storage_manager(env: *mut JNIEnv) -> bool {
    if env.is_null() { return false; }
    let find: Fn_FindClass = jcast(jni_ptr(env, IDX_FIND_CLASS));
    let getsm: Fn_GetMethodID = jcast(jni_ptr(env, IDX_GET_STATIC_METHOD_ID));
    let exc: Fn_ExceptionCheck = jcast(jni_ptr(env, IDX_EXCEPTION_CHECK));

    let cls = find(env, b"android/os/Environment\0".as_ptr() as *const c_char);
    if cls.is_null() { exc(env); return false; }
    let mid = getsm(
        env, cls,
        b"isExternalStorageManager\0".as_ptr() as *const c_char,
        b"()Z\0".as_ptr() as *const c_char,
    );
    if mid.is_null() { exc(env); return false; }
    let call: Fn_CallStaticBooleanMethod = jcast(jni_ptr(env, IDX_CALL_STATIC_BOOLEAN_METHOD));
    let ok = call(env, cls, mid, 0u32) != 0;
    if exc(env) != 0 { return false; }
    ok
}

unsafe fn request_all_files_access(env: *mut JNIEnv, activity: *mut c_void) {
    if env.is_null() || activity.is_null() { return; }
    let find: Fn_FindClass = jcast(jni_ptr(env, IDX_FIND_CLASS));
    let getm: Fn_GetMethodID = jcast(jni_ptr(env, IDX_GET_METHOD_ID));
    let call_void: Fn_CallVoidMethod = jcast(jni_ptr(env, IDX_CALL_VOID_METHOD));
    let new_str: Fn_NewStringUTF = jcast(jni_ptr(env, IDX_NEW_STRING_UTF));
    let new_obj: Fn_NewObject1 = jcast(jni_ptr(env, IDX_NEW_OBJECT));
    let get_cls: Fn_GetObjectClass = jcast(jni_ptr(env, IDX_GET_OBJECT_CLASS));
    let exc: Fn_ExceptionCheck = jcast(jni_ptr(env, IDX_EXCEPTION_CHECK));

    let icls = find(env, b"android/content/Intent\0".as_ptr() as *const c_char);
    if icls.is_null() { exc(env); return; }
    let ctor = getm(
        env, icls,
        b"<init>\0".as_ptr() as *const c_char,
        b"(Ljava/lang/String;)V\0".as_ptr() as *const c_char,
    );
    if ctor.is_null() { exc(env); return; }
    let act = new_str(env, b"android.settings.MANAGE_ALL_FILES_ACCESS_PERMISSION\0".as_ptr() as *const c_char);
    if act.is_null() { exc(env); return; }
    let intent = new_obj(env, icls, ctor, act);
    if exc(env) != 0 || intent.is_null() { return; }

    let aclz_v = get_cls(env, activity);
    let mid = getm(
        env, aclz_v,
        b"startActivity\0".as_ptr() as *const c_char,
        b"(Landroid/content/Intent;)V\0".as_ptr() as *const c_char,
    );
    if mid.is_null() { exc(env); return; }
    call_void(env, activity, mid, intent as u64);
}

// ============================================================
// CALLBACKS
// ============================================================

unsafe fn install_callbacks(a: *mut ANativeActivity) {
    let cb = (*a).callbacks;
    log(&format!("install_callbacks: table framework = {:p}", cb));
    (*cb).onStart = Some(on_start);
    (*cb).onResume = Some(on_resume);
    (*cb).onPause = Some(on_pause);
    (*cb).onStop = Some(on_stop_log);
    (*cb).onDestroy = Some(on_destroy);
    (*cb).onNativeWindowCreated = Some(on_window_created);
    (*cb).onNativeWindowResized = Some(on_window_resized);
    (*cb).onNativeWindowRedrawNeeded = Some(on_window_redraw);
    (*cb).onNativeWindowDestroyed = Some(on_window_destroyed);
    (*cb).onInputQueueCreated = Some(on_input_queue_created);
    (*cb).onInputQueueDestroyed = Some(on_input_queue_destroyed);
    (*cb).onLowMemory = Some(on_low_memory);
}

unsafe extern "C" fn on_start(a: *mut ANativeActivity) {
    let granted = check_storage_manager((*a).env);
    log(&format!("on_start granted={}", granted));
    with_state(|st| {
        st.storage_granted = granted;
    });
    if !granted {
        request_all_files_access((*a).env, (*a).clazz);
        log("request dialog terkirim");
    }
}

unsafe extern "C" fn on_resume(a: *mut ANativeActivity) {
    let granted = check_storage_manager((*a).env);
    log(&format!("on_resume granted={}", granted));
    with_state(|st| {
        let was = st.storage_granted;
        st.storage_granted = granted;
        if granted && !was && !st.scanned && !st.scanning {
            start_scan(st);
        }
        st.redraw = true;
    });
}

unsafe extern "C" fn on_pause(_a: *mut ANativeActivity) {}
unsafe extern "C" fn on_stop_log(_a: *mut ANativeActivity) { log("on_stop"); }
unsafe extern "C" fn on_low_memory(_a: *mut ANativeActivity) { log("on_low_memory"); }
unsafe extern "C" fn on_window_redraw(_a: *mut ANativeActivity, _w: *mut ANativeWindow) {
    with_state(|st| { st.redraw = true; });
}
unsafe extern "C" fn on_destroy(_a: *mut ANativeActivity) {
    log("on_destroy");
    with_state(|st| { st.quit = true; });
}
unsafe extern "C" fn on_window_created(_a: *mut ANativeActivity, w: *mut ANativeWindow) {
    log(&format!("on_window_created {}x{}", ANativeWindow_getWidth(w), ANativeWindow_getHeight(w)));
    ANativeWindow_acquire(w);
    with_state(|st| {
        st.window = w;
        st.has_window = true;
        st.buf_w = 0;
        st.buf_h = 0;
        st.redraw = true;
        if st.scanned { rebuild_tiles(st); }
    });
}
unsafe extern "C" fn on_window_resized(_a: *mut ANativeActivity, _w: *mut ANativeWindow) {
    with_state(|st| {
        if st.scanned {
            if let Some(sel) = st.sel.filter(|_| st.sel_acked) {
                rebuild_tiles_keep_sel(st, sel);
            } else {
                rebuild_tiles(st);
            }
        } else {
            st.redraw = true;
        }
    });
}
unsafe extern "C" fn on_window_destroyed(_a: *mut ANativeActivity, w: *mut ANativeWindow) {
    log("on_window_destroyed");
    with_state(|st| {
        st.has_window = false;
        if st.window == w {
            st.window = std::ptr::null_mut();
        }
    });
    ANativeWindow_release(w);
}

static INPUTQ: AtomicPtr<AInputQueue> = AtomicPtr::new(std::ptr::null_mut());
unsafe extern "C" fn on_input_queue_created(_a: *mut ANativeActivity, q: *mut AInputQueue) {
    INPUTQ.store(q, Ordering::Release);
}
unsafe extern "C" fn on_input_queue_destroyed(_a: *mut ANativeActivity, _q: *mut AInputQueue) {
    INPUTQ.store(std::ptr::null_mut(), Ordering::Release);
}

// ============================================================
// SCAN THREAD
// ============================================================

fn start_scan(st: &mut AppState) {
    if st.scanning { return; }
    st.scanning = true;
    st.scanned = false;
    st.sel = None;
    st.sel_acked = false;
    st.list_sel.clear();
    st.list_vel = 0.0;
    st.trash_vel = 0.0;
    SCAN_COUNT.store(0, Ordering::Relaxed);
    reset_viewport(st);
    st.redraw = true;

    std::thread::Builder::new().name("scanner".into()).spawn(|| {
        let mut sc = Box::new(ScanData {
            nodes: Vec::with_capacity(1 << 15),
            names: Vec::with_capacity(1 << 18),
        });
        let root = std::path::PathBuf::from("/storage/emulated/0");
        log("scan thread: mulai");
        let (total, root_idx) = scan_dir(&root, NOPARENT, &mut sc);
        let trash_items = trash::list_trash();
        log(&format!("scan selesai: {} bytes, {} nodes, {} trash", total, sc.nodes.len(), trash_items.len()));
        with_state(|st| {
            st.root_size = total;
            st.data = Some(sc);
            st.trash_items = trash_items;
            st.path_stack.clear();
            st.path_stack.push(root_idx);
            st.scanned = true;
            st.scanning = false;
            if st.has_window { rebuild_tiles(st); } else { st.redraw = true; }
        });
    }).ok();
}

// ============================================================
// INPUT THREAD (getEvent is blocking)
// ============================================================

unsafe fn input_loop() {
    loop {
        let q = INPUTQ.load(Ordering::Acquire);
        if q.is_null() || STATE.load(Ordering::Acquire).is_null() {
            std::thread::sleep(Duration::from_millis(60));
            continue;
        }
        let mut got_any = false;
        loop {
            let mut ev: *mut AInputEvent = std::ptr::null_mut();
            if AInputQueue_getEvent(q, &mut ev) < 0 || ev.is_null() {
                break;
            }
            got_any = true;
            if AInputEvent_getType(ev) == AINPUT_EVENT_TYPE_MOTION {
                let action = AMotionEvent_getAction(ev) & 0xFF;
                let count = AMotionEvent_getPointerCount(ev);
                let x0 = AMotionEvent_getX(ev, 0);
                let y0 = AMotionEvent_getY(ev, 0);
                let p1 = if count >= 2 {
                    Some((AMotionEvent_getX(ev, 1), AMotionEvent_getY(ev, 1)))
                } else {
                    None
                };
                with_state(|st| {
                    let l = current_layout(st);
                    let sc = l.sc;
                    let now = Instant::now();
                    match action {
                        AMOTION_ACTION_DOWN => {
                            st.touch = Some((x0, y0));
                            st.last_touch = Some((x0, y0));
                            st.last_move_t = Some(now);
                            st.list_vel = 0.0;
                            st.trash_vel = 0.0;
                            st.moved = false;
                            st.swipe_back = false;
                            st.pinching = false;
                        }
                        AMOTION_ACTION_POINTER_DOWN => {
                            if let Some((x1, y1)) = p1 {
                                if st.view_mode == ViewMode::Treemap && !st.tiles.is_empty() {
                                    st.pinching = true;
                                    st.moved = true;
                                    st.swipe_back = false;
                                    st.pinch_dist = (x1 - x0).hypot(y1 - y0).max(1.0);
                                    st.pinch_mid = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
                                }
                            }
                        }
                        AMOTION_ACTION_MOVE => {
                            if st.pinching {
                                if let Some((x1, y1)) = p1 {
                                    let dist = (x1 - x0).hypot(y1 - y0).max(1.0);
                                    let mid = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
                                    st.pan_x -= mid.0 - st.pinch_mid.0;
                                    st.pan_y -= mid.1 - st.pinch_mid.1;
                                    let factor = (dist / st.pinch_dist).clamp(0.5, 2.0);
                                    zoom_at(st, &l, st.zoom * factor, mid.0, mid.1);
                                    st.pinch_dist = dist;
                                    st.pinch_mid = mid;
                                }
                            } else {
                                let dt = st.last_move_t
                                    .map(|t| now.saturating_duration_since(t).as_secs_f32())
                                    .unwrap_or(0.016)
                                    .clamp(0.002, 0.1);
                                if let Some((dx, dy)) = st.touch {
                                    if (x0 - dx).abs() > 10.0 * sc || (y0 - dy).abs() > 10.0 * sc {
                                        st.moved = true;
                                    }
                                    match st.view_mode {
                                        ViewMode::Trash => {
                                            if let Some((_lx, ly)) = st.last_touch {
                                                if (y0 - dy).abs() >= (x0 - dx).abs() {
                                                    let delta = y0 - ly;
                                                    st.trash_scroll -= delta;
                                                    let inst_v = (-delta / dt).clamp(-5500.0, 5500.0);
                                                    st.trash_vel = st.trash_vel * 0.45 + inst_v * 0.55;
                                                    clamp_trash_scroll(st, &l);
                                                    st.redraw = true;
                                                } else if x0 - dx > 36.0 * sc && (y0 - dy).abs() < 48.0 * sc {
                                                    st.swipe_back = true;
                                                    st.trash_vel = 0.0;
                                                }
                                            }
                                        }
                                        ViewMode::List => {
                                            if let Some((_lx, ly)) = st.last_touch {
                                                if (y0 - dy).abs() >= (x0 - dx).abs() {
                                                    let delta = y0 - ly;
                                                    st.list_scroll -= delta;
                                                    let inst_v = (-delta / dt).clamp(-5500.0, 5500.0);
                                                    st.list_vel = st.list_vel * 0.45 + inst_v * 0.55;
                                                    clamp_list_scroll(st, &l);
                                                    st.redraw = true;
                                                } else if x0 - dx > 36.0 * sc && (y0 - dy).abs() < 48.0 * sc {
                                                    st.swipe_back = true;
                                                    st.list_vel = 0.0;
                                                }
                                            }
                                        }
                                        ViewMode::Treemap => {
                                            if st.zoom > 1.01 {
                                                if let Some((lx, ly)) = st.last_touch {
                                                    st.pan_x -= x0 - lx;
                                                    st.pan_y -= y0 - ly;
                                                    clamp_viewport(st, &l);
                                                    st.redraw = true;
                                                }
                                            } else if x0 - dx > 36.0 * sc && (y0 - dy).abs() < 48.0 * sc {
                                                st.swipe_back = true;
                                            }
                                        }
                                    }
                                }
                                st.last_touch = Some((x0, y0));
                                st.last_move_t = Some(now);
                            }
                        }
                        AMOTION_ACTION_POINTER_UP => {
                            if count <= 2 {
                                st.pinching = false;
                                st.moved = true;
                                st.last_touch = None;
                            }
                        }
                        AMOTION_ACTION_UP | AMOTION_ACTION_CANCEL => {
                            let was_pinch = st.pinching;
                            let stale_ms = st.last_move_t
                                .map(|t| now.saturating_duration_since(t).as_millis())
                                .unwrap_or(999);
                            st.pinching = false;
                            st.last_touch = None;
                            st.last_move_t = None;
                            if stale_ms > 80 || action == AMOTION_ACTION_CANCEL || !st.moved || st.swipe_back {
                                st.list_vel = 0.0;
                                st.trash_vel = 0.0;
                            }
                            if st.touch.take().is_some() && !was_pinch && action == AMOTION_ACTION_UP {
                                if BUSY_OP.load(Ordering::Acquire) != OP_NONE {
                                    // Ignore interactions while background file operation is running
                                } else if st.swipe_back && st.view_mode == ViewMode::Trash {
                                    exit_trash(st);
                                } else if st.swipe_back && (st.view_mode == ViewMode::List || st.zoom <= 1.01) {
                                    if st.view_mode == ViewMode::List && !st.list_sel.is_empty() {
                                        st.list_sel.clear();
                                        let nl = current_layout(st);
                                        clamp_list_scroll(st, &nl);
                                        st.redraw = true;
                                    } else if st.path_stack.len() > 1 {
                                        st.path_stack.pop();
                                        st.list_scroll = 0.0;
                                        reset_viewport(st);
                                        rebuild_tiles(st);
                                    }
                                } else if !st.moved {
                                    handle_tap(st, x0, y0);
                                }
                            }
                        }
                        _ => {}
                    }
                });
            }
            AInputQueue_finishEvent(q, ev, 1);
        }
        if !got_any {
            std::thread::sleep(Duration::from_millis(4));
        }
    }
}

fn toggle_list_sel(st: &mut AppState, node: u32) {
    if let Some(pos) = st.list_sel.iter().position(|&n| n == node) {
        st.list_sel.swap_remove(pos);
    } else {
        st.list_sel.push(node);
    }
}

fn exit_trash(st: &mut AppState) {
    st.view_mode = st.prev_mode;
    st.confirm_empty_trash = false;
    if st.trash_dirty_scan {
        st.trash_dirty_scan = false;
        start_scan(st);
    } else {
        st.redraw = true;
    }
}

unsafe fn handle_tap(st: &mut AppState, x: f32, y: f32) {
    let l = current_layout(st);

    // Header area
    if y < (l.hh + l.accent_h) as f32 {
        if l.up_btn.contains(x, y) {
            if st.view_mode == ViewMode::Trash {
                exit_trash(st);
            } else if st.view_mode == ViewMode::List && !st.list_sel.is_empty() {
                st.list_sel.clear();
                let nl = current_layout(st);
                clamp_list_scroll(st, &nl);
                st.redraw = true;
            } else if st.path_stack.len() > 1 {
                st.path_stack.pop();
                st.list_scroll = 0.0;
                reset_viewport(st);
                rebuild_tiles(st);
            }
        } else if st.view_mode != ViewMode::Trash && l.mode_btn.contains(x, y) {
            st.view_mode = match st.view_mode {
                ViewMode::Treemap => ViewMode::List,
                ViewMode::List => ViewMode::Treemap,
                ViewMode::Trash => ViewMode::Treemap,
            };
            st.prev_mode = st.view_mode;
            st.list_sel.clear();
            st.sel = None;
            st.sel_acked = false;
            st.list_scroll = 0.0;
            rebuild_tiles(st);
        } else if st.view_mode != ViewMode::Trash && l.trash_btn.contains(x, y) {
            st.prev_mode = st.view_mode;
            st.view_mode = ViewMode::Trash;
            st.list_sel.clear();
            st.sel = None;
            st.sel_acked = false;
            st.confirm_empty_trash = false;
            st.trash_scroll = 0.0;
            st.trash_items = trash::list_trash();
            st.redraw = true;
        }
        return;
    }

    // Safety Net (Trash) view interactions
    if st.view_mode == ViewMode::Trash {
        if l.trash_bar_h > 0 && y < l.trash_list_y as f32 {
            if st.confirm_empty_trash {
                if l.empty_yes_btn.contains(x, y) {
                    spawn_empty_trash(st);
                } else if l.empty_no_btn.contains(x, y) {
                    st.confirm_empty_trash = false;
                    st.redraw = true;
                }
            } else if l.empty_btn.contains(x, y) {
                st.confirm_empty_trash = true;
                st.redraw = true;
            }
            return;
        }

        if y >= l.trash_list_y as f32 && y < (l.trash_list_y + l.trash_list_h) as f32 {
            let mut restore_idx = None;
            let mut del_idx = None;
            for i in 0..st.trash_items.len() {
                let (card, restore_btn, perm_btn) = trash_card_rects(&l, i, st.trash_scroll);
                if card.y1 <= l.trash_list_y || card.y0 >= l.trash_list_y + l.trash_list_h {
                    continue;
                }
                if restore_btn.contains(x, y) {
                    restore_idx = Some(i);
                    break;
                }
                if perm_btn.contains(x, y) {
                    del_idx = Some(i);
                    break;
                }
            }
            if let Some(i) = restore_idx {
                let item = st.trash_items[i].clone();
                spawn_trash_restore(st, item);
            } else if let Some(i) = del_idx {
                let item = st.trash_items[i].clone();
                spawn_trash_perm_delete(st, item);
            }
        }
        return;
    }

    // Delete / multi-select confirmation info bar
    if l.ibh > 0 && y < l.tree_y as f32 {
        if st.view_mode == ViewMode::List {
            if l.list_del_btn.contains(x, y) {
                delete_list_sel(st);
            } else if l.list_all_btn.contains(x, y) {
                if st.list_sel.len() == st.list_entries.len() {
                    st.list_sel.clear();
                } else {
                    st.list_sel = st.list_entries.iter().map(|e| e.node).collect();
                }
                let nl = current_layout(st);
                clamp_list_scroll(st, &nl);
                st.redraw = true;
            } else if l.list_cancel_btn.contains(x, y) {
                st.list_sel.clear();
                let nl = current_layout(st);
                clamp_list_scroll(st, &nl);
                st.redraw = true;
            }
        } else if l.del_btn.contains(x, y) {
            delete_sel(st);
        } else {
            st.sel = None;
            st.sel_acked = false;
            rebuild_tiles(st);
        }
        return;
    }

    // Empty state: allow tap to start scan if permission already granted
    if st.list_entries.is_empty() && st.tiles.is_empty() {
        if st.storage_granted && !st.scanned && !st.scanning {
            start_scan(st);
        }
        return;
    }

    // File Browser (List) mode tap handling (multi-select for both files & folders)
    if st.view_mode == ViewMode::List {
        if y < l.tree_y as f32 || y >= (l.tree_y + l.tree_h) as f32 {
            return;
        }
        for i in 0..st.list_entries.len() {
            let row = list_row_rect(&l, i, st.list_scroll);
            if row.y1 <= l.tree_y || row.y0 >= l.tree_y + l.tree_h {
                continue;
            }
            if row.contains(x, y) {
                let node_idx = st.list_entries[i].node;
                let is_dir = match &st.data {
                    Some(d) => d.node(node_idx).is_dir,
                    None => return,
                };
                if !st.list_sel.is_empty() || !is_dir || x < list_badge_hit_x(&l, row) {
                    toggle_list_sel(st, node_idx);
                    let nl = current_layout(st);
                    clamp_list_scroll(st, &nl);
                    st.redraw = true;
                } else {
                    st.path_stack.push(node_idx);
                    st.list_scroll = 0.0;
                    reset_viewport(st);
                    rebuild_tiles(st);
                }
                return;
            }
        }
        return;
    }

    // Floating zoom controls (checked before treemap tiles)
    let cx = l.w as f32 * 0.5;
    let cy = l.tree_y as f32 + l.tree_h as f32 * 0.5;
    if l.zoom_in_btn.contains(x, y) {
        zoom_at(st, &l, st.zoom * ZOOM_STEP, cx, cy);
        return;
    }
    if l.zoom_out_btn.contains(x, y) {
        zoom_at(st, &l, st.zoom / ZOOM_STEP, cx, cy);
        return;
    }
    if st.zoom > 1.01 && l.zoom_reset_btn.contains(x, y) {
        reset_viewport(st);
        st.redraw = true;
        return;
    }

    // Treemap area (transform screen -> treemap-local coordinates)
    if y < l.tree_y as f32 || y >= (l.tree_y + l.tree_h) as f32 {
        return;
    }
    let tx = (x + st.pan_x) / st.zoom;
    let ty = (y - l.tree_y as f32 + st.pan_y) / st.zoom;
    let hit = st.tiles.iter().find_map(|t| {
        let r = t.rect;
        if tx >= r.x && tx < r.x + r.w && ty >= r.y && ty < r.y + r.h {
            Some(t.node)
        } else {
            None
        }
    });
    if let Some(node_idx) = hit {
        let is_dir = match &st.data {
            Some(d) => d.node(node_idx).is_dir,
            None => return,
        };
        if is_dir {
            st.sel = None;
            st.sel_acked = false;
            st.path_stack.push(node_idx);
            reset_viewport(st);
            rebuild_tiles(st);
        } else {
            st.sel = Some(node_idx);
            st.sel_acked = true;
            rebuild_tiles_keep_sel(st, node_idx);
        }
        return;
    }

    if st.sel_acked {
        st.sel = None;
        st.sel_acked = false;
        rebuild_tiles(st);
    }
}

fn node_full_path(data: &ScanData, target: u32) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut cur = target;
    loop {
        let n = data.node(cur);
        parts.push(data.name(n).to_string());
        if n.parent == NOPARENT { break; }
        cur = n.parent;
    }
    parts.reverse();
    let mut path = String::from(trash::STORAGE_ROOT);
    for p in &parts[1..] {
        path.push('/');
        path.push_str(p);
    }
    path
}

fn spawn_move_to_trash(st: &mut AppState, items: Vec<(u32, String, u64, bool)>) {
    if items.is_empty() || BUSY_OP.load(Ordering::Acquire) != OP_NONE { return; }
    st.list_sel.clear();
    st.sel = None;
    st.sel_acked = false;
    st.list_vel = 0.0;
    let total = items.len();
    OP_DONE.store(0, Ordering::Relaxed);
    OP_TOTAL.store(total, Ordering::Relaxed);
    BUSY_OP.store(OP_TRASH, Ordering::Release);
    st.redraw = true;

    std::thread::Builder::new().name("trash-op".into()).spawn(move || {
        let mut removed_nodes: Vec<u32> = Vec::with_capacity(total);
        for (idx, (node_idx, path, size, is_dir)) in items.into_iter().enumerate() {
            let ok = trash::move_to_trash(&path, size, is_dir);
            log(&format!("move_to_trash {}/{} {}: {}", idx + 1, total, path, ok));
            if ok {
                removed_nodes.push(node_idx);
            }
            OP_DONE.store(idx + 1, Ordering::Relaxed);
        }
        let trash_items = trash::list_trash();
        with_state(|st| {
            st.trash_items = trash_items;
            if let Some(data) = st.data.as_mut() {
                for node_idx in removed_nodes {
                    data.remove_node(node_idx);
                }
                if !data.nodes.is_empty() {
                    st.root_size = data.node(0).size;
                }
            }
            BUSY_OP.store(OP_NONE, Ordering::Release);
            rebuild_tiles(st);
            st.redraw = true;
        });
    }).ok();
}

unsafe fn delete_sel(st: &mut AppState) {
    let target = match st.sel { Some(n) => n, None => return };
    let item = {
        let data = match &st.data { Some(d) => d, None => return };
        let n = data.node(target);
        (target, node_full_path(data, target), n.size, n.is_dir)
    };
    spawn_move_to_trash(st, vec![item]);
}

unsafe fn delete_list_sel(st: &mut AppState) {
    if st.list_sel.is_empty() { return; }
    let items: Vec<(u32, String, u64, bool)> = {
        let data = match &st.data { Some(d) => d, None => return };
        st.list_sel
            .iter()
            .map(|&idx| {
                let n = data.node(idx);
                (idx, node_full_path(data, idx), n.size, n.is_dir)
            })
            .collect()
    };
    spawn_move_to_trash(st, items);
}

fn spawn_trash_restore(st: &mut AppState, item: trash::TrashItem) {
    if BUSY_OP.load(Ordering::Acquire) != OP_NONE { return; }
    st.confirm_empty_trash = false;
    st.trash_vel = 0.0;
    OP_DONE.store(0, Ordering::Relaxed);
    OP_TOTAL.store(1, Ordering::Relaxed);
    BUSY_OP.store(OP_RESTORE, Ordering::Release);
    st.redraw = true;

    std::thread::Builder::new().name("restore-op".into()).spawn(move || {
        let ok = trash::restore_item(&item);
        log(&format!("restore {}: {}", item.orig_path, ok));
        OP_DONE.store(1, Ordering::Relaxed);
        let trash_items = trash::list_trash();
        with_state(|st| {
            if ok { st.trash_dirty_scan = true; }
            st.trash_items = trash_items;
            let nl = unsafe { current_layout(st) };
            clamp_trash_scroll(st, &nl);
            BUSY_OP.store(OP_NONE, Ordering::Release);
            st.redraw = true;
        });
    }).ok();
}

fn spawn_trash_perm_delete(st: &mut AppState, item: trash::TrashItem) {
    if BUSY_OP.load(Ordering::Acquire) != OP_NONE { return; }
    st.confirm_empty_trash = false;
    st.trash_vel = 0.0;
    OP_DONE.store(0, Ordering::Relaxed);
    OP_TOTAL.store(1, Ordering::Relaxed);
    BUSY_OP.store(OP_PERM_DELETE, Ordering::Release);
    st.redraw = true;

    std::thread::Builder::new().name("perm-del-op".into()).spawn(move || {
        let ok = trash::permanent_delete(&item);
        log(&format!("permanent_delete {}: {}", item.orig_path, ok));
        OP_DONE.store(1, Ordering::Relaxed);
        let trash_items = trash::list_trash();
        with_state(|st| {
            st.trash_items = trash_items;
            let nl = unsafe { current_layout(st) };
            clamp_trash_scroll(st, &nl);
            BUSY_OP.store(OP_NONE, Ordering::Release);
            st.redraw = true;
        });
    }).ok();
}

fn spawn_empty_trash(st: &mut AppState) {
    if BUSY_OP.load(Ordering::Acquire) != OP_NONE { return; }
    let total = st.trash_items.len().max(1);
    st.confirm_empty_trash = false;
    st.trash_vel = 0.0;
    OP_DONE.store(0, Ordering::Relaxed);
    OP_TOTAL.store(total, Ordering::Relaxed);
    BUSY_OP.store(OP_EMPTY_TRASH, Ordering::Release);
    st.redraw = true;

    std::thread::Builder::new().name("empty-trash-op".into()).spawn(|| {
        let ok = trash::empty_trash_progress(|done, tot| {
            OP_DONE.store(done, Ordering::Relaxed);
            OP_TOTAL.store(tot, Ordering::Relaxed);
        });
        log(&format!("empty_trash result: {}", ok));
        let trash_items = trash::list_trash();
        with_state(|st| {
            st.trash_items = trash_items;
            st.trash_scroll = 0.0;
            let nl = unsafe { current_layout(st) };
            clamp_trash_scroll(st, &nl);
            BUSY_OP.store(OP_NONE, Ordering::Release);
            st.redraw = true;
        });
    }).ok();
}

// ============================================================
// RENDER — framebuffer + 5x7 bitmap font (u64)
// ============================================================

#[inline(always)]
fn argb_to_abgr(color: u32) -> u32 {
    (color & 0xFF00FF00) | ((color & 0x000000FF) << 16) | ((color & 0x00FF0000) >> 16)
}

fn fill_rect_clip(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    clip: IRect,
    color: u32,
) {
    let cx0 = x0.max(clip.x0).max(0);
    let cy0 = y0.max(clip.y0).max(0);
    let cx1 = x1.min(clip.x1).min(bw as i32);
    let cy1 = y1.min(clip.y1).min(bh as i32);
    if cx1 <= cx0 || cy1 <= cy0 { return; }

    let abgr = argb_to_abgr(color);
    let (ux0, ux1) = (cx0 as usize, cx1 as usize);
    for row in (cy0 as usize)..(cy1 as usize) {
        let off = row * stride;
        pixels[off + ux0..off + ux1].fill(abgr);
    }
}

fn fill_rect(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    color: u32,
) {
    let full = IRect { x0: 0, y0: 0, x1: bw as i32, y1: bh as i32 };
    fill_rect_clip(pixels, stride, bw, bh, x0, y0, x1, y1, full, color);
}

#[inline]
fn text_width(text: &str, s: i32) -> i32 {
    let n = text.chars().count() as i32;
    if n == 0 { 0 } else { n * 6 * s - s }
}

#[inline]
fn text_height(s: i32) -> i32 { 7 * s }

fn draw_text_pass(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    text: &str,
    x: i32,
    y: i32,
    s: i32,
    color: u32,
    clip: IRect,
) {
    let mut cx = x;
    for ch in text.chars() {
        if cx >= clip.x1 { break; }
        let idx = (ch as usize).min(127);
        let g = font::FONT[idx];
        if g != 0 && cx + 5 * s > clip.x0 {
            for r in 0..7 {
                let py0 = y + r * s;
                if py0 >= clip.y1 { break; }
                if py0 + s <= clip.y0 { continue; }
                for c in 0..5 {
                    if g & (1u64 << (r * 5 + c)) != 0 {
                        let px0 = cx + c * s;
                        fill_rect_clip(pixels, stride, bw, bh, px0, py0, px0 + s, py0 + s, clip, color);
                    }
                }
            }
        }
        cx += 6 * s;
    }
}

fn draw_text_clip(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    text: &str,
    x: i32,
    y: i32,
    s: i32,
    color: u32,
    shadow: bool,
    clip: IRect,
) {
    if shadow {
        let d = (s / 2).max(1);
        draw_text_pass(pixels, stride, bw, bh, text, x + d, y + d, s, COL_SHADOW, clip);
    }
    draw_text_pass(pixels, stride, bw, bh, text, x, y, s, color, clip);
}

fn draw_chevron_left(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    btn: IRect,
    color: u32,
) {
    let cx = (btn.x0 + btn.x1) / 2;
    let cy = (btn.y0 + btn.y1) / 2;
    let sz = btn.width().min(btn.height());
    let half = (sz / 4).max(6);
    let thick = (sz / 9).max(3);
    for dy in -half..=half {
        let dx = dy.abs() - half / 2;
        fill_rect_clip(
            pixels, stride, bw, bh,
            cx + dx - thick / 2, cy + dy,
            cx + dx + thick / 2 + 1, cy + dy + 1,
            btn, color,
        );
    }
}

fn draw_centered_text(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    text: &str,
    rect: IRect,
    s: i32,
    color: u32,
    shadow: bool,
) {
    let tw = text_width(text, s);
    let th = text_height(s);
    let x = rect.x0 + (rect.width() - tw) / 2;
    let y = rect.y0 + (rect.height() - th) / 2;
    draw_text_clip(pixels, stride, bw, bh, text, x, y, s, color, shadow, rect);
}

fn draw_floating_btn(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    btn: IRect,
    clip: IRect,
    border_col: u32,
    border_w: i32,
) {
    fill_rect_clip(pixels, stride, bw, bh, btn.x0, btn.y0, btn.x1, btn.y1, clip, border_col);
    fill_rect_clip(
        pixels, stride, bw, bh,
        btn.x0 + border_w, btn.y0 + border_w,
        btn.x1 - border_w, btn.y1 - border_w,
        clip, COL_SURFACE,
    );
}

fn draw_plus_minus(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    btn: IRect,
    clip: IRect,
    is_plus: bool,
    color: u32,
) {
    let cx = (btn.x0 + btn.x1) / 2;
    let cy = (btn.y0 + btn.y1) / 2;
    let half = (btn.width().min(btn.height()) / 4).max(6);
    let thick = (btn.width().min(btn.height()) / 12).max(3);
    let ht = thick / 2;
    // Horizontal bar
    fill_rect_clip(pixels, stride, bw, bh, cx - half, cy - ht, cx + half, cy - ht + thick, clip, color);
    // Vertical bar for '+'
    if is_plus {
        fill_rect_clip(pixels, stride, bw, bh, cx - ht, cy - half, cx - ht + thick, cy + half, clip, color);
    }
}

fn draw_trash_icon(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    btn: IRect,
    color: u32,
    badge_count: usize,
    sc: f32,
) {
    let cx = (btn.x0 + btn.x1) / 2;
    let cy = (btn.y0 + btn.y1) / 2;
    let sz = btn.width().min(btn.height());
    let t = (sz / 14).max(2);
    let bw_can = (sz * 4 / 9).max(12);
    let bh_can = (sz * 4 / 9).max(12);
    let lid_w = bw_can + t * 2;
    let handle_w = (bw_can / 2).max(6);

    let top_y = cy - bh_can / 2;
    let bot_y = cy + bh_can / 2;
    // Handle on top of lid
    fill_rect_clip(pixels, stride, bw, bh, cx - handle_w / 2, top_y - t * 2, cx + handle_w / 2, top_y - t, btn, color);
    // Lid bar
    fill_rect_clip(pixels, stride, bw, bh, cx - lid_w / 2, top_y - t, cx + lid_w / 2, top_y, btn, color);
    // Can outline (left, right, bottom)
    let left_x = cx - bw_can / 2;
    let right_x = cx + bw_can / 2;
    fill_rect_clip(pixels, stride, bw, bh, left_x, top_y + t, left_x + t, bot_y, btn, color);
    fill_rect_clip(pixels, stride, bw, bh, right_x - t, top_y + t, right_x, bot_y, btn, color);
    fill_rect_clip(pixels, stride, bw, bh, left_x, bot_y - t, right_x, bot_y, btn, color);
    // Inner vertical ribs
    let rib_y0 = top_y + t * 2;
    let rib_y1 = bot_y - t * 2;
    fill_rect_clip(pixels, stride, bw, bh, cx - t * 2, rib_y0, cx - t, rib_y1, btn, color);
    fill_rect_clip(pixels, stride, bw, bh, cx + t, rib_y0, cx + t * 2, rib_y1, btn, color);

    // Compact badge in top-right corner when trash is non-empty
    if badge_count > 0 {
        let lbl = if badge_count > 99 { "99".to_string() } else { badge_count.to_string() };
        let bs = (sc.round() as i32).max(1).min(2);
        let pad_b = (2.0 * sc).round().max(2.0) as i32;
        let tw = text_width(&lbl, bs);
        let th = text_height(bs);
        let bx1 = btn.x1 - 2;
        let by0 = btn.y0 + 2;
        let bx0 = (bx1 - tw - pad_b * 2).max(btn.x0);
        let by1 = (by0 + th + pad_b * 2).min(btn.y1);
        let brect = IRect { x0: bx0, y0: by0, x1: bx1, y1: by1 };
        fill_rect_clip(pixels, stride, bw, bh, brect.x0, brect.y0, brect.x1, brect.y1, btn, COL_DANGER);
        draw_centered_text(pixels, stride, bw, bh, &lbl, brect, bs, COL_TXT, false);
    }
}

fn draw_list_icon(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    btn: IRect,
    color: u32,
) {
    let cx = (btn.x0 + btn.x1) / 2;
    let cy = (btn.y0 + btn.y1) / 2;
    let sz = btn.width().min(btn.height());
    let w_tot = (sz * 5 / 9).max(14);
    let bar_h = (sz / 12).max(3);
    let step = (sz / 5).max(bar_h + 3);
    let x0 = cx - w_tot / 2;
    let x1 = cx + w_tot / 2;
    let dot_w = bar_h;
    let gap = (bar_h).max(2);

    for i in -1..=1 {
        let y0 = cy + i * step - bar_h / 2;
        fill_rect_clip(pixels, stride, bw, bh, x0, y0, x0 + dot_w, y0 + bar_h, btn, color);
        fill_rect_clip(pixels, stride, bw, bh, x0 + dot_w + gap, y0, x1, y0 + bar_h, btn, color);
    }
}

fn draw_treemap_icon(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    btn: IRect,
    color: u32,
) {
    let cx = (btn.x0 + btn.x1) / 2;
    let cy = (btn.y0 + btn.y1) / 2;
    let sz = btn.width().min(btn.height());
    let side = (sz * 5 / 9).max(14);
    let g = (sz / 16).max(2);
    let x0 = cx - side / 2;
    let y0 = cy - side / 2;
    let x1 = x0 + side;
    let y1 = y0 + side;
    let mid_x = x0 + (side * 4) / 9;
    let mid_y = y0 + side / 2;
    let right_mid_x = mid_x + g + (x1 - (mid_x + g)) / 2;

    // Tall left block
    fill_rect_clip(pixels, stride, bw, bh, x0, y0, mid_x, y1, btn, color);
    // Top-right wide block
    fill_rect_clip(pixels, stride, bw, bh, mid_x + g, y0, x1, mid_y, btn, color);
    // Bottom-right split blocks
    fill_rect_clip(pixels, stride, bw, bh, mid_x + g, mid_y + g, right_mid_x - g / 2, y1, btn, color);
    fill_rect_clip(pixels, stride, bw, bh, right_mid_x + (g + 1) / 2, mid_y + g, x1, y1, btn, color);
}

fn draw_folder_mini_icon(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    rect: IRect,
    clip: IRect,
    color: u32,
) {
    let sz = rect.width().min(rect.height());
    let fw = (sz * 5 / 8).max(12);
    let fh = (sz * 1 / 2).max(10);
    let x0 = rect.x0 + (rect.width() - fw) / 2;
    let y0 = rect.y0 + (rect.height() - fh) / 2;
    let tab_w = (fw * 2 / 5).max(5);
    let tab_h = (fh / 5).max(3);
    // Top-left folder tab
    fill_rect_clip(pixels, stride, bw, bh, x0, y0, x0 + tab_w, y0 + tab_h, clip, color);
    // Main folder body
    fill_rect_clip(pixels, stride, bw, bh, x0, y0 + tab_h, x0 + fw, y0 + fh, clip, color);
}

fn draw_check_icon(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    rect: IRect,
    clip: IRect,
    color: u32,
) {
    let cx = (rect.x0 + rect.x1) / 2;
    let cy = (rect.y0 + rect.y1) / 2;
    let sz = rect.width().min(rect.height());
    let t = (sz / 10).max(3);
    let left_len = (sz / 6).max(4);
    let right_len = (sz * 2 / 7).max(7);
    let vx = cx - left_len / 3;
    let vy = cy + left_len / 2;

    // Short left downward stroke
    for i in 0..=left_len {
        let px = vx - i;
        let py = vy - i;
        fill_rect_clip(pixels, stride, bw, bh, px - t / 2, py - t / 2, px + (t + 1) / 2, py + (t + 1) / 2, clip, color);
    }
    // Long right upward stroke
    for i in 0..=right_len {
        let px = vx + i;
        let py = vy - i;
        fill_rect_clip(pixels, stride, bw, bh, px - t / 2, py - t / 2, px + (t + 1) / 2, py + (t + 1) / 2, clip, color);
    }
}

fn draw_progress_bar(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    rect: IRect,
    clip: IRect,
    done: usize,
    total: usize,
) {
    fill_rect_clip(pixels, stride, bw, bh, rect.x0, rect.y0, rect.x1, rect.y1, clip, COL_BTN_DIM);
    let rw = rect.width().max(1);
    if total > 1 {
        let frac = (done as f32 / total as f32).clamp(0.0, 1.0);
        let fw = ((rw as f32) * frac).round().max(4.0) as i32;
        fill_rect_clip(pixels, stride, bw, bh, rect.x0, rect.y0, (rect.x0 + fw).min(rect.x1), rect.y1, clip, COL_ACCENT);
    } else {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0) as f64;
        let phase = ((t / 650.0).sin() * 0.5 + 0.5) as f32;
        let bar_w = ((rw as f32) * 0.34).round().max(16.0) as i32;
        let bar_x = rect.x0 + (((rw - bar_w).max(0) as f32) * phase) as i32;
        fill_rect_clip(pixels, stride, bw, bh, bar_x, rect.y0, (bar_x + bar_w).min(rect.x1), rect.y1, clip, COL_ACCENT);
    }
}

fn draw_busy_overlay(
    pixels: &mut [u32],
    stride: usize,
    bw: usize,
    bh: usize,
    l: &Layout,
    clip: IRect,
    busy_op: u8,
    s_bg: i32,
    s_sm: i32,
) {
    if busy_op == OP_NONE || clip.height() <= 40 { return; }
    let done = OP_DONE.load(Ordering::Relaxed);
    let total = OP_TOTAL.load(Ordering::Relaxed);
    let title = match busy_op {
        OP_TRASH => "MOVING TO TRASH",
        OP_RESTORE => "RESTORING",
        OP_PERM_DELETE => "DELETING FOREVER",
        OP_EMPTY_TRASH => "EMPTYING TRASH",
        _ => "PROCESSING",
    };
    let sub = if total > 1 {
        format!("{} / {} ITEMS", done.min(total), total)
    } else {
        "PLEASE WAIT...".to_string()
    };

    // Progress strip right below header
    let strip_h = (5.0 * l.sc).round().max(4.0) as i32;
    let strip_rect = IRect { x0: 0, y0: l.hh + l.accent_h, x1: l.w, y1: l.hh + l.accent_h + strip_h };
    let full = IRect { x0: 0, y0: 0, x1: l.w, y1: l.h };
    draw_progress_bar(pixels, stride, bw, bh, strip_rect, full, done, total);

    // Centered progress card
    let card_w = ((l.w as f32) * 0.84) as i32;
    let card_h = ((122.0 * l.sc).round() as i32).min(clip.height() - 2 * l.pad).max(64);
    let cx0 = (l.w - card_w) / 2;
    let cy0 = clip.y0 + (clip.height() - card_h) / 2;
    let card = IRect { x0: cx0, y0: cy0, x1: cx0 + card_w, y1: cy0 + card_h };
    let border = (2.0 * l.sc).round().max(2.0) as i32;

    fill_rect_clip(pixels, stride, bw, bh, card.x0 - border, card.y0 - border, card.x1 + border, card.y1 + border, clip, COL_BTN_BORDER);
    fill_rect_clip(pixels, stride, bw, bh, card.x0, card.y0, card.x1, card.y1, clip, COL_SURFACE);
    fill_rect_clip(pixels, stride, bw, bh, card.x0, card.y0, card.x1, card.y0 + l.accent_h, clip, COL_ACCENT);

    let bar_h = (8.0 * l.sc).round().max(6.0) as i32;
    let bar_y1 = card.y1 - l.pad * 2;
    let bar_y0 = (bar_y1 - bar_h).max(card.y0 + l.accent_h);
    let bar_rect = IRect { x0: card.x0 + l.pad * 2, y0: bar_y0, x1: card.x1 - l.pad * 2, y1: bar_y1 };
    draw_progress_bar(pixels, stride, bw, bh, bar_rect, clip, done, total);

    let text_top = card.y0 + l.accent_h + l.pad;
    let text_bot = (bar_y0 - l.pad).max(text_top + 4);
    let text_mid = text_top + (text_bot - text_top) / 2;
    let top_rect = IRect { x0: card.x0 + l.pad, y0: text_top, x1: card.x1 - l.pad, y1: text_mid };
    let bot_rect = IRect { x0: card.x0 + l.pad, y0: text_mid, x1: card.x1 - l.pad, y1: text_bot };
    let ts = if text_width(title, s_bg) <= top_rect.width() { s_bg } else { s_sm };
    draw_centered_text(pixels, stride, bw, bh, title, top_rect, ts, COL_TXT, false);
    draw_centered_text(pixels, stride, bw, bh, &sub, bot_rect, s_sm, COL_ACCENT, false);
}

unsafe fn render_frame(st: &mut AppState) {
    if !st.has_window || st.window.is_null() { return; }
    let w = ANativeWindow_getWidth(st.window);
    let h = ANativeWindow_getHeight(st.window);
    if w <= 0 || h <= 0 { return; }
    if st.buf_w != w || st.buf_h != h {
        let _ = ANativeWindow_setBuffersGeometry(st.window, w, h, WINDOW_FORMAT_RGBA_8888);
        st.buf_w = w;
        st.buf_h = h;
    }

    let mut buf: ANativeWindow_Buffer = std::mem::zeroed();
    if ANativeWindow_lock(st.window, &mut buf, std::ptr::null_mut()) != 0 {
        log("render: lock GAGAL");
        return;
    }
    let (bw, bh) = (buf.width as usize, buf.height as usize);
    let stride = buf.stride as usize;
    let pixels = std::slice::from_raw_parts_mut(buf.bits as *mut u32, stride * bh);

    let busy_op = BUSY_OP.load(Ordering::Acquire);
    let in_trash = st.view_mode == ViewMode::Trash;
    let show_ib = busy_op == OP_NONE
        && ((st.view_mode == ViewMode::Treemap && st.sel.is_some() && st.sel_acked)
            || (st.view_mode == ViewMode::List && !st.list_sel.is_empty()));
    let show_tb = in_trash && !st.trash_items.is_empty();
    let l = Layout::compute(bw as i32, bh as i32, show_ib, show_tb);
    let s_sm = font_small(l.sc);
    let s_bg = font_big(l.sc);

    // 1. Background
    fill_rect(pixels, stride, bw, bh, 0, 0, l.w, l.h, COL_BG);

    // 2. Header
    fill_rect(pixels, stride, bw, bh, 0, 0, l.w, l.hh, COL_SURFACE);
    fill_rect(pixels, stride, bw, bh, 0, l.hh, l.w, l.hh + l.accent_h, COL_ACCENT);

    let can_up = in_trash
        || st.path_stack.len() > 1
        || (st.view_mode == ViewMode::List && !st.list_sel.is_empty());
    fill_rect(
        pixels, stride, bw, bh,
        l.up_btn.x0, l.up_btn.y0, l.up_btn.x1, l.up_btn.y1,
        if can_up { COL_ACCENT } else { COL_BTN_DIM },
    );
    draw_chevron_left(
        pixels, stride, bw, bh, l.up_btn,
        if can_up { COL_TXT_DARK } else { COL_TXT_DIM },
    );

    if !in_trash {
        // View mode toggle button (Treemap <-> File Browser List)
        let is_list = st.view_mode == ViewMode::List;
        fill_rect(
            pixels, stride, bw, bh,
            l.mode_btn.x0, l.mode_btn.y0, l.mode_btn.x1, l.mode_btn.y1,
            if is_list { COL_ACCENT } else { COL_BTN_DIM },
        );
        if is_list {
            draw_treemap_icon(pixels, stride, bw, bh, l.mode_btn, COL_TXT_DARK);
        } else {
            draw_list_icon(pixels, stride, bw, bh, l.mode_btn, COL_TXT);
        }

        // Trash button
        let has_trash = !st.trash_items.is_empty();
        fill_rect(
            pixels, stride, bw, bh,
            l.trash_btn.x0, l.trash_btn.y0, l.trash_btn.x1, l.trash_btn.y1,
            COL_BTN_DIM,
        );
        draw_trash_icon(
            pixels, stride, bw, bh, l.trash_btn,
            if has_trash { COL_TXT } else { COL_TXT_DIM },
            st.trash_items.len(),
            l.sc,
        );
    }

    let h_right = if in_trash { l.w - l.pad } else { l.mode_btn.x0 - l.pad };
    let h_clip = IRect {
        x0: l.up_btn.x1 + l.pad,
        y0: 0,
        x1: h_right.max(l.up_btn.x1 + l.pad),
        y1: l.hh,
    };
    let line1_y = (11.0 * l.sc).round() as i32;
    let line2_y = l.hh - (11.0 * l.sc).round() as i32 - text_height(s_bg);

    if in_trash {
        let total_trash: u64 = st.trash_items.iter().map(|i| i.size).sum();
        let sz_str = fmt_size(total_trash);
        let sz_w = text_width(&sz_str, s_sm);
        draw_text_clip(pixels, stride, bw, bh, "SAFETY NET", h_clip.x0, line1_y, s_sm, COL_TXT_DIM, false, h_clip);
        let name_avail = (h_clip.width() - sz_w - l.pad).max(0);
        let name_clip = IRect { x0: h_clip.x0, y0: h_clip.y0, x1: h_clip.x0 + name_avail, y1: h_clip.y1 };
        draw_text_clip(pixels, stride, bw, bh, "TRASH", h_clip.x0, line2_y, s_bg, COL_TXT, true, name_clip);
        let sz_x = h_clip.x1 - sz_w;
        let sz_y = line2_y + (text_height(s_bg) - text_height(s_sm)) / 2;
        draw_text_clip(pixels, stride, bw, bh, &sz_str, sz_x, sz_y, s_sm, COL_ACCENT, false, h_clip);
    } else if st.scanning {
        draw_text_clip(pixels, stride, bw, bh, "WIZTREE ANDROID", h_clip.x0, line1_y, s_sm, COL_TXT_DIM, false, h_clip);
        draw_text_clip(pixels, stride, bw, bh, "SCANNING...", h_clip.x0, line2_y, s_bg, COL_TXT, true, h_clip);
    } else if st.scanned {
        if let Some(data) = &st.data {
            let cur_idx = st.path_stack.last().copied().unwrap_or(0);
            let cur_node = data.node(cur_idx);
            let size_str = fmt_size(cur_node.size);
            let sz_w = text_width(&size_str, s_sm);

            // Line 1: dim parent breadcrumb
            let crumb = if st.path_stack.len() > 1 {
                let parents: Vec<String> = st.path_stack[..st.path_stack.len() - 1]
                    .iter()
                    .map(|&idx| data.name(data.node(idx)).to_uppercase())
                    .collect();
                parents.join(">")
            } else {
                "STORAGE".to_string()
            };
            let max_c1 = ((h_clip.width() + s_sm) / (6 * s_sm)).max(1) as usize;
            let crumb_t = trunc_front(&crumb, max_c1);
            draw_text_clip(pixels, stride, bw, bh, &crumb_t, h_clip.x0, line1_y, s_sm, COL_TXT_DIM, false, h_clip);

            // Line 2: bright current folder + right-aligned size
            let name_avail = (h_clip.width() - sz_w - l.pad).max(0);
            let max_c2 = ((name_avail + s_bg) / (6 * s_bg)).max(1) as usize;
            let cur_name = trunc_end(&data.name(cur_node).to_uppercase(), max_c2);
            let name_clip = IRect { x0: h_clip.x0, y0: h_clip.y0, x1: h_clip.x0 + name_avail, y1: h_clip.y1 };
            draw_text_clip(pixels, stride, bw, bh, &cur_name, h_clip.x0, line2_y, s_bg, COL_TXT, true, name_clip);

            let sz_x = h_clip.x1 - sz_w;
            let sz_y = line2_y + (text_height(s_bg) - text_height(s_sm)) / 2;
            draw_text_clip(pixels, stride, bw, bh, &size_str, sz_x, sz_y, s_sm, COL_ACCENT, false, h_clip);
        }
    } else if !st.storage_granted {
        draw_text_clip(pixels, stride, bw, bh, "WIZTREE ANDROID", h_clip.x0, line1_y, s_sm, COL_TXT_DIM, false, h_clip);
        draw_text_clip(pixels, stride, bw, bh, "PERMISSION REQUIRED", h_clip.x0, line2_y + 3, s_sm, COL_TXT, true, h_clip);
    } else {
        draw_text_clip(pixels, stride, bw, bh, "WIZTREE ANDROID", h_clip.x0, line1_y, s_sm, COL_TXT_DIM, false, h_clip);
        draw_text_clip(pixels, stride, bw, bh, "TAP TO SCAN", h_clip.x0, line2_y, s_bg, COL_TXT, true, h_clip);
    }

    // 2b. Safety Net (Trash) view body
    if in_trash {
        let ib_y0 = l.hh + l.accent_h;
        if l.trash_bar_h > 0 {
            let bar_bg = if st.confirm_empty_trash { COL_DANGER_BG } else { COL_SURFACE };
            fill_rect(pixels, stride, bw, bh, 0, ib_y0, l.w, ib_y0 + l.trash_bar_h, bar_bg);
            fill_rect(pixels, stride, bw, bh, 0, ib_y0 + l.trash_bar_h - 1, l.w, ib_y0 + l.trash_bar_h, COL_BTN_DIM);

            if st.confirm_empty_trash {
                let lbl_clip = IRect { x0: l.pad, y0: ib_y0, x1: (l.empty_yes_btn.x0 - l.pad).max(l.pad), y1: ib_y0 + l.trash_bar_h };
                let ly = ib_y0 + (l.trash_bar_h - text_height(s_sm)) / 2;
                draw_text_clip(pixels, stride, bw, bh, "DELETE ALL?", lbl_clip.x0, ly, s_sm, COL_TXT, false, lbl_clip);
                fill_rect(pixels, stride, bw, bh, l.empty_yes_btn.x0, l.empty_yes_btn.y0, l.empty_yes_btn.x1, l.empty_yes_btn.y1, COL_DANGER);
                draw_centered_text(pixels, stride, bw, bh, "YES", l.empty_yes_btn, s_sm, COL_TXT, false);
                fill_rect(pixels, stride, bw, bh, l.empty_no_btn.x0, l.empty_no_btn.y0, l.empty_no_btn.x1, l.empty_no_btn.y1, COL_BTN_DIM);
                draw_centered_text(pixels, stride, bw, bh, "CANCEL", l.empty_no_btn, s_sm, COL_TXT, false);
            } else {
                let info = if st.trash_items.len() == 1 {
                    "1 ITEM".to_string()
                } else {
                    format!("{} ITEMS", st.trash_items.len())
                };
                let lbl_clip = IRect { x0: l.pad, y0: ib_y0, x1: (l.empty_btn.x0 - l.pad).max(l.pad), y1: ib_y0 + l.trash_bar_h };
                let ly = ib_y0 + (l.trash_bar_h - text_height(s_sm)) / 2;
                draw_text_clip(pixels, stride, bw, bh, &info, lbl_clip.x0, ly, s_sm, COL_TXT_DIM, false, lbl_clip);
                fill_rect(pixels, stride, bw, bh, l.empty_btn.x0, l.empty_btn.y0, l.empty_btn.x1, l.empty_btn.y1, COL_DANGER);
                draw_centered_text(pixels, stride, bw, bh, "EMPTY", l.empty_btn, s_sm, COL_TXT, false);
            }
        }

        let list_clip = IRect { x0: 0, y0: l.trash_list_y, x1: l.w, y1: l.trash_list_y + l.trash_list_h };
        if st.trash_items.is_empty() {
            if l.trash_list_h > 40 {
                let card_w = ((l.w as f32) * 0.84) as i32;
                let card_h = ((104.0 * l.sc).round() as i32).min(l.trash_list_h - 2 * l.pad).max(40);
                let cx0 = (l.w - card_w) / 2;
                let cy0 = l.trash_list_y + (l.trash_list_h - card_h) / 2;
                let card = IRect { x0: cx0, y0: cy0, x1: cx0 + card_w, y1: cy0 + card_h };
                fill_rect_clip(pixels, stride, bw, bh, card.x0, card.y0, card.x1, card.y1, list_clip, COL_SURFACE);
                fill_rect_clip(pixels, stride, bw, bh, card.x0, card.y0, card.x1, card.y0 + l.accent_h, list_clip, COL_RESTORE);
                let top_rect = IRect { x0: card.x0 + l.pad, y0: card.y0 + l.accent_h + l.pad, x1: card.x1 - l.pad, y1: card.y0 + card.height() / 2 + 4 };
                let bot_rect = IRect { x0: card.x0 + l.pad, y0: card.y0 + card.height() / 2 + 4, x1: card.x1 - l.pad, y1: card.y1 - l.pad };
                draw_centered_text(pixels, stride, bw, bh, "TRASH IS EMPTY", top_rect, s_bg, COL_TXT, false);
                draw_centered_text(pixels, stride, bw, bh, "DELETED FILES APPEAR HERE", bot_rect, s_sm, COL_TXT_DIM, false);
            }
        } else {
            let strip_w = (4.0 * l.sc).round().max(3.0) as i32;
            let s_sub = (s_sm - 1).max(2);
            for (i, item) in st.trash_items.iter().enumerate() {
                let (card, restore_btn, perm_btn) = trash_card_rects(&l, i, st.trash_scroll);
                if card.y1 <= list_clip.y0 || card.y0 >= list_clip.y1 {
                    continue;
                }
                let card_clip = IRect {
                    x0: card.x0.max(list_clip.x0),
                    y0: card.y0.max(list_clip.y0),
                    x1: card.x1.min(list_clip.x1),
                    y1: card.y1.min(list_clip.y1),
                };
                fill_rect_clip(pixels, stride, bw, bh, card.x0, card.y0, card.x1, card.y1, list_clip, COL_SURFACE);
                let strip_col = if item.is_dir { COL_ACCENT } else { COL_RESTORE };
                fill_rect_clip(pixels, stride, bw, bh, card.x0, card.y0, card.x0 + strip_w, card.y1, list_clip, strip_col);

                let tx0 = card.x0 + strip_w + l.pad;
                let tx1 = (card.x1 - l.pad).max(tx0);
                let row1_y = card.y0 + l.pad;
                let sz_str = fmt_size(item.size);
                let sz_w = text_width(&sz_str, s_sm);
                let nm_avail = (tx1 - tx0 - sz_w - l.pad).max(0);
                let max_nm = ((nm_avail + s_sm) / (6 * s_sm)).max(1) as usize;
                let raw_nm = if item.is_dir { format!("{}/", item.name.to_uppercase()) } else { item.name.to_uppercase() };
                let nm = trunc_end(&raw_nm, max_nm);
                let nm_clip = IRect { x0: tx0, y0: card_clip.y0, x1: (tx0 + nm_avail).min(card_clip.x1), y1: card_clip.y1 };
                draw_text_clip(pixels, stride, bw, bh, &nm, tx0, row1_y, s_sm, COL_TXT, false, nm_clip);
                draw_text_clip(pixels, stride, bw, bh, &sz_str, tx1 - sz_w, row1_y, s_sm, COL_ACCENT, false, card_clip);

                let row2_y = row1_y + text_height(s_sm) + (5.0 * l.sc).round() as i32;
                let max_p = ((tx1 - tx0 + s_sub) / (6 * s_sub)).max(1) as usize;
                let orig_lbl = trunc_front(&item.rel_parent.to_uppercase(), max_p);
                draw_text_clip(pixels, stride, bw, bh, &orig_lbl, tx0, row2_y, s_sub, COL_TXT_DIM, false, card_clip);

                // Restore & Permanent Delete buttons (strictly clipped to list_clip)
                fill_rect_clip(pixels, stride, bw, bh, restore_btn.x0, restore_btn.y0, restore_btn.x1, restore_btn.y1, list_clip, COL_RESTORE);
                let r_clip = IRect {
                    x0: restore_btn.x0.max(list_clip.x0),
                    y0: restore_btn.y0.max(list_clip.y0),
                    x1: restore_btn.x1.min(list_clip.x1),
                    y1: restore_btn.y1.min(list_clip.y1),
                };
                if r_clip.width() > 0 && r_clip.height() > 0 {
                    let rx = restore_btn.x0 + (restore_btn.width() - text_width("RESTORE", s_sub)) / 2;
                    let ry = restore_btn.y0 + (restore_btn.height() - text_height(s_sub)) / 2;
                    draw_text_clip(pixels, stride, bw, bh, "RESTORE", rx, ry, s_sub, COL_TXT_DARK, false, r_clip);
                }

                fill_rect_clip(pixels, stride, bw, bh, perm_btn.x0, perm_btn.y0, perm_btn.x1, perm_btn.y1, list_clip, COL_DANGER);
                let p_clip = IRect {
                    x0: perm_btn.x0.max(list_clip.x0),
                    y0: perm_btn.y0.max(list_clip.y0),
                    x1: perm_btn.x1.min(list_clip.x1),
                    y1: perm_btn.y1.min(list_clip.y1),
                };
                if p_clip.width() > 0 && p_clip.height() > 0 {
                    let perm_lbl = if text_width("DELETE FOREVER", s_sub) <= perm_btn.width() - 8 {
                        "DELETE FOREVER"
                    } else {
                        "DELETE"
                    };
                    let px = perm_btn.x0 + (perm_btn.width() - text_width(perm_lbl, s_sub)) / 2;
                    let py = perm_btn.y0 + (perm_btn.height() - text_height(s_sub)) / 2;
                    draw_text_clip(pixels, stride, bw, bh, perm_lbl, px, py, s_sub, COL_TXT, false, p_clip);
                }
            }
        }

        if busy_op != OP_NONE {
            draw_busy_overlay(pixels, stride, bw, bh, &l, list_clip, busy_op, s_bg, s_sm);
        }

        let _ = ANativeWindow_unlockAndPost(st.window);
        if !FRAME_LOGGED.swap(true, Ordering::Relaxed) {
            log(&format!("frame pertama {}x{}", bw, bh));
        }
        return;
    }

    // Scanning progress strip directly below header
    if st.scanning && busy_op == OP_NONE {
        let row0 = l.hh + l.accent_h;
        let bar_h = (5.0 * l.sc).round().max(4.0) as i32;
        let strip = IRect { x0: 0, y0: row0, x1: l.w, y1: row0 + bar_h };
        let full = IRect { x0: 0, y0: 0, x1: l.w, y1: l.h };
        draw_progress_bar(pixels, stride, bw, bh, strip, full, 0, 0);
    }

    // 3. Delete / multi-select confirmation info bar
    if l.ibh > 0 {
        let ib_y0 = l.hh + l.accent_h;
        if st.view_mode == ViewMode::List && !st.list_sel.is_empty() {
            if let Some(data) = &st.data {
                fill_rect(pixels, stride, bw, bh, 0, ib_y0, l.w, ib_y0 + l.ibh, COL_DANGER_BG);

                let top_clip = IRect { x0: l.pad, y0: ib_y0, x1: l.w - l.pad, y1: l.list_del_btn.y0 };
                let total_sz: u64 = st.list_sel.iter().map(|&idx| data.node(idx).size).sum();
                let sz_str = fmt_size(total_sz);
                let sz_w = text_width(&sz_str, s_sm);
                let nm_avail = (top_clip.width() - sz_w - l.pad).max(0);
                let max_nm = ((nm_avail + s_sm) / (6 * s_sm)).max(1) as usize;
                let raw_lbl = if st.list_sel.len() == 1 {
                    let n = data.node(st.list_sel[0]);
                    if n.is_dir {
                        format!("{}/", data.name(n).to_uppercase())
                    } else {
                        data.name(n).to_uppercase()
                    }
                } else {
                    format!("{} SELECTED", st.list_sel.len())
                };
                let nm = trunc_end(&raw_lbl, max_nm);
                let ty = ib_y0 + ((l.list_del_btn.y0 - ib_y0) - text_height(s_sm)) / 2;

                let nm_clip = IRect { x0: top_clip.x0, y0: top_clip.y0, x1: top_clip.x0 + nm_avail, y1: top_clip.y1 };
                draw_text_clip(pixels, stride, bw, bh, &nm, top_clip.x0, ty, s_sm, COL_TXT, false, nm_clip);
                draw_text_clip(pixels, stride, bw, bh, &sz_str, top_clip.x1 - sz_w, ty, s_sm, COL_ACCENT, false, top_clip);

                // TO TRASH, ALL/NONE, and CANCEL buttons
                fill_rect(pixels, stride, bw, bh, l.list_del_btn.x0, l.list_del_btn.y0, l.list_del_btn.x1, l.list_del_btn.y1, COL_DANGER);
                draw_centered_text(pixels, stride, bw, bh, "TO TRASH", l.list_del_btn, s_sm, COL_TXT, false);

                let all_selected = !st.list_entries.is_empty() && st.list_sel.len() == st.list_entries.len();
                fill_rect(pixels, stride, bw, bh, l.list_all_btn.x0, l.list_all_btn.y0, l.list_all_btn.x1, l.list_all_btn.y1, COL_BTN_DIM);
                draw_centered_text(pixels, stride, bw, bh, if all_selected { "NONE" } else { "ALL" }, l.list_all_btn, s_sm, COL_TXT, false);

                fill_rect(pixels, stride, bw, bh, l.list_cancel_btn.x0, l.list_cancel_btn.y0, l.list_cancel_btn.x1, l.list_cancel_btn.y1, COL_BTN_DIM);
                draw_centered_text(pixels, stride, bw, bh, "CANCEL", l.list_cancel_btn, s_sm, COL_TXT, false);
            }
        } else if let (Some(sel_idx), Some(data)) = (st.sel, &st.data) {
            let n = data.node(sel_idx);
            fill_rect(pixels, stride, bw, bh, 0, ib_y0, l.w, ib_y0 + l.ibh, COL_DANGER_BG);

            let top_clip = IRect { x0: l.pad, y0: ib_y0, x1: l.w - l.pad, y1: l.del_btn.y0 };
            let sz_str = fmt_size(n.size);
            let sz_w = text_width(&sz_str, s_sm);
            let nm_avail = (top_clip.width() - sz_w - l.pad).max(0);
            let max_nm = ((nm_avail + s_sm) / (6 * s_sm)).max(1) as usize;
            let nm = trunc_end(&data.name(n).to_uppercase(), max_nm);
            let ty = ib_y0 + ((l.del_btn.y0 - ib_y0) - text_height(s_sm)) / 2;

            let nm_clip = IRect { x0: top_clip.x0, y0: top_clip.y0, x1: top_clip.x0 + nm_avail, y1: top_clip.y1 };
            draw_text_clip(pixels, stride, bw, bh, &nm, top_clip.x0, ty, s_sm, COL_TXT, false, nm_clip);
            draw_text_clip(pixels, stride, bw, bh, &sz_str, top_clip.x1 - sz_w, ty, s_sm, COL_ACCENT, false, top_clip);

            // TO TRASH (safe delete) & CANCEL buttons
            fill_rect(pixels, stride, bw, bh, l.del_btn.x0, l.del_btn.y0, l.del_btn.x1, l.del_btn.y1, COL_DANGER);
            draw_centered_text(pixels, stride, bw, bh, "TO TRASH", l.del_btn, s_sm, COL_TXT, false);

            fill_rect(pixels, stride, bw, bh, l.cancel_btn.x0, l.cancel_btn.y0, l.cancel_btn.x1, l.cancel_btn.y1, COL_BTN_DIM);
            draw_centered_text(pixels, stride, bw, bh, "CANCEL", l.cancel_btn, s_sm, COL_TXT, false);
        }
    }

    // 4. Main content: File Browser (List), Treemap (heatmap + zoom/pan), or status card
    let tree_clip = IRect { x0: 0, y0: l.tree_y, x1: l.w, y1: l.tree_y + l.tree_h };

    if st.view_mode == ViewMode::List && !st.list_entries.is_empty() {
        let strip_w = (6.0 * l.sc).round().max(4.0) as i32;
        let bar_h = (3.0 * l.sc).round().max(2.0) as i32;
        let badge_sz = (34.0 * l.sc).round().max(24.0) as i32;
        let s_sub = (s_sm - 1).max(2);
        let s_badge = (s_sm - 1).max(1);
        let line_gap = (5.0 * l.sc).round().max(3.0) as i32;

        if let Some(data) = &st.data {
            for (i, entry) in st.list_entries.iter().enumerate() {
                let row = list_row_rect(&l, i, st.list_scroll);
                if row.y1 <= tree_clip.y0 || row.y0 >= tree_clip.y1 {
                    continue;
                }
                let row_clip = IRect {
                    x0: row.x0.max(tree_clip.x0),
                    y0: row.y0.max(tree_clip.y0),
                    x1: row.x1.min(tree_clip.x1),
                    y1: row.y1.min(tree_clip.y1),
                };

                let n = data.node(entry.node);
                let is_sel = st.list_sel.contains(&entry.node);
                let heat_col = heatmap_color(entry.heat);
                let card_bg = if is_sel { COL_DANGER_BG } else { COL_SURFACE };
                let strip_col = if is_sel { COL_ACCENT } else { heat_col };

                // Card surface + left thermal heat strip
                fill_rect_clip(pixels, stride, bw, bh, row.x0, row.y0, row.x1, row.y1, tree_clip, card_bg);
                fill_rect_clip(pixels, stride, bw, bh, row.x0, row.y0, row.x0 + strip_w, row.y1, tree_clip, strip_col);

                // Bottom thermal proportion bar
                let bar_y0 = row.y1 - bar_h;
                let track_x0 = row.x0 + strip_w;
                let track_w = (row.x1 - track_x0).max(0);
                fill_rect_clip(pixels, stride, bw, bh, track_x0, bar_y0, row.x1, row.y1, tree_clip, COL_BTN_DIM);
                let fill_w = if entry.size > 0 {
                    ((track_w as f32) * entry.share.clamp(0.0, 1.0)).round().max(2.0) as i32
                } else {
                    0
                };
                if fill_w > 0 {
                    fill_rect_clip(
                        pixels, stride, bw, bh,
                        track_x0, bar_y0, (track_x0 + fill_w).min(row.x1), row.y1,
                        tree_clip, heat_col,
                    );
                }

                // Type badge (checkmark when selected, else mini folder icon or 3-char uppercase extension)
                let content_h = (row.height() - bar_h).max(1);
                let bx0 = row.x0 + strip_w + l.pad;
                let by0 = row.y0 + (content_h - badge_sz) / 2;
                let badge = IRect { x0: bx0, y0: by0, x1: bx0 + badge_sz, y1: by0 + badge_sz };
                let badge_bg = if is_sel { COL_ACCENT } else { heat_col };
                fill_rect_clip(pixels, stride, bw, bh, badge.x0, badge.y0, badge.x1, badge.y1, tree_clip, badge_bg);
                let b_clip = IRect {
                    x0: badge.x0.max(row_clip.x0),
                    y0: badge.y0.max(row_clip.y0),
                    x1: badge.x1.min(row_clip.x1),
                    y1: badge.y1.min(row_clip.y1),
                };
                if b_clip.width() > 0 && b_clip.height() > 0 {
                    if is_sel {
                        draw_check_icon(pixels, stride, bw, bh, badge, b_clip, COL_TXT_DARK);
                    } else if n.is_dir {
                        draw_folder_mini_icon(pixels, stride, bw, bh, badge, b_clip, COL_TXT_DARK);
                    } else {
                        let ext = file_ext_badge(data.name(n));
                        let bs = if text_width(&ext, s_badge) <= badge.width() - 4 { s_badge } else { 1 };
                        let ex = badge.x0 + (badge.width() - text_width(&ext, bs)) / 2;
                        let ey = badge.y0 + (badge.height() - text_height(bs)) / 2;
                        draw_text_clip(pixels, stride, bw, bh, &ext, ex, ey, bs, COL_TXT_DARK, false, b_clip);
                    }
                }

                // Text columns: name + right-aligned heat-colored size, metadata below
                let tx0 = badge.x1 + l.pad;
                let tx1 = (row.x1 - l.pad).max(tx0);
                let txt_h = text_height(s_sm) + line_gap + text_height(s_sub);
                let row1_y = row.y0 + (content_h - txt_h) / 2;
                let row2_y = row1_y + text_height(s_sm) + line_gap;

                let sz_str = fmt_size(entry.size);
                let sz_w = text_width(&sz_str, s_sm);
                let nm_avail = (tx1 - tx0 - sz_w - l.pad).max(0);
                let max_nm = ((nm_avail + s_sm) / (6 * s_sm)).max(1) as usize;
                let raw_nm = if n.is_dir {
                    format!("{}/", data.name(n).to_uppercase())
                } else {
                    data.name(n).to_uppercase()
                };
                let nm = trunc_end(&raw_nm, max_nm);
                let nm_clip = IRect {
                    x0: tx0.max(row_clip.x0),
                    y0: row_clip.y0,
                    x1: (tx0 + nm_avail).min(row_clip.x1),
                    y1: row_clip.y1,
                };
                draw_text_clip(pixels, stride, bw, bh, &nm, tx0, row1_y, s_sm, COL_TXT, false, nm_clip);
                draw_text_clip(pixels, stride, bw, bh, &sz_str, tx1 - sz_w, row1_y, s_sm, heat_col, false, row_clip);

                let meta = if n.is_dir {
                    if entry.child_count == 1 {
                        format!("1 ITEM - {}", fmt_share(entry.share))
                    } else {
                        format!("{} ITEMS - {}", entry.child_count, fmt_share(entry.share))
                    }
                } else {
                    format!("FILE - {}", fmt_share(entry.share))
                };
                let max_m = ((tx1 - tx0 + s_sub) / (6 * s_sub)).max(1) as usize;
                let meta_t = trunc_end(&meta, max_m);
                draw_text_clip(pixels, stride, bw, bh, &meta_t, tx0, row2_y, s_sub, COL_TXT_DIM, false, row_clip);
            }
        }
    } else if st.view_mode == ViewMode::Treemap && !st.tiles.is_empty() {
        let g = (1.0 * l.sc).round().max(1.0) as i32;
        let tp = (5.0 * l.sc).round().max(4.0) as i32;
        let line_gap = (3.0 * l.sc).round().max(2.0) as i32;
        let folder_bar = (3.0 * l.sc).round().max(2.0) as i32;
        let zoom = st.zoom;
        let pan_x = st.pan_x;
        let pan_y = st.pan_y;

        if let Some(data) = &st.data {
            for t in &st.tiles {
                let r = t.rect;
                let x0 = (r.x * zoom - pan_x).round() as i32;
                let y0 = l.tree_y + (r.y * zoom - pan_y).round() as i32;
                let x1 = ((r.x + r.w) * zoom - pan_x).round() as i32;
                let y1 = l.tree_y + ((r.y + r.h) * zoom - pan_y).round() as i32;

                // Viewport culling before drawing
                if x1 <= tree_clip.x0 || x0 >= tree_clip.x1 || y1 <= tree_clip.y0 || y0 >= tree_clip.y1 {
                    continue;
                }

                let ix0 = (x0 + g).max(tree_clip.x0);
                let iy0 = (y0 + g).max(tree_clip.y0);
                let ix1 = (x1 - g).min(tree_clip.x1);
                let iy1 = (y1 - g).min(tree_clip.y1);
                if ix1 - ix0 < 2 || iy1 - iy0 < 2 { continue; }

                let n = data.node(t.node);
                let base_color = heatmap_color(t.heat);
                let color = if Some(t.node) == st.sel { COL_SEL } else { base_color };
                fill_rect_clip(pixels, stride, bw, bh, ix0, iy0, ix1, iy1, tree_clip, color);

                // Subtle top highlight strip on folder tiles so folders are easy to spot on heatmap
                if n.is_dir && iy1 - iy0 > folder_bar + 4 {
                    let top_col = lerp_color(color, 0xFFFFFFFF, 0.30);
                    fill_rect_clip(pixels, stride, bw, bh, ix0, iy0, ix1, iy0 + folder_bar, tree_clip, top_col);
                }

                // Strictly clipped label inside visible tile bounds
                let top_off = if n.is_dir { folder_bar + tp / 2 } else { tp };
                let tclip = IRect { x0: ix0 + tp, y0: iy0 + top_off, x1: ix1 - tp, y1: iy1 - tp };
                let aw = tclip.width();
                let ah = tclip.height();
                if aw < 3 * 6 * s_sm || ah < text_height(s_sm) { continue; }

                let use_big = aw >= 6 * 6 * s_bg && ah >= text_height(s_bg) + line_gap + text_height(s_sm);
                let fs = if use_big { s_bg } else { s_sm };
                let maxch = ((aw + fs) / (6 * fs)).max(1) as usize;
                let raw_name = if n.is_dir {
                    format!("{}/", data.name(n).to_uppercase())
                } else {
                    data.name(n).to_uppercase()
                };
                let nm = trunc_end(&raw_name, maxch);
                draw_text_clip(pixels, stride, bw, bh, &nm, tclip.x0, tclip.y0, fs, COL_TXT_DARK, false, tclip);

                let sy = tclip.y0 + text_height(fs) + line_gap;
                if sy + text_height(s_sm) <= tclip.y1 {
                    let szt = fmt_size(n.size);
                    if text_width(&szt, s_sm) <= aw {
                        draw_text_clip(pixels, stride, bw, bh, &szt, tclip.x0, sy, s_sm, COL_TILE_SUB, false, tclip);
                    }
                }
            }
        }

        // Floating Google Maps-style zoom controls (+, -, and zoom reset when zoomed)
        let bw_px = (1.5 * l.sc).round().max(2.0) as i32;
        if st.zoom > 1.01 {
            draw_floating_btn(pixels, stride, bw, bh, l.zoom_reset_btn, tree_clip, COL_ACCENT, bw_px);
            let zlbl = if st.zoom >= 10.0 {
                format!("{:.0}X", st.zoom)
            } else {
                format!("{:.1}X", st.zoom)
            };
            let zs = (s_sm - 1).max(2);
            draw_centered_text(pixels, stride, bw, bh, &zlbl, l.zoom_reset_btn, zs, COL_ACCENT, false);
        }

        draw_floating_btn(pixels, stride, bw, bh, l.zoom_in_btn, tree_clip, COL_BTN_BORDER, bw_px);
        draw_plus_minus(
            pixels, stride, bw, bh, l.zoom_in_btn, tree_clip, true,
            if st.zoom < ZOOM_MAX - 0.05 { COL_TXT } else { COL_TXT_DIM },
        );

        draw_floating_btn(pixels, stride, bw, bh, l.zoom_out_btn, tree_clip, COL_BTN_BORDER, bw_px);
        draw_plus_minus(
            pixels, stride, bw, bh, l.zoom_out_btn, tree_clip, false,
            if st.zoom > ZOOM_MIN + 0.01 { COL_TXT } else { COL_TXT_DIM },
        );
    } else if l.tree_h > 40 && busy_op == OP_NONE {
        let card_w = ((l.w as f32) * 0.84) as i32;
        let card_h = ((118.0 * l.sc).round() as i32).min(l.tree_h - 2 * l.pad).max(48);
        let cx0 = (l.w - card_w) / 2;
        let cy0 = l.tree_y + (l.tree_h - card_h) / 2;
        let card = IRect { x0: cx0, y0: cy0, x1: cx0 + card_w, y1: cy0 + card_h };

        fill_rect_clip(pixels, stride, bw, bh, card.x0, card.y0, card.x1, card.y1, tree_clip, COL_SURFACE);
        fill_rect_clip(pixels, stride, bw, bh, card.x0, card.y0, card.x1, card.y0 + l.accent_h, tree_clip, COL_ACCENT);

        let scan_sub;
        let (title, sub) = if st.scanning {
            let cnt = SCAN_COUNT.load(Ordering::Relaxed);
            scan_sub = if cnt > 0 {
                format!("{} ITEMS SCANNED", cnt)
            } else {
                "PLEASE WAIT...".to_string()
            };
            ("SCANNING STORAGE", scan_sub.as_str())
        } else if !st.storage_granted {
            ("PERMISSION REQUIRED", "ENABLE ALL FILES ACCESS")
        } else if st.scanned {
            ("EMPTY FOLDER", "NO FILES HERE")
        } else {
            ("READY TO SCAN", "TAP SCREEN TO START")
        };

        let bar_space = if st.scanning { (16.0 * l.sc).round() as i32 } else { 0 };
        let text_bot = (card.y1 - l.pad - bar_space).max(card.y0 + l.accent_h + 10);
        let text_mid = card.y0 + l.accent_h + l.pad + (text_bot - (card.y0 + l.accent_h + l.pad)) / 2;
        let ts = if text_width(title, s_bg) <= card.width() - 2 * l.pad { s_bg } else { s_sm };
        let top_rect = IRect { x0: card.x0 + l.pad, y0: card.y0 + l.accent_h + l.pad, x1: card.x1 - l.pad, y1: text_mid };
        let bot_rect = IRect { x0: card.x0 + l.pad, y0: text_mid, x1: card.x1 - l.pad, y1: text_bot };
        draw_centered_text(pixels, stride, bw, bh, title, top_rect, ts, COL_TXT, false);
        draw_centered_text(pixels, stride, bw, bh, sub, bot_rect, s_sm, if st.scanning { COL_ACCENT } else { COL_TXT_DIM }, false);

        if st.scanning {
            let bar_h = (6.0 * l.sc).round().max(5.0) as i32;
            let bar_y1 = card.y1 - l.pad * 2;
            let bar_y0 = (bar_y1 - bar_h).max(text_bot);
            let bar_rect = IRect { x0: card.x0 + l.pad * 2, y0: bar_y0, x1: card.x1 - l.pad * 2, y1: bar_y1 };
            draw_progress_bar(pixels, stride, bw, bh, bar_rect, tree_clip, 0, 0);
        }
    }

    if busy_op != OP_NONE {
        draw_busy_overlay(pixels, stride, bw, bh, &l, tree_clip, busy_op, s_bg, s_sm);
    }

    let _ = ANativeWindow_unlockAndPost(st.window);
    if !FRAME_LOGGED.swap(true, Ordering::Relaxed) {
        log(&format!("frame pertama {}x{}", bw, bh));
    }
}

static FRAME_LOGGED: AtomicBool = AtomicBool::new(false);
static NOWIN_LOGGED: AtomicBool = AtomicBool::new(false);

// ============================================================
// MAIN LOOPS
// ============================================================

fn render_loop() {
    let t0 = Instant::now();
    let mut last_frame = Instant::now();
    loop {
        let frame_start = Instant::now();
        let dt = frame_start.saturating_duration_since(last_frame).as_secs_f32().clamp(0.001, 0.05);
        last_frame = frame_start;

        let step = with_state(|st| {
            if st.quit {
                return None;
            }
            if !NOWIN_LOGGED.load(Ordering::Relaxed) && !st.has_window && t0.elapsed().as_secs() >= 12 {
                NOWIN_LOGGED.store(true, Ordering::Relaxed);
                log(&format!(
                    "WATCHDOG: 12s tanpa window (scanned={} granted={})",
                    st.scanned, st.storage_granted
                ));
            }

            // Advance smooth scroll fling inertia when finger is lifted
            if st.touch.is_none() {
                let decay = (-5.5 * dt).exp();
                if st.view_mode == ViewMode::List && st.list_vel.abs() > 1.0 {
                    let prev = st.list_scroll;
                    st.list_scroll += st.list_vel * dt;
                    let l = unsafe { current_layout(st) };
                    clamp_list_scroll(st, &l);
                    st.list_vel *= decay;
                    if (st.list_scroll - prev).abs() < 0.05 || st.list_vel.abs() < 20.0 {
                        st.list_vel = 0.0;
                    }
                    st.redraw = true;
                } else if st.view_mode == ViewMode::Trash && st.trash_vel.abs() > 1.0 {
                    let prev = st.trash_scroll;
                    st.trash_scroll += st.trash_vel * dt;
                    let l = unsafe { current_layout(st) };
                    clamp_trash_scroll(st, &l);
                    st.trash_vel *= decay;
                    if (st.trash_scroll - prev).abs() < 0.05 || st.trash_vel.abs() < 20.0 {
                        st.trash_vel = 0.0;
                    }
                    st.redraw = true;
                }
            }

            let busy = BUSY_OP.load(Ordering::Acquire) != OP_NONE;
            if (st.redraw || st.scanning || busy) && st.has_window && !st.window.is_null() {
                unsafe { render_frame(st); }
                st.redraw = false;
                Some(true)
            } else {
                Some(false)
            }
        });

        match step {
            None | Some(None) => {
                std::thread::sleep(Duration::from_millis(80));
            }
            Some(Some(true)) => {
                let elapsed = frame_start.elapsed();
                let target = Duration::from_millis(16);
                if elapsed < target {
                    std::thread::sleep(target - elapsed);
                }
            }
            Some(Some(false)) => {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

fn input_thread() {
    unsafe { input_loop(); }
}

// ============================================================
// ENTRY
// ============================================================

static INIT_DONE: AtomicBool = AtomicBool::new(false);

#[no_mangle]
pub extern "C" fn ANativeActivity_onCreate(
    activity: *mut ANativeActivity,
    _saved: *mut c_void,
    _len: usize,
) {
    unsafe {
        let boxed = Box::new(AppState {
            window: std::ptr::null_mut(),
            has_window: false,
            scanning: false,
            scanned: false,
            root_size: 0,
            env: std::ptr::null_mut(),
            activity: std::ptr::null_mut(),
            storage_granted: false,
            data: None,
            path_stack: Vec::new(),
            tiles: Vec::new(),
            list_entries: Vec::new(),
            list_scroll: 0.0,
            list_vel: 0.0,
            list_sel: Vec::new(),
            sel: None,
            sel_acked: false,
            redraw: true,
            buf_w: 0,
            buf_h: 0,
            view_mode: ViewMode::Treemap,
            prev_mode: ViewMode::Treemap,
            trash_items: Vec::new(),
            trash_scroll: 0.0,
            trash_vel: 0.0,
            confirm_empty_trash: false,
            trash_dirty_scan: false,
            zoom: ZOOM_MIN,
            pan_x: 0.0,
            pan_y: 0.0,
            touch: None,
            last_touch: None,
            last_move_t: None,
            moved: false,
            swipe_back: false,
            pinching: false,
            pinch_dist: 1.0,
            pinch_mid: (0.0, 0.0),
            quit: false,
        });
        let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let old = STATE.swap(Box::into_raw(boxed), Ordering::AcqRel);
        if !old.is_null() {
            drop(Box::from_raw(old));
        }

        install_callbacks(activity);

        let st = &mut *STATE.load(Ordering::Acquire);
        st.env = (*activity).env;
        let gref: Fn_NewGlobalRef = jcast(jni_ptr((*activity).env, IDX_NEW_GLOBAL_REF));
        st.activity = gref((*activity).env, (*activity).clazz);

        log("onCreate: cek permission");
        if check_storage_manager((*activity).env) {
            st.storage_granted = true;
            log("permission OK -> start_scan");
            start_scan(st);
        } else {
            log("permission BELUM -> request dialog");
            request_all_files_access((*activity).env, (*activity).clazz);
        }
    }
    log("onCreate selesai, threads di-spawn");

    if !INIT_DONE.swap(true, Ordering::SeqCst) {
        let _ = std::thread::Builder::new().name("render".into()).spawn(render_loop);
        let _ = std::thread::Builder::new().name("input".into()).spawn(input_thread);
    }
}
