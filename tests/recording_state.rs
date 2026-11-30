use atimage::models::ResourceId;
use atimage::recording::state::{RecordingPhase, RecordingStateMachine};

#[test]
fn transitions_through_prepare_record_pause_resume_and_completion() {
    let mut state = RecordingStateMachine::default();
    let prepared = state.prepare("Display 1", 1_920, 1_080).unwrap();
    assert_eq!(state.phase(), RecordingPhase::Prepared);

    state.start(&prepared.session_id).unwrap();
    assert_eq!(state.phase(), RecordingPhase::Recording);
    state.pause(&prepared.session_id).unwrap();
    assert_eq!(state.phase(), RecordingPhase::Paused);
    state.resume(&prepared.session_id).unwrap();
    assert_eq!(state.phase(), RecordingPhase::Recording);

    let completed = state
        .complete(&prepared.session_id, ResourceId::from("recording-resource"))
        .unwrap();
    assert_eq!(completed.resource_id.as_str(), "recording-resource");
    assert_eq!(state.phase(), RecordingPhase::Completed);
    assert_eq!(state.completed().unwrap(), &completed);
}

#[test]
fn rejects_concurrent_sessions_and_invalid_transitions() {
    let mut state = RecordingStateMachine::default();
    let prepared = state.prepare("Display 1", 1_920, 1_080).unwrap();

    let error = state.prepare("Display 2", 1_280, 720).unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_ACTIVE");
    let error = state.pause(&prepared.session_id).unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_STATE_INVALID");
    let error = state.start("wrong-session").unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_SESSION_INVALID");

    state.start(&prepared.session_id).unwrap();
    let error = state.resume(&prepared.session_id).unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_STATE_INVALID");
}

#[test]
fn cancellation_is_idempotent_and_shutdown_returns_active_cleanup() {
    let mut state = RecordingStateMachine::default();
    let prepared = state.prepare("Display 1", 1_920, 1_080).unwrap();
    state.start(&prepared.session_id).unwrap();

    assert!(state.cancel(&prepared.session_id).unwrap());
    assert!(!state.cancel(&prepared.session_id).unwrap());
    assert_eq!(state.phase(), RecordingPhase::Idle);

    let prepared = state.prepare("Display 2", 1_280, 720).unwrap();
    assert_eq!(state.shutdown_cleanup(), Some(prepared.session_id));
    assert_eq!(state.phase(), RecordingPhase::Idle);
    assert_eq!(state.shutdown_cleanup(), None);
}
