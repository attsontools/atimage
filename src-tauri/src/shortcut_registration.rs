use atimage::settings::ImageSettings;
use atimage::transport::{ShortcutAcknowledgement, ShortcutRegistrationFailure};
use atimage::StandaloneService;
use serde_json::Value;
use tauri::async_runtime::Mutex;

use crate::policy::{shortcut_entries, ShortcutEntry};
use crate::Result;

pub(crate) trait ShortcutRegistrar: Send {
    fn clear(&mut self) -> bool;
    fn register(&mut self, entry: &ShortcutEntry) -> bool;
}

pub(crate) struct ShortcutRegistration {
    installed: Option<Vec<ShortcutEntry>>,
}

impl Default for ShortcutRegistration {
    fn default() -> Self {
        Self {
            installed: Some(Vec::new()),
        }
    }
}

struct Outcome {
    installed: Option<ImageSettings>,
    error: Option<ShortcutRegistrationFailure>,
}

impl ShortcutRegistration {
    fn pair(&self) -> Option<ImageSettings> {
        let entries = self.installed.as_ref()?;
        Some(ImageSettings {
            capture_shortcut: entries
                .iter()
                .find(|entry| entry.id == "capture")?
                .accelerator
                .clone(),
            recording_shortcut: entries
                .iter()
                .find(|entry| entry.id == "recording")?
                .accelerator
                .clone(),
        })
    }

    fn outcome(&self, error: Option<ShortcutRegistrationFailure>) -> Outcome {
        Outcome {
            installed: self.pair(),
            error,
        }
    }

    pub(crate) fn clear(&mut self, registrar: &mut impl ShortcutRegistrar) -> bool {
        if registrar.clear() {
            self.installed = Some(Vec::new());
            true
        } else {
            self.installed = None;
            false
        }
    }

    fn apply(
        &mut self,
        desired: &ImageSettings,
        registrar: &mut impl ShortcutRegistrar,
    ) -> Outcome {
        if self.pair().as_ref() == Some(desired) {
            return self.outcome(None);
        }
        let next = match shortcut_entries(&atimage::shortcuts::sync_event(desired)) {
            Ok(next) => next,
            Err(_) => {
                return self.outcome(Some(if self.installed.is_some() {
                    ShortcutRegistrationFailure::RegistrationFailed
                } else {
                    ShortcutRegistrationFailure::RollbackFailed
                }))
            }
        };
        let old = self.installed.clone();
        if !self.clear(registrar) {
            return self.outcome(Some(ShortcutRegistrationFailure::UnregisterFailed));
        }
        if next.iter().all(|entry| registrar.register(entry)) {
            self.installed = Some(next);
            return self.outcome(None);
        }
        if !self.clear(registrar) {
            return self.outcome(Some(ShortcutRegistrationFailure::RollbackFailed));
        }
        if let Some(old) = old {
            if old.iter().all(|entry| registrar.register(entry)) {
                self.installed = Some(old);
                return self.outcome(Some(ShortcutRegistrationFailure::RegistrationFailed));
            }
        }
        self.installed = None;
        self.outcome(Some(ShortcutRegistrationFailure::RollbackFailed))
    }
}

async fn reconcile_locked(
    service: &StandaloneService,
    state: &mut ShortcutRegistration,
    registrar: &mut impl ShortcutRegistrar,
) -> Result<()> {
    loop {
        let snapshot = service.shortcut_state().await?;
        let outcome = state.apply(&snapshot.desired, registrar);
        let result = service
            .acknowledge_shortcuts(ShortcutAcknowledgement {
                revision: snapshot.revision,
                desired: snapshot.desired,
                installed: outcome.installed,
                error: outcome.error,
            })
            .await?;
        if result.applied {
            return Ok(());
        }
    }
}

pub(crate) async fn reconcile(
    service: &StandaloneService,
    state: &Mutex<ShortcutRegistration>,
    registrar: &mut impl ShortcutRegistrar,
) -> Result<()> {
    reconcile_locked(service, &mut *state.lock().await, registrar).await
}

pub(crate) async fn shortcut_request(
    service: &StandaloneService,
    state: &Mutex<ShortcutRegistration>,
    registrar: &mut impl ShortcutRegistrar,
    method: &str,
    params: Value,
) -> Result<Value> {
    let mut state = state.lock().await;
    let result = service.request(method, params).await?;
    if method.ends_with(".set") {
        reconcile_locked(service, &mut state, registrar).await?;
        service
            .request(
                method.trim_end_matches(".set").to_owned() + ".get",
                serde_json::json!({}),
            )
            .await
    } else {
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atimage::{ImageService, ServiceServer, ServiceSupervisor};
    use serde_json::json;
    use std::collections::VecDeque;
    use std::sync::Arc;
    use std::time::Duration;

    #[derive(Default)]
    struct FakeRegistrar {
        results: VecDeque<bool>,
        calls: usize,
    }
    impl ShortcutRegistrar for FakeRegistrar {
        fn clear(&mut self) -> bool {
            self.next()
        }
        fn register(&mut self, _: &ShortcutEntry) -> bool {
            self.next()
        }
    }
    impl FakeRegistrar {
        fn next(&mut self) -> bool {
            self.calls += 1;
            self.results.pop_front().unwrap_or(true)
        }
    }

    #[test]
    fn candidate_failure_restores_the_known_pair_and_reports_registration_error() {
        let mut state = ShortcutRegistration::default();
        let mut registrar = FakeRegistrar::default();
        let old = ImageSettings::default();
        assert!(state.apply(&old, &mut registrar).error.is_none());
        let mut next = old.clone();
        next.capture_shortcut = "Alt+Shift+C".into();
        registrar.results = [true, false, true, true, true].into();
        let result = state.apply(&next, &mut registrar);
        assert_eq!(
            result.error,
            Some(ShortcutRegistrationFailure::RegistrationFailed)
        );
        assert_eq!(result.installed, Some(old.clone()));
        let calls = registrar.calls;
        assert!(state.apply(&old, &mut registrar).error.is_none());
        assert_eq!(registrar.calls, calls);
    }

    #[test]
    fn rollback_failure_marks_installed_state_unknown_and_same_desired_pair_retries() {
        let mut state = ShortcutRegistration::default();
        let mut registrar = FakeRegistrar::default();
        let old = ImageSettings::default();
        state.apply(&old, &mut registrar);
        let mut next = old.clone();
        next.capture_shortcut = "Alt+Shift+C".into();
        registrar.results = [true, false, true, false].into();
        let result = state.apply(&next, &mut registrar);
        assert_eq!(
            result.error,
            Some(ShortcutRegistrationFailure::RollbackFailed)
        );
        assert_eq!(result.installed, None);
        let calls = registrar.calls;
        assert_eq!(state.apply(&old, &mut registrar).installed, Some(old));
        assert!(
            registrar.calls > calls,
            "unknown OS state cannot use the cached pair"
        );
    }

    #[test]
    fn failed_cleanup_does_not_claim_that_the_previous_pair_was_restored() {
        let mut state = ShortcutRegistration::default();
        let mut registrar = FakeRegistrar::default();
        let old = ImageSettings::default();
        state.apply(&old, &mut registrar);
        let mut next = old;
        next.capture_shortcut = "Alt+Shift+C".into();
        registrar.results = [true, false, false].into();
        let result = state.apply(&next, &mut registrar);
        assert_eq!(
            result.error,
            Some(ShortcutRegistrationFailure::RollbackFailed)
        );
        assert_eq!(result.installed, None);
    }

    #[test]
    fn initiating_and_reconnected_frontends_observe_native_registration_outcomes() {
        tauri::async_runtime::block_on(async {
            let root = tempfile::tempdir().unwrap();
            let endpoint = root.path().join("endpoint.json");
            let domain = Arc::new(ImageService::new(root.path(), "g").unwrap());
            let server = ServiceServer::bind_with_service(
                endpoint.clone(),
                root.path().into(),
                env!("CARGO_PKG_VERSION"),
                domain,
            )
            .await
            .unwrap();
            let stop = server.stop_handle();
            let running = tauri::async_runtime::spawn(server.run());
            let service = StandaloneService::new(ServiceSupervisor::new(
                endpoint,
                root.path().into(),
                root.path().join("unused"),
                "test",
                env!("CARGO_PKG_VERSION"),
                Duration::from_secs(1),
            ));
            service.connect().await.unwrap();
            let state = Mutex::new(ShortcutRegistration::default());
            let mut registrar = FakeRegistrar::default();
            reconcile(&service, &state, &mut registrar).await.unwrap();
            registrar.results = [true, false, true, true, true].into();
            let result = shortcut_request(
                &service,
                &state,
                &mut registrar,
                "image.capture.shortcut.set",
                json!({"shortcut":"Alt+Shift+C"}),
            )
            .await
            .unwrap();
            assert_eq!(result["shortcut"], "CommandOrControl+Shift+A");
            assert!(result["registrationError"]
                .as_str()
                .unwrap()
                .contains("registration failed"));
            assert!(!result.to_string().contains(root.path().to_str().unwrap()));
            let persisted: serde_json::Value =
                serde_json::from_slice(&std::fs::read(root.path().join("settings.json")).unwrap())
                    .unwrap();
            assert_eq!(persisted["captureShortcut"], result["shortcut"]);
            reconcile(&service, &state, &mut registrar).await.unwrap();
            assert!(service
                .request("image.capture.shortcut.get", json!({}))
                .await
                .unwrap()["registrationError"]
                .is_string());
            registrar.results = [true, false, true, false].into();
            let result = shortcut_request(
                &service,
                &state,
                &mut registrar,
                "image.capture.shortcut.set",
                json!({"shortcut":"Alt+Shift+D"}),
            )
            .await
            .unwrap();
            assert_eq!(result["shortcut"], "Alt+Shift+D");
            assert!(result["registrationError"]
                .as_str()
                .unwrap()
                .contains("rollback failed"));
            service.disconnect().await;
            service.connect().await.unwrap();
            let result = service
                .request("image.capture.shortcut.get", json!({}))
                .await
                .unwrap();
            assert!(result["registrationError"]
                .as_str()
                .unwrap()
                .contains("unknown"));
            stop.notify_one();
            running.await.unwrap().unwrap();
        });
    }
}
