//! ADD_OBJECT registration with named root credentials and allocation-call diagnostics. Requested Rust
//! heap only, not RSS/PSS, allocator internals, code or kernel buffers.
#![allow(dead_code)]
#[path = "../src/acl.rs"]
mod acl;
#[path = "../src/client.rs"]
mod client;
mod heap_support;
#[path = "../src/obj.rs"]
mod obj;
mod registration_fixture;
#[path = "../src/server.rs"]
mod server;
#[path = "../src/sys.rs"]
mod sys;

fn main() {
    registration_fixture::measure(registration_fixture::Fixture::NamedRoot);
}
