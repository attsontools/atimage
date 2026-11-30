use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use gst::prelude::*;
use gstreamer as gst;
use image::{DynamicImage, ImageFormat, RgbaImage};

use super::{
    NativePreparedSource, NativeRecordingBackend, NativeRecordingCapabilities,
    NativeRecordingTerminalHandler, PipelinePlan,
};
use crate::protocol::{RecordingOptions, RecordingSource};
use crate::ImageError;

const CONTROL_TIMEOUT: Duration = Duration::from_secs(20);
const FRAME_TIMEOUT: Duration = Duration::from_millis(50);
const MAX_SOURCE_QUEUE_BYTES: u64 = 64 * 1024 * 1024;

enum WorkerCommand {
    Start {
        session_id: String,
        plan: PipelinePlan,
        output: PathBuf,
        response: mpsc::SyncSender<Result<(), ImageError>>,
    },
    Pause(mpsc::SyncSender<Result<(), ImageError>>),
    Resume(mpsc::SyncSender<Result<(), ImageError>>),
    Stop(mpsc::SyncSender<Result<(), ImageError>>),
    Cancel(mpsc::SyncSender<Result<(), ImageError>>),
}

struct WorkerController {
    worker_id: uuid::Uuid,
    sender: mpsc::Sender<WorkerCommand>,
}

#[derive(Default)]
pub struct LinuxNativeBackend {
    controller: Arc<Mutex<Option<WorkerController>>>,
    terminal_handler: Mutex<Option<NativeRecordingTerminalHandler>>,
}

impl NativeRecordingBackend for LinuxNativeBackend {
    fn set_terminal_handler(&self, handler: NativeRecordingTerminalHandler) {
        if let Ok(mut terminal_handler) = self.terminal_handler.lock() {
            *terminal_handler = Some(handler);
        }
    }

    fn capabilities(&self) -> NativeRecordingCapabilities {
        let supported = std::env::var("XDG_SESSION_TYPE")
            .map(|value| value.eq_ignore_ascii_case("wayland"))
            .unwrap_or(false);
        NativeRecordingCapabilities {
            supported,
            system_audio_supported: !supported,
            microphone_supported: !supported,
            window_supported: !supported,
        }
    }

    fn prepare(
        &self,
        _source: RecordingSource,
        _options: &RecordingOptions,
    ) -> Result<NativePreparedSource, ImageError> {
        let controller_state = self.controller.clone();
        let worker_controller_state = controller_state.clone();
        let mut controller = controller_state.lock().map_err(|_| backend_error())?;
        if controller.is_some() {
            return Err(ImageError::new(
                "IMAGE_RECORDING_ACTIVE",
                "Another recording is already active",
            ));
        }
        let (command_tx, command_rx) = mpsc::channel();
        let (prepared_tx, prepared_rx) = mpsc::sync_channel(1);
        let worker_id = uuid::Uuid::new_v4();
        let terminal_handler = self
            .terminal_handler
            .lock()
            .map_err(|_| backend_error())?
            .clone();
        thread::Builder::new()
            .name("atimage-recording".to_string())
            .spawn(move || {
                run_worker(
                    command_rx,
                    prepared_tx,
                    worker_controller_state,
                    worker_id,
                    terminal_handler,
                )
            })
            .map_err(|_| backend_error())?;
        let next = WorkerController {
            worker_id,
            sender: command_tx,
        };
        match prepared_rx.recv_timeout(CONTROL_TIMEOUT) {
            Ok(Ok(prepared)) => {
                *controller = Some(next);
                Ok(prepared)
            }
            Ok(Err(error)) => Err(error),
            Err(_) => {
                let (response_tx, _) = mpsc::sync_channel(1);
                let _ = next.sender.send(WorkerCommand::Cancel(response_tx));
                Err(backend_error())
            }
        }
    }

    fn start(
        &self,
        session_id: &str,
        plan: &PipelinePlan,
        output: &Path,
    ) -> Result<(), ImageError> {
        self.request(|response| WorkerCommand::Start {
            session_id: session_id.to_string(),
            plan: plan.clone(),
            output: output.to_path_buf(),
            response,
        })
    }

    fn pause(&self, _session_id: &str) -> Result<(), ImageError> {
        self.request(WorkerCommand::Pause)
    }

    fn resume(&self, _session_id: &str) -> Result<(), ImageError> {
        self.request(WorkerCommand::Resume)
    }

    fn stop(&self, _session_id: &str) -> Result<(), ImageError> {
        self.finish(WorkerCommand::Stop)
    }

    fn cancel(&self, _session_id: &str) -> Result<(), ImageError> {
        self.finish(WorkerCommand::Cancel)
    }
}

impl LinuxNativeBackend {
    fn request(
        &self,
        command: impl FnOnce(mpsc::SyncSender<Result<(), ImageError>>) -> WorkerCommand,
    ) -> Result<(), ImageError> {
        let sender = self
            .controller
            .lock()
            .map_err(|_| backend_error())?
            .as_ref()
            .map(|controller| controller.sender.clone())
            .ok_or_else(backend_error)?;
        request(&sender, command)
    }

    fn finish(
        &self,
        command: impl FnOnce(mpsc::SyncSender<Result<(), ImageError>>) -> WorkerCommand,
    ) -> Result<(), ImageError> {
        let controller = self
            .controller
            .lock()
            .map_err(|_| backend_error())?
            .take()
            .ok_or_else(backend_error)?;
        request(&controller.sender, command)
    }
}

impl Drop for LinuxNativeBackend {
    fn drop(&mut self) {
        let Ok(mut controller) = self.controller.lock() else {
            return;
        };
        let Some(controller) = controller.take() else {
            return;
        };
        let (response, _) = mpsc::sync_channel(1);
        let _ = controller.sender.send(WorkerCommand::Cancel(response));
    }
}

fn request(
    sender: &mpsc::Sender<WorkerCommand>,
    command: impl FnOnce(mpsc::SyncSender<Result<(), ImageError>>) -> WorkerCommand,
) -> Result<(), ImageError> {
    let (response_tx, response_rx) = control_response_channel();
    sender
        .send(command(response_tx))
        .map_err(|_| backend_error())?;
    response_rx
        .recv_timeout(CONTROL_TIMEOUT)
        .map_err(|_| backend_error())?
}

fn control_response_channel() -> (
    mpsc::SyncSender<Result<(), ImageError>>,
    mpsc::Receiver<Result<(), ImageError>>,
) {
    mpsc::sync_channel(0)
}

fn run_worker(
    commands: mpsc::Receiver<WorkerCommand>,
    prepared: mpsc::SyncSender<Result<NativePreparedSource, ImageError>>,
    controller: Arc<Mutex<Option<WorkerController>>>,
    worker_id: uuid::Uuid,
    terminal_handler: Option<NativeRecordingTerminalHandler>,
) {
    let terminal_session = match run_worker_inner(commands, &prepared) {
        Ok(terminal_session) => terminal_session,
        Err(error) => {
            let _ = prepared.try_send(Err(error));
            None
        }
    };
    finish_worker_exit(&controller, worker_id, terminal_session, terminal_handler);
}

fn run_worker_inner(
    commands: mpsc::Receiver<WorkerCommand>,
    prepared: &mpsc::SyncSender<Result<NativePreparedSource, ImageError>>,
) -> Result<Option<String>, ImageError> {
    let monitor = xcap::Monitor::all()
        .map_err(|_| backend_error())?
        .into_iter()
        .next()
        .ok_or_else(backend_error)?;
    let (recorder, frames) = monitor.video_recorder().map_err(|_| backend_error())?;
    recorder.start().map_err(|_| backend_error())?;
    let first_frame = frames
        .recv_timeout(CONTROL_TIMEOUT)
        .map_err(|_| backend_error())?;
    let source_width = first_frame.width;
    let source_height = first_frame.height;
    let preview = RgbaImage::from_raw(source_width, source_height, first_frame.raw)
        .ok_or_else(backend_error)?;
    let mut preview_png = Vec::new();
    DynamicImage::ImageRgba8(preview)
        .write_to(&mut Cursor::new(&mut preview_png), ImageFormat::Png)
        .map_err(|_| backend_error())?;
    prepared
        .send(Ok(NativePreparedSource {
            source_label: format!("Wayland display {source_width} x {source_height}"),
            source_width,
            source_height,
            preview_png,
        }))
        .map_err(|_| backend_error())?;

    let (session_id, plan, output, start_response) = loop {
        while frames.try_recv().is_ok() {}
        match commands.recv_timeout(FRAME_TIMEOUT) {
            Ok(WorkerCommand::Start {
                session_id,
                plan,
                output,
                response,
            }) => break (session_id, plan, output, response),
            Ok(WorkerCommand::Cancel(response)) => {
                let _ = recorder.stop();
                let _ = response.send(Ok(()));
                return Ok(None);
            }
            Ok(WorkerCommand::Pause(response))
            | Ok(WorkerCommand::Resume(response))
            | Ok(WorkerCommand::Stop(response)) => {
                let _ = response.send(Err(state_error()));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = recorder.stop();
                return Ok(None);
            }
        }
    };

    let temporary = output.with_file_name(format!(".{}.part", uuid::Uuid::new_v4()));
    let initialized = gst::init()
        .map_err(|_| backend_error())
        .and_then(|_| initialize_pipeline(&plan, source_width, source_height, &temporary));
    let (pipeline, source) = match initialized {
        Ok(initialized) => initialized,
        Err(error) => {
            let _ = recorder.stop();
            let _ = fs::remove_file(&temporary);
            let _ = start_response.send(Err(error));
            return Ok(None);
        }
    };
    while frames.try_recv().is_ok() {}
    if start_response.send(Ok(())).is_err() {
        let _ = recorder.stop();
        let _ = pipeline.set_state(gst::State::Null);
        let _ = fs::remove_file(&temporary);
        return Ok(None);
    }

    let mut paused = false;
    let finish = loop {
        let command = if paused {
            match commands.recv() {
                Ok(command) => Some(command),
                Err(_) => break Finish::Cancel(None),
            }
        } else {
            match commands.try_recv() {
                Ok(command) => Some(command),
                Err(mpsc::TryRecvError::Disconnected) => break Finish::Cancel(None),
                Err(mpsc::TryRecvError::Empty) => None,
            }
        };
        if let Some(command) = command {
            match command {
                WorkerCommand::Pause(response) if !paused => {
                    let result = recorder.stop().map_err(|_| backend_error());
                    if result.is_ok() {
                        paused = true;
                        while frames.try_recv().is_ok() {}
                    }
                    let failed = result.is_err();
                    let _ = response.send(result);
                    if failed {
                        break Finish::Cancel(None);
                    }
                }
                WorkerCommand::Resume(response) if paused => {
                    let result = recorder.start().map_err(|_| backend_error());
                    if result.is_ok() {
                        paused = false;
                    }
                    let failed = result.is_err();
                    let _ = response.send(result);
                    if failed {
                        break Finish::Cancel(None);
                    }
                }
                WorkerCommand::Stop(response) => break Finish::Stop(response),
                WorkerCommand::Cancel(response) => break Finish::Cancel(Some(response)),
                WorkerCommand::Pause(response) | WorkerCommand::Resume(response) => {
                    let _ = response.send(Err(state_error()));
                }
                WorkerCommand::Start { response, .. } => {
                    let _ = response.send(Err(state_error()));
                }
            }
        }
        if paused {
            continue;
        }
        match frames.recv_timeout(FRAME_TIMEOUT) {
            Ok(frame) => {
                if source
                    .push_buffer(gst::Buffer::from_mut_slice(frame.raw))
                    .is_err()
                {
                    break Finish::Cancel(None);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break Finish::Cancel(None),
        }
    };

    let _ = recorder.stop();
    let spontaneous = matches!(&finish, Finish::Cancel(None));
    match finish {
        Finish::Stop(response) => {
            let result = finalize_pipeline(&pipeline, &source, &temporary, &output);
            publish_stop_result(result, response, &output);
        }
        Finish::Cancel(response) => {
            let _ = pipeline.set_state(gst::State::Null);
            let _ = fs::remove_file(&temporary);
            let _ = fs::remove_file(&output);
            if let Some(response) = response {
                let _ = response.send(Ok(()));
            }
        }
    }
    Ok(spontaneous.then_some(session_id))
}

fn publish_stop_result(
    result: Result<(), ImageError>,
    response: mpsc::SyncSender<Result<(), ImageError>>,
    output: &Path,
) {
    if response.send(result).is_err() {
        let _ = fs::remove_file(output);
    }
}

fn finish_worker_exit(
    controller: &Mutex<Option<WorkerController>>,
    worker_id: uuid::Uuid,
    terminal_session: Option<String>,
    terminal_handler: Option<NativeRecordingTerminalHandler>,
) {
    if let Ok(mut controller) = controller.lock() {
        if controller.as_ref().map(|controller| controller.worker_id) == Some(worker_id) {
            controller.take();
        }
    }
    if let (Some(session_id), Some(handler)) = (terminal_session, terminal_handler) {
        handler(session_id, backend_error());
    }
}

fn initialize_pipeline(
    plan: &PipelinePlan,
    source_width: u32,
    source_height: u32,
    temporary: &Path,
) -> Result<(gst::Pipeline, gstreamer_app::AppSrc), ImageError> {
    let pipeline = gst::parse::launch(&plan.description)
        .map_err(|_| backend_error())?
        .downcast::<gst::Pipeline>()
        .map_err(|_| backend_error())?;
    let source = pipeline
        .by_name("source")
        .and_then(|element| element.downcast::<gstreamer_app::AppSrc>().ok())
        .ok_or_else(backend_error)?;
    let sink = pipeline.by_name("sink").ok_or_else(backend_error)?;
    sink.set_property("location", temporary.to_string_lossy().as_ref());
    source.set_caps(Some(
        &gst::Caps::builder("video/x-raw")
            .field("format", "RGBA")
            .field("width", source_width as i32)
            .field("height", source_height as i32)
            .field("framerate", gst::Fraction::new(plan.frame_rate as i32, 1))
            .build(),
    ));
    source.set_format(gst::Format::Time);
    source.set_is_live(true);
    source.set_do_timestamp(true);
    configure_source_queue(&source);
    pipeline
        .set_state(gst::State::Playing)
        .map_err(|_| backend_error())?;
    Ok((pipeline, source))
}

fn configure_source_queue(source: &gstreamer_app::AppSrc) {
    source.set_block(false);
    source.set_max_bytes(MAX_SOURCE_QUEUE_BYTES);
    source.set_leaky_type(gstreamer_app::AppLeakyType::Downstream);
}

fn finalize_pipeline(
    pipeline: &gst::Pipeline,
    source: &gstreamer_app::AppSrc,
    temporary: &Path,
    output: &Path,
) -> Result<(), ImageError> {
    let result = (|| {
        source.end_of_stream().map_err(|_| backend_error())?;
        let bus = pipeline.bus().ok_or_else(backend_error)?;
        let message = bus
            .timed_pop_filtered(
                gst::ClockTime::from_seconds(15),
                &[gst::MessageType::Eos, gst::MessageType::Error],
            )
            .ok_or_else(backend_error)?;
        if matches!(message.view(), gst::MessageView::Error(_)) {
            return Err(backend_error());
        }
        pipeline
            .set_state(gst::State::Null)
            .map_err(|_| backend_error())?;
        fs::rename(temporary, output).map_err(|_| backend_error())
    })();
    if result.is_err() {
        let _ = pipeline.set_state(gst::State::Null);
        let _ = fs::remove_file(temporary);
    }
    result
}

enum Finish {
    Stop(mpsc::SyncSender<Result<(), ImageError>>),
    Cancel(Option<mpsc::SyncSender<Result<(), ImageError>>>),
}

fn state_error() -> ImageError {
    ImageError::new(
        "IMAGE_RECORDING_STATE_INVALID",
        "Recording state transition is invalid",
    )
}

fn backend_error() -> ImageError {
    ImageError::new("IMAGE_RECORDING_BACKEND_FAILED", "Recording backend failed")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn configures_a_bounded_non_blocking_source_queue() {
        gst::init().unwrap();
        let source = gstreamer_app::AppSrc::builder().build();

        configure_source_queue(&source);

        assert!(!source.is_block());
        assert_eq!(source.max_bytes(), 64 * 1024 * 1024);
        assert_eq!(source.leaky_type(), gstreamer_app::AppLeakyType::Downstream);
    }

    #[test]
    fn spontaneous_exit_clears_the_worker_before_reporting_terminal_error() {
        let worker_id = uuid::Uuid::new_v4();
        let (sender, _commands) = mpsc::channel();
        let controller = Arc::new(Mutex::new(Some(WorkerController { worker_id, sender })));
        let observed = Arc::new(Mutex::new(Vec::new()));
        let handler: crate::recording::native::NativeRecordingTerminalHandler = {
            let controller = controller.clone();
            let observed = observed.clone();
            Arc::new(move |session_id, error| {
                assert!(controller.lock().unwrap().is_none());
                observed.lock().unwrap().push((session_id, error.code));
            })
        };

        finish_worker_exit(
            &controller,
            worker_id,
            Some("session-1".to_string()),
            Some(handler),
        );

        assert_eq!(
            observed.lock().unwrap().as_slice(),
            [("session-1".to_string(), "IMAGE_RECORDING_BACKEND_FAILED")]
        );
    }

    #[test]
    fn late_stop_completion_removes_unclaimed_output() {
        let output = std::env::temp_dir().join(format!(
            "atimage-late-recording-{}.webm",
            uuid::Uuid::new_v4()
        ));
        fs::write(&output, b"completed recording").unwrap();
        let (response, receiver) = control_response_channel();
        let (completed_tx, completed_rx) = mpsc::sync_channel(1);
        let worker_output = output.clone();
        let worker = thread::spawn(move || {
            publish_stop_result(Ok(()), response, &worker_output);
            completed_tx.send(()).unwrap();
        });

        assert_eq!(
            completed_rx.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        drop(receiver);
        completed_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        worker.join().unwrap();

        assert!(!output.exists());
    }
}
