use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::Arc;

use halo_core::protocol::clock::{ClockFormat, ClockSample};
use halo_core::protocol::{model, parse_frame};
use halo_core::HaloError;
use halo_device::io_thread::IoHandle;
use halo_device::DeviceManager;
use parking_lot::Mutex;

fn reply(command: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = vec![0x2f, 0xbb, 0xec, command, 0, payload.len() as u8];
    frame.extend_from_slice(payload);
    frame.push(frame[1..].iter().copied().fold(0u8, u8::wrapping_add));
    frame
}

type Writes = Arc<Mutex<Vec<(u8, Vec<u8>)>>>;

fn speaker(supported: bool, responses: &[u8]) -> (DeviceManager, Writes) {
    let mut bits = [0; 22];
    bits[21] = u8::from(supported);
    let mut queue = VecDeque::from([reply(0xd8, &bits)]);
    queue.extend(responses.iter().map(|status| reply(0x77, &[*status])));
    let writes = Writes::default();
    let sent = writes.clone();
    let io = IoHandle::spawn(
        move |bytes| {
            let frame = parse_frame(bytes)?;
            sent.lock().push((frame.command, frame.payload));
            Ok(bytes.len())
        },
        move |_| {
            queue
                .pop_front()
                .ok_or_else(|| HaloError::transport("等待设备应答超时"))
        },
        Default::default(),
    );
    let mut manager = DeviceManager::new();
    manager.begin_connect().unwrap();
    manager
        .finish_connect("test".into(), "Halo".into(), model::PIXELBAR_PRO, io)
        .unwrap();
    (manager, writes)
}

fn sample(second: u8) -> ClockSample {
    ClockSample {
        unix_seconds: 0,
        year: 2026,
        month: 12,
        day: 29,
        hour: 23,
        minute: 59,
        second,
    }
}

#[test]
fn unsupported_speaker_only_receives_feature_query() {
    let (manager, sent) = speaker(false, &[]);
    assert_eq!(manager.sync_clock(|| panic!("不应采样")).unwrap(), None);
    assert_eq!(*sent.lock(), vec![(0xd8, vec![])]);
}

#[test]
fn explicit_retry_samples_again_and_requires_success_ack() {
    let (manager, sent) = speaker(true, &[2, 1]);
    let seconds = Cell::new(0);
    let result = manager.sync_clock(|| {
        seconds.set(seconds.get() + 1);
        sample(seconds.get())
    });
    assert_eq!(result.unwrap(), Some(ClockFormat::LocalTime));
    assert_eq!(
        *sent.lock(),
        vec![
            (0xd8, vec![]),
            (0x77, vec![23, 59, 1, 0, 1]),
            (0x77, vec![23, 59, 2, 0, 1]),
        ]
    );
}

#[test]
fn missing_or_negative_ack_does_not_disconnect_or_loop() {
    for status in [&[][..], &[0], &[3], &[2, 2]] {
        let (manager, sent) = speaker(true, status);
        assert!(manager.sync_clock(|| sample(0)).is_err());
        assert!(manager.is_connected());
        assert_eq!(sent.lock().len(), if status == [2, 2] { 3 } else { 2 });
    }
}
