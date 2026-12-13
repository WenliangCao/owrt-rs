//! Requested Rust heap retained by the real Registry, not process RSS/PSS.
//! The fixture includes object and path indexes plus one shared empty type.
//! Allocator rounding, libc internals, socket buffers and daemon clients are
//! outside this diagnostic. Do not use this instrumented binary for timing.
#![allow(dead_code)]
#[path = "../src/obj.rs"]
mod obj;
#[path = "../src/sys.rs"]
mod sys;

mod heap_support;

fn path(index: u32, len: usize) -> Vec<u8> {
    let mut bytes = vec![b'x'; len];
    let number = format!("{index:08}");
    bytes[..8].copy_from_slice(number.as_bytes());
    bytes
}

fn main() {
    println!("objects,path_bytes,retained_requested_bytes,construction_peak_requested_bytes");
    // Warm up formatting/HashMap initialization before measuring the fixture.
    drop(path(0, 16));
    drop(obj::Registry::default());
    for len in [16, 64, 256] {
        for count in [1u32, 64, 128, 512] {
            let baseline = heap_support::live();
            heap_support::reset_peak();
            let mut r = obj::Registry::default();
            r.types.insert(
                2048,
                obj::ObjType {
                    refcount: 0,
                    methods: Vec::new(),
                },
            );
            for i in 0..count {
                r.create(Some(obj::Signature::Existing(2048)), Some(4096 + i))
                    .unwrap();
                assert!(r.set_path(4096 + i, &path(i, len)));
            }
            let retained = heap_support::live() - baseline;
            let peak = heap_support::peak() - baseline;
            for i in 0..count {
                assert_eq!(r.by_path(&path(i, len)), Some(4096 + i));
            }
            // A path snapshot must remain valid across deletion and index
            // destruction; releasing all owners must return heap to baseline.
            let held = r.get(4096).unwrap().path.clone().unwrap();
            drop(r.destroy(4096).unwrap());
            assert!(r.by_path(&held).is_none());
            assert_eq!(&held[..], path(0, len).as_slice());
            drop(r);
            assert_eq!(&held[..], path(0, len).as_slice());
            drop(held);
            assert_eq!(
                heap_support::live(),
                baseline,
                "registry allocations retained after drop"
            );
            println!("{count},{len},{retained},{peak}");
        }
    }
}
