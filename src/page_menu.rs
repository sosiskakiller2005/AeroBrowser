//! Use WebView2's own command IDs so inspection still targets the clicked
//! node, including a node inside a subframe. No injected inspector scripts.
use super::*;
use crate::engine::string;
use webview2_com::Microsoft::Web::WebView2::Win32::*;

pub(super) struct Context {
    pub point: POINT,
    args: ICoreWebView2ContextMenuRequestedEventArgs,
    completion: ICoreWebView2Deferral,
}
impl Drop for Context {
    fn drop(&mut self) {
        unsafe {
            let _ = self.completion.Complete();
        }
    }
}
impl Context {
    pub fn select(self, a: &mut App, command: Cmd) -> Result<()> {
        match command {
            Cmd::PageCommand(id) => unsafe { self.args.SetSelectedCommandId(id) },
            Cmd::PageSubmenu(items) => a.menu_at(items, Some(self)),
            _ => Ok(()),
        }
    }
}
fn build(
    items: &ICoreWebView2ContextMenuItemCollection,
    inspect: &mut bool,
) -> Result<Vec<(String, Cmd)>> {
    unsafe {
        let mut entries = Vec::new();
        let mut n = 0;
        items.Count(&mut n)?;
        for i in 0..n {
            let item = items.GetValueAtIndex(i)?;
            let mut kind = COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND;
            item.Kind(&mut kind)?;
            if kind == COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR {
                entries.push((String::new(), Cmd::Empty));
                continue;
            }
            let mut label = string(|p| item.Label(p))?.replace('&', "");
            let name = string(|p| item.Name(p)).unwrap_or_default();
            if matches!(name.as_str(), "inspectElement" | "inspect")
                || matches!(
                    label.as_str(),
                    "Проверить" | "Inspect" | "Исследовать элемент"
                )
            {
                *inspect = true;
                label = "Исследовать элемент".into();
            }
            let keys = string(|p| item.ShortcutKeyDescription(p)).unwrap_or_default();
            if !keys.is_empty() {
                label.push('\t');
                label.push_str(&keys);
            }
            let mut enabled = BOOL(1);
            item.IsEnabled(&mut enabled)?;
            let cmd = if !enabled.as_bool() {
                Cmd::Empty
            } else if kind == COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU {
                label.push_str("  ›");
                Cmd::PageSubmenu(build(&item.Children()?, inspect)?)
            } else {
                if matches!(
                    kind,
                    COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_CHECK_BOX
                        | COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_RADIO
                ) {
                    let mut checked = BOOL(0);
                    item.IsChecked(&mut checked)?;
                    if checked.as_bool() {
                        label.insert_str(0, "✓ ");
                    }
                }
                let mut id = 0;
                item.CommandId(&mut id)?;
                Cmd::PageCommand(id)
            };
            entries.push((label, cmd));
        }
        Ok(entries)
    }
}
pub fn show(id: u64, args: ICoreWebView2ContextMenuRequestedEventArgs) -> Result<()> {
    unsafe {
        let mut inspect = false;
        let entries = build(&args.MenuItems()?, &mut inspect)?;
        if !inspect {
            return Ok(());
        }
        let mut point = POINT::default();
        args.Location(&mut point)?;
        let mut context = Context {
            point,
            completion: args.GetDeferral()?,
            args,
        };
        context.args.SetHandled(true)?;
        dispatch(move |a| {
            let t = &a.tabs[a.active];
            if t.id != id {
                return Ok(());
            }
            let Some(v) = &t.view else { return Ok(()) };
            let mut bounds = RECT::default();
            v.ctrl.Bounds(&mut bounds)?;
            // Location uses WebView coordinates, Bounds uses physical pixels.
            let mut raster = a.ui.dpi as f64 / 96.;
            if let Ok(c) = v.ctrl.cast::<ICoreWebView2Controller3>() {
                let _ = c.RasterizationScale(&mut raster);
            }
            context.point.x = bounds.left + (context.point.x as f64 * raster).round() as i32;
            context.point.y = bounds.top + (context.point.y as f64 * raster).round() as i32;
            let _ = ClientToScreen(a.ui.h, &mut context.point);
            a.menu_at(entries, Some(context))
        });
        Ok(())
    }
}
