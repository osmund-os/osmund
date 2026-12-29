//! Non-Unix (Windows) `CFMessagePort` registration delegating directly to
//! `obuntu_abi_darwin::message_port` (Windows Named Pipes / in-process registry).

use std::collections::HashMap;

pub fn register(syms: &mut HashMap<&'static str, usize>) {
    obuntu_abi_darwin::message_port::register(syms);
}
