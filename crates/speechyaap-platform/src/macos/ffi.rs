//! Minimal hand-written bindings for CoreFoundation, ApplicationServices
//! (AX), CoreGraphics event taps and IOKit HID used by the macOS backend.
#![allow(non_upper_case_globals, non_camel_case_types, dead_code)]

use std::ffi::{c_char, c_void, CStr};

pub type CFTypeRef = *const c_void;
pub type CFStringRef = *const c_void;
pub type CFArrayRef = *const c_void;
pub type CFDictionaryRef = *const c_void;
pub type CFIndex = isize;
pub type CFTypeID = usize;
pub type CFRunLoopRef = *mut c_void;
pub type CFRunLoopSourceRef = *mut c_void;
pub type CFMachPortRef = *mut c_void;
pub type AXUIElementRef = *const c_void;
pub type AXObserverRef = *mut c_void;
pub type AXValueRef = *const c_void;
pub type AXError = i32;
pub type pid_t = i32;
pub type CGEventRef = *mut c_void;
pub type CGEventTapProxy = *mut c_void;
pub type Boolean = u8;

pub const kAXErrorSuccess: AXError = 0;
pub const kAXErrorNotificationAlreadyRegistered: AXError = -25209;
pub const kCFStringEncodingUTF8: u32 = 0x0800_0100;
pub const kCFNumberSInt64Type: i32 = 4;
pub const kCFNumberFloat64Type: i32 = 6;

// AXValue types
pub const kAXValueCGPointType: u32 = 1;
pub const kAXValueCGSizeType: u32 = 2;
pub const kAXValueCFRangeType: u32 = 4;
pub const kAXValueAXErrorType: u32 = 5;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGSize {
    pub width: f64,
    pub height: f64,
}
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CFRange {
    pub location: CFIndex,
    pub length: CFIndex,
}

#[repr(C)]
pub struct CFArrayCallBacks {
    _private: [u8; 0],
}
#[repr(C)]
pub struct CFDictionaryKeyCallBacks {
    _private: [u8; 0],
}
#[repr(C)]
pub struct CFDictionaryValueCallBacks {
    _private: [u8; 0],
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    pub fn CFNotificationCenterGetDistributedCenter() -> *const c_void;
    pub fn CFNotificationCenterPostNotification(center: *const c_void, name: CFStringRef, object: *const c_void, user_info: CFDictionaryRef, deliver_immediately: u8);
    pub static kCFTypeArrayCallBacks: CFArrayCallBacks;
    pub static kCFTypeDictionaryKeyCallBacks: CFDictionaryKeyCallBacks;
    pub static kCFTypeDictionaryValueCallBacks: CFDictionaryValueCallBacks;
    pub static kCFBooleanTrue: CFTypeRef;
    pub static kCFBooleanFalse: CFTypeRef;
    pub static kCFRunLoopDefaultMode: CFStringRef;
    pub static kCFRunLoopCommonModes: CFStringRef;

    pub fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    pub fn CFRelease(cf: CFTypeRef);
    pub fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
    pub fn CFHash(cf: CFTypeRef) -> usize;
    pub fn CFEqual(a: CFTypeRef, b: CFTypeRef) -> Boolean;
    pub fn CFStringGetTypeID() -> CFTypeID;
    pub fn CFNumberGetTypeID() -> CFTypeID;
    pub fn CFBooleanGetTypeID() -> CFTypeID;
    pub fn CFArrayGetTypeID() -> CFTypeID;
    pub fn CFURLGetTypeID() -> CFTypeID;
    pub fn CFStringCreateWithBytes(alloc: CFTypeRef, bytes: *const u8, len: CFIndex, enc: u32, ext: Boolean) -> CFStringRef;
    pub fn CFStringGetLength(s: CFStringRef) -> CFIndex;
    pub fn CFStringGetCString(s: CFStringRef, buf: *mut c_char, size: CFIndex, enc: u32) -> Boolean;
    pub fn CFStringGetCStringPtr(s: CFStringRef, enc: u32) -> *const c_char;
    pub fn CFStringGetMaximumSizeForEncoding(len: CFIndex, enc: u32) -> CFIndex;
    pub fn CFArrayGetCount(a: CFArrayRef) -> CFIndex;
    pub fn CFArrayGetValueAtIndex(a: CFArrayRef, i: CFIndex) -> CFTypeRef;
    pub fn CFArrayCreate(alloc: CFTypeRef, values: *const CFTypeRef, n: CFIndex, cb: *const CFArrayCallBacks) -> CFArrayRef;
    pub fn CFNumberGetValue(n: CFTypeRef, ty: i32, out: *mut c_void) -> Boolean;
    pub fn CFBooleanGetValue(b: CFTypeRef) -> Boolean;
    pub fn CFDictionaryCreate(
        alloc: CFTypeRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        n: CFIndex,
        kcb: *const CFDictionaryKeyCallBacks,
        vcb: *const CFDictionaryValueCallBacks,
    ) -> CFDictionaryRef;
    pub fn CFDictionaryGetValue(d: CFDictionaryRef, key: CFTypeRef) -> CFTypeRef;
    pub fn CFURLGetString(url: CFTypeRef) -> CFStringRef;
    pub fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    pub fn CFRunLoopAddSource(rl: CFRunLoopRef, src: CFRunLoopSourceRef, mode: CFStringRef);
    pub fn CFRunLoopRemoveSource(rl: CFRunLoopRef, src: CFRunLoopSourceRef, mode: CFStringRef);
    pub fn CFRunLoopRunInMode(mode: CFStringRef, seconds: f64, return_after_source: Boolean) -> i32;
    pub fn CFRunLoopRun();
    pub fn CFMachPortCreateRunLoopSource(alloc: CFTypeRef, port: CFMachPortRef, order: CFIndex) -> CFRunLoopSourceRef;
}

pub type AXObserverCallbackWithInfo =
    extern "C" fn(observer: AXObserverRef, element: AXUIElementRef, notification: CFStringRef, info: CFDictionaryRef, refcon: *mut c_void);

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    pub static kAXTrustedCheckOptionPrompt: CFStringRef;
    pub fn AXIsProcessTrusted() -> Boolean;
    pub fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> Boolean;
    pub fn AXUIElementGetTypeID() -> CFTypeID;
    pub fn AXValueGetTypeID() -> CFTypeID;
    pub fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    pub fn AXUIElementCreateApplication(pid: pid_t) -> AXUIElementRef;
    pub fn AXUIElementGetAttributeValueCount(el: AXUIElementRef, attr: CFStringRef, count: *mut CFIndex) -> AXError;
    pub fn AXUIElementCopyAttributeValue(el: AXUIElementRef, attr: CFStringRef, value: *mut CFTypeRef) -> AXError;
    pub fn AXUIElementCopyMultipleAttributeValues(el: AXUIElementRef, attrs: CFArrayRef, options: u32, values: *mut CFArrayRef) -> AXError;
    pub fn AXUIElementCopyParameterizedAttributeValue(el: AXUIElementRef, attr: CFStringRef, param: CFTypeRef, value: *mut CFTypeRef) -> AXError;
    pub fn AXUIElementIsAttributeSettable(el: AXUIElementRef, attr: CFStringRef, settable: *mut Boolean) -> AXError;
    pub fn AXUIElementSetAttributeValue(el: AXUIElementRef, attr: CFStringRef, value: CFTypeRef) -> AXError;
    pub fn AXUIElementPerformAction(el: AXUIElementRef, action: CFStringRef) -> AXError;
    pub fn AXUIElementCopyActionNames(el: AXUIElementRef, names: *mut CFArrayRef) -> AXError;
    pub fn AXUIElementGetPid(el: AXUIElementRef, pid: *mut pid_t) -> AXError;
    pub fn AXUIElementCopyElementAtPosition(app: AXUIElementRef, x: f32, y: f32, el: *mut AXUIElementRef) -> AXError;
    pub fn AXUIElementSetMessagingTimeout(el: AXUIElementRef, seconds: f32) -> AXError;
    pub fn AXValueGetType(v: AXValueRef) -> u32;
    pub fn AXValueGetValue(v: AXValueRef, ty: u32, out: *mut c_void) -> Boolean;
    pub fn AXValueCreate(ty: u32, value: *const c_void) -> AXValueRef;
    pub fn AXObserverCreateWithInfoCallback(pid: pid_t, cb: AXObserverCallbackWithInfo, out: *mut AXObserverRef) -> AXError;
    pub fn AXObserverAddNotification(obs: AXObserverRef, el: AXUIElementRef, notification: CFStringRef, refcon: *mut c_void) -> AXError;
    pub fn AXObserverGetRunLoopSource(obs: AXObserverRef) -> CFRunLoopSourceRef;
}

pub type CGEventTapCallBack = extern "C" fn(proxy: CGEventTapProxy, ty: u32, event: CGEventRef, user: *mut c_void) -> CGEventRef;

pub const kCGSessionEventTap: u32 = 1;
pub const kCGHIDEventTap: u32 = 0;
pub const kCGHeadInsertEventTap: u32 = 0;
pub const kCGEventTapOptionDefault: u32 = 0;
pub const kCGEventKeyDown: u32 = 10;
pub const kCGEventKeyUp: u32 = 11;
pub const kCGEventFlagsChanged: u32 = 12;
pub const kCGEventLeftMouseDown: u32 = 1;
pub const kCGEventLeftMouseUp: u32 = 2;
pub const kCGEventRightMouseDown: u32 = 3;
pub const kCGEventRightMouseUp: u32 = 4;
pub const kCGEventMouseMoved: u32 = 5;
pub const kCGEventLeftMouseDragged: u32 = 6;
pub const kCGEventTapDisabledByTimeout: u32 = 0xFFFF_FFFE;
pub const kCGEventTapDisabledByUserInput: u32 = 0xFFFF_FFFF;
pub const kCGKeyboardEventAutorepeat: u32 = 8;
pub const kCGKeyboardEventKeycode: u32 = 9;
pub const kCGEventSourceUserData: u32 = 42;
pub const kCGEventFlagMaskAlphaShift: u64 = 0x0001_0000;
pub const kCGEventFlagMaskShift: u64 = 0x0002_0000;
pub const kCGEventFlagMaskControl: u64 = 0x0004_0000;
pub const kCGEventFlagMaskAlternate: u64 = 0x0008_0000;
pub const kCGEventFlagMaskCommand: u64 = 0x0010_0000;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    pub fn CGEventTapCreate(tap: u32, place: u32, options: u32, mask: u64, cb: CGEventTapCallBack, user: *mut c_void) -> CFMachPortRef;
    pub fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    pub fn CGEventGetIntegerValueField(e: CGEventRef, field: u32) -> i64;
    pub fn CGEventSetIntegerValueField(e: CGEventRef, field: u32, v: i64);
    pub fn CGEventGetFlags(e: CGEventRef) -> u64;
    pub fn CGEventSetFlags(e: CGEventRef, flags: u64);
    pub fn CGEventKeyboardGetUnicodeString(e: CGEventRef, max: usize, actual: *mut usize, buf: *mut u16);
    pub fn CGEventKeyboardSetUnicodeString(e: CGEventRef, len: usize, buf: *const u16);
    pub fn CGEventCreateKeyboardEvent(src: CFTypeRef, key: u16, down: bool) -> CGEventRef;
    pub fn CGEventCreateMouseEvent(src: CFTypeRef, ty: u32, pos: CGPoint, button: u32) -> CGEventRef;
    pub fn CGEventCreate(src: CFTypeRef) -> CGEventRef;
    pub fn CGEventCreateScrollWheelEvent(src: CFTypeRef, units: u32, wheel_count: u32, wheel1: i32, ...) -> CGEventRef;
    pub fn CGEventGetLocation(e: CGEventRef) -> CGPoint;
    pub fn CGEventPost(tap: u32, e: CGEventRef);
    pub fn CGMainDisplayID() -> u32;
    pub fn CGDisplayBounds(display: u32) -> CGRect;
    pub fn CGSetDisplayTransferByFormula(
        display: u32,
        rmin: f32,
        rmax: f32,
        rgamma: f32,
        gmin: f32,
        gmax: f32,
        ggamma: f32,
        bmin: f32,
        bmax: f32,
        bgamma: f32,
    ) -> i32;
    pub fn CGDisplayRestoreColorSyncSettings();
    pub fn CGPreflightScreenCaptureAccess() -> bool;
    pub fn CGRequestScreenCaptureAccess() -> bool;
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    pub fn IOServiceMatching(name: *const c_char) -> CFDictionaryRef;
    pub fn IOServiceGetMatchingService(main_port: u32, matching: CFDictionaryRef) -> u32;
    pub fn IOServiceOpen(service: u32, task: u32, ty: u32, connect: *mut u32) -> i32;
    pub fn IOServiceClose(connect: u32) -> i32;
    pub fn IOObjectRelease(obj: u32) -> i32;
    pub fn IOHIDGetModifierLockState(connect: u32, selector: i32, state: *mut bool) -> i32;
    pub fn IOHIDSetModifierLockState(connect: u32, selector: i32, state: bool) -> i32;
}

extern "C" {
    pub static mach_task_self_: u32;
}

/// Owned CF reference, released on drop.
pub struct CF(pub(super) CFTypeRef);

unsafe impl Send for CF {}
unsafe impl Sync for CF {}

impl CF {
    /// Takes ownership of a +1 reference (Create/Copy rule).
    ///
    /// # Safety
    /// A non-null pointer must be a valid CF object with a reference the caller owns.
    pub unsafe fn owned(r: CFTypeRef) -> Option<CF> {
        if r.is_null() { None } else { Some(CF(r)) }
    }
    /// Retains a +0 reference (Get rule).
    ///
    /// # Safety
    /// A non-null pointer must remain a valid CF object until it is retained.
    pub unsafe fn retained(r: CFTypeRef) -> Option<CF> {
        if r.is_null() {
            None
        } else {
            unsafe { CFRetain(r) };
            Some(CF(r))
        }
    }
    pub fn type_id(&self) -> CFTypeID {
        unsafe { CFGetTypeID(self.0) }
    }
    pub fn as_string(&self) -> Option<String> {
        unsafe { (self.type_id() == CFStringGetTypeID()).then(|| cfstring_to_string(self.0)) }
    }
    pub fn as_bool(&self) -> Option<bool> {
        unsafe {
            if self.type_id() == CFBooleanGetTypeID() {
                Some(CFBooleanGetValue(self.0) != 0)
            } else if self.type_id() == CFNumberGetTypeID() {
                self.as_i64().map(|v| v != 0)
            } else {
                None
            }
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        unsafe {
            if self.type_id() != CFNumberGetTypeID() {
                return None;
            }
            let mut v: i64 = 0;
            (CFNumberGetValue(self.0, kCFNumberSInt64Type, &mut v as *mut i64 as *mut c_void) != 0).then_some(v)
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        unsafe {
            if self.type_id() != CFNumberGetTypeID() {
                return None;
            }
            let mut v: f64 = 0.0;
            (CFNumberGetValue(self.0, kCFNumberFloat64Type, &mut v as *mut f64 as *mut c_void) != 0).then_some(v)
        }
    }
    pub fn is_array(&self) -> bool {
        unsafe { self.type_id() == CFArrayGetTypeID() }
    }
    pub fn is_element(&self) -> bool {
        unsafe { self.type_id() == AXUIElementGetTypeID() }
    }
    pub fn is_ax_value(&self) -> bool {
        unsafe { self.type_id() == AXValueGetTypeID() }
    }
    /// Is this an AXValue wrapping an AXError (a missing attribute in a bulk fetch)?
    pub fn is_ax_error(&self) -> bool {
        self.is_ax_value() && unsafe { AXValueGetType(self.0) } == kAXValueAXErrorType
    }
    pub fn array(&self) -> Vec<CF> {
        if !self.is_array() {
            return vec![];
        }
        unsafe {
            let n = CFArrayGetCount(self.0);
            (0..n).filter_map(|i| CF::retained(CFArrayGetValueAtIndex(self.0, i))).collect()
        }
    }
    pub fn point(&self) -> Option<CGPoint> {
        self.ax_value(kAXValueCGPointType)
    }
    pub fn size(&self) -> Option<CGSize> {
        self.ax_value(kAXValueCGSizeType)
    }
    pub fn range(&self) -> Option<CFRange> {
        self.ax_value(kAXValueCFRangeType)
    }
    fn ax_value<T: Default>(&self, ty: u32) -> Option<T> {
        if !self.is_ax_value() {
            return None;
        }
        let mut v = T::default();
        unsafe { (AXValueGetValue(self.0, ty, &mut v as *mut T as *mut c_void) != 0).then_some(v) }
    }
    /// Best-effort conversion of any attribute value to display text.
    pub fn to_text(&self) -> String {
        if let Some(s) = self.as_string() {
            return s;
        }
        unsafe {
            if self.type_id() == CFURLGetTypeID() {
                let s = CFURLGetString(self.0);
                return if s.is_null() { String::new() } else { cfstring_to_string(s) };
            }
        }
        if let Some(f) = self.as_f64() {
            return if f.fract() == 0.0 { format!("{}", f as i64) } else { format!("{f:.2}").trim_end_matches('0').to_string() };
        }
        String::new()
    }
}

impl Clone for CF {
    fn clone(&self) -> Self {
        unsafe { CFRetain(self.0) };
        CF(self.0)
    }
}

impl Drop for CF {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

impl std::fmt::Debug for CF {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CF({:p})", self.0)
    }
}

pub fn cfstr(s: &str) -> CF {
    unsafe { CF(CFStringCreateWithBytes(std::ptr::null(), s.as_ptr(), s.len() as CFIndex, kCFStringEncodingUTF8, 0)) }
}

/// # Safety
/// `s` must be a valid, non-null CFString for the duration of the call.
pub unsafe fn cfstring_to_string(s: CFStringRef) -> String {
    let p = CFStringGetCStringPtr(s, kCFStringEncodingUTF8);
    if !p.is_null() {
        return CStr::from_ptr(p).to_string_lossy().into_owned();
    }
    let len = CFStringGetLength(s);
    let cap = CFStringGetMaximumSizeForEncoding(len, kCFStringEncodingUTF8) + 1;
    let mut buf = vec![0u8; cap as usize];
    if CFStringGetCString(s, buf.as_mut_ptr() as *mut c_char, cap, kCFStringEncodingUTF8) != 0 {
        CStr::from_ptr(buf.as_ptr() as *const c_char).to_string_lossy().into_owned()
    } else {
        String::new()
    }
}

pub fn cfarray(items: &[&CF]) -> CF {
    let ptrs: Vec<CFTypeRef> = items.iter().map(|c| c.0).collect();
    unsafe { CF(CFArrayCreate(std::ptr::null(), ptrs.as_ptr(), ptrs.len() as CFIndex, &kCFTypeArrayCallBacks)) }
}

pub fn cfdict(pairs: &[(&CF, CFTypeRef)]) -> CF {
    let keys: Vec<CFTypeRef> = pairs.iter().map(|(k, _)| k.0).collect();
    let vals: Vec<CFTypeRef> = pairs.iter().map(|(_, v)| *v).collect();
    unsafe {
        CF(CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            vals.as_ptr(),
            keys.len() as CFIndex,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_native_objects_have_no_reference_to_release() {
        unsafe {
            assert!(CF::owned(std::ptr::null()).is_none());
            assert!(CF::retained(std::ptr::null()).is_none());
        }
    }
}
