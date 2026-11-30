mod support;

use std::io::Cursor;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use image::{DynamicImage, ImageFormat};
use serde_json::json;

use atimage::imaging::ocr::{
    OcrCommand, OcrEngine, OcrProcessOutput, OcrProcessStatus, OcrRunner, OcrRuntime,
};
use atimage::service::ImageService;
use atimage::ImageError;
use support::FakeSelections;

struct FakeRunner {
    output: Mutex<Option<Result<OcrProcessOutput, ImageError>>>,
    commands: Mutex<Vec<OcrCommand>>,
}

impl FakeRunner {
    fn returning(output: OcrProcessOutput) -> Arc<Self> {
        Arc::new(Self {
            output: Mutex::new(Some(Ok(output))),
            commands: Mutex::new(Vec::new()),
        })
    }
}

impl OcrRunner for FakeRunner {
    fn run(&self, command: OcrCommand) -> Result<OcrProcessOutput, ImageError> {
        self.commands.lock().unwrap().push(command);
        self.output.lock().unwrap().take().unwrap()
    }
}

struct BlockingRunner {
    started: Mutex<Option<mpsc::Sender<()>>>,
}

impl OcrRunner for BlockingRunner {
    fn run(&self, command: OcrCommand) -> Result<OcrProcessOutput, ImageError> {
        if let Some(started) = self.started.lock().unwrap().take() {
            let _ = started.send(());
        }
        while !command.is_cancelled() {
            thread::sleep(Duration::from_millis(5));
        }
        Ok(OcrProcessOutput {
            status: OcrProcessStatus::Cancelled,
            stdout: Vec::new(),
            stderr: Vec::new(),
        })
    }
}

#[test]
fn uses_the_service_owned_runtime_and_allows_only_shipped_languages() {
    let directory = tempfile::tempdir().unwrap();
    let runtime_root = directory.path().join("runtime");
    let tessdata = runtime_root.join("tessdata");
    std::fs::create_dir_all(&tessdata).unwrap();
    let program = runtime_root.join("tesseract");
    std::fs::write(&program, b"runtime").unwrap();
    let input = directory.path().join("private-input.png");
    std::fs::write(&input, png_bytes()).unwrap();
    let selections = Arc::new(FakeSelections::default());
    selections.add_file("input", input.clone(), "scan.png");
    let runner = FakeRunner::returning(OcrProcessOutput {
        status: OcrProcessStatus::Success,
        stdout: b"recognized text".to_vec(),
        stderr: Vec::new(),
    });
    let runtime = OcrRuntime::new(&runtime_root, &program, Some(&tessdata)).unwrap();
    let service = ImageService::with_ocr_dependencies(
        directory.path().join("service"),
        "generation-1",
        selections,
        OcrEngine::new(runtime, runner.clone()),
    )
    .unwrap();

    let response = service
        .request_at(
            "image.ocr.run",
            json!({ "inputToken": "input", "languages": "eng+chi_sim" }),
            1_000,
        )
        .unwrap();
    assert_eq!(response, json!({ "text": "recognized text" }));
    let commands = runner.commands.lock().unwrap();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].program, program.canonicalize().unwrap());
    assert_eq!(commands[0].tessdata, Some(tessdata.canonicalize().unwrap()));
    assert_eq!(commands[0].input, input);
    assert_eq!(commands[0].languages, "eng+chi_sim");
}

#[test]
fn rejects_unshipped_languages_before_starting_the_runner() {
    let (service, runner) = service_with_output(success_output());
    let error = service
        .request_at(
            "image.ocr.run",
            json!({ "inputToken": "input", "languages": "eng+kor" }),
            1_000,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_OCR_LANGUAGE_UNSUPPORTED");
    assert!(runner.commands.lock().unwrap().is_empty());
}

#[test]
fn maps_timeout_cancellation_nonzero_and_bounded_output_without_path_leaks() {
    let cases = [
        (
            OcrProcessOutput {
                status: OcrProcessStatus::TimedOut,
                stdout: Vec::new(),
                stderr: Vec::new(),
            },
            "IMAGE_OCR_TIMEOUT",
        ),
        (
            OcrProcessOutput {
                status: OcrProcessStatus::Cancelled,
                stdout: Vec::new(),
                stderr: Vec::new(),
            },
            "IMAGE_OCR_CANCELLED",
        ),
        (
            OcrProcessOutput {
                status: OcrProcessStatus::Exit(7),
                stdout: Vec::new(),
                stderr: b"failed at /Users/private/runtime".to_vec(),
            },
            "IMAGE_OCR_FAILED",
        ),
        (
            OcrProcessOutput {
                status: OcrProcessStatus::Success,
                stdout: vec![b'x'; 1024 * 1024 + 1],
                stderr: Vec::new(),
            },
            "IMAGE_OCR_OUTPUT_TOO_LARGE",
        ),
        (
            OcrProcessOutput {
                status: OcrProcessStatus::Exit(1),
                stdout: Vec::new(),
                stderr: vec![b'x'; 256 * 1024 + 1],
            },
            "IMAGE_OCR_OUTPUT_TOO_LARGE",
        ),
    ];

    for (output, expected_code) in cases {
        let (service, _) = service_with_output(output);
        let error = service
            .request_at(
                "image.ocr.run",
                json!({ "inputToken": "input", "languages": "eng" }),
                1_000,
            )
            .unwrap_err();
        assert_eq!(error.code, expected_code);
        assert!(!error.message.contains("/Users/"));
    }
}

#[test]
fn cancellation_reaches_an_active_runner() {
    let directory = tempfile::tempdir().unwrap();
    let runtime_root = directory.path().join("runtime");
    let tessdata = runtime_root.join("tessdata");
    std::fs::create_dir_all(&tessdata).unwrap();
    let program = runtime_root.join("tesseract");
    std::fs::write(&program, b"runtime").unwrap();
    let input = directory.path().join("input.png");
    std::fs::write(&input, png_bytes()).unwrap();
    let (started_tx, started_rx) = mpsc::channel();
    let engine = Arc::new(OcrEngine::new(
        OcrRuntime::new(&runtime_root, &program, Some(&tessdata)).unwrap(),
        Arc::new(BlockingRunner {
            started: Mutex::new(Some(started_tx)),
        }),
    ));
    let active = engine.clone();
    let recognition = thread::spawn(move || active.recognize(&input, "eng"));
    started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    engine.cancel();

    assert_eq!(
        recognition.join().unwrap().unwrap_err().code,
        "IMAGE_OCR_CANCELLED"
    );
}

fn service_with_output(output: OcrProcessOutput) -> (ImageService, Arc<FakeRunner>) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.keep();
    let runtime_root = root.join("runtime");
    let tessdata = runtime_root.join("tessdata");
    std::fs::create_dir_all(&tessdata).unwrap();
    let program = runtime_root.join("tesseract");
    std::fs::write(&program, b"runtime").unwrap();
    let input = root.join("private-input.png");
    std::fs::write(&input, png_bytes()).unwrap();
    let selections = Arc::new(FakeSelections::default());
    selections.add_file("input", input, "scan.png");
    let runner = FakeRunner::returning(output);
    let runtime = OcrRuntime::new(&runtime_root, &program, Some(&tessdata)).unwrap();
    let service = ImageService::with_ocr_dependencies(
        root.join("service"),
        "generation-1",
        selections,
        OcrEngine::new(runtime, runner.clone()),
    )
    .unwrap();
    (service, runner)
}

fn success_output() -> OcrProcessOutput {
    OcrProcessOutput {
        status: OcrProcessStatus::Success,
        stdout: b"text".to_vec(),
        stderr: Vec::new(),
    }
}

fn png_bytes() -> Vec<u8> {
    let image = DynamicImage::new_rgba8(3, 2);
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, ImageFormat::Png).unwrap();
    output.into_inner()
}
