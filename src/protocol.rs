//! Length-prefixed JSON over stdio: the Mac menu bar, Workbench and Chrome
//! Native Messaging all speak it. The worker exits when idle so model memory
//! goes back to the system.
use std::io::{self, Read, Write};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::Value;

use crate::detect::{Detector, MAX_MESSAGE, reply};

pub fn read_frame(input: &mut impl Read) -> Option<Vec<u8>> {
    let mut header = [0u8; 4];
    input.read_exact(&mut header).ok()?;
    let size = u32::from_le_bytes(header) as usize;
    if size == 0 || size > MAX_MESSAGE {
        return None;
    }
    let mut payload = vec![0u8; size];
    input.read_exact(&mut payload).ok()?;
    Some(payload)
}

pub fn write_frame(output: &mut impl Write, value: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(value)?;
    output.write_all(&(body.len() as u32).to_le_bytes())?;
    output.write_all(&body)?;
    output.flush()
}

pub fn answer(detector: &mut Detector, payload: &[u8], browser: bool) -> Value {
    let request = serde_json::from_slice::<Value>(payload).unwrap_or(Value::Null);
    reply(detector, &request, browser)
}

pub fn serve(mut detector: Detector, browser: bool) {
    // One frame stays buffered while inference runs.
    let (sender, frames) = mpsc::sync_channel::<Vec<u8>>(1);
    std::thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        while let Some(frame) = read_frame(&mut stdin) {
            if sender.send(frame).is_err() {
                break;
            }
        }
    });
    let mut stdout = io::stdout().lock();
    while let Ok(payload) = frames.recv_timeout(Duration::from_secs(detector.options.idle_seconds as u64)) {
        let response = answer(&mut detector, &payload, browser);
        if write_frame(&mut stdout, &response).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_reject_oversize() {
        let mut buffer = Vec::new();
        write_frame(&mut buffer, &serde_json::json!({"kind": "text"})).unwrap();
        assert_eq!(read_frame(&mut buffer.as_slice()).unwrap(), br#"{"kind":"text"}"#);
        let huge = ((MAX_MESSAGE + 1) as u32).to_le_bytes();
        assert!(read_frame(&mut huge.as_slice()).is_none());
        assert!(read_frame(&mut [0u8, 0, 0, 0].as_slice()).is_none());
    }
}
