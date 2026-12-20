//! Objects, object types and subscriptions.
//!
//! The C daemon links these with pointers; here everything is addressed by id
//! so the graph stays acyclic and checkable. List order matters and is
//! preserved: libubox `list_add` inserts at the head, so `subscribers`,
//! `targets` and a client's object list all iterate in reverse insertion
//! order, and the path index is a byte-ordered map (avl_strcmp).

use std::collections::BTreeMap;
use std::collections::{hash_map::Entry, HashMap};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::rc::Rc;

/// Randomized 1-multiply hasher for ubus u32 IDs (clients, objects, types).
/// Preserves per-map randomization while eliminating SipHash overhead on hot
/// 4-byte integer lookups.
/// Safe without SipHash because ubusd itself allocates all u32 IDs; peers cannot choose keys.
#[derive(Clone, Copy)]
pub struct FastU32BuildHasher {
    seed: u64,
}

impl Default for FastU32BuildHasher {
    fn default() -> Self {
        let seed = RandomState::new().hash_one(0x9e37_79b9_7f4a_7c15u64) | 1;
        Self { seed }
    }
}

pub struct FastU32Hasher {
    seed: u64,
    state: u64,
}

impl BuildHasher for FastU32BuildHasher {
    type Hasher = FastU32Hasher;

    #[inline]
    fn build_hasher(&self) -> Self::Hasher {
        FastU32Hasher {
            seed: self.seed,
            state: self.seed,
        }
    }
}

impl Hasher for FastU32Hasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.state
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = self.state;
        for &b in bytes {
            h = (h ^ u64::from(b)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
        self.state = h ^ (h >> 32);
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        let x = (u64::from(i) ^ self.seed).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.state = x ^ (x >> 32);
    }
}

pub type IdMap<V> = HashMap<u32, V, FastU32BuildHasher>;

/// Ids below this are reserved for the built-in system objects.
pub const SYSTEM_OBJECT_MAX: u32 = 1024;
pub const SYSTEM_OBJECT_EVENT: u32 = 1;
pub const SYSTEM_OBJECT_ACL: u32 = 2;
pub const SYSTEM_OBJECT_MONITOR: u32 = 3;

/// One validated method: the canonical blobmsg attribute C emits on lookup.
/// The ACL name is read from that same blob so registration does not retain a
/// second allocation for identical bytes.
pub struct Method {
    blob: Vec<u8>,
}

/// A method attribute's declared name is missing, truncated or unterminated.
#[derive(Debug)]
pub struct InvalidMethodName;

impl std::fmt::Display for InvalidMethodName {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.write_str("method attribute lacks a complete NUL-terminated name")
    }
}

impl std::error::Error for InvalidMethodName {}

impl TryFrom<Vec<u8>> for Method {
    type Error = InvalidMethodName;

    /// Validate the name extent before retaining canonical signature bytes.
    ///
    /// # Errors
    /// Returns [`InvalidMethodName`] for missing length bytes or a missing name terminator.
    fn try_from(blob: Vec<u8>) -> Result<Self, Self::Error> {
        let header = blob.get(4..6).ok_or(InvalidMethodName)?;
        let length = usize::from(u16::from_be_bytes([header[0], header[1]]));
        if blob.get(6 + length) != Some(&0) {
            return Err(InvalidMethodName);
        }
        Ok(Self { blob })
    }
}

impl Method {
    /// `blob` must be a validated, canonical method attribute.
    ///
    /// # Panics
    /// Panics if the attribute does not contain its complete, terminated name.
    pub fn new(blob: Vec<u8>) -> Self {
        Self::try_from(blob).expect("canonical method name must fit and end in NUL")
    }

    /// Borrow the canonical signature without allowing its name bounds to change.
    pub fn as_bytes(&self) -> &[u8] {
        &self.blob
    }

    pub fn name(&self) -> &[u8] {
        let len = u16::from_be_bytes([self.blob[4], self.blob[5]]) as usize;
        &self.blob[6..6 + len]
    }
}

/// A registration either names an existing type or contributes all the
/// methods for a new one. Absence of either is represented by None.
pub enum Signature {
    Existing(u32),
    Defined(Vec<Method>),
}

pub struct ObjType {
    pub refcount: u32,
    pub methods: Vec<Method>,
}

pub struct Object {
    pub type_id: Option<u32>,
    /// Registered path, without the trailing NUL. `None` for anonymous objects.
    pub path: Option<Rc<[u8]>>,
    /// Owning client id; `None` for the three built-in system objects.
    pub client: Option<u32>,
    // Store both sides in insertion order. Mutate them only as a pair;
    // observers and teardown still see newest first (libubox list_add).
    subscribers: Vec<u32>,
    targets: Vec<u32>,
    pub invoke_seq: u16,
    pub has_patterns: bool,
    pub event_seen: u32,
}

impl Object {
    fn new(type_id: Option<u32>) -> Self {
        Object {
            type_id,
            path: None,
            client: None,
            subscribers: Vec::new(),
            targets: Vec::new(),
            invoke_seq: 0,
            has_patterns: false,
            event_seen: 0,
        }
    }

    pub fn subscribers(&self) -> impl Iterator<Item = u32> + '_ {
        self.subscribers.iter().rev().copied()
    }

    pub fn subscriber_count(&self) -> usize {
        self.subscribers.len()
    }

    pub fn newest_target(&self) -> Option<u32> {
        self.targets.last().copied()
    }
}

#[derive(Default)]
pub struct Registry {
    pub objects: IdMap<Object>,
    pub types: IdMap<ObjType>,
    /// path -> object id, ordered by strcmp so lookup can walk prefixes.
    pub paths: BTreeMap<Rc<[u8]>, u32>,
}

impl Registry {
    /// Allocate an id that is free in `taken`, at least SYSTEM_OBJECT_MAX.
    pub fn alloc_id<F>(exists: F) -> u32
    where
        F: Fn(u32) -> bool,
    {
        loop {
            let id = crate::sys::random_id(SYSTEM_OBJECT_MAX);
            if !exists(id) {
                return id;
            }
        }
    }

    fn new_type(types: &mut IdMap<ObjType>, methods: Vec<Method>) -> u32 {
        loop {
            let id = crate::sys::random_id(SYSTEM_OBJECT_MAX);
            if let Entry::Vacant(slot) = types.entry(id) {
                slot.insert(ObjType {
                    refcount: 1,
                    methods,
                });
                return id;
            }
        }
    }

    fn unref_type(&mut self, id: u32) {
        if let Entry::Occupied(mut slot) = self.types.entry(id) {
            let t = slot.get_mut();
            t.refcount -= 1;
            if t.refcount == 0 {
                slot.remove();
            }
        }
    }

    /// Create an object with a fresh random id (or the given fixed id, for the
    /// three system objects). Claim the type only once a slot is available.
    /// An unknown type results in a typeless object, as in ubusd_create_object.
    pub fn create(
        &mut self,
        signature: Option<Signature>,
        fixed_id: Option<u32>,
    ) -> std::io::Result<u32> {
        loop {
            let id = match fixed_id {
                Some(id) => id,
                None => crate::sys::random_id(SYSTEM_OBJECT_MAX),
            };
            match self.objects.entry(id) {
                Entry::Occupied(_) if fixed_id.is_some() => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::AlreadyExists,
                        "object id in use",
                    ));
                }
                Entry::Occupied(_) => continue,
                Entry::Vacant(slot) => {
                    let type_id = match signature {
                        Some(Signature::Existing(id)) => self.types.get_mut(&id).map(|t| {
                            t.refcount += 1;
                            id
                        }),
                        Some(Signature::Defined(methods)) => {
                            Some(Self::new_type(&mut self.types, methods))
                        }
                        None => None,
                    };
                    slot.insert(Object::new(type_id));
                    return Ok(id);
                }
            }
        }
    }

    pub fn get(&self, id: u32) -> Option<&Object> {
        self.objects.get(&id)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Object> {
        self.objects.get_mut(&id)
    }

    pub fn by_path(&self, path: &[u8]) -> Option<u32> {
        self.paths.get(path).copied()
    }

    /// Bind an unclaimed path to an existing, unnamed object.
    /// Returns false without mutation if the object is missing or either side is bound.
    pub fn set_path(&mut self, id: u32, path: &[u8]) -> bool {
        let Some(obj) = self.objects.get_mut(&id) else {
            return false;
        };
        if obj.path.is_some() || self.paths.contains_key(path) {
            return false;
        }
        // Both indexes own the same immutable bytes. The single-threaded
        // registry needs neither atomics nor a second path allocation.
        let path: Rc<[u8]> = path.into();
        self.paths.insert(path.clone(), id);
        obj.path = Some(path);
        true
    }

    fn endpoints(&mut self, subscriber: u32, target: u32) -> Option<(&mut Object, &mut Object)> {
        if subscriber == target {
            return None;
        }
        let [source, destination] = self.objects.get_disjoint_mut([&subscriber, &target]);
        Some((source?, destination?))
    }

    /// Duplicate subscriptions are distinct. Only the first activates the target.
    pub fn subscribe(&mut self, subscriber: u32, target: u32) -> bool {
        let Some((source, destination)) = self.endpoints(subscriber, target) else {
            return false;
        };
        let first = destination.subscribers.is_empty();
        source.targets.push(target);
        destination.subscribers.push(subscriber);
        first
    }

    /// Remove one newest matching pair. Distinguish an absent subscription
    /// from a successful removal that leaves the target active.
    pub fn unsubscribe(&mut self, subscriber: u32, target: u32) -> Option<bool> {
        let (source, destination) = self.endpoints(subscriber, target)?;
        let outgoing = source.targets.iter().rposition(|&id| id == target)?;
        let incoming = destination
            .subscribers
            .iter()
            .rposition(|&id| id == subscriber)?;
        source.targets.remove(outgoing);
        destination.subscribers.remove(incoming);
        Some(destination.subscribers.is_empty())
    }

    /// Refuse to detach an object while either side still needs notification.
    pub fn destroy(&mut self, id: u32) -> Option<Object> {
        let Entry::Occupied(slot) = self.objects.entry(id) else {
            return None;
        };
        if !slot.get().targets.is_empty() || !slot.get().subscribers.is_empty() {
            return None;
        }
        let obj = slot.remove();
        if let Some(p) = &obj.path {
            self.paths.remove(p);
        }
        if let Some(t) = obj.type_id {
            self.unref_type(t);
        }
        Some(obj)
    }
}

/// C strings on the wire stop at the first NUL; blob strings also carry a
/// trailing NUL. Both are dropped here so keys compare like strcmp.
pub fn cstr_bytes(raw: &[u8]) -> &[u8] {
    match raw.iter().position(|&b| b == 0) {
        Some(i) => &raw[..i],
        None => raw,
    }
}

/// `ubus_strmatch_len`: the number of leading bytes two C strings share, and
/// whether they are equal. Both slices are NUL-free.
pub fn strmatch_len(a: &[u8], b: &[u8]) -> (bool, usize) {
    let mut i = 0;
    while i < a.len() && i < b.len() && a[i] == b[i] {
        i += 1;
    }
    let full = i == a.len() && i == b.len();
    (full, i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn method_name_preserves_binary_bytes_inside_its_validated_extent() {
        let bytes = [0x82, 0, 0, 12, 0, 3, b'p', 0xff, b'g', 0, 0, 0];
        let method = Method::new(bytes.to_vec());
        assert_eq!(method.name(), &[b'p', 0xff, b'g']);
        assert_eq!(method.as_bytes(), bytes);
    }

    #[test]
    fn method_constructor_rejects_a_name_beyond_its_storage() {
        for bytes in [
            vec![],
            vec![0x82, 0, 0, 8, 0, 4, b'x', 0],
            vec![0x82, 0, 0, 8, 0, 1, b'x', b'y'],
        ] {
            assert!(Method::try_from(bytes).is_err());
        }
    }

    #[test]
    fn strmatch_matches_c_semantics() {
        assert_eq!(strmatch_len(b"network", b"network"), (true, 7));
        assert_eq!(strmatch_len(b"network.interface", b"network"), (false, 7));
        assert_eq!(strmatch_len(b"net", b"network"), (false, 3));
        assert_eq!(strmatch_len(b"", b""), (true, 0));
        assert_eq!(strmatch_len(b"a", b"b"), (false, 0));
    }

    #[test]
    fn cstr_stops_at_nul() {
        assert_eq!(cstr_bytes(b"path\0"), b"path");
        assert_eq!(cstr_bytes(b"a\0b\0"), b"a");
        assert_eq!(cstr_bytes(b"none"), b"none");
    }

    #[test]
    fn failed_path_binding_preserves_both_registry_indexes() {
        let mut registry = Registry::default();
        assert!(!registry.set_path(2000, b"missing"));
        assert!(registry.by_path(b"missing").is_none());
        registry.objects.insert(2000, Object::new(None));
        assert!(registry.set_path(2000, b"original"));
        assert!(!registry.set_path(2000, b"replacement"));
        registry.objects.insert(3000, Object::new(None));
        assert!(!registry.set_path(3000, b"original"));
        assert!(registry.get(3000).unwrap().path.is_none());
        assert_eq!(registry.by_path(b"original"), Some(2000));
        assert!(registry.by_path(b"replacement").is_none());
        registry.destroy(2000).unwrap();
        assert!(registry.paths.is_empty());
    }

    #[test]
    fn subscriptions_are_paired_newest_first_and_reversible() {
        let mut r = Registry::default();
        for id in [10u32, 11, 12] {
            r.objects.insert(id, Object::new(None));
        }
        for (a, b) in [(11, 11), (11, 99), (99, 10)] {
            assert!(!r.subscribe(a, b));
            assert_eq!(r.unsubscribe(a, b), None);
        }
        assert!(r.get(10).unwrap().subscribers.is_empty());
        assert!(r.get(11).unwrap().targets.is_empty());
        assert!(r.subscribe(11, 10));
        assert!(!r.subscribe(12, 10));
        assert!(!r.subscribe(11, 10));
        assert_eq!(
            r.get(10).unwrap().subscribers().collect::<Vec<_>>(),
            [11, 12, 11]
        );
        assert_eq!(r.get(11).unwrap().targets, [10, 10]);
        assert!(r.destroy(11).is_none());
        assert!(r.destroy(10).is_none());
        assert_eq!(r.unsubscribe(11, 10), Some(false));
        assert_eq!(
            r.get(10).unwrap().subscribers().collect::<Vec<_>>(),
            [12, 11]
        );
        assert_eq!(r.get(11).unwrap().targets, [10]);
        assert_eq!(r.unsubscribe(12, 10), Some(false));
        assert_eq!(r.unsubscribe(11, 10), Some(true));
        assert_eq!(r.unsubscribe(11, 10), None);
        assert!(r.get(10).unwrap().subscribers.is_empty());
        assert!(r.get(11).unwrap().targets.is_empty());
        assert!(r.destroy(11).is_some());
        assert!(r.destroy(10).is_some());
    }

    #[test]
    fn types_are_claimed_only_for_live_objects() {
        let mut r = Registry::default();
        let a = r
            .create(Some(Signature::Defined(Vec::new())), Some(4000))
            .unwrap();
        let t = r.get(a).unwrap().type_id.unwrap();
        for signature in [Signature::Existing(t), Signature::Defined(Vec::new())] {
            let err = r.create(Some(signature), Some(a)).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        }
        assert_eq!(r.types.len(), 1);
        assert_eq!(r.types[&t].refcount, 1);
        let b = r.create(Some(Signature::Existing(t)), None).unwrap();
        assert_eq!(r.get(b).unwrap().type_id, Some(t));
        assert_eq!(r.types[&t].refcount, 2);
        r.destroy(a);
        assert_eq!(r.types[&t].refcount, 1);
        r.destroy(b);
        assert!(r.types.is_empty());
        let c = r.create(Some(Signature::Existing(t)), None).unwrap();
        assert!(r.get(c).unwrap().type_id.is_none());
    }
}
