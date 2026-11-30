use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::ImageError;

const OCR_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_STDOUT_BYTES: usize = 1024 * 1024;
const MAX_STDERR_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub struct OcrRuntime {
    program: PathBuf,
    tessdata: Option<PathBuf>,
}

impl OcrRuntime {
    pub fn new(
        root: impl AsRef<Path>,
        program: impl AsRef<Path>,
        tessdata: Option<impl AsRef<Path>>,
    ) -> Result<Self, ImageError> {
        let root = root.as_ref().canonicalize().map_err(|_| runtime_error())?;
        let program = program
            .as_ref()
            .canonicalize()
            .map_err(|_| runtime_error())?;
        if !program.starts_with(&root) || !program.is_file() {
            return Err(runtime_error());
        }
        let tessdata = tessdata
            .map(|path| path.as_ref().canonicalize().map_err(|_| runtime_error()))
            .transpose()?;
        if tessdata
            .as_ref()
            .is_some_and(|path| !path.starts_with(&root) || !path.is_dir())
        {
            return Err(runtime_error());
        }
        Ok(Self { program, tessdata })
    }
}

#[derive(Debug, Clone)]
pub struct OcrCommand {
    pub program: PathBuf,
    pub tessdata: Option<PathBuf>,
    pub input: PathBuf,
    pub languages: String,
    pub timeout: Duration,
    cancellation: Arc<AtomicBool>,
}

impl OcrCommand {
    pub fn is_cancelled(&self) -> bool {
        self.cancellation.load(Ordering::Acquire)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OcrProcessStatus {
    Success,
    Exit(i32),
    TimedOut,
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct OcrProcessOutput {
    pub status: OcrProcessStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub trait OcrRunner: Send + Sync {
    fn run(&self, command: OcrCommand) -> Result<OcrProcessOutput, ImageError>;
}

pub struct OcrEngine {
    runtime: OcrRuntime,
    runner: Arc<dyn OcrRunner>,
    cancellation: Arc<AtomicBool>,
}

impl OcrEngine {
    pub fn new(runtime: OcrRuntime, runner: Arc<dyn OcrRunner>) -> Self {
        Self {
            runtime,
            runner,
            cancellation: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn validate_languages(&self, languages: &str) -> Result<(), ImageError> {
        if matches!(
            languages,
            "eng+chi_sim" | "eng+chi_tra" | "chi_sim" | "eng" | "eng+jpn"
        ) {
            Ok(())
        } else {
            Err(ImageError::new(
                "IMAGE_OCR_LANGUAGE_UNSUPPORTED",
                "OCR language selection is unavailable",
            ))
        }
    }

    pub fn recognize(&self, input: &Path, languages: &str) -> Result<String, ImageError> {
        self.validate_languages(languages)?;
        self.cancellation.store(false, Ordering::Release);
        let output = self.runner.run(OcrCommand {
            program: self.runtime.program.clone(),
            tessdata: self.runtime.tessdata.clone(),
            input: input.to_path_buf(),
            languages: languages.to_string(),
            timeout: OCR_TIMEOUT,
            cancellation: self.cancellation.clone(),
        })?;
        if output.stdout.len() > MAX_STDOUT_BYTES || output.stderr.len() > MAX_STDERR_BYTES {
            return Err(ImageError::new(
                "IMAGE_OCR_OUTPUT_TOO_LARGE",
                "OCR process output exceeds the limit",
            ));
        }
        match output.status {
            OcrProcessStatus::Success => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
            OcrProcessStatus::TimedOut => Err(ImageError::new(
                "IMAGE_OCR_TIMEOUT",
                "OCR recognition timed out",
            )),
            OcrProcessStatus::Cancelled => Err(ImageError::new(
                "IMAGE_OCR_CANCELLED",
                "OCR recognition was cancelled",
            )),
            OcrProcessStatus::Exit(_) => Err(ImageError::new(
                "IMAGE_OCR_FAILED",
                "OCR recognition failed",
            )),
        }
    }

    pub fn cancel(&self) {
        self.cancellation.store(true, Ordering::Release);
    }
}

pub struct SystemOcrRunner;

impl OcrRunner for SystemOcrRunner {
    fn run(&self, command: OcrCommand) -> Result<OcrProcessOutput, ImageError> {
        let mut process = Command::new(&command.program);
        process
            .arg(&command.input)
            .arg("-")
            .arg("-l")
            .arg(&command.languages)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(tessdata) = &command.tessdata {
            process.arg("--tessdata-dir").arg(tessdata);
        }
        let mut child = process.spawn().map_err(|_| runtime_error())?;
        let stdout = child.stdout.take().ok_or_else(runtime_error)?;
        let stderr = child.stderr.take().ok_or_else(runtime_error)?;
        let stdout_reader = thread::spawn(move || read_bounded(stdout, MAX_STDOUT_BYTES + 1));
        let stderr_reader = thread::spawn(move || read_bounded(stderr, MAX_STDERR_BYTES + 1));
        let started = Instant::now();
        let status = loop {
            if command.is_cancelled() {
                let _ = child.kill();
                let _ = child.wait();
                break OcrProcessStatus::Cancelled;
            }
            if started.elapsed() >= command.timeout {
                let _ = child.kill();
                let _ = child.wait();
                break OcrProcessStatus::TimedOut;
            }
            match child.try_wait().map_err(|_| process_error())? {
                Some(exit) if exit.success() => break OcrProcessStatus::Success,
                Some(exit) => break OcrProcessStatus::Exit(exit.code().unwrap_or(-1)),
                None => thread::sleep(Duration::from_millis(20)),
            }
        };
        let stdout = stdout_reader.join().map_err(|_| process_error())??;
        let stderr = stderr_reader.join().map_err(|_| process_error())??;
        Ok(OcrProcessOutput {
            status,
            stdout,
            stderr,
        })
    }
}

#[derive(Debug, Serialize)]
pub struct OcrResponse {
    pub text: String,
}

fn read_bounded(mut reader: impl Read, limit: usize) -> Result<Vec<u8>, ImageError> {
    let mut stored = Vec::new();
    let mut buffer = [0_u8; 8192];
    loop {
        let count = reader.read(&mut buffer).map_err(|_| process_error())?;
        if count == 0 {
            break;
        }
        if stored.len() < limit {
            let remaining = limit - stored.len();
            stored.extend_from_slice(&buffer[..count.min(remaining)]);
        }
    }
    Ok(stored)
}

fn runtime_error() -> ImageError {
    ImageError::new("IMAGE_OCR_RUNTIME_INVALID", "OCR runtime is unavailable")
}

fn process_error() -> ImageError {
    ImageError::new("IMAGE_OCR_FAILED", "OCR recognition failed")
}
