//! Category shelves borrow the current All projection; they do not own another
//! catalogue, source selection or playback order.
use super::{OttAction, OttRow, Runtime};
use ott_data::ott::MAX_CATALOG_ENTRIES;
use ott_machine::machine::UiMode;
use ott_screens::ott::OttShelf;
use std::collections::{HashMap, HashSet};

/// Display-only identity, never a provider category or a command target.
const ALL_SHELF_ID: &str = "ott-presentation:all";
/// Display-only identity of the provider-folders shelf, never a command target.
pub(super) const PROVIDERS_SHELF_ID: &str = "ott-presentation:providers";
/// Stable row-id prefix for a provider folder card. The profile id is the identity.
const FOLDER_ROW_PREFIX: &str = "provider-folder:";
/// A single provider stays on the ordinary flat All shelf; folders earn their
/// shelf only when there is a choice to make.
const MIN_PROVIDER_FOLDERS: usize = 2;

/// Presentation memory only, never accepted as a command or read authority.
/// Category navigation and user ordering do not replace the underlying source.
pub(super) fn context(runtime: &Runtime) -> String {
    let identity = serde_json::json!([
        runtime.remote.runtime(), runtime.generation, runtime.effective_profile(), runtime.provider,
    ]);
    ott_data::ott::favorites_wire::hash(identity.to_string().as_bytes())
}

pub(super) fn eligible(runtime: &Runtime) -> bool {
    runtime.interface_mode() == UiMode::Modern
        && runtime.page == "channels"
        && !runtime.view_selection().1
        && runtime.effective_category().is_empty()
        && runtime.search_view().is_some_and(|search| search.query.is_empty())
        && runtime.transient.accepted.is_none()
        && runtime.transient.candidate.is_none()
}

/// What the folder card can honestly say about its source without loading every
/// provider at once. Only the active profile has live catalogue progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FolderState { Active, Loading, Ready, Unconfigured, Offline }

impl FolderState {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Loading => "Loading…",
            Self::Ready => "Ready",
            Self::Unconfigured => "Not set",
            Self::Offline => "Offline",
        }
    }
}

/// One provider/profile card in the Modern folder shelf. It is a container that
/// selects the canonical profile; it never carries a playback locator of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProviderFolder {
    pub profile_id: String,
    pub row_id: String,
    pub title: String,
    pub detail: String,
    pub state: FolderState,
    pub enabled: bool,
    pub action: OttAction,
}

fn folder_state(runtime: &Runtime, profile: &super::ProviderProfile,
    effective: Option<&str>, failed: bool) -> FolderState {
    if profile.source.is_empty() { return FolderState::Unconfigured; }
    if effective != Some(profile.id.as_str()) { return FolderState::Ready; }
    if failed { return FolderState::Offline; }
    if runtime.catalog_loading { return FolderState::Loading; }
    if runtime.catalog_complete {
        if runtime.saved.profiles.active_profile.as_deref() == Some(profile.id.as_str()) {
            FolderState::Active
        } else { FolderState::Ready }
    } else { FolderState::Loading }
}

/// Every enabled profile across all providers, still exposed at the same time.
/// Order is the provider registry order, then the saved profile order.
pub(super) fn provider_folders(runtime: &Runtime) -> Vec<ProviderFolder> {
    let effective = runtime.effective_profile().map(|profile| profile.id.clone());
    let effective = effective.as_deref();
    let failed = runtime.catalog_diagnostics.current_failure(runtime.generation).is_some();
    let mut folders = Vec::new();
    for kind in super::ProviderKind::all() {
        for profile in runtime.saved.profiles.profiles.iter()
            .filter(|profile| profile.enabled && profile.kind == kind
                && !super::managed::shadows_profile(runtime, profile))
        {
            let provider = super::commands::provider_name(kind);
            let title = match profile.name.trim() {
                "" => provider.to_owned(),
                name => name.to_owned(),
            };
            let state = folder_state(runtime, profile, effective, failed);
            folders.push(ProviderFolder {
                profile_id: profile.id.clone(),
                row_id: format!("{FOLDER_ROW_PREFIX}{}", profile.id),
                title,
                detail: format!("{provider} · {}", state.label()),
                state,
                enabled: state != FolderState::Unconfigured,
                action: OttAction::SelectProfile(profile.id.clone()),
            });
        }
    }
    folders
}

/// The folder cards rendered above the active catalogue. Single-provider
/// installations keep the unchanged list with no extra folder layer.
pub(super) fn folder_rows(runtime: &Runtime) -> Vec<OttRow> {
    if !eligible(runtime) { return Vec::new(); }
    let folders = provider_folders(runtime);
    if folders.len() < MIN_PROVIDER_FOLDERS { return Vec::new(); }
    folders.into_iter().map(|folder| {
        let mut row = super::ui_projection::row(folder.row_id.clone(), folder.title.clone(),
            folder.detail.clone(), folder.action.clone(), false);
        row.content_title = Some(folder.title.clone());
        row.enabled = folder.enabled;
        row
    }).collect()
}

/// Project saved canonical rows plus the optional provider-folders tail into
/// shelves. `catalogue_len` is the exact filtered catalogue prefix; anything
/// after it must be the folder cards emitted by `folder_rows`.
pub(super) fn project(runtime: &Runtime, rows: &[OttRow], catalogue_len: usize) -> Vec<OttShelf> {
    if !eligible(runtime) || catalogue_len == 0 || catalogue_len > rows.len() { return Vec::new(); }
    let catalogue = &rows[..catalogue_len];
    if catalogue.iter().any(|row| !row.enabled || row.media.is_none()
        || !matches!(&row.action, OttAction::Play(id) if id == &row.id))
    { return Vec::new(); }
    let positions: HashMap<&str, usize> = catalogue.iter().enumerate()
        .map(|(index, row)| (row.id.as_str(), index)).collect();
    if positions.len() != catalogue.len() { return Vec::new(); }
    let folders = provider_folders(runtime);
    let folder_count = if folders.len() >= MIN_PROVIDER_FOLDERS { folders.len() } else { 0 };
    let tail = &rows[catalogue_len..];
    if tail.len() != folder_count { return Vec::new(); }
    if folder_count > 0 && folders.iter().zip(tail).any(|(folder, row)|
        row.id != folder.row_id
            || row.action != folder.action
            || row.enabled != folder.enabled
            || row.media.is_some()
            || row.content_title.as_deref() != Some(folder.title.as_str()))
    { return Vec::new(); }
    let mut identities = HashSet::new();
    if !rows.iter().all(|row| identities.insert(row.id.as_str())) { return Vec::new(); }
    let mut shelves = Vec::new();
    // All, every real category and the folder shelf share one total occurrence budget.
    let mut occurrences = rows.len();
    if occurrences > MAX_CATALOG_ENTRIES { return Vec::new(); }
    if let Some(projection) = runtime.organization_projection() {
        for category in &projection.categories {
            let indices = category.members.iter().filter_map(|id| positions.get(id.as_str()).copied());
            let Some(rows) = bounded_rows(indices, &mut occurrences) else { return Vec::new(); };
            shelves.push(OttShelf { id: category.id.clone(), title: category.label.clone(), rows });
        }
    } else {
        let Ok(groups) = runtime.catalog.checked_category_groups() else { return Vec::new(); };
        for category in groups {
            let indices = category.indices.into_iter().filter_map(|index| runtime.catalog.entries.get(index))
                .filter_map(|entry| positions.get(entry.id.as_str()).copied());
            let Some(rows) = bounded_rows(indices, &mut occurrences) else { return Vec::new(); };
            shelves.push(OttShelf { id: category.id, title: category.label, rows });
        }
    }
    complete_with_folders(catalogue_len, folder_count, shelves)
}

/// Ancestor categories can repeat each canonical row many times. Admit the
/// whole presentation before allocating occurrence keys; never truncate All.
fn bounded_rows(indices: impl Iterator<Item = usize>, total: &mut usize) -> Option<Vec<usize>> {
    let mut rows = Vec::new();
    for index in indices {
        if *total >= MAX_CATALOG_ENTRIES { return None; }
        *total += 1;
        rows.push(index);
    }
    Some(rows)
}

/// All preserves every canonical row, including uncategorised content. Real
/// categories keep their source identities/order; malformed or oversized maps
/// retain the ordinary flat grid instead of truncating content or sharing keys.
fn complete_with_folders(catalogue_len: usize, folder_count: usize,
    mut shelves: Vec<OttShelf>) -> Vec<OttShelf> {
    if catalogue_len == 0 || catalogue_len > MAX_CATALOG_ENTRIES { return Vec::new(); }
    let folder_total = catalogue_len.checked_add(folder_count);
    let Some(folder_total) = folder_total.filter(|total| *total <= MAX_CATALOG_ENTRIES) else {
        return Vec::new();
    };
    let mut identities = HashSet::new();
    let mut total = folder_total;
    for shelf in &shelves {
        if shelf.id.is_empty() || shelf.id == ALL_SHELF_ID
            || shelf.id == PROVIDERS_SHELF_ID || !identities.insert(&shelf.id)
        {
            return Vec::new();
        }
        total = match total.checked_add(shelf.rows.len()).filter(|total| *total <= MAX_CATALOG_ENTRIES) {
            Some(total) => total,
            None => return Vec::new(),
        };
        let mut seen = HashSet::new();
        if shelf.rows.iter().any(|&index| index >= catalogue_len || !seen.insert(index)) {
            return Vec::new();
        }
    }
    drop(identities);
    shelves.retain(|shelf| !shelf.rows.is_empty());
    shelves.insert(0, OttShelf { id: ALL_SHELF_ID.into(),
        title: ott_platform::i18n::msg::browse_library_all().into(), rows: (0..catalogue_len).collect() });
    if folder_count > 0 {
        shelves.insert(0, OttShelf { id: PROVIDERS_SHELF_ID.into(),
            title: ott_platform::i18n::msg::ott_providers().into(),
            rows: (catalogue_len..folder_total).collect() });
    }
    shelves
}

#[cfg(test)]
fn complete(catalogue_len: usize, shelves: Vec<OttShelf>) -> Vec<OttShelf> {
    complete_with_folders(catalogue_len, 0, shelves)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn shelf(id: &str, rows: &[usize]) -> OttShelf {
        OttShelf { id: id.into(), title: id.into(), rows: rows.to_vec() }
    }
    #[test]
    fn shared_membership_retains_category_order_without_duplicating_rows() {
        let shelves = vec![shelf("films", &[2, 0]), shelf("3d", &[2, 1]), shelf("empty", &[])];
        let result = complete(3, shelves);
        assert_eq!(result[0].id, ALL_SHELF_ID);
        assert_eq!(result[0].rows, [0, 1, 2]);
        assert_eq!(result[1..], [shelf("films", &[2, 0]), shelf("3d", &[2, 1])]);
    }
    #[test]
    fn all_keeps_uncategorised_items_without_changing_real_categories() {
        let result = complete(3, vec![shelf("films", &[0, 1])]);
        assert_eq!(result[0].rows, [0, 1, 2]);
        assert_eq!(result[1], shelf("films", &[0, 1]));
        assert_eq!(complete(3, vec![])[0].rows, [0, 1, 2]);
    }
    #[test]
    fn invalid_or_colliding_memberships_keep_the_complete_flat_fallback() {
        for shelves in [vec![shelf("films", &[0, 3])], vec![shelf("films", &[0, 0])],
            vec![shelf("", &[0])], vec![shelf(ALL_SHELF_ID, &[])],
            vec![shelf("films", &[0]), shelf("films", &[1])],
            vec![shelf(PROVIDERS_SHELF_ID, &[0])]] {
            assert!(complete(3, shelves).is_empty());
        }
    }
    #[test]
    fn all_and_categories_share_the_unchanged_total_occurrence_limit() {
        let count = MAX_CATALOG_ENTRIES / 2;
        let result = complete(count, vec![shelf("films", &(0..count).collect::<Vec<_>>())]);
        assert_eq!(result.iter().map(|shelf| shelf.rows.len()).sum::<usize>(), MAX_CATALOG_ENTRIES);
        assert!(complete(count, vec![shelf("films", &(0..count).collect::<Vec<_>>()), shelf("other", &[0])]).is_empty());
        assert_eq!(complete(MAX_CATALOG_ENTRIES, vec![])[0].rows.len(), MAX_CATALOG_ENTRIES);
        assert!(complete(MAX_CATALOG_ENTRIES + 1, vec![]).is_empty());
    }
    #[test]
    fn repeated_ancestor_memberships_share_one_bounded_occurrence_budget() {
        let mut total = 0;
        assert_eq!(bounded_rows(0..MAX_CATALOG_ENTRIES, &mut total).unwrap().len(), MAX_CATALOG_ENTRIES);
        assert!(bounded_rows(std::iter::empty(), &mut total).unwrap().is_empty());
        assert!(bounded_rows(std::iter::once(0), &mut total).is_none());
        assert_eq!(total, MAX_CATALOG_ENTRIES);
    }
    #[test]
    fn provider_folders_precede_all_without_stealing_catalogue_membership() {
        let result = complete_with_folders(2, 3, vec![shelf("films", &[0, 1])]);
        assert_eq!(result.iter().map(|shelf| shelf.id.as_str()).collect::<Vec<_>>(),
            [PROVIDERS_SHELF_ID, ALL_SHELF_ID, "films"]);
        assert_eq!(result[0].rows, [2, 3, 4]);
        assert_eq!(result[1].rows, [0, 1]);
        assert_eq!(result[2].rows, [0, 1]);
    }
    #[test]
    fn provider_folder_occurrences_share_the_same_bounded_budget() {
        let count = MAX_CATALOG_ENTRIES / 2;
        assert_eq!(complete_with_folders(count, 2, vec![])[0].rows, [count, count + 1]);
        let room = MAX_CATALOG_ENTRIES - count;
        assert_eq!(complete_with_folders(count, room, vec![])[0].rows.len(), room);
        assert!(complete_with_folders(count, room + 1, vec![]).is_empty(), "All plus folders exceeds the cap");
        assert!(complete_with_folders(count, room, vec![shelf("films", &[0])]).is_empty());
        assert_eq!(complete_with_folders(count, count, vec![])[0].rows.len(), count);
        assert!(complete_with_folders(MAX_CATALOG_ENTRIES, 1, vec![]).is_empty());
        assert!(complete_with_folders(0, 2, vec![]).is_empty());
    }
    #[test]
    fn category_memberships_cannot_point_at_provider_folder_rows() {
        assert!(complete_with_folders(2, 2, vec![shelf("films", &[3])]).is_empty());
        assert!(complete_with_folders(2, 2, vec![shelf("films", &[0, 4])]).is_empty());
    }
}
