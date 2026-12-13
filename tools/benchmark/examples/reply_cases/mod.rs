//! In-memory DATA frames, including a field split across several messages.
use owrt_ubus::{attr, status, BlobBuf, Reply};

pub fn cases() -> impl Iterator<Item = (String, Reply)> {
    [(80, 1), (1024, 1), (1024, 2), (1024, 8), (8192, 1)]
        .into_iter()
        .map(|(size, frames)| {
            let mut fields = BlobBuf::new();
            fields.msg_string("data", &"x".repeat(size));
            let bytes = fields.payload();
            let response = Reply {
                status: status::OK,
                data: bytes
                    .chunks(bytes.len().div_ceil(frames))
                    .map(|chunk| {
                        let mut b = BlobBuf::new();
                        b.put_u32(attr::OBJID, 1).put(attr::DATA, chunk);
                        b.into_payload()
                    })
                    .collect(),
                fd: None,
            };
            assert_eq!(response.data.len(), frames);
            assert_eq!(response.fields(), bytes);
            (format!("reply-{size}x{frames}"), response)
        })
}
