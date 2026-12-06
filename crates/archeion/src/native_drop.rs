use std::{cell::Cell, io, path::PathBuf};

use gpui::{point, px};
use views::EpubDropBounds;
use windows::Win32::{
    Foundation::{HGLOBAL, HWND, POINTL},
    System::{
        Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, TYMED_HGLOBAL},
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        Ole::{
            CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
            RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
        },
        SystemServices::MODIFIERKEYS_FLAGS,
    },
    UI::Shell::{DROPFILES, DragQueryFileW, HDROP},
};
use windows::core::{Ref, implement};
use windows_sys::Win32::{
    Foundation::POINT, Graphics::Gdi::ScreenToClient, UI::HiDpi::GetDpiForWindow,
};

pub(super) enum Event {
    Hover(bool),
    Open(PathBuf),
}

pub(super) fn register(
    hwnd: windows_sys::Win32::Foundation::HWND,
    area: EpubDropBounds,
) -> io::Result<async_channel::Receiver<Event>> {
    let (events, receiver) = async_channel::unbounded();
    let target: IDropTarget = EpubDropTarget {
        hwnd: HWND(hwnd),
        area,
        events,
        supports_copy: Cell::new(false),
        hovering: Cell::new(false),
    }
    .into();

    // SAFETY: The live GPUI window and the new OLE target share the same STA.
    unsafe {
        RevokeDragDrop(HWND(hwnd))?;
        RegisterDragDrop(HWND(hwnd), &target)?;
    }
    Ok(receiver)
}

pub(super) fn revoke(hwnd: windows_sys::Win32::Foundation::HWND) -> io::Result<()> {
    // SAFETY: The host calls this for its registered window on the original
    // STA, after approving close and before Win32 can destroy the HWND.
    unsafe { RevokeDragDrop(HWND(hwnd))? };
    Ok(())
}

#[implement(IDropTarget)]
struct EpubDropTarget {
    hwnd: HWND,
    area: EpubDropBounds,
    events: async_channel::Sender<Event>,
    supports_copy: Cell<bool>,
    hovering: Cell<bool>,
}

impl EpubDropTarget {
    fn hits_target(&self, position: &POINTL) -> bool {
        let Some(area) = self.area.get() else {
            return false;
        };
        let mut position = POINT {
            x: position.x,
            y: position.y,
        };
        // SAFETY: OLE invokes this target while the registered HWND is live.
        let dpi = unsafe { GetDpiForWindow(self.hwnd.0) };
        if dpi == 0 || unsafe { ScreenToClient(self.hwnd.0, &mut position) } == 0 {
            return false;
        }
        let scale = dpi as f32 / 96.0;
        area.contains(&point(
            px(position.x as f32 / scale),
            px(position.y as f32 / scale),
        ))
    }

    fn set_hover(&self, hover: bool) {
        if self.hovering.replace(hover) != hover {
            let _ = self.events.try_send(Event::Hover(hover));
        }
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for EpubDropTarget_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        // SAFETY: OLE provides an in/out effect slot for the duration of the call.
        let effect = unsafe { effect.as_mut() }.ok_or(windows::core::Error::from_hresult(
            windows::Win32::Foundation::E_POINTER,
        ))?;
        let eligible = (*effect & DROPEFFECT_COPY) == DROPEFFECT_COPY
            && data.as_ref().and_then(only_epub).is_some();
        self.supports_copy.set(eligible);
        let hover = eligible && self.hits_target(pt);
        self.set_hover(hover);
        *effect = if hover {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        };
        Ok(())
    }

    fn DragOver(
        &self,
        _: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        // SAFETY: OLE provides an in/out effect slot for the duration of the call.
        let effect = unsafe { effect.as_mut() }.ok_or(windows::core::Error::from_hresult(
            windows::Win32::Foundation::E_POINTER,
        ))?;
        let hover = self.supports_copy.get()
            && (*effect & DROPEFFECT_COPY) == DROPEFFECT_COPY
            && self.hits_target(pt);
        self.set_hover(hover);
        *effect = if hover {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        };
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.supports_copy.set(false);
        self.set_hover(false);
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        // SAFETY: OLE provides an in/out effect slot for the duration of the call.
        let effect = unsafe { effect.as_mut() }.ok_or(windows::core::Error::from_hresult(
            windows::Win32::Foundation::E_POINTER,
        ))?;
        let permits_copy = (*effect & DROPEFFECT_COPY) == DROPEFFECT_COPY;
        *effect = DROPEFFECT_NONE;
        self.set_hover(false);
        if self.supports_copy.replace(false)
            && permits_copy
            && self.hits_target(pt)
            && let Some(path) = data.as_ref().and_then(only_epub)
            && self.events.try_send(Event::Open(path)).is_ok()
        {
            *effect = DROPEFFECT_COPY;
        }
        Ok(())
    }
}

struct Medium(STGMEDIUM);

impl Drop for Medium {
    fn drop(&mut self) {
        // SAFETY: The IDataObject transferred this one medium to the caller.
        unsafe { ReleaseStgMedium(&mut self.0) };
    }
}

fn only_epub(data: &IDataObject) -> Option<PathBuf> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: OLE fills one owned medium for the requested Shell path format.
    let medium = Medium(unsafe { data.GetData(&format) }.ok()?);
    if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
        return None;
    }
    // SAFETY: Only TYMED_HGLOBAL uses the hGlobal union arm. The medium
    // remains owned throughout the Shell queries.
    read_epub_path(unsafe { medium.0.u.hGlobal })
}

fn read_epub_path(memory: HGLOBAL) -> Option<PathBuf> {
    // Inspect the transfer before giving it to the Shell path reader. In
    // particular, never turn a partially decoded list into a one-file drop.
    if memory.is_invalid() || !has_one_path(memory) {
        return None;
    }
    let drop = HDROP(memory.0);
    // SAFETY: The owned HGLOBAL contains a bounded, terminated one-entry DROPFILES.
    let length = unsafe { DragQueryFileW(drop, 0, None) } as usize;
    if !(1..=32_767).contains(&length) {
        return None;
    }
    let mut units = vec![0; length + 1];
    // SAFETY: Same native drop and a writable buffer with room for its terminator.
    if unsafe { DragQueryFileW(drop, 0, Some(&mut units)) } as usize != length {
        return None;
    }
    let path = PathBuf::from(String::from_utf16(&units[..length]).ok()?);
    crate::activation::check_path(&path).ok()?;
    Some(path)
}

fn has_one_path(memory: HGLOBAL) -> bool {
    const HEADER: usize = size_of::<DROPFILES>();
    const MAX_BYTES: usize = HEADER + 2 * (32_767 + 2);
    // SAFETY: The caller owns the OLE HGLOBAL for this check.
    let length = unsafe { GlobalSize(memory) }.min(MAX_BYTES);
    if length < HEADER {
        return false;
    }
    // SAFETY: We hold the global lock until the header and payload check finish.
    let data = unsafe { GlobalLock(memory) }.cast::<u8>();
    if data.is_null() {
        return false;
    }
    let valid = {
        // SAFETY: The locked block has at least HEADER bytes and may be unaligned.
        let header = unsafe { data.cast::<DROPFILES>().read_unaligned() };
        // SAFETY: The locked allocation has at least length bytes.
        let bytes = unsafe { std::slice::from_raw_parts(data, length) };
        let offset = header.pFiles as usize;
        if offset < HEADER || offset >= length {
            false
        } else if header.fWide.as_bool() {
            offset.is_multiple_of(2)
                && one_terminated_entry(
                    bytes[offset..]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .map(u16::from_le_bytes),
                )
        } else {
            one_terminated_entry(bytes[offset..].iter().copied())
        }
    };
    // SAFETY: Balances the successful GlobalLock above.
    let _ = unsafe { GlobalUnlock(memory) };
    valid
}

fn one_terminated_entry<T: Default + Eq>(mut units: impl Iterator<Item = T>) -> bool {
    let zero = T::default();
    units
        .position(|unit| unit == zero)
        .is_some_and(|length| length > 0)
        && units.next() == Some(zero)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc};
    use windows_sys::Win32::Foundation::GlobalFree;

    #[test]
    fn rejects_a_native_drop_with_a_valid_epub_and_an_undecodable_second_entry() {
        fn read(list: &[u16]) -> Option<PathBuf> {
            let size = size_of::<DROPFILES>() + size_of_val(list);
            // SAFETY: This test creates and owns one Shell-format global block.
            unsafe {
                let memory = GlobalAlloc(GMEM_MOVEABLE, size).unwrap();
                let data = GlobalLock(memory).cast::<DROPFILES>();
                assert!(!data.is_null());
                data.write_unaligned(DROPFILES {
                    pFiles: size_of::<DROPFILES>() as u32,
                    fWide: true.into(),
                    ..Default::default()
                });
                std::ptr::copy_nonoverlapping(list.as_ptr(), data.add(1).cast::<u16>(), list.len());
                let _ = GlobalUnlock(memory);
                let path = read_epub_path(memory);
                assert!(GlobalFree(memory.0).is_null());
                path
            }
        }
        let path = r"C:\Disposable Books\Valid.epub";
        let mut entries: Vec<u16> = path.encode_utf16().chain([0]).collect();
        assert_eq!(
            read(&[entries.as_slice(), &[0]].concat()),
            Some(PathBuf::from(path))
        );
        entries.extend([0xd800, 0, 0]);
        assert_eq!(read(&entries), None);
        assert_eq!(read(&[0xd800, 0, 0]), None);
    }
}
