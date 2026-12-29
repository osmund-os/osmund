//! SwiftUI's views: initializers of the containers and controls implemented here.

use crate::boxes::new_box;
use crate::core_types::*;
use crate::eval::{read_alignment, ViewSpec};
use crate::model::{Alignment, Axis, Node};
use crate::state::BINDING;
use crate::swift::{Closure, Value};
use crate::types::{generic, meta};
use obuntu_abi_swift::swiftcc::SwiftFrame;
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;

/// Writes a runtime view object holding `spec` as the (one-word) result.
fn ret_view(f: &mut SwiftFrame, spec: ViewSpec) {
    let obj = new_box(spec) as u64;
    if f.indirect >= 0x1000 {
        unsafe { *(f.indirect as *mut u64) = obj };
    }
    f.ret1(obj);
}

/// Calls a `@noescape () -> V` builder closure (`args i, i+1`) producing a `V` without
/// retaining its (possibly stack-allocated) context.
fn build(f: &SwiftFrame, i: usize, view_type: usize) -> Value {
    let func = f.arg(i) as usize;
    let ctx = f.arg(i + 1) as usize;
    Value::init_with(view_type, |buf| {
        if func >= 0x1000 {
            crate::swift::call(func, ctx, buf, &[]);
        }
    })
}

fn owned_closure(f: &SwiftFrame, i: usize) -> Option<Rc<Closure>> {
    let func = f.arg(i) as usize;
    (func != 0).then(|| Rc::new(Closure { func, ctx: f.arg(i + 1) as usize }))
}

/// A `Text` value made from a string (for convenience initializers' titles).
pub(crate) fn text_value(s: &str) -> Value {
    let w = crate::swift::make_string(s);
    Value::init_with(meta(TEXT), |buf| unsafe {
        *(buf as *mut [u64; 4]) = [w[0], w[1], 0, obuntu_abi_swift::stdlib::empty_array_storage_ptr() as u64];
    })
}

/// A `Binding<V>` value made from exploded words.
fn binding_value(value_type: usize, words: &[u64]) -> Value {
    Value::copy_from(generic(BINDING, &[value_type]), words.as_ptr() as usize)
}

// --- Stacks and containers ---

fn write_stack(f: &mut SwiftFrame, kind: &str, layout_words: &[u64], content_type: usize, closure_at: usize) {
    let content = build(f, closure_at, content_type);
    let result = generic(kind, &[content_type]);
    let offs = field_offsets(result);
    let dst = f.indirect as usize;
    unsafe {
        for (i, w) in layout_words.iter().enumerate() {
            *((dst + i * 8) as *mut u64) = *w;
        }
    }
    obuntu_abi_swift::metadata::value_take(content_type as *const c_void, (dst + offs[1]) as *mut u8, content.addr() as *mut u8);
    content.discard();
}

/// `VStack(alignment:spacing:content:)`: alignment, `CGFloat?` (2 words), builder, `Content`.
extern "C" fn vstack_init(f: &mut SwiftFrame) {
    let layout = [f.arg(0), f.arg(1), f.arg(2) & 0xff];
    write_stack(f, VSTACK, &layout, f.arg(5) as usize, 3);
}

extern "C" fn hstack_init(f: &mut SwiftFrame) {
    let layout = [f.arg(0), f.arg(1), f.arg(2) & 0xff];
    write_stack(f, HSTACK, &layout, f.arg(5) as usize, 3);
}

/// `ZStack(alignment:content:)`.
extern "C" fn zstack_init(f: &mut SwiftFrame) {
    let layout = [f.arg(0), f.arg(1)];
    write_stack(f, ZSTACK, &layout, f.arg(4) as usize, 2);
}

/// `LazyVStack(alignment:spacing:pinnedViews:content:)` / `LazyHStack`: laid out like the
/// eager stacks.
extern "C" fn lazy_vstack_init(f: &mut SwiftFrame) {
    let content = build(f, 4, f.arg(6) as usize);
    let spacing = (f.arg(2) & 1 == 0).then(|| f64::from_bits(f.arg(1)));
    let alignment = Alignment { x: crate::eval::h_align(f.arg(0)), y: 0.5 };
    ret_view(f, ViewSpec::Stack { axis: Axis::Vertical, alignment, spacing, content });
}

extern "C" fn lazy_hstack_init(f: &mut SwiftFrame) {
    let content = build(f, 4, f.arg(6) as usize);
    let spacing = (f.arg(2) & 1 == 0).then(|| f64::from_bits(f.arg(1)));
    let alignment = Alignment { x: 0.5, y: crate::eval::v_align(f.arg(0)) };
    ret_view(f, ViewSpec::Stack { axis: Axis::Horizontal, alignment, spacing, content });
}

/// `TupleView(_ value: T)`: the tuple (owned, by address), `T`.
extern "C" fn tuple_view_init(f: &mut SwiftFrame) {
    obuntu_abi_swift::metadata::value_take(f.arg(1) as *const c_void, f.indirect as *mut u8, f.arg(0) as *mut u8);
}

/// `Group(content:)`.
extern "C" fn group_init(f: &mut SwiftFrame) {
    let content_type = f.arg(2) as usize;
    let content = build(f, 0, content_type);
    obuntu_abi_swift::metadata::value_take(content_type as *const c_void, f.indirect as *mut u8, content.addr() as *mut u8);
    content.discard();
}

/// `AnyView(_ view: V)`: view (owned, by address), `V`, wt. Resilient: write through `indirect` as well as `ret1`.
extern "C" fn any_view_init(f: &mut SwiftFrame) {
    let v = Value::take_from(f.arg(1) as usize, f.arg(0) as usize);
    ret_view(f, ViewSpec::Wrapped(v));
}

extern "C" fn divider_init(f: &mut SwiftFrame) {
    ret_view(f, ViewSpec::Node(Node::Divider));
}

/// `ScrollView(_ axes:showsIndicators:content:)`: `Axis.Set` (1 word), Bool, builder,
/// `Content`.
extern "C" fn scroll_view_init(f: &mut SwiftFrame) {
    let axes = f.arg(0) as u8;
    let content = build(f, 2, f.arg(4) as usize);
    ret_view(f, ViewSpec::Scroll { axes: (axes & 1 != 0, axes & 2 != 0), content });
}

/// `Form(content:)` / `List(content:)`: content laid out as a column.
extern "C" fn form_init(f: &mut SwiftFrame) {
    let content = build(f, 0, f.arg(2) as usize);
    ret_view(f, ViewSpec::Container(content));
}

/// `List<Never, Content>(content:)`: builder, `Content`.
extern "C" fn list_init(f: &mut SwiftFrame) {
    let content = build(f, 0, f.arg(2) as usize);
    ret_view(f, ViewSpec::Container(content));
}

/// `ForEach(_ data: Range<Int>, content: (Int) -> Content)`: range (2 words), builder,
/// `Content`.
extern "C" fn for_each_range(f: &mut SwiftFrame) {
    let (lo, hi) = (f.arg(0) as i64, f.arg(1) as i64);
    let content_type = f.arg(4) as usize;
    let c = Closure { func: f.arg(2) as usize, ctx: f.arg(3) as usize };
    let mut items = Vec::new();
    for i in lo..hi.min(lo + 10_000) {
        items.push(Value::init_with(content_type, |buf| {
            c.call(buf, &[i as u64], &[]);
        }));
    }
    ret_view(f, ViewSpec::Each(items));
}

fn descriptor_name_of(meta: usize) -> Option<String> {
    let desc = obuntu_abi_swift::metadata::swift_getTypeContextDescriptor(meta as *const c_void) as usize;
    if desc < 0x1000 {
        return None;
    }
    // Both Darwin `TargetContextDescriptor` and host nominal descriptors store a signed 32-bit
    // relative offset to the NUL-terminated name at `desc + 8`.
    let rel = unsafe { *((desc + 8) as *const i32) };
    let name_ptr = (desc + 8).wrapping_add(rel as isize as usize) as *const std::ffi::c_char;
    if (name_ptr as usize) < 0x1000 {
        return None;
    }
    unsafe { std::ffi::CStr::from_ptr(name_ptr) }.to_str().ok().map(str::to_owned)
}

/// Copies all elements of a Swift `Array<T>`, `ContiguousArray<T>`, or `Binding<Array<T>>` (up to `limit`).
fn collection_elements(data_ptr: usize, data_meta: usize, limit: usize) -> Vec<Value> {
    if data_ptr < 0x1000 || data_meta < 0x1000 {
        return Vec::new();
    }
    if crate::types::type_of(data_meta) == Some(BINDING) {
        let inner_meta = crate::types::arg(data_meta, 0);
        if inner_meta < 0x1000 {
            return Vec::new();
        }
        let inner = Value::init_with(inner_meta, |dst| {
            crate::state::binding_read(data_ptr, data_meta, dst);
        });
        let elems = collection_elements(inner.addr(), inner_meta, limit);
        return elems
            .into_iter()
            .map(|e| {
                let b_meta = generic(BINDING, &[e.meta]);
                Value::init_with(b_meta, |dst| {
                    let offs = field_offsets(b_meta);
                    unsafe {
                        *(dst as *mut u64) = 0;
                        *((dst + offs[1]) as *mut u64) = 0;
                    }
                    obuntu_abi_swift::metadata::value_copy(
                        e.meta as *const c_void,
                        (dst + offs[2]) as *mut u8,
                        e.addr() as *const u8,
                    );
                })
            })
            .collect();
    }
    let desc_name = descriptor_name_of(data_meta);
    let mut out = Vec::new();
    if matches!(desc_name.as_deref(), Some("Array") | Some("ContiguousArray")) {
        let elem_meta = crate::types::arg(data_meta, 0);
        if elem_meta < 0x1000 {
            return out;
        }
        let raw = unsafe { *(data_ptr as *const usize) };
        let storage = raw & 0x0000_ffff_ffff_ffff;
        if storage >= 0x1000 && storage != obuntu_abi_swift::stdlib::empty_array_storage_ptr() as usize {
            let count = unsafe { *((storage + 16) as *const usize) }.min(limit);
            let stride = obuntu_abi_swift::metadata::metadata_stride(elem_meta as *const c_void);
            let base = storage + 32;
            for i in 0..count {
                out.push(Value::copy_from(elem_meta, base + i * stride));
            }
        }
    }
    out
}

/// Reads a `Text` value passed in 4 consecutive Swift argument registers starting at `start`.
fn text_from_regs(f: &SwiftFrame, start: usize) -> String {
    let raw = [f.arg(start), f.arg(start + 1), f.arg(start + 2) & 0xff, f.arg(start + 3)];
    crate::values::read_text(raw.as_ptr() as usize)
        .into_iter()
        .map(|r| r.text)
        .collect()
}

/// Iterates a `RandomAccessCollection` (supports `Array<T>`, `ContiguousArray<T>`, `Binding<Array<T>>`,
/// `Range<Int>`, and `ClosedRange<Int>`) and evaluates a generic `(Element) -> Content` closure for each item.
fn eval_for_each_collection(data_ptr: usize, data_meta: usize, c: Closure, content_type: usize) -> Vec<Value> {
    if data_ptr < 0x1000 || data_meta < 0x1000 || content_type < 0x1000 || c.func < 0x1000 {
        return Vec::new();
    }
    if crate::types::type_of(data_meta) == Some(BINDING) {
        return collection_elements(data_ptr, data_meta, 4096)
            .into_iter()
            .map(|elem| {
                Value::init_with(content_type, |buf| {
                    c.call(buf, &[elem.addr() as u64], &[]);
                })
            })
            .collect();
    }
    let desc_name = descriptor_name_of(data_meta);
    let mut items = Vec::new();
    match desc_name.as_deref() {
        Some("Array") | Some("ContiguousArray") => {
            let elem_meta = crate::types::arg(data_meta, 0);
            let raw = unsafe { *(data_ptr as *const usize) };
            let storage = raw & 0x0000_ffff_ffff_ffff;
            if storage >= 0x1000 && storage != obuntu_abi_swift::stdlib::empty_array_storage_ptr() as usize {
                let count = unsafe { *((storage + 16) as *const usize) }.min(4096);
                let stride = obuntu_abi_swift::metadata::metadata_stride(elem_meta as *const c_void);
                let base = storage + 32;
                for i in 0..count {
                    let elem_ptr = base + i * stride;
                    items.push(Value::init_with(content_type, |buf| {
                        c.call(buf, &[elem_ptr as u64], &[]);
                    }));
                }
            }
        }
        Some("Range") | Some("ClosedRange") => {
            let lo = unsafe { *(data_ptr as *const i64) };
            let hi = unsafe { *((data_ptr + 8) as *const i64) };
            let end = if desc_name.as_deref() == Some("ClosedRange") {
                hi.saturating_add(1).min(lo.saturating_add(4096))
            } else {
                hi.min(lo.saturating_add(4096))
            };
            for i in lo..end {
                let v = i;
                items.push(Value::init_with(content_type, |buf| {
                    c.call(buf, &[(&v as *const i64) as u64], &[]);
                }));
            }
        }
        _ => {}
    }
    items
}

/// `ForEach.create(_:id:content:)` (`static func`, guaranteed params — caller releases `content` after return):
/// `&data` (`0`), `id` (`1`), `content` closure (`2..4`), `Data` (`4`), `Content` (`5`).
/// (`ID` is carried by `KeyPath`'s class metadata, so Swift omits `ID.Type` from the argument list.)
extern "C" fn for_each_create_id(f: &mut SwiftFrame) {
    let c = Closure::new(f.arg(2) as usize, f.arg(3) as usize);
    let items = eval_for_each_collection(f.arg(0) as usize, f.arg(4) as usize, c, f.arg(5) as usize);
    ret_view(f, ViewSpec::Each(items));
}

/// `ForEach(_ data: Data, id: KeyPath<Data.Element, ID>, content:)` (`init`, owned params):
/// `&data` (`0`), `id` (`1`), `content` closure (`2..4`), `Data` (`4`), `Content` (`5`).
extern "C" fn for_each_id(f: &mut SwiftFrame) {
    let c = Closure { func: f.arg(2) as usize, ctx: f.arg(3) as usize };
    let items = eval_for_each_collection(f.arg(0) as usize, f.arg(4) as usize, c, f.arg(5) as usize);
    ret_view(f, ViewSpec::Each(items));
}

/// `ForEach.create(_:content:)` (`Identifiable`, `static func`, guaranteed params):
/// `&data` (`0`), `content` closure (`1..3`), `Data` (`3`), `ID` (`4`), `Content` (`5`).
extern "C" fn for_each_create_identifiable(f: &mut SwiftFrame) {
    let c = Closure::new(f.arg(1) as usize, f.arg(2) as usize);
    let items = eval_for_each_collection(f.arg(0) as usize, f.arg(3) as usize, c, f.arg(5) as usize);
    ret_view(f, ViewSpec::Each(items));
}

/// `ForEach(_ data: Data, content:)` (`Identifiable`, `init`, owned params):
/// `&data` (`0`), `content` closure (`1..3`), `Data` (`3`), `ID` (`4`), `Content` (`5`).
extern "C" fn for_each_identifiable(f: &mut SwiftFrame) {
    let c = Closure { func: f.arg(1) as usize, ctx: f.arg(2) as usize };
    let items = eval_for_each_collection(f.arg(0) as usize, f.arg(3) as usize, c, f.arg(5) as usize);
    ret_view(f, ViewSpec::Each(items));
}

/// `Button<DefaultButtonLabel>(role:action:)`: role (`0`), action (`1..3`).
extern "C" fn button_default_role(f: &mut SwiftFrame) {
    let action = owned_closure(f, 1);
    ret_view(f, ViewSpec::Button { label: text_value("Close"), action, role: Some(f.arg(0) as u8) });
}

/// `ForEach.content.setter` / `Layout` default witnesses / `Animatable` empty modify.
extern "C" fn view_noop(_f: &mut SwiftFrame) {}

extern "C" fn layout_explicit_alignment_nil(f: &mut SwiftFrame) {
    f.ret2(0, 1);
}

extern "C" fn layout_properties_default(f: &mut SwiftFrame) {
    if f.indirect >= 0x1000 {
        unsafe { std::ptr::write_bytes(f.indirect as *mut u8, 0, 8) };
    }
    f.ret1(0);
}

extern "C" fn layout_spacing_default(f: &mut SwiftFrame) {
    if f.indirect >= 0x1000 {
        unsafe { *(f.indirect as *mut u64) = 0 };
    }
    f.ret1(0);
}
// --- Controls ---

/// `Button(action:label:)`: action (owned), label builder, `Label`.
extern "C" fn button_action_label(f: &mut SwiftFrame) {
    let action = owned_closure(f, 0);
    let label = build(f, 2, f.arg(4) as usize);
    ret_view(f, ViewSpec::Button { label, action, role: None });
}

/// The case of a `ButtonRole?` passed by address.
fn read_role(ptr: u64) -> Option<u8> {
    let ty = crate::types::meta("7SwiftUI10ButtonRoleV") as *const std::ffi::c_void;
    let p = ptr as usize as *const u8;
    (!p.is_null() && obuntu_abi_swift::metadata::value_enum_tag_single_payload(ty, p, 1) == 0).then(|| unsafe { *p })
}

/// `Button(role:action:label:)`: role (`ButtonRole?`, by address), action, label, `Label`.
extern "C" fn button_role_action_label(f: &mut SwiftFrame) {
    let role = read_role(f.arg(0));
    let action = owned_closure(f, 1);
    let label = build(f, 3, f.arg(5) as usize);
    ret_view(f, ViewSpec::Button { label, action, role });
}

/// `Button<Text>(_ title: S, action:)`: title (by address), action, `S`, wt.
extern "C" fn button_title(f: &mut SwiftFrame) {
    let title = crate::values::read_string_protocol(f.arg(0) as usize, f.arg(3) as usize);
    let action = owned_closure(f, 1);
    ret_view(f, ViewSpec::Button { label: text_value(&title), action, role: None });
}

/// `Button<Text>(_ title: S, role:action:)`.
extern "C" fn button_title_role(f: &mut SwiftFrame) {
    let title = crate::values::read_string_protocol(f.arg(0) as usize, f.arg(4) as usize);
    let action = owned_closure(f, 2);
    ret_view(f, ViewSpec::Button { label: text_value(&title), action, role: None });
}

/// `Button<Text>(_ titleKey: LocalizedStringKey, action:)`.
extern "C" fn button_key(f: &mut SwiftFrame) {
    let key = crate::swift::string_from_words(f.arg(0), f.arg(1));
    let action = owned_closure(f, 4);
    ret_view(f, ViewSpec::Button { label: text_value(&crate::values::localize(&key, None, 0)), action, role: None });
}

fn bool_type() -> usize {
    crate::types::bool_t()
}

fn string_type() -> usize {
    crate::types::string_t()
}

/// `Toggle(isOn: Binding<Bool>, label:)`: binding (3 words), builder, `Label`.
extern "C" fn toggle_label(f: &mut SwiftFrame) {
    let is_on = binding_value(bool_type(), &[f.arg(0), f.arg(1), f.arg(2)]);
    let label = build(f, 3, f.arg(5) as usize);
    ret_view(f, ViewSpec::Toggle { label, is_on });
}

/// `Toggle<Text>(_ titleKey: LocalizedStringKey, isOn:)`.
extern "C" fn toggle_key(f: &mut SwiftFrame) {
    let key = crate::swift::string_from_words(f.arg(0), f.arg(1));
    let is_on = binding_value(bool_type(), &[f.arg(4), f.arg(5), f.arg(6)]);
    ret_view(f, ViewSpec::Toggle { label: text_value(&crate::values::localize(&key, None, 0)), is_on });
}

/// `Toggle<Text>(_ title: S, isOn:)`: title by address, binding (3 words), `S`, wt.
extern "C" fn toggle_title(f: &mut SwiftFrame) {
    let title = crate::values::read_string_protocol(f.arg(0) as usize, f.arg(4) as usize);
    let is_on = binding_value(bool_type(), &[f.arg(1), f.arg(2), f.arg(3)]);
    ret_view(f, ViewSpec::Toggle { label: text_value(&title), is_on });
}

/// Placeholder text of a `Text?` given as four words.
fn prompt_text(words: [u64; 4]) -> Option<String> {
    if words == [0; 4] {
        return None;
    }
    Some(crate::values::read_text(words.as_ptr() as usize).into_iter().map(|r| r.text).collect())
}

/// `TextField<Text>(_ titleKey:text:prompt:)`: key (4), `Binding<String>` (4), `Text?` (4).
fn text_field_key(f: &mut SwiftFrame, secure: bool) {
    let key = crate::swift::string_from_words(f.arg(0), f.arg(1));
    let text = binding_value(string_type(), &[f.arg(4), f.arg(5), f.arg(6), f.arg(7)]);
    let prompt = prompt_text([f.arg(8), f.arg(9), f.arg(10), f.arg(11)])
        .unwrap_or_else(|| crate::values::localize(&key, None, 0));
    ret_view(f, ViewSpec::TextField { text, prompt, secure, on_commit: None });
}

extern "C" fn text_field_key_prompt(f: &mut SwiftFrame) {
    text_field_key(f, false);
}

extern "C" fn secure_field_key_prompt(f: &mut SwiftFrame) {
    text_field_key(f, true);
}

/// `TextField<Text>(_ title: S, text:prompt:)`: title by address, binding (4), prompt (4), `S`.
fn text_field_title(f: &mut SwiftFrame, secure: bool) {
    let text = binding_value(string_type(), &[f.arg(1), f.arg(2), f.arg(3), f.arg(4)]);
    let title = crate::values::read_string_protocol(f.arg(0) as usize, f.arg(9) as usize);
    let prompt = prompt_text([f.arg(5), f.arg(6), f.arg(7), f.arg(8)]).unwrap_or(title);
    ret_view(f, ViewSpec::TextField { text, prompt, secure, on_commit: None });
}

extern "C" fn text_field_title_prompt(f: &mut SwiftFrame) {
    text_field_title(f, false);
}

extern "C" fn secure_field_title_prompt(f: &mut SwiftFrame) {
    text_field_title(f, true);
}

/// `TextField<Text>(_ titleKey:text:onEditingChanged:onCommit:)`: key (4), binding (4),
/// two closures.
extern "C" fn text_field_key_commit(f: &mut SwiftFrame) {
    let key = crate::swift::string_from_words(f.arg(0), f.arg(1));
    let text = binding_value(string_type(), &[f.arg(4), f.arg(5), f.arg(6), f.arg(7)]);
    let on_commit = owned_closure(f, 10);
    ret_view(f, ViewSpec::TextField { text, prompt: crate::values::localize(&key, None, 0), secure: false, on_commit });
}

/// `TextField(text:prompt:label:)`: binding (4), prompt (4), label builder (2), `Label`.
extern "C" fn text_field_label(f: &mut SwiftFrame) {
    let text = binding_value(string_type(), &[f.arg(0), f.arg(1), f.arg(2), f.arg(3)]);
    let prompt = prompt_text([f.arg(4), f.arg(5), f.arg(6), f.arg(7)]).unwrap_or_default();
    ret_view(f, ViewSpec::TextField { text, prompt, secure: false, on_commit: None });
}

/// `TextField(text:prompt:axis:label:)`: binding (4), prompt (4), axis (1), label builder (2), `Label`.
extern "C" fn text_field_axis_label(f: &mut SwiftFrame) {
    let text = binding_value(string_type(), &[f.arg(0), f.arg(1), f.arg(2), f.arg(3)]);
    let prompt = prompt_text([f.arg(4), f.arg(5), f.arg(6), f.arg(7)]).unwrap_or_default();
    ret_view(f, ViewSpec::TextField { text, prompt, secure: false, on_commit: None });
}

/// `TextField(_ resource: LocalizedStringResource, text: Binding<String>)`: &resource (1), binding (4).
extern "C" fn text_field_resource(f: &mut SwiftFrame) {
    let prompt = crate::values::read_localized_resource(f.arg(0) as usize);
    let text = binding_value(string_type(), &[f.arg(1), f.arg(2), f.arg(3), f.arg(4)]);
    ret_view(f, ViewSpec::TextField { text, prompt, secure: false, on_commit: None });
}

/// `DisclosureGroup(content:label:)`: `@escaping` owned content (0..2), `@noescape` label (2..4), `Label` (4), `Content` (5).
extern "C" fn disclosure_group_simple(f: &mut SwiftFrame) {
    let content = build(f, 0, f.arg(5) as usize);
    let content_ctx = f.arg(1) as usize;
    if content_ctx >= 0x1000 {
        obuntu_abi_swift::heap::swift_release(content_ctx as *mut obuntu_abi_swift::heap::SwiftHeapObject);
    }
    let label = build(f, 2, f.arg(4) as usize);
    let is_expanded = Value::init_with(crate::types::generic(crate::state::BINDING, &[bool_type()]), |_| {});
    ret_view(f, ViewSpec::DisclosureGroup { label, content, is_expanded });
}

/// `DisclosureGroup(_ title: S, content:)`: &title (0), `@escaping` owned content (1..3), `Content` (3), `S` (4).
extern "C" fn disclosure_group_title(f: &mut SwiftFrame) {
    let title = crate::values::read_string_protocol(f.arg(0) as usize, f.arg(4) as usize);
    let content = build(f, 1, f.arg(3) as usize);
    let content_ctx = f.arg(2) as usize;
    if content_ctx >= 0x1000 {
        obuntu_abi_swift::heap::swift_release(content_ctx as *mut obuntu_abi_swift::heap::SwiftHeapObject);
    }
    let is_expanded = Value::init_with(crate::types::generic(crate::state::BINDING, &[bool_type()]), |_| {});
    ret_view(f, ViewSpec::DisclosureGroup { label: text_value(&title), content, is_expanded });
}

/// `TabView(content:)` (macOS 15 `TabContentBuilder` overload): evaluates content builder (0..2), `C.Type` (2).
extern "C" fn tab_view_modern(f: &mut SwiftFrame) {
    let content = build(f, 0, f.arg(2) as usize);
    ret_view(f, ViewSpec::TabView(content));
}

/// Legacy `TabView(content:)`: `content` (`0..2`), `Content` (`2`).
extern "C" fn tab_view_legacy(f: &mut SwiftFrame) {
    let content = build(f, 0, f.arg(2) as usize);
    ret_view(f, ViewSpec::TabView(content));
}

/// `SecureField<Text>(_ titleKey:text:onCommit:)`: key (4), binding (4), closure.
extern "C" fn secure_field_key_commit(f: &mut SwiftFrame) {
    let key = crate::swift::string_from_words(f.arg(0), f.arg(1));
    let text = binding_value(string_type(), &[f.arg(4), f.arg(5), f.arg(6), f.arg(7)]);
    let on_commit = owned_closure(f, 8);
    ret_view(f, ViewSpec::TextField { text, prompt: crate::values::localize(&key, None, 0), secure: true, on_commit });
}

/// `Link(destination: URL, label:)`: URL (by address), builder, `Label`.
extern "C" fn link_label(f: &mut SwiftFrame) {
    let url = crate::environment::read_url(f.arg(0) as usize);
    let label = build(f, 1, f.arg(3) as usize);
    ret_view(f, ViewSpec::Link { label, url });
}

/// `Link<Text>(_ title: S, destination: URL)`: title, URL (both by address), `S`.
extern "C" fn link_title(f: &mut SwiftFrame) {
    let title = crate::values::read_string_protocol(f.arg(0) as usize, f.arg(2) as usize);
    let url = crate::environment::read_url(f.arg(1) as usize);
    ret_view(f, ViewSpec::Link { label: text_value(&title), url });
}

/// `ProgressView()`: indeterminate.
extern "C" fn progress_indeterminate(f: &mut SwiftFrame) {
    ret_view(f, ViewSpec::Progress { fraction: None, label: None });
}

/// `ProgressView(value: V?, total: V)`: value (`V?`, by address), total (by address), `V`.
extern "C" fn progress_value_total(f: &mut SwiftFrame) {
    let ty = f.arg(2) as usize;
    let read = |p: u64| crate::environment::read_number(p as usize, ty);
    let fraction = match (read(f.arg(0)), read(f.arg(1))) {
        (Some(v), Some(t)) if t > 0.0 => Some(v / t),
        (None, _) => None,
        _ => Some(0.0),
    };
    ret_view(f, ViewSpec::Progress { fraction, label: None });
}

/// `ProgressView(label: () -> Label)`: `label` (2), `Label.Type`.
extern "C" fn progress_label(f: &mut SwiftFrame) {
    let label = build(f, 0, f.arg(2) as usize);
    ret_view(f, ViewSpec::Progress { fraction: None, label: Some(label) });
}

/// `ProgressView(value: V?, total: V, label:, currentValueLabel:)`:
/// `value` (0), `total` (1), `label` (2..4), `cur` (4..6), `Label.Type` (6), `Cur.Type` (7), `V.Type` (8).
extern "C" fn progress_value_total_labels(f: &mut SwiftFrame) {
    let label_ty = f.arg(6) as usize;
    let val_ty = f.arg(8) as usize;
    let read = |p: u64| crate::environment::read_number(p as usize, val_ty);
    let fraction = match (read(f.arg(0)), read(f.arg(1))) {
        (Some(v), Some(t)) if t > 0.0 => Some(v / t),
        (None, _) => None,
        _ => Some(0.0),
    };
    let label = if label_ty >= 0x1000 && f.arg(2) >= 0x1000 { Some(build(f, 2, label_ty)) } else { None };
    ret_view(f, ViewSpec::Progress { fraction, label });
}

/// `Label<Text, Image>(_ title: S, systemImage: String)`: title by address, symbol (2), `S`.
extern "C" fn label_system_image(f: &mut SwiftFrame) {
    let title = crate::values::read_string_protocol(f.arg(0) as usize, f.arg(3) as usize);
    let symbol = crate::swift::string_from_words(f.arg(1), f.arg(2));
    let icon = Value::init_with(meta(IMAGE), |buf| unsafe {
        *(buf as *mut u64) = crate::values::image_value(
            crate::model::ImageSource::System(symbol),
            crate::model::ImageOptions { template: true, ..Default::default() },
        );
    });
    ret_view(f, ViewSpec::Label { title: text_value(&title), icon });
}

/// `Label(title:icon:)`: two builders, `Title`, `Icon`.
extern "C" fn label_title_icon(f: &mut SwiftFrame) {
    let title = build(f, 0, f.arg(4) as usize);
    let icon = build(f, 2, f.arg(5) as usize);
    ret_view(f, ViewSpec::Label { title, icon });
}

/// `GeometryReader.init(content:)`: `(fn_ptr, ctx_ptr, Content, Content: View) -> (fn_ptr, ctx_ptr)`.
extern "C" fn geometry_reader_init(f: &mut SwiftFrame) {
    f.ret2(f.arg(0), f.arg(1));
}

fn read_proxy_rect(proxy_ptr: u64) -> [f64; 4] {
    if proxy_ptr < 0x1000 {
        return [0.0, 0.0, 0.0, 0.0];
    }
    unsafe { *(proxy_ptr as *const [f64; 4]) }
}

/// `GeometryProxy.size`: `self` = `&GeometryProxy` -> `(width, height)`.
extern "C" fn geometry_proxy_size(f: &mut SwiftFrame) {
    let r = read_proxy_rect(f.self_);
    f.ret_f64(&[r[2], r[3]]);
}

/// `GeometryProxy.safeAreaInsets`: `self` = `&GeometryProxy` -> `(top, leading, bottom, trailing)`.
extern "C" fn geometry_proxy_safe_area(f: &mut SwiftFrame) {
    f.ret_f64(&[0.0, 0.0, 0.0, 0.0]);
}

/// `GeometryProxy.frame(in:)`: `self` = `&GeometryProxy` -> `(x, y, width, height)`.
extern "C" fn geometry_proxy_frame(f: &mut SwiftFrame) {
    let r = read_proxy_rect(f.self_);
    f.ret_f64(&r);
}

/// `GeometryProxy.bounds(of:)`: returns `Optional<CGRect>.some(rect)` indirectly (33 bytes).
extern "C" fn geometry_proxy_bounds(f: &mut SwiftFrame) {
    if f.indirect >= 0x1000 {
        let r = read_proxy_rect(f.self_);
        unsafe {
            *(f.indirect as *mut [f64; 4]) = r;
            *((f.indirect + 32) as *mut u8) = 0; // .some
        }
    }
}

/// `ContentUnavailableView(label:description:actions:)`: three builders (`0..2`, `2..4`, `4..6`), `Label`, `Description`, `Actions`.
extern "C" fn content_unavailable_init(f: &mut SwiftFrame) {
    let label = build(f, 0, f.arg(6) as usize);
    ret_view(f, ViewSpec::Wrapped(label));
}

/// `LabeledContent<Text, Content>(_ title: LocalizedStringResource, content:)`:
/// resource by address (`0`), content builder (`1..3`), `Content` (`3`).
extern "C" fn labeled_resource_content(f: &mut SwiftFrame) {
    let title = crate::values::read_localized_resource(f.arg(0) as usize);
    let content = build(f, 1, f.arg(3) as usize);
    ret_view(f, ViewSpec::Labeled { label: text_value(&title), content });
}

/// `LabeledContent<Text, Text>(_ title: LocalizedStringResource, value: S)`:
/// resource (`0`), value (`1`), `S` (`2`).
extern "C" fn labeled_resource_value(f: &mut SwiftFrame) {
    let title = crate::values::read_localized_resource(f.arg(0) as usize);
    let value = crate::values::read_string_protocol(f.arg(1) as usize, f.arg(2) as usize);
    ret_view(f, ViewSpec::Labeled { label: text_value(&title), content: text_value(&value) });
}

/// `LabeledContent(content:label:)`: content builder (`0..2`), label builder (`2..4`), `Label` (`4`), `Content` (`5`).
extern "C" fn labeled_content_label(f: &mut SwiftFrame) {
    let content = build(f, 0, f.arg(5) as usize);
    let label = build(f, 2, f.arg(4) as usize);
    ret_view(f, ViewSpec::Labeled { label, content });
}

/// `DisclosureGroup(isExpanded:content:label:)`:
/// `Binding<Bool>` (`0..3`), `@escaping` owned content closure (`3..5`), `@noescape` label closure (`5..7`), `Label` (`7`), `Content` (`8`).
extern "C" fn disclosure_group_expanded(f: &mut SwiftFrame) {
    let is_expanded = binding_value(bool_type(), &[f.arg(0), f.arg(1), f.arg(2)]);
    let content = build(f, 3, f.arg(8) as usize);
    // `content` is `@escaping () -> Content` (owned); release its context after calling.
    let content_ctx = f.arg(4) as usize;
    if content_ctx >= 0x1000 {
        obuntu_abi_swift::heap::swift_release(content_ctx as *mut obuntu_abi_swift::heap::SwiftHeapObject);
    }
    let label = build(f, 5, f.arg(7) as usize);
    ret_view(f, ViewSpec::DisclosureGroup { label, content, is_expanded });
}

/// `Section.create(isExpanded:content:header:footer:)`:
/// `Binding<Bool>?` (`0..3`), content (`3`), header (`4`), footer (`5`), `Parent` (`6`), `Content` (`7`), `Footer` (`8`).
extern "C" fn section_create(f: &mut SwiftFrame) {
    let mut items = Vec::new();
    let header_ty = f.arg(6) as usize;
    let content_ty = f.arg(7) as usize;
    let footer_ty = f.arg(8) as usize;
    if header_ty >= 0x1000 && f.arg(4) >= 0x1000 {
        items.push(Value::copy_from(header_ty, f.arg(4) as usize));
    }
    if content_ty >= 0x1000 && f.arg(3) >= 0x1000 {
        items.push(Value::copy_from(content_ty, f.arg(3) as usize));
    }
    if footer_ty >= 0x1000 && f.arg(5) >= 0x1000 {
        items.push(Value::copy_from(footer_ty, f.arg(5) as usize));
    }
    ret_view(f, ViewSpec::Each(items));
}

/// `VSplitView(content:)`: builder (`0..2`), `Content` (`2`).
extern "C" fn vsplit_view_init(f: &mut SwiftFrame) {
    ret_view(f, ViewSpec::Container(build(f, 0, f.arg(2) as usize)));
}

/// `Menu(content:label:)` and `Menu(content:label:primaryAction:)`:
/// content (`0..2`), label (`2..4`), [primaryAction (`4..6`)], `Label` (`4` or `6`).
extern "C" fn menu_content_label(f: &mut SwiftFrame) {
    let label = build(f, 2, f.arg(4) as usize);
    ret_view(f, ViewSpec::Wrapped(label));
}

extern "C" fn menu_content_label_action(f: &mut SwiftFrame) {
    let label = build(f, 2, f.arg(6) as usize);
    let action = owned_closure(f, 4);
    ret_view(f, ViewSpec::Button { label, action, role: None });
}

/// `List(selection:content:)` (both `Binding<SelectionValue?>?`, `Binding<Set<SelectionValue>>?`, and `Binding<SelectionValue>`):
/// generic `Binding` is passed indirectly at `arg(0)`, content builder at `1..3`, `SelectionValue` (`3`), `Content` (`4`).
extern "C" fn list_selection_content(f: &mut SwiftFrame) {
    ret_view(f, ViewSpec::Container(build(f, 1, f.arg(4) as usize)));
}

/// `NavigationSplitView(columnVisibility:sidebar:detail:)`:
/// `&Binding<NavigationSplitViewVisibility>` (`0`), `sidebar` (`1..3`), `detail` (`3..5`), `Sidebar` (`5`), `Detail` (`6`).
extern "C" fn nav_split_view_sidebar_detail(f: &mut SwiftFrame) {
    let sidebar = build(f, 1, f.arg(5) as usize);
    let detail = build(f, 3, f.arg(6) as usize);
    let content = Value::init_with(meta(ANY_VIEW), |buf| unsafe {
        *(buf as *mut u64) = new_box(ViewSpec::Each(vec![sidebar, detail])) as u64;
    });
    ret_view(f, ViewSpec::Stack { axis: Axis::Horizontal, alignment: Alignment { x: 0.0, y: 0.0 }, spacing: Some(0.0), content });
}

/// `Tab(content:label:)` (`Tab<Never, Content, Label>`):
/// `content` (`0..2`), `label` (`2..4`), `Content` (`4`), `Label` (`5`).
extern "C" fn tab_content_label(f: &mut SwiftFrame) {
    let content = build(f, 0, f.arg(4) as usize);
    let label = build(f, 2, f.arg(5) as usize);
    ret_view(f, ViewSpec::Tab { label, content });
}

/// Copies a `Binding<T>` passed by address (`ptr`) when both `ptr` and `val_ty` are valid.
fn copy_selection_binding(ptr: usize, val_ty: usize) -> Option<(Value, usize)> {
    if ptr < 0x1000 || val_ty < 0x1000 {
        return None;
    }
    let b_ty = crate::types::generic(crate::state::BINDING, &[val_ty]);
    Some((Value::copy_from(b_ty, ptr), val_ty))
}

/// `Picker(selection:label:content:)`: selection (`0`), label (`1`), content (`2..4`), `Label` (`4`), `SelectionValue` (`5`), `Content` (`6`).
extern "C" fn picker_selection_label_content(f: &mut SwiftFrame) {
    let label_ty = f.arg(4) as usize;
    let label_ptr = f.arg(1) as usize;
    let label = (label_ty >= 0x1000 && label_ptr >= 0x1000).then(|| Value::copy_from(label_ty, label_ptr));
    let content_ty = f.arg(6) as usize;
    let content = (content_ty >= 0x1000 && f.arg(2) >= 0x1000).then(|| build(f, 2, content_ty));
    let selection = copy_selection_binding(f.arg(0) as usize, f.arg(5) as usize);
    ret_view(f, ViewSpec::Picker { label, content, current: None, selection });
}

/// `Picker(selection:content:label:currentValueLabel:)`:
/// `&Binding` (`0`), `content` (`1..3`), `label` (`3..5`), `currentValueLabel` (`5..7`),
/// `Label` (`7`), `SelectionValue` (`8`), `Content` (`9`), `CurrentValueLabel` (`10`).
extern "C" fn picker_cur_value_label(f: &mut SwiftFrame) {
    let label_ty = f.arg(7) as usize;
    let label = (label_ty >= 0x1000 && f.arg(3) >= 0x1000).then(|| build(f, 3, label_ty));
    let content_ty = f.arg(9) as usize;
    let content = (content_ty >= 0x1000 && f.arg(1) >= 0x1000).then(|| build(f, 1, content_ty));
    let cur_ty = f.arg(10) as usize;
    let current = (cur_ty >= 0x1000 && f.arg(5) >= 0x1000).then(|| build(f, 5, cur_ty));
    let selection = copy_selection_binding(f.arg(0) as usize, f.arg(8) as usize);
    ret_view(f, ViewSpec::Picker { label, content, current, selection });
}

/// `ControlGroup(content:)` / `GroupBox(content:)` / `TabView(content:)`: `content` (`0..2`), `Content` (`2`).
extern "C" fn container_content_0(f: &mut SwiftFrame) {
    ret_view(f, ViewSpec::Container(build(f, 0, f.arg(2) as usize)));
}

fn localized_key_text(f: &SwiftFrame) -> String {
    let key = crate::swift::string_from_words(f.arg(0), f.arg(1));
    let key = crate::values::key_with_arguments(&key, f.arg(3));
    crate::values::localize(&key, None, 0)
}

/// `Label(_ titleKey: LocalizedStringKey, systemImage: String)`: key (`0..4`), name (`4..6`).
extern "C" fn label_key_system_image(f: &mut SwiftFrame) {
    let title = localized_key_text(f);
    let sym = crate::swift::string_from_words(f.arg(4), f.arg(5));
    let label = text_value(&title);
    let icon = Value::init_with(meta(IMAGE), |buf| unsafe {
        *(buf as *mut u64) = new_box(crate::values::ImageBox(
            crate::model::ImageSource::System(sym),
            crate::model::ImageOptions::default(),
        )) as u64;
    });
    ret_view(f, ViewSpec::Label { title: label, icon });
}

/// `Button(_ titleKey: LocalizedStringKey, role: ButtonRole?, action:)`: key (`0..4`), role (`4`), action (`5..7`).
extern "C" fn button_key_role(f: &mut SwiftFrame) {
    let title = localized_key_text(f);
    let role = read_role(f.arg(4));
    let action = owned_closure(f, 5);
    ret_view(f, ViewSpec::Button { label: text_value(&title), action, role });
}

/// `Picker(_ titleKey: LocalizedStringKey, selection: Binding<S>, content:)`:
/// key (`0..4`), `&Binding<S>` (`4`), content (`5..7`), `S` (`7`), `Content` (`8`).
extern "C" fn picker_key_selection(f: &mut SwiftFrame) {
    let title = localized_key_text(f);
    let content_ty = f.arg(8) as usize;
    let content = (content_ty >= 0x1000 && f.arg(5) >= 0x1000).then(|| build(f, 5, content_ty));
    let selection = copy_selection_binding(f.arg(4) as usize, f.arg(7) as usize);
    ret_view(f, ViewSpec::Picker { label: Some(text_value(&title)), content, current: None, selection });
}

/// `ColorPicker(selection:supportsOpacity:label:)`: `Binding<Color>` (`0..3`), bool (`3`), label (`4..6`), `Label` (`6`).
extern "C" fn color_picker_label(f: &mut SwiftFrame) {
    let binding = binding_value(meta(COLOR), &[f.arg(0), f.arg(1), f.arg(2)]);
    let label_ty = f.arg(6) as usize;
    let label = (label_ty >= 0x1000 && f.arg(4) >= 0x1000).then(|| build(f, 4, label_ty));
    ret_view(f, ViewSpec::ColorSwatch { label, color: Some(binding) });
}

/// `ColorPicker(_ titleKey: LocalizedStringKey, selection:supportsOpacity:)`:
/// key (`0..4`), `Binding<Color>` (`4..7`), `supportsOpacity` (`7`).
extern "C" fn color_picker_key(f: &mut SwiftFrame) {
    let title = localized_key_text(f);
    let binding = binding_value(meta(COLOR), &[f.arg(4), f.arg(5), f.arg(6)]);
    ret_view(f, ViewSpec::ColorSwatch { label: Some(text_value(&title)), color: Some(binding) });
}

/// `Slider(...)`: renders a macOS-styled horizontal track + accent fill + thumb.
extern "C" fn slider_control(f: &mut SwiftFrame) {
    use crate::model::{Modifier, Paint, Semantic, ShapeKind};
    let track = Node::Modified(
        Rc::new(Node::Shape {
            kind: ShapeKind::RoundedRectangle(2.0),
            fill: Paint::Semantic(Semantic::Separator),
            stroke: None,
        }),
        Modifier::Frame(Some(120.0), Some(4.0), Alignment::CENTER),
    );
    let fill = Node::Modified(
        Rc::new(Node::Shape {
            kind: ShapeKind::RoundedRectangle(2.0),
            fill: Paint::Semantic(Semantic::Accent),
            stroke: None,
        }),
        Modifier::Frame(Some(60.0), Some(4.0), Alignment { x: 0.0, y: 0.5 }),
    );
    let thumb = Node::Modified(
        Rc::new(Node::Shape {
            kind: ShapeKind::Circle,
            fill: Paint::Rgba([0.92, 0.92, 0.94, 1.0]),
            stroke: Some(1.0),
        }),
        Modifier::Frame(Some(14.0), Some(14.0), Alignment::CENTER),
    );
    let slider = Node::Stack {
        axis: Axis::Depth,
        alignment: Alignment::CENTER,
        spacing: None,
        children: vec![track, fill, thumb],
    };
    ret_view(f, ViewSpec::Node(slider));
}

/// Attempts to read and format a `Binding<Input>` (or `Binding<Input?>`) using `F: ParseableFormatStyle`.
fn format_bound_field_value(
    binding_ptr: usize,
    fmt_ptr: u64,
    fmt_meta: u64,
    parseable_wt: u64,
    optional: bool,
) -> Option<String> {
    if binding_ptr < 0x1000 || fmt_ptr < 0x1000 || fmt_meta < 0x1000 {
        return None;
    }
    let (fs_wt, input_meta_u64) = obuntu_abi_swift::format_style::format_style_input(fmt_meta, parseable_wt)?;
    let input_meta = input_meta_u64 as usize;
    let val_meta = if optional {
        obuntu_abi_swift::metadata::make_optional_metadata(input_meta as *const c_void) as usize
    } else {
        input_meta
    };
    let binding_meta = crate::types::generic(crate::state::BINDING, &[val_meta]);
    let val = Value::init_with(val_meta, |dst| {
        crate::state::binding_read(binding_ptr, binding_meta, dst);
    });
    if optional {
        let is_nil = obuntu_abi_swift::metadata::value_enum_tag_single_payload(
            input_meta as *const c_void,
            val.addr() as *const u8,
            1,
        ) != 0;
        if is_nil {
            return None;
        }
    }
    let s = crate::format::format_with_style(val.addr() as u64, fmt_ptr, fmt_meta, fs_wt);
    let t = s.trim();
    if t.is_empty() { None } else { Some(t.to_owned()) }
}

/// `TextField(value:format:prompt:label:)`: `&Binding` (`0`), `&F` (`1`), `prompt: Text?` (`2..6`),
/// `label` (`6..8`), `Label.Type` (`8`), `F.Type` (`9`), `F: ParseableFormatStyle` (`10`).
fn text_field_formatted_inner(f: &mut SwiftFrame, optional: bool) {
    use crate::model::{Insets, Modifier, Paint, Semantic, TextAttr, TextRun};
    let formatted = format_bound_field_value(f.arg(0) as usize, f.arg(1), f.arg(9), f.arg(10), optional);
    let is_placeholder = formatted.is_none();
    let shown = formatted
        .or_else(|| prompt_text([f.arg(2), f.arg(3), f.arg(4), f.arg(5)]))
        .unwrap_or_default();
    let color = if is_placeholder { Semantic::Secondary } else { Semantic::Primary };
    let text_node = Node::Text(vec![TextRun {
        text: shown,
        attrs: vec![TextAttr::Color(Paint::Semantic(color))],
    }]);
    let box_node = Node::Modified(
        Rc::new(Node::Modified(
            Rc::new(Node::Modified(
                Rc::new(Node::Modified(
                    Rc::new(Node::Modified(
                        Rc::new(text_node),
                        Modifier::Padding(Insets { top: 2.0, leading: 6.0, bottom: 2.0, trailing: 6.0 }),
                    )),
                    Modifier::Frame(Some(56.0), Some(22.0), Alignment { x: 1.0, y: 0.5 }),
                )),
                Modifier::Background(
                    Rc::new(Node::Paint(Paint::Opacity(Box::new(Paint::Semantic(Semantic::Tertiary)), 0.2))),
                    Alignment::CENTER,
                ),
            )),
            Modifier::CornerRadius(5.0),
        )),
        Modifier::Border(Paint::Semantic(Semantic::Separator), 1.0),
    );
    ret_view(f, ViewSpec::Node(box_node));
}

extern "C" fn text_field_formatted(f: &mut SwiftFrame) {
    text_field_formatted_inner(f, false);
}

extern "C" fn text_field_opt_formatted(f: &mut SwiftFrame) {
    text_field_formatted_inner(f, true);
}

/// `Stepper(value:in:step:format:label:onEditingChanged:)`:
/// `&Binding` (`0`), `&ClosedRange` (`1`), `&Stride` (`2`), `&F` (`3`), `label` (`4..6`),
/// `onEditingChanged` (`6..8`), `Label` (`8`), `F` (`9`), `Label: View` (`10`), `F: ParseableFormatStyle` (`11`).
extern "C" fn stepper_formatted(f: &mut SwiftFrame) {
    let text = format_bound_field_value(f.arg(0) as usize, f.arg(3), f.arg(9), f.arg(11), false).unwrap_or_default();
    let label_ty = f.arg(8) as usize;
    let label = (label_ty >= 0x1000 && f.arg(4) >= 0x1000).then(|| build(f, 4, label_ty));
    ret_view(f, ViewSpec::Stepper { label, text });
}

/// `Stepper(value:in:step:onEditingChanged:label:)`:
/// `&Binding` (`0`), `&ClosedRange` (`1`), `&Stride` (`2`), `onEditingChanged` (`3..5`),
/// `label` (`5..7`), `Label` (`7`), `V` (`8`).
/// Unlike the `format:` overload, macOS apps pair this stepper beside their own `TextField`,
/// so it renders its label and stepper arrows without duplicating the value box.
extern "C" fn stepper_label(f: &mut SwiftFrame) {
    let label_ty = f.arg(7) as usize;
    let label = (label_ty >= 0x1000 && f.arg(5) >= 0x1000).then(|| build(f, 5, label_ty));
    ret_view(f, ViewSpec::Stepper { label, text: String::new() });
}

/// `Stepper(_ titleKey: LocalizedStringKey, value:in:step:onEditingChanged:)`: renders its title cleanly.
extern "C" fn stepper_key(f: &mut SwiftFrame) {
    let title = localized_key_text(f);
    ret_view(f, ViewSpec::Stepper { label: Some(text_value(&title)), text: String::new() });
}

/// `TextField(_ titleKey: LocalizedStringKey, value:formatter:onEditingChanged:onCommit:)`: renders a text field.
extern "C" fn text_field_key_formatter(f: &mut SwiftFrame) {
    let title = localized_key_text(f);
    ret_view(f, ViewSpec::Wrapped(text_value(&title)));
}

/// `ProgressView(_ titleKey: LocalizedStringKey)`: indeterminate spinner + label.
extern "C" fn progress_key(f: &mut SwiftFrame) {
    let title = localized_key_text(f);
    ret_view(f, ViewSpec::Wrapped(text_value(&title)));
}

/// `ContentUnavailableView(_ titleKey:, systemImage:, description:)`.
extern "C" fn content_unavailable_key(f: &mut SwiftFrame) {
    let title = localized_key_text(f);
    ret_view(f, ViewSpec::Wrapped(text_value(&title)));
}

/// `AsyncImage(url:scale:transaction:content:)`: renders empty phase safely.
extern "C" fn async_image_init(f: &mut SwiftFrame) {
    ret_view(f, ViewSpec::Node(Node::Empty));
}

/// `AsyncImagePhase.image: Image?` -> nil (0).
extern "C" fn async_image_phase_image(f: &mut SwiftFrame) {
    f.ret1(0);
}

/// Empty placeholder for views not yet laid out (e.g. `Table`, `TableColumn`).
extern "C" fn empty_runtime_view(f: &mut SwiftFrame) {
    ret_view(f, ViewSpec::Node(Node::Empty));
}

/// `TableColumn.width(...)` -> return retained copy of `self` (runtime handle) to `indirect`.
extern "C" fn table_col_passthrough(f: &mut SwiftFrame) {
    if f.indirect >= 0x1000 {
        let h = if f.self_ >= 0x1000 { unsafe { *(f.self_ as *const usize) } } else { 0 };
        if h >= 0x1000 {
            crate::boxes::retain(h);
            unsafe { *(f.indirect as *mut usize) = h };
        } else {
            ret_view(f, ViewSpec::Node(Node::Empty));
        }
    }
}

/// `Table(_ data:, selection: Binding<ID?>, sortOrder:, columns:)`:
/// `&data` (`0`), `&selection` (`1`), `sortOrder` (`2..5`), `columns` (`5..7`),
/// `RowValue` (`7`), `Columns` (`8`), `Data` (`9`).
extern "C" fn table_data_sel_sort(f: &mut SwiftFrame) {
    let rows = collection_elements(f.arg(0) as usize, f.arg(9) as usize, 120);
    let columns = build(f, 5, f.arg(8) as usize);
    ret_view(f, ViewSpec::Table { columns, rows: crate::eval::TableRows::Data(rows) });
}

/// `Table(_ data:, selection: Binding<Set<ID>>, sortOrder:, columns:)`:
/// `&data` (`0`), `selection` (`1..4`), `sortOrder` (`4..7`), `columns` (`7..9`),
/// `RowValue` (`9`), `Columns` (`10`), `Data` (`11`).
extern "C" fn table_data_sel_set_sort(f: &mut SwiftFrame) {
    let rows = collection_elements(f.arg(0) as usize, f.arg(11) as usize, 120);
    let columns = build(f, 7, f.arg(10) as usize);
    ret_view(f, ViewSpec::Table { columns, rows: crate::eval::TableRows::Data(rows) });
}

/// `Table(_ data:, selection: Binding<Set<ID>>, columns:)`:
/// `&data` (`0`), `selection` (`1..4`), `columns` (`4..6`), `RowValue` (`6`), `Columns` (`7`), `Data` (`8`).
extern "C" fn table_data_sel(f: &mut SwiftFrame) {
    let rows = collection_elements(f.arg(0) as usize, f.arg(8) as usize, 120);
    let columns = build(f, 4, f.arg(7) as usize);
    ret_view(f, ViewSpec::Table { columns, rows: crate::eval::TableRows::Data(rows) });
}

/// `Table(selection: Binding<ID?>, columns:, rows:)`:
/// `&selection` (`0`), `columns` (`1..3`), `rows` (`3..5`), `RowValue` (`5`), `Rows` (`6`), `Columns` (`7`).
extern "C" fn table_sel_cols_rows(f: &mut SwiftFrame) {
    let columns = build(f, 1, f.arg(7) as usize);
    let rows = build(f, 3, f.arg(6) as usize);
    ret_view(f, ViewSpec::Table { columns, rows: crate::eval::TableRows::Content(rows) });
}

/// `Table(selection: Binding<Set<ID>>, columns:, rows:)`:
/// `selection` (`0..3`), `columns` (`3..5`), `rows` (`5..7`), `RowValue` (`7`), `Rows` (`8`), `Columns` (`9`).
extern "C" fn table_sel_set_cols_rows(f: &mut SwiftFrame) {
    let columns = build(f, 3, f.arg(9) as usize);
    let rows = build(f, 5, f.arg(8) as usize);
    ret_view(f, ViewSpec::Table { columns, rows: crate::eval::TableRows::Content(rows) });
}

/// `TableColumn(_ title: Text, value: KeyPath, content:)` -> `content` (`5..7`), `Content` (`8`).
extern "C" fn table_col_val_content(f: &mut SwiftFrame) {
    let title = text_from_regs(f, 0);
    let Some(content) = owned_closure(f, 5) else {
        ret_view(f, ViewSpec::Node(Node::Empty));
        return;
    };
    ret_view(f, ViewSpec::TableColumn(crate::eval::TableColSpec::Closure {
        title,
        content,
        cell_meta: f.arg(8) as usize,
    }));
}

/// `TableColumn(_ title: Text, sortUsing:, content:)` -> `content` (`5..7`), `Content` (`9`).
extern "C" fn table_col_sort_content(f: &mut SwiftFrame) {
    let title = text_from_regs(f, 0);
    let Some(content) = owned_closure(f, 5) else {
        ret_view(f, ViewSpec::Node(Node::Empty));
        return;
    };
    ret_view(f, ViewSpec::TableColumn(crate::eval::TableColSpec::Closure {
        title,
        content,
        cell_meta: f.arg(9) as usize,
    }));
}

/// `TableColumn(_ title: Text, value: KeyPath, comparator:, content:)` -> `content` (`6..8`), `Content` (`9`).
extern "C" fn table_col_val_cmp_content(f: &mut SwiftFrame) {
    let title = text_from_regs(f, 0);
    let Some(content) = owned_closure(f, 6) else {
        ret_view(f, ViewSpec::Node(Node::Empty));
        return;
    };
    ret_view(f, ViewSpec::TableColumn(crate::eval::TableColSpec::Closure {
        title,
        content,
        cell_meta: f.arg(9) as usize,
    }));
}

/// `TableColumn(_ title: Text, value: KeyPath<Row, String>, comparator:)` -> `keypath` (`4`).
extern "C" fn table_col_val_str(f: &mut SwiftFrame) {
    let title = text_from_regs(f, 0);
    ret_view(f, ViewSpec::TableColumn(crate::eval::TableColSpec::KeyPath {
        title,
        keypath: f.arg(4) as usize,
    }));
}

/// `TableColumn(_ title: Text, content:)` -> `content` (`4..6`), `Content` (`7`).
extern "C" fn table_col_content(f: &mut SwiftFrame) {
    let title = text_from_regs(f, 0);
    let Some(content) = owned_closure(f, 4) else {
        ret_view(f, ViewSpec::Node(Node::Empty));
        return;
    };
    ret_view(f, ViewSpec::TableColumn(crate::eval::TableColSpec::Closure {
        title,
        content,
        cell_meta: f.arg(7) as usize,
    }));
}

/// `TableRow.init(_ value:)`: `&value` (`0`), `Value.Type` (`1`).
extern "C" fn table_row_init(f: &mut SwiftFrame) {
    let val_ptr = f.arg(0) as usize;
    let val_ty = f.arg(1) as usize;
    if val_ptr >= 0x1000 && val_ty >= 0x1000 {
        ret_view(f, ViewSpec::TableRow(Value::copy_from(val_ty, val_ptr)));
    } else {
        ret_view(f, ViewSpec::Node(Node::Empty));
    }
}

/// `Section(content:header:)` for `TableRowContent`:
/// `content` (`0..2`), `header` (`2..4`), `Content` (`4`), `RowValue` (`5`), `Header` (`6`).
extern "C" fn table_section_hdr(f: &mut SwiftFrame) {
    let content = build(f, 0, f.arg(4) as usize);
    let hdr_ty = f.arg(6) as usize;
    let header = (hdr_ty >= 0x1000 && f.arg(2) >= 0x1000).then(|| build(f, 2, hdr_ty));
    ret_view(f, ViewSpec::TableSection { header, content });
}

/// `Section(_ title: S, content:)` for `TableRowContent`:
/// `&title` (`0`), `content` (`1..3`), `Content` (`3`), `RowValue` (`4`), `S` (`5`).
extern "C" fn table_section_title(f: &mut SwiftFrame) {
    let title = crate::values::read_string_protocol(f.arg(0) as usize, f.arg(5) as usize);
    let content = build(f, 1, f.arg(3) as usize);
    ret_view(f, ViewSpec::TableSection { header: Some(text_value(&title)), content });
}

fn collect_outline(
    data_ptr: usize,
    data_meta: usize,
    kp: usize,
    opt_data_meta: usize,
    depth: usize,
    out: &mut Vec<(Value, usize)>,
) {
    if depth > 4 || out.len() >= 120 {
        return;
    }
    for elem in collection_elements(data_ptr, data_meta, 120) {
        if out.len() >= 120 {
            break;
        }
        let child_opt = Value::init_with(opt_data_meta, |dst| {
            obuntu_abi_swift::keypath::read(kp, elem.addr(), false, dst, opt_data_meta);
        });
        out.push((elem, depth));
        let is_nil = obuntu_abi_swift::metadata::value_enum_tag_single_payload(
            data_meta as *const c_void,
            child_opt.addr() as *const u8,
            1,
        ) != 0;
        if !is_nil {
            collect_outline(child_opt.addr(), data_meta, kp, opt_data_meta, depth + 1, out);
        }
    }
}

/// `OutlineGroup(_ data:, children:)` for `TableRowContent`: `&data` (`0`), `children: KeyPath` (`1`).
extern "C" fn outline_group_table(f: &mut SwiftFrame) {
    let data_ptr = f.arg(0) as usize;
    let kp = f.arg(1) as usize;
    if data_ptr < 0x1000 || kp < 0x1000 || !obuntu_abi_swift::keypath::is_key_path(kp as u64) {
        ret_view(f, ViewSpec::Node(Node::Empty));
        return;
    }
    let opt_data_meta = obuntu_abi_swift::keypath::value_type(kp as u64) as usize;
    let data_meta = if opt_data_meta >= 0x1000 { crate::types::arg(opt_data_meta, 0) } else { 0 };
    if data_meta < 0x1000 {
        ret_view(f, ViewSpec::Node(Node::Empty));
        return;
    }
    let mut rows = Vec::new();
    collect_outline(data_ptr, data_meta, kp, opt_data_meta, 0, &mut rows);
    ret_view(f, ViewSpec::TableOutline(rows));
}

extern "C" fn dismiss_call(_f: &mut SwiftFrame) {
    crate::host::dismiss_current();
}

/// `NSViewRepresentable` default protocol witnesses (`_makeView`, `_makeViewList`, `body`).
extern "C" fn representable_noop(_f: &mut SwiftFrame) {}
crate::swift_fns! {
    "_$s7SwiftUI6VStackV9alignment7spacing7contentACyxGAA19HorizontalAlignmentV_12CoreGraphics7CGFloatVSgxyXEtcfC" => obuntu_sui_v_vstack: vstack_init,
    "_$s7SwiftUI6HStackV9alignment7spacing7contentACyxGAA17VerticalAlignmentV_12CoreGraphics7CGFloatVSgxyXEtcfC" => obuntu_sui_v_hstack: hstack_init,
    "_$s7SwiftUI6ZStackV9alignment7contentACyxGAA9AlignmentV_xyXEtcfC" => obuntu_sui_v_zstack: zstack_init,
    "_$s7SwiftUI10LazyVStackV9alignment7spacing11pinnedViews7contentACyxGAA19HorizontalAlignmentV_12CoreGraphics7CGFloatVSgAA016PinnedScrollableH0VxyXEtcfC" => obuntu_sui_v_lazy_vstack: lazy_vstack_init,
    "_$s7SwiftUI10LazyHStackV9alignment7spacing11pinnedViews7contentACyxGAA17VerticalAlignmentV_12CoreGraphics7CGFloatVSgAA016PinnedScrollableH0VxyXEtcfC" => obuntu_sui_v_lazy_hstack: lazy_hstack_init,
    "_$s7SwiftUI9TupleViewVyACyxGxcfC" => obuntu_sui_v_tuple: tuple_view_init,
    "_$s7SwiftUI5GroupVA2A4ViewRzlE7contentACyxGxyXE_tcfC" => obuntu_sui_v_group: group_init,
    "_$s7SwiftUI7AnyViewVyACxcAA0D0RzlufC" => obuntu_sui_v_any_view: any_view_init,
    "_$s7SwiftUI7DividerVACycfC" => obuntu_sui_v_divider: divider_init,
    "_$s7SwiftUI10ScrollViewV_15showsIndicators7contentACyxGAA4AxisO3SetV_SbxyXEtcfC" => obuntu_sui_v_scroll: scroll_view_init,
    "_$s7SwiftUI4FormV7contentACyxGxyXE_tcfC" => obuntu_sui_v_form: form_init,
    "_$s7SwiftUI4ListVAAs5NeverORszrlE7contentACyAEq_Gq_yXE_tcfC" => obuntu_sui_v_list: list_init,
    "_$s7SwiftUI7ForEachVAASnySiGRszSiRs_AA4ViewR0_rlE_7contentACyADSiq0_GAD_q0_SictcfC" => obuntu_sui_v_foreach_range: for_each_range,
    "_$s7SwiftUI7ForEachVAAE6create_2id7contentACyxq_q0_Gx_s7KeyPathCy7ElementQzq_Gq0_AKctFZ" => obuntu_sui_v_foreach_create_id: for_each_create_id,
    "_$s7SwiftUI7ForEachVA2A4ViewR0_rlE_2id7contentACyxq_q0_Gx_s7KeyPathCy7ElementQzq_Gq0_AKctcfC" => obuntu_sui_v_foreach_id: for_each_id,
    "_$s7SwiftUI7ForEachVA2A15TableRowContentR0_rlE_2id7contentACyxq_q0_Gx_s7KeyPathCy7ElementQzq_Gq0_AKctc0eF5ValueQy0_Rsd__lufC" => obuntu_sui_v_foreach_table_id: for_each_id,
    "_$s7SwiftUI7ForEachVAA7Element_2IDQZRs_s12IdentifiableADRpzrlE6create_7contentACyxq_q0_Gx_q0_AHctFZ" => obuntu_sui_v_foreach_create_ident: for_each_create_identifiable,
    "_$s7SwiftUI7ForEachVAA7Element_2IDQZRs_AA4ViewR0_s12IdentifiableADRpzrlE_7contentACyxq_q0_Gx_q0_AIctcfC" => obuntu_sui_v_foreach_ident: for_each_identifiable,
    "_$s7SwiftUI7ForEachV7contentyq0_7ElementQzcvs" => obuntu_sui_v_foreach_set_content: view_noop,
    "_$s7SwiftUI6ButtonVA2A07DefaultC5LabelVRszrlE4role6actionACyAEGAA0C4RoleV_yyctcfC" => obuntu_sui_v_button_def_role: button_default_role,
    "_$s7SwiftUI8HelpLinkV6anchorACSS_tcfC" => obuntu_sui_v_help_link_anchor: empty_runtime_view,
    "_$s7SwiftUI8HelpLinkV6actionACyyc_tcfC" => obuntu_sui_v_help_link_action: empty_runtime_view,
    "_$s7SwiftUI6LayoutPAAE05_makeC4View4root6inputs4bodyAA01_E7OutputsVAA11_GraphValueVyxG_AA01_E6InputsVAA01_e4ListI0VAA01_J0V_ANtXEtFZ" => obuntu_sui_v_layout_make: view_noop,
    "_$s7SwiftUI6LayoutPAAE11updateCache_8subviewsy0E0Qzz_AA0C8SubviewsVtF" => obuntu_sui_v_layout_update: view_noop,
    "_$s7SwiftUI6LayoutPAAyt5CacheRtzrlE04makeD08subviewsyAA0C8SubviewsV_tF" => obuntu_sui_v_layout_make_cache: view_noop,
    "_$s7SwiftUI6LayoutPAAE16layoutPropertiesAA0cE0VvgZ" => obuntu_sui_v_layout_props: layout_properties_default,
    "_$s7SwiftUI6LayoutPAAE7spacing8subviews5cacheAA11ViewSpacingVAA0C8SubviewsV_5CacheQzztF" => obuntu_sui_v_layout_spacing: layout_spacing_default,
    "_$s7SwiftUI6LayoutPAAE17explicitAlignment2of2in8proposal8subviews5cache12CoreGraphics7CGFloatVSgAA010HorizontalE0V_So6CGRectVAA16ProposedViewSizeVAA0C8SubviewsV5CacheQzztF" => obuntu_sui_v_layout_align_h: layout_explicit_alignment_nil,
    "_$s7SwiftUI6LayoutPAAE17explicitAlignment2of2in8proposal8subviews5cache12CoreGraphics7CGFloatVSgAA08VerticalE0V_So6CGRectVAA16ProposedViewSizeVAA0C8SubviewsV5CacheQzztF" => obuntu_sui_v_layout_align_v: layout_explicit_alignment_nil,
    "_$s7SwiftUI13DismissActionV14callAsFunctionyyF" => obuntu_sui_v_dismiss_call: dismiss_call,
    "_$s7SwiftUI6ButtonV6action5labelACyxGyyc_xyXEtcfC" => obuntu_sui_v_button: button_action_label,
    "_$s7SwiftUI6ButtonV4role6action5labelACyxGAA0C4RoleVSg_yycxyXEtcfC" => obuntu_sui_v_button_role: button_role_action_label,
    "_$s7SwiftUI6ButtonVA2A4TextVRszrlE_6actionACyAEGqd___yyctcSyRd__lufC" => obuntu_sui_v_button_title: button_title,
    "_$s7SwiftUI6ButtonVA2A4TextVRszrlE_4role6actionACyAEGqd___AA0C4RoleVSgyyctcSyRd__lufC" => obuntu_sui_v_button_title_role: button_title_role,
    "_$s7SwiftUI6ButtonVA2A4TextVRszrlE_6actionACyAEGAA18LocalizedStringKeyV_yyctcfC" => obuntu_sui_v_button_key: button_key,
    "_$s7SwiftUI6ToggleV4isOn5labelACyxGAA7BindingVySbG_xyXEtcfC" => obuntu_sui_v_toggle: toggle_label,
    "_$s7SwiftUI6ToggleVA2A4TextVRszrlE_4isOnACyAEGAA18LocalizedStringKeyV_AA7BindingVySbGtcfC" => obuntu_sui_v_toggle_key: toggle_key,
    "_$s7SwiftUI6ToggleVA2A4TextVRszrlE_4isOnACyAEGqd___AA7BindingVySbGtcSyRd__lufC" => obuntu_sui_v_toggle_title: toggle_title,
    "_$s7SwiftUI9TextFieldVA2A0C0VRszrlE_4text6promptACyAEGAA18LocalizedStringKeyV_AA7BindingVySSGAESgtcfC" => obuntu_sui_v_tf_key: text_field_key_prompt,
    "_$s7SwiftUI9TextFieldVA2A0C0VRszrlE_4text6promptACyAEGqd___AA7BindingVySSGAESgtcSyRd__lufC" => obuntu_sui_v_tf_title: text_field_title_prompt,
    "_$s7SwiftUI9TextFieldVA2A0C0VRszrlE_4text16onEditingChanged0F6CommitACyAEGAA18LocalizedStringKeyV_AA7BindingVySSGySbcyyctcfC" => obuntu_sui_v_tf_commit: text_field_key_commit,
    "_$s7SwiftUI9TextFieldV4text6prompt5labelACyxGAA7BindingVySSG_AA0C0VSgxyXEtcfC" => obuntu_sui_v_tf_label: text_field_label,
    "_$s7SwiftUI9TextFieldV4text6prompt4axis5labelACyxGAA7BindingVySSG_AA0C0VSgAA4AxisOxyXEtcfC" => obuntu_sui_v_tf_axis_label: text_field_axis_label,
    "_$s7SwiftUI9TextFieldVA2A0C0VRszrlE_4textACyAEG10Foundation23LocalizedStringResourceV_AA7BindingVySSGtcfC" => obuntu_sui_v_tf_resource: text_field_resource,
    "_$s7SwiftUI9TextFieldV5value6format6prompt5labelACyxGAA7BindingVy11FormatInputQyd__G_qd__AA0C0VSgxyXEtc10Foundation09ParseableJ5StyleRd__SS0J6OutputRtd__lufC" => obuntu_sui_v_tf_val_fmt: text_field_formatted,
    "_$s7SwiftUI9TextFieldV5value6format6prompt5labelACyxGAA7BindingVy11FormatInputQyd__SgG_qd__AA0C0VSgxyXEtc10Foundation09ParseableJ5StyleRd__SS0J6OutputRtd__lufC" => obuntu_sui_v_tf_optval_fmt: text_field_opt_formatted,
    "_$s7SwiftUI11SecureFieldVA2A4TextVRszrlE_4text6promptACyAEGAA18LocalizedStringKeyV_AA7BindingVySSGAESgtcfC" => obuntu_sui_v_sf_key: secure_field_key_prompt,
    "_$s7SwiftUI11SecureFieldVA2A4TextVRszrlE_4text6promptACyAEGqd___AA7BindingVySSGAESgtcSyRd__lufC" => obuntu_sui_v_sf_title: secure_field_title_prompt,
    "_$s7SwiftUI11SecureFieldVA2A4TextVRszrlE_4text8onCommitACyAEGAA18LocalizedStringKeyV_AA7BindingVySSGyyctcfC" => obuntu_sui_v_sf_commit: secure_field_key_commit,
    "_$s7SwiftUI4LinkV11destination5labelACyxG10Foundation3URLV_xyXEtcfC" => obuntu_sui_v_link: link_label,
    "_$s7SwiftUI4LinkVA2A4TextVRszrlE_11destinationACyAEGqd___10Foundation3URLVtcSyRd__lufC" => obuntu_sui_v_link_title: link_title,
    "_$s7SwiftUI12ProgressViewVA2A05EmptyD0VRs_rlEACyA2EGycAERszrlufC" => obuntu_sui_v_progress: progress_indeterminate,
    "_$s7SwiftUI12ProgressViewVA2A05EmptyD0VRs_rlE5labelACyxAEGxyXE_tcfC" => obuntu_sui_v_progress_label: progress_label,
    "_$s7SwiftUI12ProgressViewV5value5totalACyAA05EmptyD0VAGGqd__Sg_qd__tcAGRszAGRs_SBRd__lufC" => obuntu_sui_v_progress_value: progress_value_total,
    "_$s7SwiftUI12ProgressViewV5value5total5label17currentValueLabelACyxq_Gqd__Sg_qd__xyXEq_yXEtcSBRd__lufC" => obuntu_sui_v_progress_value_labels: progress_value_total_labels,
    "_$s7SwiftUI5LabelVA2A4TextVRszAA5ImageVRs_rlE_06systemE0ACyAeGGqd___SStcSyRd__lufC" => obuntu_sui_v_label_system: label_system_image,
    "_$s7SwiftUI5LabelV5title4iconACyxq_GxyXE_q_yXEtcfC" => obuntu_sui_v_label: label_title_icon,
    "_$s7SwiftUI14GeometryReaderV7contentACyxGxAA0C5ProxyVc_tcfC" => obuntu_sui_v_geom_reader: geometry_reader_init,
    "_$s7SwiftUI13GeometryProxyV4sizeSo6CGSizeVvg" => obuntu_sui_v_geom_size: geometry_proxy_size,
    "_$s7SwiftUI13GeometryProxyV14safeAreaInsetsAA04EdgeG0Vvg" => obuntu_sui_v_geom_insets: geometry_proxy_safe_area,
    "_$s7SwiftUI13GeometryProxyV5frame2inSo6CGRectVAA15CoordinateSpaceO_tF" => obuntu_sui_v_geom_frame_space: geometry_proxy_frame,
    "_$s7SwiftUI13GeometryProxyV5frame2inSo6CGRectVx_tAA23CoordinateSpaceProtocolRzlF" => obuntu_sui_v_geom_frame_proto: geometry_proxy_frame,
    "_$s7SwiftUI13GeometryProxyV6bounds2ofSo6CGRectVSgAA20NamedCoordinateSpaceV_tF" => obuntu_sui_v_geom_bounds: geometry_proxy_bounds,
    "_$s7SwiftUI22ContentUnavailableViewV5label11description7actionsACyxq_q0_GxyXE_q_yXEq0_yXEtcfC" => obuntu_sui_v_content_unavailable: content_unavailable_init,
    "_$s7SwiftUI14LabeledContentVA2A4TextVRszAA4ViewR_rlE_7contentACyAEq_G10Foundation23LocalizedStringResourceV_q_yXEtcfC" => obuntu_sui_v_labeled_res_content: labeled_resource_content,
    "_$s7SwiftUI14LabeledContentVA2A4TextVRszAERs_rlE_5valueACyA2EG10Foundation23LocalizedStringResourceV_qd__tcSyRd__lufC" => obuntu_sui_v_labeled_res_value: labeled_resource_value,
    "_$s7SwiftUI14LabeledContentVA2A4ViewRzAaDR_rlE7content5labelACyxq_Gq_yXE_xyXEtcfC" => obuntu_sui_v_labeled_content_label: labeled_content_label,
    "_$s7SwiftUI15DisclosureGroupV10isExpanded7content5labelACyxq_GAA7BindingVySbG_q_ycxyXEtcfC" => obuntu_sui_v_disclosure_expanded: disclosure_group_expanded,
    "_$s7SwiftUI15DisclosureGroupV7content5labelACyxq_Gq_yc_xyXEtcfC" => obuntu_sui_v_disclosure_simple: disclosure_group_simple,
    "_$s7SwiftUI15DisclosureGroupVA2A4TextVRszrlE_7contentACyAEq_Gqd___q_yctcSyRd__lufC" => obuntu_sui_v_disclosure_title: disclosure_group_title,
    "_$s7SwiftUI11ColorPickerV9selection15supportsOpacity5labelACyxGAA7BindingVyAA0C0VG_SbxyXEtcfC" => obuntu_sui_v_color_picker_lbl: color_picker_label,
    "_$s7SwiftUI11ColorPickerVA2A4TextVRszrlE_9selection15supportsOpacityACyAEGAA18LocalizedStringKeyV_AA7BindingVyAA0C0VGSbtcfC" => obuntu_sui_v_color_picker_key: color_picker_key,
    "_$s7SwiftUI7StepperV5value2in4step16onEditingChanged5labelACyxGAA7BindingVyqd__G_SNyqd__G6StrideQyd__ySbcxyXEtcSxRd__lufC" => obuntu_sui_v_stepper_lbl: stepper_label,
    "_$s7SwiftUI7StepperV5value2in4step6format5label16onEditingChangedACyxGAA7BindingVy11FormatInputQyd__G_SNyANGAM_6StrideQYd__qd__xyXEySbctc10Foundation09ParseableM5StyleRd__SBANRQSS0M6OutputRtd__lufC" => obuntu_sui_v_stepper_fmt: stepper_formatted,
    "_$s7SwiftUI6PickerV9selection7content5label17currentValueLabelACyxq_q0_GAA7BindingVyq_G_q0_yXExyXEqd__yXEtcAA4ViewRd__lufC" => obuntu_sui_v_picker_cur_lbl: picker_cur_value_label,
    "_$s7SwiftUI14LabeledContentVA2A4TextVRszAERs_rlE_5value6formatACyA2EG10Foundation23LocalizedStringResourceV_11FormatInputQyd__qd__tcAI0L5StyleRd__SQAMRQSS0L6OutputRtd__lufC" => obuntu_sui_v_labeled_res_fmt: empty_runtime_view,
    "_$s7SwiftUI7TabViewV7contentACys5NeverOAA0C14ContentBuilderV0G0VyAF_qd__GGqd__yXE_tcAFRszAKRs_AA0cG0Rd__lufC" => obuntu_sui_v_tab_view_modern: tab_view_modern,
    "_$s7SwiftUI6SliderV5value2in12neutralValue13enabledBounds5label07currentG5Label07minimumgL007maximumgL05ticks16onEditingChangedACyxq_GAA7BindingVyqd__G_SNyqd__Gqd__SgARSgxyXEqd_0_yXEq_yXEq_yXEqd_1_yXEySbctc0G0Qyd_1_Rsd__AA4ViewRd_0_AA0C11TickContentRd_1_SB6StrideRpd__r1_lufC" => obuntu_sui_v_slider_ticks: slider_control,
    "_$s7SwiftUI7SectionV6create10isExpanded7content6header6footerACyxq_q0_GAA7BindingVySbGSg_q_xq0_tFZ" => obuntu_sui_v_section_create: section_create,
    "_$s7SwiftUI10VSplitViewV7contentACyxGxyXE_tcfC" => obuntu_sui_v_vsplit_view: vsplit_view_init,
    "_$s7SwiftUI4MenuV7content5labelACyxq_Gq_yXE_xyXEtcfC" => obuntu_sui_v_menu: menu_content_label,
    "_$s7SwiftUI4MenuV7content5label13primaryActionACyxq_Gq_yXE_xyXEyyctcfC" => obuntu_sui_v_menu_action: menu_content_label_action,
    "_$s7SwiftUI4ListV9selection7contentACyxq_GAA7BindingVyxSgGSg_q_yXEtcfC" => obuntu_sui_v_list_sel: list_selection_content,
    "_$s7SwiftUI4ListV9selection7contentACyxq_GAA7BindingVyxG_q_yXEtcfC" => obuntu_sui_v_list_sel_nonopt: list_selection_content,
    "_$s7SwiftUI4ListV9selection7contentACyxq_GAA7BindingVyShyxGGSg_q_yXEtcfC" => obuntu_sui_v_list_sel_set: list_selection_content,
    "_$s7SwiftUI19NavigationSplitViewV16columnVisibility7sidebar6detailACyxAA05EmptyE0Vq0_GAA7BindingVyAA0cdeG0VG_xyXEq0_yXEtcAHRs_rlufC" => obuntu_sui_v_nav_split_vis: nav_split_view_sidebar_detail,
    "_$s7SwiftUI3TabVAAs5NeverORszAA4ViewR_AaFR0_rlE7content5labelACyAEq_q0_Gq_yXE_q0_yXEtcfC" => obuntu_sui_v_tab_content_lbl: tab_content_label,
    "_$s7SwiftUI12TimelineViewVA2A0D0R_rlE_7contentACyxq_Gx_q_AC7ContextVyxq__GctcfC" => obuntu_sui_v_timeline: empty_runtime_view,
    "_$s7SwiftUI12ControlGroupV7contentACyxGxyXE_tcfC" => obuntu_sui_v_control_group: container_content_0,
    "_$s7SwiftUI8GroupBoxVA2A9EmptyViewVRszrlE7contentACyAEq_Gq_yXE_tcfC" => obuntu_sui_v_group_box: container_content_0,
    "_$s7SwiftUI7TabViewVAASiRszrlE7contentACySiq_Gq_yXE_tcfC" => obuntu_sui_v_tab_view: tab_view_legacy,
    "_$s7SwiftUI5LabelVA2A4TextVRszAA5ImageVRs_rlE_06systemE0ACyAeGGAA18LocalizedStringKeyV_SStcfC" => obuntu_sui_v_label_key_sys: label_key_system_image,
    "_$s7SwiftUI6ButtonVA2A4TextVRszrlE_4role6actionACyAEGAA18LocalizedStringKeyV_AA0C4RoleVSgyyctcfC" => obuntu_sui_v_button_key_role: button_key_role,
    "_$s7SwiftUI6PickerVA2A4TextVRszrlE_9selection7contentACyAEq_q0_GAA18LocalizedStringKeyV_AA7BindingVyq_Gq0_yXEtcfC" => obuntu_sui_v_picker_key: picker_key_selection,
    "_$s7SwiftUI7StepperVA2A4TextVRszrlE_5value2in4step16onEditingChangedACyAEGAA18LocalizedStringKeyV_AA7BindingVyqd__GSNyqd__G6StrideQyd__ySbctcSxRd__lufC" => obuntu_sui_v_stepper_key: stepper_key,
    "_$s7SwiftUI9TextFieldVA2A0C0VRszrlE_5value9formatter16onEditingChanged0G6CommitACyAEGAA18LocalizedStringKeyV_AA7BindingVyqd__GSo11NSFormatterCySbcyyctclufC" => obuntu_sui_v_tf_formatter: text_field_key_formatter,
    "_$s7SwiftUI12ProgressViewVA2A05EmptyD0VRs_rlEyACyAA4TextVAEGAA18LocalizedStringKeyVcAGRszrlufC" => obuntu_sui_v_progress_key: progress_key,
    "_$s7SwiftUI22ContentUnavailableViewVA2A5LabelVyAA4TextVAA5ImageVGRszAGSgRs_AA05EmptyE0VRs0_rlE_06systemH011descriptionACyAjkMGAA18LocalizedStringKeyV_SSAKtcfC" => obuntu_sui_v_cuv_key: content_unavailable_key,
    "_$s7SwiftUI10AsyncImageV3url5scale11transaction7contentACyxG10Foundation3URLVSg_12CoreGraphics7CGFloatVAA11TransactionVxAA0cD5PhaseOctcfC" => obuntu_sui_v_async_img: async_image_init,
    "_$s7SwiftUI15AsyncImagePhaseO5imageAA0D0VSgvg" => obuntu_sui_v_async_img_phase: async_image_phase_image,
    "_$s7SwiftUI6PickerV9selection5label7contentACyxq_q0_GAA7BindingVyq_G_xq0_yXEtcfC" => obuntu_sui_v_picker: picker_selection_label_content,
    "_$s7SwiftUI5TableV_9selection9sortOrder7columnsACyxAA0C14ForEachContentVyqd__Gq0_Gqd___AA7BindingVy2IDQzSgGALySayqd_0_GGq0_yXEtcAIRs_SkRd__10Foundation14SortComparatorRd_0_7ElementQyd__0C8RowValueRt0_8ComparedQyd_0_AVRSr0_lufC" => obuntu_sui_v_table: table_data_sel_sort,
    "_$s7SwiftUI5TableV_9selection9sortOrder7columnsACyxAA0C14ForEachContentVyqd__Gq0_Gqd___AA7BindingVyShy2IDQzGGALySayqd_0_GGq0_yXEtcAIRs_SkRd__10Foundation14SortComparatorRd_0_7ElementQyd__0C8RowValueRt0_8ComparedQyd_0_AVRSr0_lufC" => obuntu_sui_v_table_set_sort: table_data_sel_set_sort,
    "_$s7SwiftUI5TableV_9selection7columnsACyxAA0C14ForEachContentVyqd__Gq0_Gqd___AA7BindingVyShy2IDQzGGq0_yXEtcAHRs_SkRd__7ElementQyd__0C8RowValueRt0_lufC" => obuntu_sui_v_table_set: table_data_sel,
    "_$s7SwiftUI5TableV9selection7columns4rowsACyxq_q0_GAA7BindingVy2IDQzSgG_q0_yXEq_yXEtcfC" => obuntu_sui_v_table_rows_opt: table_sel_cols_rows,
    "_$s7SwiftUI5TableV9selection7columns4rowsACyxq_q0_GAA7BindingVyShy2IDQzGG_q0_yXEq_yXEtcfC" => obuntu_sui_v_table_rows_set: table_sel_set_cols_rows,
    "_$s7SwiftUI11TableColumnVAA10Foundation17KeyPathComparatorVyxGRs_AA4TextVRs1_rlE_5value7contentACyxAGq0_AIGAI_s0fG0Cyxqd__Gq0_xctcSLRd__lufC" => obuntu_sui_v_table_col1: table_col_val_content,
    "_$s7SwiftUI11TableColumnVAA8ComparedQy_RszAA4TextVRs1_rlE_9sortUsing7contentACyxq_q0_AGGAG_q_q0_xctcfC" => obuntu_sui_v_table_col2: table_col_sort_content,
    "_$s7SwiftUI11TableColumnVAA10Foundation17KeyPathComparatorVyxGRs_AA4TextVRs1_rlE_5value10comparator7contentACyxAGq0_AIGAI_s0fG0Cyxqd__Gqd_0_q0_xctc8ComparedQyd_0_Rsd__AD04SortH0Rd_0_r0_lufC" => obuntu_sui_v_table_col3: table_col_val_cmp_content,
    "_$s7SwiftUI11TableColumnVAA10Foundation17KeyPathComparatorVyxGRs_AA4TextVRs1_rlE_5value10comparatorACyxAg2IGAI_s0fG0CyxSSGSSADE08StandardH0VtcAIRs0_rlufC" => obuntu_sui_v_table_col4: table_col_val_str,
    "_$s7SwiftUI11TableColumnVAAs5NeverORs_AA4TextVRs1_rlE_7contentACyxAEq0_AGGAG_q0_xctcfC" => obuntu_sui_v_table_col5: table_col_content,
    "_$s7SwiftUI11TableColumnV5width3min5ideal3maxACyxq_q0_q1_G12CoreGraphics7CGFloatVSg_A2LtF" => obuntu_sui_v_table_col_w_flex: table_col_passthrough,
    "_$s7SwiftUI11TableColumnV5widthyACyxq_q0_q1_G12CoreGraphics7CGFloatVSgF" => obuntu_sui_v_table_col_w: table_col_passthrough,
    "_$s7SwiftUI8TableRowVyACyxGxcfC" => obuntu_sui_v_table_row: table_row_init,
    "_$s7SwiftUI7SectionVA2A15TableRowContentRzAaDR_AaDR0_rlE7content6headerACyAA0d6HeadereF0Vyqd__qd_0_Gq_AA05EmptydeF0Vyqd__GGq_yXE_qd_0_yXEtcAIRszALRs0_0dE5ValueQy_Rsd__AA4ViewRd_0_r0_lufC" => obuntu_sui_v_table_section_hdr: table_section_hdr,
    "_$s7SwiftUI7SectionVA2A15TableRowContentRzAaDR_AaDR0_rlE_7contentACyAA0d6HeadereF0Vyqd__AA4TextVGq_AA05EmptydeF0Vyqd__GGqd_0__q_yXEtcAJRszAMRs0_0dE5ValueQy_Rsd__SyRd_0_r0_lufC" => obuntu_sui_v_table_section_title: table_section_title,
    "_$s7SwiftUI12OutlineGroupVAA7Element_2IDQZRs_AA15TableRowContentR0_q1_Rs0_q2_Rs1_0gH5ValueQy0_ADRtzrlE_8childrenACyxq_AA0gH0Vyqd__GA2NGx_s7KeyPathCyqd__xSgGtcAEQyd__Rs_ANRs0_ANRs1_ANRs2_s12IdentifiableRd__AJRsd__lufC" => obuntu_sui_v_outline_group_table: outline_group_table,
    "_$s7SwiftUI19NSViewRepresentablePAAE9_makeView4view6inputsAA01_F7OutputsVAA11_GraphValueVyxG_AA01_F6InputsVtFZ" => obuntu_sui_v_nsvr_make: representable_noop,
    "_$s7SwiftUI19NSViewRepresentablePAAE13_makeViewList4view6inputsAA01_fG7OutputsVAA11_GraphValueVyxG_AA01_fG6InputsVtFZ" => obuntu_sui_v_nsvr_makelist: representable_noop,
    "_$s7SwiftUI19NSViewRepresentablePAAE4bodys5NeverOvg" => obuntu_sui_v_nsvr_body: representable_noop,
}

pub fn register(syms: &mut HashMap<&'static str, usize>) {
    register_swift_fns(syms);
    let _ = read_alignment;
}
