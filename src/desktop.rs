use crate::{
    guide::{Control, Kind, Step, safe_id, safe_label, safe_window},
    target::{Mouse, Point, Rect, Target},
};
use std::ptr::null_mut;
use windows::{
    Win32::{
        Foundation::{HWND as ComHwnd, POINT as ComPoint},
        System::{Com::*, Variant::VARIANT},
        UI::Accessibility::*,
    },
    core::Interface,
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::*,
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

pub fn physical_pixels() {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn root_at(point: Point) -> isize {
    unsafe {
        let hit = WindowFromPoint(POINT {
            x: point.x,
            y: point.y,
        });
        GetAncestor(hit, GA_ROOT) as isize
    }
}

pub fn monitor_dpi(monitor: HMONITOR) -> u32 {
    let mut x = 96;
    let mut y = 96;
    unsafe {
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    x.clamp(96, 480)
}

fn dpi(point: Point) -> u32 {
    unsafe {
        monitor_dpi(MonitorFromPoint(
            POINT {
                x: point.x,
                y: point.y,
            },
            MONITOR_DEFAULTTONEAREST,
        ))
    }
}

fn owner(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    pid
}

fn application(pid: u32) -> Option<String> {
    if pid == 0 || pid == std::process::id() {
        return None;
    }
    let path = pulse_ui::native::executable(pid)?;
    Some(path.file_name()?.to_str()?.to_owned())
}

fn window_class(window: HWND) -> Option<String> {
    let mut class = [0; 256];
    let len = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
    (len > 0).then(|| class_key(&String::from_utf16_lossy(&class[..len as usize])).to_owned())
}

fn class_key(class: &str) -> &str {
    // WPF and WinForms append per-instance IDs that don't survive a restart.
    if class.starts_with("HwndWrapper[") && class.ends_with(']') {
        return "HwndWrapper";
    }
    if class.starts_with("WindowsForms10.")
        && let Some((family, _)) = class.split_once(".app.")
    {
        return family;
    }
    class
}

pub fn client(window: isize) -> Option<Rect> {
    unsafe {
        let window = window as HWND;
        let mut rect = RECT::default();
        if IsWindowVisible(window) == 0
            || IsIconic(window) != 0
            || GetClientRect(window, &mut rect) == 0
        {
            return None;
        }
        let mut start = POINT {
            x: rect.left,
            y: rect.top,
        };
        let mut end = POINT {
            x: rect.right,
            y: rect.bottom,
        };
        if ClientToScreen(window, &mut start) == 0 || ClientToScreen(window, &mut end) == 0 {
            return None;
        }
        Rect::new(
            start.x.min(end.x),
            start.y.min(end.y),
            start.x.max(end.x),
            start.y.max(end.y),
        )
    }
}

pub fn still_visible(target: Target) -> bool {
    owner(target.root as HWND) == owner(unsafe { GetForegroundWindow() })
        && client(target.root) == Some(target.client)
        && root_at(target.point) == target.root
}

fn active_window(step: &Step) -> Option<(HWND, u32)> {
    unsafe {
        let active = GetForegroundWindow();
        let pid = owner(active);
        if !application(pid)?.eq_ignore_ascii_case(&step.app) {
            return None;
        }
        if window_class(active)? == step.class {
            return Some((active, pid));
        }
        // A popup menu can be on the active thread without being the foreground HWND.
        let thread = GetWindowThreadProcessId(active, null_mut());
        let class: Vec<_> = step.class.encode_utf16().chain([0]).collect();
        let mut popup = null_mut();
        for _ in 0..48 {
            popup = FindWindowExW(null_mut(), popup, class.as_ptr(), std::ptr::null());
            if popup.is_null() {
                break;
            }
            if GetWindowThreadProcessId(popup, null_mut()) == thread
                && GetWindowLongPtrW(popup, GWL_STYLE) as u32 & WS_POPUP != 0
                && IsWindowVisible(popup) != 0
            {
                return Some((popup, pid));
            }
        }
        None
    }
}

const KINDS: &[(Kind, UIA_CONTROLTYPE_ID)] = &[
    (Kind::Button, UIA_ButtonControlTypeId),
    (Kind::CheckBox, UIA_CheckBoxControlTypeId),
    (Kind::RadioButton, UIA_RadioButtonControlTypeId),
    (Kind::MenuItem, UIA_MenuItemControlTypeId),
    (Kind::SplitButton, UIA_SplitButtonControlTypeId),
    (Kind::Tab, UIA_TabItemControlTypeId),
    (Kind::ComboBox, UIA_ComboBoxControlTypeId),
    (Kind::ListItem, UIA_ListItemControlTypeId),
    (Kind::Link, UIA_HyperlinkControlTypeId),
];

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

pub struct Desktop {
    automation: Option<IUIAutomation>,
    _apartment: Option<Apartment>,
}

pub struct Capture {
    pub step: Step,
    pub pid: u32,
    pub dpi: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    Window,
    Control,
    Covered,
    Unavailable,
}

pub trait TargetSource {
    fn has_automation(&self) -> bool;
    fn capture(&self, event: Mouse, pinned_pid: Option<u32>, labels: bool) -> Option<Capture>;
    fn resolve(
        &self,
        step: &Step,
        point_only: bool,
        previous: Option<Target>,
    ) -> Result<Target, Missing>;
}

impl Desktop {
    pub fn new() -> Self {
        physical_pixels();
        unsafe {
            let apartment = if CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() {
                Some(Apartment)
            } else {
                None
            };
            let automation = apartment.as_ref().and_then(|_| {
                let uia: IUIAutomation =
                    CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                        .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
                        .ok()?;
                if let Ok(options) = uia.cast::<IUIAutomation2>() {
                    let _ = options.SetConnectionTimeout(600);
                    let _ = options.SetTransactionTimeout(800);
                }
                Some(uia)
            });
            Self {
                automation,
                _apartment: apartment,
            }
        }
    }
}

impl TargetSource for Desktop {
    fn has_automation(&self) -> bool {
        self.automation.is_some()
    }

    fn capture(&self, event: Mouse, pinned_pid: Option<u32>, labels: bool) -> Option<Capture> {
        let window = event.root as HWND;
        let pid = owner(window);
        if pinned_pid.is_some_and(|p| p != pid)
            || pid != owner(unsafe { GetForegroundWindow() })
            || root_at(event.point) != event.root
        {
            return None;
        }
        let rect = client(event.root)?;
        let at = rect.relative(event.point)?;
        let app = application(pid)?;
        let class = window_class(window)?;
        if !safe_window(&app, &class) {
            return None;
        }
        let control = match &self.automation {
            Some(uia) => identify(uia, pid, rect, event.point, labels).ok()?,
            None => None,
        };
        Some(Capture {
            pid,
            dpi: dpi(event.point),
            step: Step {
                app,
                class,
                at,
                control,
                note: String::new(),
            },
        })
    }

    fn resolve(
        &self,
        step: &Step,
        point_only: bool,
        previous: Option<Target>,
    ) -> Result<Target, Missing> {
        let (window, pid) = active_window(step).ok_or(Missing::Window)?;
        let root = window as isize;
        let rect = client(root).ok_or(Missing::Window)?;
        let area = if let Some(control) = step.control.as_ref().filter(|_| !point_only) {
            let uia = self.automation.as_ref().ok_or(Missing::Unavailable)?;
            let hint = previous
                .filter(|t| t.root == root && t.client == rect)
                .map_or_else(|| rect.expected_center(control), |t| t.point);
            Some(find_control(uia, window, pid, rect, control, hint).ok_or(Missing::Control)?)
        } else {
            None
        };
        let point = area.map_or_else(|| rect.project(step.at), Rect::center);
        let target = Target {
            root,
            client: rect,
            point,
            area,
            dpi: dpi(point),
        };
        still_visible(target)
            .then_some(target)
            .ok_or(Missing::Covered)
    }
}

fn from_point(uia: &IUIAutomation, point: Point) -> Option<IUIAutomationElement> {
    unsafe {
        uia.ElementFromPoint(ComPoint {
            x: point.x,
            y: point.y,
        })
        .ok()
    }
}

fn bounds(element: &IUIAutomationElement, client: Rect) -> Option<Rect> {
    let r = unsafe { element.CurrentBoundingRectangle().ok()? };
    client.intersect(Rect::new(r.left, r.top, r.right, r.bottom)?)
}

fn parent(uia: &IUIAutomation, element: &IUIAutomationElement) -> Option<IUIAutomationElement> {
    unsafe { uia.ControlViewWalker().ok()?.GetParentElement(element).ok() }
}

// A password element rejects the entire click; unavailable metadata permits only a point.
struct Protected;

fn identify(
    uia: &IUIAutomation,
    pid: u32,
    client: Rect,
    point: Point,
    labels: bool,
) -> Result<Option<Control>, Protected> {
    let Some(mut element) = from_point(uia, point) else {
        return Ok(None);
    };
    unsafe {
        for _ in 0..4 {
            if element.CurrentProcessId().ok() != Some(pid as i32) {
                break;
            }
            match element.CurrentIsPassword() {
                Ok(flag) if flag.as_bool() => return Err(Protected),
                Err(_) => break,
                _ => {}
            }
            let Ok(role) = element.CurrentControlType() else {
                break;
            };
            if let Some(&(kind, _)) = KINDS.iter().find(|(_, id)| *id == role) {
                let Some(area) = bounds(&element, client).filter(|r| r.contains(point)) else {
                    break;
                };
                let id = element
                    .CurrentAutomationId()
                    .ok()
                    .filter(|s| s.len() <= 80)
                    .map(|s| s.to_string())
                    .filter(|s| safe_id(s));
                let name = if labels && kind.permits_label() {
                    element
                        .CurrentName()
                        .ok()
                        .filter(|s| s.len() <= 80)
                        .map(|s| s.to_string())
                        .filter(|s| safe_label(s))
                } else {
                    None
                };
                if (id.is_some() || name.is_some())
                    && let Some((min, max)) = client.relative_bounds(area)
                {
                    return Ok(Some(Control {
                        kind,
                        id,
                        name,
                        min,
                        max,
                    }));
                }
                break;
            }
            if ![
                UIA_TextControlTypeId,
                UIA_ImageControlTypeId,
                UIA_CustomControlTypeId,
                UIA_PaneControlTypeId,
            ]
            .contains(&role)
            {
                break;
            }
            let Some(parent) = parent(uia, &element) else {
                break;
            };
            element = parent;
        }
    }
    Ok(None)
}

fn find_control(
    uia: &IUIAutomation,
    window: HWND,
    pid: u32,
    client: Rect,
    control: &Control,
    hint: Point,
) -> Option<Rect> {
    let (_, role) = KINDS.iter().find(|(kind, _)| *kind == control.kind)?;
    let (property, value) = match &control.id {
        Some(id) => (UIA_AutomationIdPropertyId, id),
        None => (UIA_NamePropertyId, control.name.as_ref()?),
    };
    let usable = |element: &IUIAutomationElement| unsafe {
        if element.CurrentProcessId().ok()? != pid as i32
            || element.CurrentControlType().ok()? != *role
            || element.CurrentIsPassword().ok()?.as_bool()
            || element.CurrentIsOffscreen().ok()?.as_bool()
            || !element.CurrentIsEnabled().ok()?.as_bool()
        {
            return None;
        }

        bounds(element, client)
    };
    unsafe {
        if root_at(hint) == window as isize
            && let Some(mut element) = from_point(uia, hint)
        {
            // A button's center can hit its child icon or text node.
            for _ in 0..4 {
                if let Some(area) = usable(&element) {
                    let current = if control.id.is_some() {
                        element.CurrentAutomationId()
                    } else {
                        element.CurrentName()
                    };
                    if current.is_ok_and(|s| s.iter().copied().eq(value.encode_utf16())) {
                        return Some(area);
                    }
                    break;
                }
                let Some(next) = parent(uia, &element) else {
                    break;
                };
                element = next;
            }
        }

        // Search only the matching app window, never the desktop or arbitrary user text.
        let root = uia.ElementFromHandle(ComHwnd(window)).ok()?;
        let by_key = uia
            .CreatePropertyCondition(property, &VARIANT::from(value.as_str()))
            .ok()?;
        let by_role = uia
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(role.0))
            .ok()?;
        let filter = uia.CreateAndCondition(&by_role, &by_key).ok()?;
        let matches = root.FindAll(TreeScope_Descendants, &filter).ok()?;
        (0..matches.Length().ok()?.min(32))
            .filter_map(|i| usable(&matches.GetElement(i).ok()?))
            .min_by_key(|r| r.center().distance_squared(hint))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolkit_instance_suffixes_do_not_break_portability() {
        assert_eq!(
            class_key("HwndWrapper[Viewer;;abc]"),
            class_key("HwndWrapper[Viewer;;def]")
        );
        assert_eq!(
            class_key("WindowsForms10.Window.8.app.0.341909_r6_ad1"),
            class_key("WindowsForms10.Window.8.app.0.1ac339_r7_ad1")
        );
        assert_ne!(
            class_key("WindowsForms10.Window.8.app.0.1"),
            class_key("WindowsForms10.Edit.app.0.1")
        );
        assert_ne!(class_key("Main.app.1"), class_key("Main.app.2"));
    }
}
