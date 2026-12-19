//! Cadenced call tones. Dropping the ring tells its audio thread to stop.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;

pub struct Ring {
    pub incoming: bool,
    _stop: mpsc::Sender<()>,
}

impl Ring {
    pub fn start(incoming: bool) -> Self {
        let (stop, rx) = mpsc::channel();
        if let Err(error) = std::thread::Builder::new().name("call-ring".into()).spawn(move || {
            if let Err(error) = play(incoming, rx) {
                eprintln!("vimgram: call tone: {error}");
            }
        }) {
            eprintln!("vimgram: call tone: {error}");
        }
        Self { incoming, _stop: stop }
    }
}

fn play(incoming: bool, stop: mpsc::Receiver<()>) -> Result<(), String> {
    gst::init().map_err(|e| e.to_string())?;
    let (volume, silence) = if incoming { (0.3, 2) } else { (0.12, 4) };
    let pipeline = gst::parse::launch(&format!(
        "audiotestsrc wave=sine freq=425 volume={volume} is-live=true ! autoaudiosink"
    )).map_err(|e| e.to_string())?
        .downcast::<gst::Pipeline>().map_err(|_| "Invalid call tone pipeline".to_owned())?;

    let result = (|| {
        let mut state = gst::State::Playing;
        while matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            pipeline.set_state(state).map_err(|e| e.to_string())?;
            let seconds = if state == gst::State::Playing { 1 } else { silence };
            if !matches!(stop.recv_timeout(Duration::from_secs(seconds)), Err(RecvTimeoutError::Timeout)) {
                break;
            }
            if let Some(error) = pipeline.bus().and_then(|bus| {
                bus.iter().find_map(|message| match message.view() {
                    gst::MessageView::Error(error) => Some(error.error().to_string()),
                    _ => None,
                })
            }) {
                return Err(error);
            }
            state = if state == gst::State::Playing { gst::State::Paused } else { gst::State::Playing };
        }
        Ok(())
    })();
    let _ = pipeline.set_state(gst::State::Null);
    result
}
