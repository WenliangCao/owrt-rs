//! Keep these peer-close checks in a process without concurrently spawned
//! children. A fork can retain an extra writer even for CLOEXEC descriptors
//! until exec, hiding EOF or a hangup from an otherwise correct test.

use owrt_platform::{ipc::recv_into, rpcd::readiness::Readiness};
use rustix::io::{read, write, Errno};
use rustix::net::{sendmsg, SendAncillaryBuffer, SendAncillaryMessage, SendFlags};
use rustix::pipe::{pipe_with, PipeFlags};
use std::io::{IoSlice, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::net::UnixStream;

#[test]
fn two_rights_keep_first_and_close_truncated_descriptor() {
    let (sender, receiver) = UnixStream::pair().unwrap();
    let flags = PipeFlags::CLOEXEC | PipeFlags::NONBLOCK;
    let (first_reader, first_writer) = pipe_with(flags).unwrap();
    let (second_reader, second_writer) = pipe_with(flags).unwrap();
    {
        let rights = [first_writer.as_fd(), second_writer.as_fd()];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(2))];
        let mut ancillary = SendAncillaryBuffer::new(&mut space);
        assert!(ancillary.push(SendAncillaryMessage::ScmRights(&rights)));
        assert_eq!(
            sendmsg(
                &sender,
                &[IoSlice::new(b"x")],
                &mut ancillary,
                SendFlags::DONTWAIT,
            )
            .unwrap(),
            1
        );
    }
    drop(first_writer);
    drop(second_writer);

    // Only the queued SCM_RIGHTS references now keep these pipes open.
    let mut byte = [0];
    assert_eq!(read(&first_reader, &mut byte), Err(Errno::AGAIN));
    assert_eq!(read(&second_reader, &mut byte), Err(Errno::AGAIN));

    let (count, received) = recv_into(receiver.as_raw_fd(), &mut byte, true, true).unwrap();
    assert_eq!(count, 1);
    assert_eq!(byte, *b"x");
    let received = received.expect("the first descriptor fits the 20-byte control area");
    // A leaked second descriptor would leave this read at EAGAIN, not EOF.
    assert_eq!(read(&second_reader, &mut byte).unwrap(), 0);
    assert_eq!(read(&first_reader, &mut byte), Err(Errno::AGAIN));
    assert_eq!(write(&received, b"y").unwrap(), 1);
    assert_eq!(read(&first_reader, &mut byte).unwrap(), 1);
    assert_eq!(byte, *b"y");

    // The returned OwnedFd holds the first pipe's final writer reference.
    drop(received);
    assert_eq!(read(&first_reader, &mut byte).unwrap(), 0);
}

#[test]
fn level_readiness_remains_until_consumed_and_reports_closure() {
    let (mut a, mut send_a) = UnixStream::pair().unwrap();
    let (b, mut send_b) = UnixStream::pair().unwrap();
    let mut readiness = Readiness::new([a.as_raw_fd(), b.as_raw_fd()]);
    assert!(readiness.uses_epoll());
    assert_eq!(readiness.wait(0).unwrap(), [false, false]);
    send_a.write_all(b"x").unwrap();
    assert_eq!(readiness.wait(100).unwrap(), [true, false]);
    assert_eq!(readiness.wait(0).unwrap(), [true, false]);
    a.read_exact(&mut [0]).unwrap();
    assert_eq!(readiness.wait(0).unwrap(), [false, false]);
    send_b.write_all(b"x").unwrap();
    assert_eq!(readiness.wait(100).unwrap(), [false, true]);
    drop(send_a);
    assert_eq!(readiness.wait(100).unwrap(), [true, true]);
}

#[test]
fn failed_registration_keeps_poll_fallback() {
    let (mut a, mut send) = UnixStream::pair().unwrap();
    let mut readiness = Readiness::new([a.as_raw_fd(), -1]);
    assert!(!readiness.uses_epoll());
    assert_eq!(readiness.wait(0).unwrap(), [false, false]);
    send.write_all(b"x").unwrap();
    assert_eq!(readiness.wait(100).unwrap(), [true, false]);
    assert_eq!(readiness.wait(0).unwrap(), [true, false]);
    a.read_exact(&mut [0]).unwrap();
    assert_eq!(readiness.wait(0).unwrap(), [false, false]);
}
