//! Zero-dependency Rust proc-macro for cross-platform Windows ABI calling conventions:
//! - On `x86_64` (Linux & Windows): keeps `extern "win64"` verbatim (zero overhead).
//! - On `aarch64` / non-`x86_64` (OSmund Mobile ARM64): rewrites `extern "win64"` to
//!   `extern "C"` (matching Windows ARM64 AAPCS64 calling convention).

extern crate proc_macro;

use proc_macro::{Group, Literal, TokenStream, TokenTree};

fn rewrite_win64_to_c(stream: TokenStream) -> TokenStream {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        if let TokenTree::Ident(ref id) = tokens[i] {
            if id.to_string() == "extern" && i + 1 < tokens.len() {
                if let TokenTree::Literal(ref lit) = tokens[i + 1] {
                    if lit.to_string() == "\"win64\"" {
                        out.push(tokens[i].clone());
                        let mut c_lit = Literal::string("C");
                        c_lit.set_span(lit.span());
                        out.push(TokenTree::Literal(c_lit));
                        i += 2;
                        continue;
                    }
                }
            }
        }
        match &tokens[i] {
            TokenTree::Group(g) => {
                let mut ng = Group::new(g.delimiter(), rewrite_win64_to_c(g.stream()));
                ng.set_span(g.span());
                out.push(TokenTree::Group(ng));
            }
            other => out.push(other.clone()),
        }
        i += 1;
    }
    out.into_iter().collect()
}

/// Emits two mutually-exclusive `#[cfg]` copies of the annotated module or item:
/// - `#[cfg(target_arch = "x86_64")]`: verbatim `extern "win64"`
/// - `#[cfg(not(target_arch = "x86_64"))]`: rewritten `extern "C"` (ARM64 AAPCS64)
#[proc_macro_attribute]
pub fn win_abi_mod(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let cfg_x64: TokenStream = "#[cfg(target_arch = \"x86_64\")]".parse().unwrap();
    let cfg_other: TokenStream = "#[cfg(not(target_arch = \"x86_64\"))]".parse().unwrap();
    let mut out = TokenStream::new();
    out.extend(cfg_x64);
    out.extend(item.clone());
    out.extend(cfg_other);
    out.extend(rewrite_win64_to_c(item));
    out
}
