//! Bounded background loading of enabled non-active provider catalogues for
//! Modern merged shelves. One sequential worker at a time; every result is
//! presentation-only cache guarded by profile identity and configured source.
//! It never selects a profile, answers a command or grants playback authority.
use super::modern_shelves::{CachedCatalog, FolderState};
use super::{CatalogEvent, Runtime};
use ott_data::ott::{Catalog, ProviderKind, ProviderProfile};
use ott_machine::machine::UiMode;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// At most this many prefetch events are consumed per frame so the active
/// provider's catalogue work and input dispatch stay responsive.
const DRAIN_PER_FRAME: usize = 8;

#[derive(Clone, Debug)]
pub(super) struct Job {
    pub token: u64,
    pub profile_id: String,
    pub source: String,
}

struct InFlight {
    job: Job,
    catalog: Catalog,
    error: Option<&'static str>,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
pub(super) struct State {
    token: u64,
    in_flight: Option<InFlight>,
    /// Profile id -> configured source already attempted in this session. A
    /// failed or empty provider is not retried in a loop; a changed source,
    /// re-enabled profile or explicit provider selection makes it eligible again.
    attempted: HashMap<String, String>,
}

/// A background load needs only the plain provider transport. Plex needs an App
/// capture owner and Local filesystem roots need a verified folder grant, so
/// both keep using their canonical foreground loaders. A server-library Local
/// profile is an ordinary HTTP source and may be prefetched.
fn prefetchable(profile: &ProviderProfile) -> bool {
    match profile.kind {
        ProviderKind::Plex => false,
        ProviderKind::Local => ott_data::ott::http_url(&profile.source).is_some(),
        _ => true,
    }
}

fn cancelled(message: &str) -> bool {
    message.to_ascii_lowercase().contains("cancel")
}

impl Runtime {
    /// True while this profile's own background catalogue request is running.
    pub(super) fn prefetching(&self, profile: &ProviderProfile) -> bool {
        self.modern_prefetch.in_flight.as_ref().is_some_and(|in_flight|
            in_flight.job.profile_id == profile.id && in_flight.job.source == profile.source)
    }

    /// Drain background outcomes and start the next eligible provider. Called
    /// from the frame pump after the active provider's own launch attempt.
    pub(super) fn pump_modern_prefetch(&mut self) {
        self.drain_modern_prefetch();
        if self.modern_prefetch.in_flight.is_some() { return; }
        let Some(profile) = self.next_modern_prefetch_target() else { return; };
        self.start_modern_prefetch(profile);
    }

    /// The next enabled non-active provider whose catalogue has not been
    /// observed or attempted yet. Deterministic provider registry + saved order.
    pub(super) fn next_modern_prefetch_target(&self) -> Option<ProviderProfile> {
        if self.interface_mode() != UiMode::Modern || !self.loaded || self.saving {
            return None;
        }
        let active = self.effective_profile().map(|profile| profile.id.clone());
        for profile in super::modern_shelves::enabled_profiles(self) {
            if profile.source.is_empty() || profile.validate().is_err() || !prefetchable(&profile) {
                continue;
            }
            if active.as_deref() == Some(profile.id.as_str()) { continue; }
            if self.catalog_owner.as_ref().is_some_and(|(id, _)| *id == profile.id) {
                continue;
            }
            if self.modern_catalogs.get(&profile.id)
                .is_some_and(|entry| entry.source == profile.source)
            {
                continue;
            }
            if self.modern_prefetch.attempted.get(&profile.id) == Some(&profile.source) {
                continue;
            }
            return Some(profile.clone());
        }
        None
    }

    /// Retire background eligibility for removed, disabled or re-sourced
    /// profiles and cancel a worker whose target is now the active profile.
    pub(super) fn prune_modern_prefetch(&mut self) {
        let profiles = &self.saved.profiles.profiles;
        self.modern_prefetch.attempted.retain(|id, source| profiles.iter()
            .any(|profile| profile.id == *id && profile.enabled && profile.source == *source));
        let active = self.effective_profile().map(|profile| profile.id.clone());
        if let Some(id) = active.as_deref() {
            self.modern_prefetch.attempted.remove(id);
        }
        let stale = self.modern_prefetch.in_flight.as_ref().is_some_and(|in_flight| {
            let job = &in_flight.job;
            active.as_deref() == Some(job.profile_id.as_str())
                || !profiles.iter().any(|profile|
                    profile.id == job.profile_id && profile.enabled && profile.source == job.source)
        });
        if stale {
            if let Some(in_flight) = self.modern_prefetch.in_flight.take() {
                in_flight.cancel.store(true, Ordering::Release);
            }
        }
    }

    /// Consume ready background events. Exposed separately so tests can feed
    /// real outcomes without scheduling another worker.
    pub(super) fn drain_modern_prefetch(&mut self) {
        let mut finished = Vec::new();
        for _ in 0..DRAIN_PER_FRAME {
            let Ok(event) = self.modern_prefetch_rx.try_recv() else { break; };
            match event {
                CatalogEvent::Batch(token, batch) => {
                    if let Some(in_flight) = self.modern_prefetch.in_flight.as_mut()
                        .filter(|in_flight| in_flight.job.token == token)
                    {
                        if in_flight.catalog.merge(batch).is_err() {
                            in_flight.error = Some("Catalogue limit reached");
                        }
                    }
                }
                CatalogEvent::Finished(token, result) => {
                    if self.modern_prefetch.in_flight.as_ref()
                        .is_some_and(|in_flight| in_flight.job.token == token)
                    {
                        let in_flight = self.modern_prefetch.in_flight.take();
                        if let Some(in_flight) = in_flight {
                            finished.push((in_flight, result));
                        }
                    }
                }
                _ => {}
            }
        }
        for (in_flight, result) in finished {
            self.settle_modern_prefetch(in_flight, result);
        }
    }

    fn start_modern_prefetch(&mut self, profile: ProviderProfile) {
        let token = self.modern_prefetch.token.wrapping_add(1);
        self.modern_prefetch.token = token;
        let job = Job {
            token,
            profile_id: profile.id.clone(),
            source: profile.source.clone(),
        };
        self.modern_prefetch.attempted.insert(profile.id.clone(), profile.source.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(true));
        let tx = self.modern_prefetch_tx.clone();
        let started = super::ott_catalog::start(
            super::ott_catalog::Task::Provider(profile.clone()),
            token,
            cancel.clone(),
            tx,
            done,
        );
        if started {
            self.modern_prefetch.in_flight = Some(InFlight {
                job,
                catalog: Catalog::default(),
                error: None,
                cancel,
            });
        } else {
            self.record_modern_prefetch_state(&profile, FolderState::Offline);
        }
    }

    fn settle_modern_prefetch(&mut self, in_flight: InFlight, result: Result<(), &'static str>) {
        let job = in_flight.job;
        // Stale guards: the profile must still exist, be enabled, keep the same
        // source and shadow policy, and must not have become the active owner
        // while the background request was in flight.
        let Some(profile) = self.saved.profiles.profiles.iter()
            .find(|profile| profile.id == job.profile_id && profile.enabled
                && profile.source == job.source
                && !super::managed::shadows_profile(self, profile))
            .cloned()
        else { return; };
        let active = self.effective_profile()
            .is_some_and(|active| active.id == profile.id && active.source == profile.source);
        if active || self.catalog_owner.as_ref()
            .is_some_and(|(id, source)| *id == profile.id && *source == profile.source)
        {
            return;
        }
        let outcome: Result<(), &'static str> = match result {
            Ok(()) => match in_flight.error {
                Some(error) => Err(error),
                None => Ok(()),
            },
            Err(error) => Err(error),
        };
        match outcome {
            Ok(()) => {
                let state = if in_flight.catalog.entries.is_empty() {
                    FolderState::Empty
                } else {
                    FolderState::Ready
                };
                self.modern_prefetch.attempted.insert(profile.id.clone(), profile.source.clone());
                if state == FolderState::Empty {
                    self.record_modern_prefetch_state(&profile, state);
                } else {
                    self.modern_catalogs.insert(
                        profile.id.clone(),
                        CachedCatalog::ready(&profile, in_flight.catalog),
                    );
                    self.changed();
                }
            }
            Err(error) if cancelled(error) => {
                // Cancellation is not a provider outcome; keep any prior state.
                self.modern_prefetch.attempted.remove(&profile.id);
            }
            Err(error) => {
                let state = if super::catalog_diagnostics::is_authorization_failure(error) {
                    FolderState::AuthRequired
                } else {
                    FolderState::Offline
                };
                self.record_modern_prefetch_state(&profile, state);
            }
        }
    }

    /// Install an in-flight background job without spawning a worker. Tests feed
    /// real CatalogEvent values through `modern_prefetch_tx` and drain them.
    #[cfg(all(test, feature = "hostsim"))]
    pub(super) fn begin_modern_prefetch_for_test(&mut self, profile: &ProviderProfile) -> u64 {
        let token = self.modern_prefetch.token.wrapping_add(1);
        self.modern_prefetch.token = token;
        self.modern_prefetch.attempted.insert(profile.id.clone(), profile.source.clone());
        self.modern_prefetch.in_flight = Some(InFlight {
            job: Job {
                token,
                profile_id: profile.id.clone(),
                source: profile.source.clone(),
            },
            catalog: Catalog::default(),
            error: None,
            cancel: Arc::new(AtomicBool::new(false)),
        });
        token
    }

    #[cfg(all(test, feature = "hostsim"))]
    pub(super) fn modern_prefetch_in_flight_profile_for_test(&self) -> Option<String> {
        self.modern_prefetch.in_flight.as_ref().map(|in_flight| in_flight.job.profile_id.clone())
    }

    fn record_modern_prefetch_state(&mut self, profile: &ProviderProfile, state: FolderState) {
        self.modern_catalogs.insert(
            profile.id.clone(),
            CachedCatalog::state_only(profile, state),
        );
        self.changed();
    }
}
