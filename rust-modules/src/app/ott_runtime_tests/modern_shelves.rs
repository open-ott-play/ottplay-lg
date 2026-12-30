//! Source-owned category projection without navigation or playback effects.
use super::*;
use ott_data::ott::{CategoryHierarchy, CategoryMembership, CategoryNode};

fn fixture() -> Box<App> {
    let mut app = Box::new(ready_app_fixture());
    let runtime = app.ott.as_mut().unwrap();
    runtime.provider = ProviderKind::VPortal;
    runtime.saved.profiles.profiles = vec![synthetic_profile()];
    runtime.saved.profiles.active_profile = Some("portal-fixture".into());
    runtime.saved.settings.insert("interfaceMode".into(), json!(1));
    runtime.catalog = ott_data::ott::parse_vportal_response(&json!({
        "type":"videoportal", "items":[
            {"type":"stream","id":"one","title":"One","request":{"id":"one"}},
            {"type":"stream","id":"two","title":"Two","request":{"id":"two"}}
        ]
    }).to_string(), &synthetic_profile(), "").unwrap().catalog;
    let ids: Vec<_> = runtime.catalog.entries.iter().map(|entry| entry.id.clone()).collect();
    runtime.catalog.hierarchy = Some(CategoryHierarchy {
        nodes: [("films", "Films"), ("3d", "3D"), ("empty", "Empty")].into_iter()
            .map(|(id, label)| CategoryNode { id:id.into(), parent:None, label:label.into(),
                anonymous_fingerprint:None, source_identity:None }).collect(),
        memberships: vec![
            CategoryMembership { entry_id:ids[0].clone(), category_id:"films".into() },
            CategoryMembership { entry_id:ids[1].clone(), category_id:"films".into() },
            CategoryMembership { entry_id:ids[1].clone(), category_id:"3d".into() },
        ],
    });
    runtime.page = "channels";
    runtime.catalog_loading = false;
    runtime.catalog_complete = true;
    runtime.sync_saved_context();
    runtime.changed();
    app
}

#[test]
fn modern_all_shelves_reference_one_canonical_catalogue() {
    let _lock = ott_base::testlock::serial();
    let app = fixture();
    let runtime = app.ott.as_ref().unwrap();
    let saved = serde_json::to_value(&runtime.saved).unwrap();
    let view = runtime.view();
    assert_eq!(view.rows.len(), 2);
    assert_eq!(view.shelves.iter().map(|shelf| shelf.title.as_str()).collect::<Vec<_>>(), [ott_platform::i18n::msg::browse_library_all(), "Films", "3D"]);
    assert_eq!(view.shelves[0].rows, [0, 1]);
    assert_eq!(view.shelves[1].rows, [0, 1]);
    assert_eq!(view.shelves[2].rows, [1]);
    for row in &view.rows {
        assert_eq!(row.action, OttAction::Play(row.id.clone()));
        assert!(runtime.catalog.entries.iter().any(|entry| entry.id == row.id));
    }
    assert_eq!(serde_json::to_value(&runtime.saved).unwrap(), saved);
    assert!(runtime.playing.is_none() && runtime.resolver_next.is_none());
}

#[test]
fn shelf_memory_context_is_presentation_only_and_retires_with_the_source() {
    let _lock = ott_base::testlock::serial();
    let mut app = fixture();
    let runtime = app.ott.as_mut().unwrap();
    let context = runtime.view().shelf_context.unwrap();
    runtime.navigation_epoch += 1;
    runtime.revision += 1;
    assert_eq!(runtime.view().shelf_context.as_deref(), Some(context.as_str()));
    runtime.generation += 1;
    assert_ne!(runtime.view().shelf_context.as_deref(), Some(context.as_str()));
}

#[test]
fn category_membership_and_user_order_use_the_existing_projection() {
    let _lock = ott_base::testlock::serial();
    let mut app = fixture();
    let runtime = app.ott.as_mut().unwrap();
    let source = catalog_organization::Source::new(&synthetic_profile()).unwrap();
    let mut document = catalog_organization::Document::default();
    let first = runtime.organization_projection().unwrap().categories[0].id.clone();
    document.apply(&source, &runtime.catalog, catalog_organization::Operation::Rename {
        category:first.clone(), label:"Cinema".into(),
    }).unwrap();
    document.apply(&source, &runtime.catalog, catalog_organization::Operation::MoveMember {
        category:first, item:runtime.catalog.entries[1].id.clone(),
        direction:catalog_organization::Direction::Up,
    }).unwrap();
    document.write_into(&mut runtime.saved.settings).unwrap();
    let view = runtime.view();
    assert_eq!(view.shelves[0].rows, [0, 1]);
    assert_eq!(view.shelves[1].title, "Cinema");
    assert_eq!(view.shelves[1].rows, [1, 0]);
    assert_eq!(view.rows[0].id, runtime.catalog.entries[0].id);
}

#[test]
fn classic_filtered_and_favorites_keep_the_flat_view() {
    let _lock = ott_base::testlock::serial();
    for case in 0..3 {
        let mut app = fixture();
        let runtime = app.ott.as_mut().unwrap();
        match case {
            0 => { runtime.saved.settings.insert("interfaceMode".into(), json!(0)); },
            1 => { runtime.saved.category = "films".into(); },
            _ => { runtime.saved.favorites_selected = true; runtime.page = "favorites"; },
        }
        let view = runtime.view();
        assert!(view.shelves.is_empty(), "case {case}");
    }
}


#[test]
fn uncategorised_all_preserves_canonical_rows_and_real_category_identity() {
    let _lock = ott_base::testlock::serial();
    let mut app = fixture();
    let runtime = app.ott.as_mut().unwrap();
    let before = runtime.view();
    let id = runtime.catalog.entries[0].id.clone();
    runtime.catalog.hierarchy.as_mut().unwrap().memberships
        .retain(|membership| membership.entry_id != id);
    runtime.catalog_revision += 1;
    let saved = serde_json::to_value(&runtime.saved).unwrap();
    let after = runtime.view();
    assert_eq!(after.rows, before.rows);
    assert_eq!(after.shelves[0], before.shelves[0]);
    assert_eq!(after.shelves.iter().skip(1).map(|shelf| (&shelf.id, &shelf.title)).collect::<Vec<_>>(),
        before.shelves.iter().skip(1).map(|shelf| (&shelf.id, &shelf.title)).collect::<Vec<_>>());
    assert_eq!(after.shelves[1].rows, [1]);
    assert_eq!(after.shelves[2].rows, [1]);
    assert_eq!(serde_json::to_value(&runtime.saved).unwrap(), saved);
    assert!(runtime.playing.is_none() && runtime.resolver_next.is_none());
}

#[test]
fn all_occurrence_identity_survives_append_and_reorder_in_the_same_source() {
    let _lock = ott_base::testlock::serial();
    let mut app = fixture();
    let runtime = app.ott.as_mut().unwrap();
    let before = runtime.view();
    let selected = before.rows[1].id.clone();
    let identity = (before.shelf_context.clone(), before.shelves[0].id.clone(), selected.clone());
    let mut appended = runtime.catalog.entries[0].clone();
    appended.id = "unclassified-appended-item".into();
    appended.title = "Appended item".into();
    runtime.catalog.entries.push(appended);
    runtime.catalog.entries.reverse();
    runtime.catalog_revision += 1;
    let saved = serde_json::to_value(&runtime.saved).unwrap();
    let after = runtime.view();
    assert_eq!(after.shelves[0].rows, (0..after.rows.len()).collect::<Vec<_>>());
    assert!(after.shelves[0].rows.iter().any(|&index| after.rows[index].id == selected));
    assert_eq!((after.shelf_context, after.shelves[0].id.clone(), selected), identity);
    assert_eq!(after.rows.len(), 3);
    assert_eq!(serde_json::to_value(&runtime.saved).unwrap(), saved);
}

#[test]
fn m3u_and_local_parsers_share_all_without_replacing_playback_identity() {
    let _lock = ott_base::testlock::serial();
    for kind in [ProviderKind::M3u, ProviderKind::Local] {
        let mut app = fixture();
        let runtime = app.ott.as_mut().unwrap();
        let mut profile = synthetic_profile();
        profile.kind = kind;
        profile.source = if kind == ProviderKind::Local { "/fixture/videos".into() }
            else { "https://playlist.invalid/list.m3u".into() };
        runtime.catalog = if kind == ProviderKind::Local {
            ott_data::ott::catalog_from_local_files(&[
                ott_data::ott::LocalFile { relative_path:"Family/One.mp4".into(), size:1, duration_ms:None },
                ott_data::ott::LocalFile { relative_path:"Two.mkv".into(), size:1, duration_ms:None },
            ], &profile).unwrap()
        } else {
            ott_data::ott::parse_m3u(concat!("#EXTM3U\n",
                "#EXTINF:-1 group-title=\"Family\",One\nhttps://media.invalid/one.ts\n",
                "#EXTINF:-1,Two\nhttps://media.invalid/two.ts\n"), &profile).unwrap()
        };
        runtime.provider = kind;
        runtime.saved.profiles.profiles = vec![profile];
        runtime.catalog_revision += 1;
        let entries = runtime.catalog.entries.clone();
        let saved = serde_json::to_value(&runtime.saved).unwrap();
        let view = runtime.view();
        assert_eq!(view.shelves[0].rows, [0, 1]);
        assert_eq!(view.shelves[0].title, ott_platform::i18n::msg::browse_library_all());
        for (row, entry) in view.rows.iter().zip(&entries) {
            assert_eq!(row.id, entry.id);
            assert_eq!(row.action, OttAction::Play(entry.id.clone()));
            assert_eq!(row.content_title.as_deref(), Some(entry.title.as_str()));
            assert_eq!(row.description, entry.description);
        }
        assert_eq!(runtime.catalog.entries, entries);
        assert_eq!(serde_json::to_value(&runtime.saved).unwrap(), saved);
        assert!(runtime.playing.is_none() && runtime.resolver_next.is_none());
    }
}


#[test]
fn all_plus_membership_overflow_keeps_every_canonical_row_in_the_flat_view() {
    let _lock = ott_base::testlock::serial();
    let mut app = fixture();
    let runtime = app.ott.as_mut().unwrap();
    let template = runtime.catalog.entries[0].clone();
    let count = ott_data::ott::MAX_CATALOG_ENTRIES / 2 + 1;
    runtime.catalog.entries = (0..count).map(|index| {
        let mut entry = template.clone();
        entry.id = format!("bounded-item-{index}");
        entry
    }).collect();
    runtime.catalog.hierarchy = Some(CategoryHierarchy {
        nodes: vec![CategoryNode { id:"films".into(), parent:None, label:"Films".into(),
            anonymous_fingerprint:None, source_identity:None }],
        memberships: runtime.catalog.entries.iter().map(|entry| CategoryMembership {
            entry_id:entry.id.clone(), category_id:"films".into(),
        }).collect(),
    });
    runtime.catalog_revision += 1;
    let view = runtime.view();
    assert_eq!(view.rows.len(), count);
    assert!(view.shelves.is_empty(), "All plus category occurrences must not raise the existing cap");
    for (row, entry) in view.rows.iter().zip(&runtime.catalog.entries) {
        assert_eq!(row.id, entry.id);
        assert_eq!(row.action, OttAction::Play(entry.id.clone()));
    }
}

fn multi_provider_fixture() -> Box<App> {
    let mut app = fixture();
    let runtime = app.ott.as_mut().unwrap();
    runtime.saved.profiles.profiles.extend([
        ProviderProfile {
            id: "m3u-fixture".into(), name: "Home TV".into(), kind: ProviderKind::M3u,
            source: "https://playlist.invalid/list.m3u".into(), source_alias: String::new(), enabled: true,
        },
        ProviderProfile {
            id: "local-empty".into(), name: "Unused local".into(), kind: ProviderKind::Local,
            source: String::new(), source_alias: String::new(), enabled: true,
        },
        ProviderProfile {
            id: "plex-fixture".into(), name: "Plex Home".into(), kind: ProviderKind::Plex,
            source: "server-fixture".into(), source_alias: String::new(), enabled: true,
        },
        ProviderProfile {
            id: "plex-off".into(), name: "Disabled Plex".into(), kind: ProviderKind::Plex,
            source: "server-off".into(), source_alias: String::new(), enabled: false,
        },
    ]);
    runtime.sync_saved_context();
    runtime.changed();
    app
}

#[test]
fn modern_shows_every_enabled_provider_as_folders_above_the_active_catalogue() {
    let _lock = ott_base::testlock::serial();
    let app = multi_provider_fixture();
    let runtime = app.ott.as_ref().unwrap();
    let saved = serde_json::to_value(&runtime.saved).unwrap();
    let view = runtime.view();
    assert_eq!(view.rows.len(), 6, "two canonical catalogue rows and four enabled provider folders");
    assert_eq!(view.shelves.iter().map(|shelf| shelf.title.as_str()).collect::<Vec<_>>(),
        [ott_platform::i18n::msg::ott_providers(), ott_platform::i18n::msg::browse_library_all(), "Films", "3D"]);
    assert_eq!(view.shelves[0].id, super::super::modern_shelves::PROVIDERS_SHELF_ID);
    assert_eq!(view.shelves[1].id, "ott-presentation:all");
    assert_eq!(view.shelves[0].rows, [2, 3, 4, 5]);
    assert_eq!(view.shelves[1].rows, [0, 1]);
    assert_eq!(view.shelves[2].rows, [0, 1]);
    assert_eq!(view.shelves[3].rows, [1]);
    // Provider registry order: M3U, VPortal, Local, Plex; disabled profile absent.
    let folders = &view.rows[2..];
    assert_eq!(folders.iter().map(|row| row.title.as_str()).collect::<Vec<_>>(),
        ["Home TV", "Fixture", "Unused local", "Plex Home"]);
    assert_eq!(folders[0].detail, "M3U · Ready");
    assert_eq!(folders[1].detail, "VPortal · Active");
    assert_eq!(folders[2].detail, "Local videos · Not set");
    assert_eq!(folders[3].detail, "Plex · Ready");
    assert_eq!(folders.iter().map(|row| row.action.clone()).collect::<Vec<_>>(),
        ["m3u-fixture", "portal-fixture", "local-empty", "plex-fixture"]
            .map(|id| OttAction::SelectProfile(id.into())));
    assert!(folders.iter().all(|row| row.media.is_none() && row.poster.is_none()));
    assert_eq!(folders.iter().map(|row| row.enabled).collect::<Vec<_>>(),
        [true, true, false, true]);
    assert!(folders.iter().all(|row| row.content_title.as_deref() == Some(row.title.as_str())));
    for row in &view.rows[..2] {
        assert_eq!(row.action, OttAction::Play(row.id.clone()));
        assert!(runtime.catalog.entries.iter().any(|entry| entry.id == row.id));
    }
    assert_eq!(serde_json::to_value(&runtime.saved).unwrap(), saved);
    assert!(runtime.playing.is_none() && runtime.resolver_next.is_none());
}

#[test]
fn a_single_enabled_provider_never_gains_a_redundant_folder_layer() {
    let _lock = ott_base::testlock::serial();
    let mut app = fixture();
    let runtime = app.ott.as_mut().unwrap();
    runtime.saved.profiles.profiles.push(ProviderProfile {
        id: "plex-off".into(), name: "Disabled Plex".into(), kind: ProviderKind::Plex,
        source: "server-off".into(), source_alias: String::new(), enabled: false,
    });
    runtime.changed();
    let view = runtime.view();
    assert_eq!(view.rows.len(), 2);
    assert_eq!(view.shelves.iter().map(|shelf| shelf.title.as_str()).collect::<Vec<_>>(),
        [ott_platform::i18n::msg::browse_library_all(), "Films", "3D"]);
    assert!(view.shelves.iter().all(|shelf| shelf.id != super::super::modern_shelves::PROVIDERS_SHELF_ID));
    assert!(view.rows.iter().all(|row| !matches!(row.action, OttAction::SelectProfile(_))));
}

#[test]
fn provider_folder_state_tracks_the_active_catalogue_loading_and_failure() {
    let _lock = ott_base::testlock::serial();
    for case in 0..3 {
        let mut app = multi_provider_fixture();
        let runtime = app.ott.as_mut().unwrap();
        match case {
            0 => { runtime.catalog_complete = false; runtime.catalog_loading = true; }
            1 => {
                runtime.catalog_complete = false;
                runtime.catalog_loading = false;
                runtime.catalog_diagnostics.failed(runtime.generation,
                    super::super::catalog_diagnostics::Failure::CatalogFailed);
            }
            _ => {}
        }
        let view = runtime.view();
        let active = &view.rows[3];
        assert_eq!(active.id, "provider-folder:portal-fixture");
        match case {
            0 => assert_eq!(active.detail, "VPortal · Loading…"),
            1 => { assert_eq!(active.detail, "VPortal · Offline"); assert!(active.enabled, "offline folder remains selectable for retry"); }
            _ => assert_eq!(active.detail, "VPortal · Active"),
        }
        if case == 1 {
            // The last good canonical rows are still presented below the folder shelf.
            assert_eq!(view.shelves[0].rows, [2, 3, 4, 5]);
            assert_eq!(view.shelves[1].rows, [0, 1]);
        }
    }
}

#[test]
fn provider_folder_occurrences_share_the_catalogue_occurrence_budget() {
    let _lock = ott_base::testlock::serial();
    let mut app = multi_provider_fixture();
    let runtime = app.ott.as_mut().unwrap();
    let count = ott_data::ott::MAX_CATALOG_ENTRIES - 4;
    let template = runtime.catalog.entries[0].clone();
    runtime.catalog.entries = (0..count).map(|index| {
        let mut entry = template.clone();
        entry.id = format!("bounded-item-{index}");
        entry
    }).collect();
    runtime.catalog.hierarchy = Some(CategoryHierarchy { nodes: vec![], memberships: vec![] });
    runtime.catalog_revision += 1;
    let view = runtime.view();
    assert_eq!(view.rows.len(), count + 4);
    // All (count) + folders (4) == MAX_CATALOG_ENTRIES exactly.
    assert_eq!(view.shelves.iter().map(|shelf| shelf.rows.len()).sum::<usize>(), ott_data::ott::MAX_CATALOG_ENTRIES);
    assert_eq!(view.shelves[0].id, super::super::modern_shelves::PROVIDERS_SHELF_ID);
    assert_eq!(view.shelves[0].rows, [count, count + 1, count + 2, count + 3]);
    assert_eq!(view.shelves[1].rows, (0..count).collect::<Vec<_>>());

    let runtime = app.ott.as_mut().unwrap();
    let mut entry = runtime.catalog.entries[0].clone();
    entry.id = "bounded-item-extra".into();
    runtime.catalog.entries.push(entry);
    runtime.catalog_revision += 1;
    let view = runtime.view();
    assert_eq!(view.rows.len(), count + 5);
    assert!(view.shelves.is_empty(), "one more catalogue entry must fall back to the flat grid");
    for (row, entry) in view.rows[..count + 1].iter().zip(&runtime.catalog.entries) {
        assert_eq!(row.id, entry.id);
        assert_eq!(row.action, OttAction::Play(entry.id.clone()));
    }
    assert!(view.rows[count + 1..].iter().all(|row| matches!(row.action, OttAction::SelectProfile(_))));
}

fn cached_provider_catalog(kind: ProviderKind, ids: &[&str]) -> ott_data::ott::Catalog {
    let _ = kind;
    let template = ott_data::ott::CatalogEntry {
        protection: None, id: String::new(), title: String::new(), category: "News".into(),
        description: "Programme".into(), synopsis: None, poster: String::new(),
        media: ott_data::ott::MediaLocator::Http { url: "https://media.invalid/live.ts".into() },
        duration_ms: None, provider_id: Some("live".into()), provider_id_field: None,
        live: Some(Default::default()),
    };
    let entries: Vec<_> = ids.iter().enumerate().map(|(index, id)| {
        let mut entry = template.clone();
        entry.id = (*id).into();
        entry.title = format!("Cached {index}");
        entry
    }).collect();
    let memberships = entries.iter().map(|entry| CategoryMembership {
        entry_id: entry.id.clone(), category_id: "news".into(),
    }).collect();
    ott_data::ott::Catalog {
        entries,
        hierarchy: Some(CategoryHierarchy {
            nodes: vec![CategoryNode { id: "news".into(), parent: None, label: "News".into(),
                anonymous_fingerprint: None, source_identity: None }],
            memberships,
        }),
    }
}

fn seed_cached(runtime: &mut Runtime, profile_id: &str, state: super::super::modern_shelves::FolderState,
    catalog: ott_data::ott::Catalog) {
    let profile = runtime.saved.profiles.profiles.iter()
        .find(|profile| profile.id == profile_id).unwrap().clone();
    runtime.modern_catalogs.insert(profile_id.into(),
        super::super::modern_shelves::CachedCatalog { source: profile.source, state, catalog });
}

#[test]
fn merged_modern_shelves_include_retained_catalogues_of_other_providers() {
    let _lock = ott_base::testlock::serial();
    let mut app = multi_provider_fixture();
    let runtime = app.ott.as_mut().unwrap();
    let cached = cached_provider_catalog(ProviderKind::M3u, &["m3u-live-1", "m3u-live-2"]);
    seed_cached(runtime, "m3u-fixture", super::super::modern_shelves::FolderState::Ready, cached);
    let view = runtime.view();
    assert_eq!(view.rows.len(), 8, "2 active + 4 folders + 2 retained provider rows");
    assert_eq!(view.shelves.iter().map(|shelf| shelf.title.as_str()).collect::<Vec<_>>(),
        [ott_platform::i18n::msg::ott_providers(), ott_platform::i18n::msg::browse_library_all(),
            "Films", "3D", "Home TV · All", "Home TV · News"]);
    assert_eq!(view.shelves[0].rows, [2, 3, 4, 5]);
    assert_eq!(view.shelves[4].rows, [6, 7]);
    assert_eq!(view.shelves[5].rows, [6, 7]);
    let merged = &view.rows[6..];
    assert_eq!(merged.iter().map(|row| row.action.clone()).collect::<Vec<_>>(),
        ["m3u-live-1", "m3u-live-2"].map(|id| OttAction::Play(id.into())));
    assert!(merged.iter().all(|row| row.id.starts_with(super::super::modern_shelves::MERGED_ROW_PREFIX)
        && row.media.is_some() && row.enabled));
    assert_eq!(merged[0].content_title.as_deref(), Some("Cached 0"));
    assert_eq!(view.rows[2].detail, "M3U · Ready");
    let merged_titles = view.shelves.iter().skip(4).map(|shelf| shelf.title.as_str()).collect::<Vec<_>>();
    assert_eq!(merged_titles, ["Home TV · All", "Home TV · News"]);
    assert!(view.shelves[4].rows.iter().all(|&index| index >= 6));
}

#[test]
fn merged_catalogue_dedupes_canonical_ids_already_owned_by_the_active_provider() {
    let _lock = ott_base::testlock::serial();
    let mut app = multi_provider_fixture();
    let runtime = app.ott.as_mut().unwrap();
    let active_ids: Vec<_> = runtime.catalog.entries.iter().map(|entry| entry.id.clone()).collect();
    let refs: Vec<&str> = active_ids.iter().map(String::as_str).collect();
    let cached = cached_provider_catalog(ProviderKind::M3u, &refs);
    seed_cached(runtime, "m3u-fixture", super::super::modern_shelves::FolderState::Ready, cached);
    let view = runtime.view();
    assert_eq!(view.rows.len(), 6, "duplicate canonical entries are skipped");
    assert!(view.shelves.iter().all(|shelf| !shelf.id.starts_with("provider:")));
}

#[test]
fn merged_catalogue_folder_state_reports_empty_auth_offline_and_loading_without_rows() {
    let _lock = ott_base::testlock::serial();
    use super::super::modern_shelves::FolderState;
    for (state, label) in [(FolderState::Empty, "Empty"), (FolderState::AuthRequired, "Sign in required"),
        (FolderState::Offline, "Offline"), (FolderState::Loading, "Loading…")]
    {
        let mut app = multi_provider_fixture();
        let runtime = app.ott.as_mut().unwrap();
        seed_cached(runtime, "m3u-fixture", state,
            cached_provider_catalog(ProviderKind::M3u, &["m3u-live-1"]));
        let view = runtime.view();
        assert_eq!(view.rows.len(), 6, "{label} retains only folders and active rows");
        assert_eq!(view.rows[2].detail, format!("M3U · {label}"));
        assert!(view.shelves.iter().all(|shelf| !shelf.id.starts_with("provider:")));
    }
}

#[test]
fn merged_provider_occurrences_share_the_bounded_budget_and_fall_back_together() {
    let _lock = ott_base::testlock::serial();
    let mut app = multi_provider_fixture();
    let runtime = app.ott.as_mut().unwrap();
    let template = runtime.catalog.entries[0].clone();
    let active = ott_data::ott::MAX_CATALOG_ENTRIES / 2 - 6;
    runtime.catalog.entries = (0..active).map(|index| {
        let mut entry = template.clone();
        entry.id = format!("active-{index}");
        entry
    }).collect();
    runtime.catalog.hierarchy = Some(CategoryHierarchy {
        nodes: vec![CategoryNode { id: "films".into(), parent: None, label: "Films".into(),
            anonymous_fingerprint: None, source_identity: None }],
        memberships: runtime.catalog.entries.iter().map(|entry| CategoryMembership {
            entry_id: entry.id.clone(), category_id: "films".into(),
        }).collect(),
    });
    let provider_count = (ott_data::ott::MAX_CATALOG_ENTRIES - 2 * active - 4) / 2;
    let ids: Vec<String> = (0..provider_count).map(|index| format!("m3u-{index}")).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let cached = cached_provider_catalog(ProviderKind::M3u, &refs);
    seed_cached(runtime, "m3u-fixture", super::super::modern_shelves::FolderState::Ready, cached);
    runtime.catalog_revision += 1;
    let view = runtime.view();
    assert_eq!(view.shelves.iter().map(|shelf| shelf.rows.len()).sum::<usize>(),
        ott_data::ott::MAX_CATALOG_ENTRIES);
    assert!(view.shelves.iter().any(|shelf| shelf.id.starts_with("provider:m3u-fixture:category:")));
    let runtime = app.ott.as_mut().unwrap();
    let mut grown = cached_provider_catalog(ProviderKind::M3u, &refs);
    let mut entry = template.clone();
    entry.id = "m3u-extra".into();
    grown.entries.push(entry);
    grown.hierarchy.as_mut().unwrap().memberships.push(CategoryMembership {
        entry_id: "m3u-extra".into(), category_id: "news".into(),
    });
    seed_cached(runtime, "m3u-fixture", super::super::modern_shelves::FolderState::Ready, grown);
    runtime.catalog_revision += 1;
    let view = runtime.view();
    assert!(view.shelves.is_empty(), "exceeding the cap falls back to the complete flat grid");
    assert_eq!(view.rows.len(), active + 4 + provider_count + 1);
}

fn prefetch_profile(runtime: &Runtime, id: &str) -> ProviderProfile {
    runtime.saved.profiles.profiles.iter()
        .find(|profile| profile.id == id).unwrap().clone()
}

#[test]
fn prefetch_targets_only_enabled_non_active_provider_profiles() {
    let _lock = ott_base::testlock::serial();
    let mut app = multi_provider_fixture();
    let runtime = app.ott.as_mut().unwrap();
    // Plex needs an App capture owner and the Local profile has no source; the
    // enabled M3U profile is the first eligible background target.
    assert_eq!(runtime.next_modern_prefetch_target().unwrap().id, "m3u-fixture");
    let cached = cached_provider_catalog(ProviderKind::M3u, &["m3u-live-1"]);
    seed_cached(runtime, "m3u-fixture", super::super::modern_shelves::FolderState::Ready, cached);
    assert!(runtime.next_modern_prefetch_target().is_none());
    // A source change retires the stale catalogue and makes the profile eligible.
    runtime.saved.profiles.profiles.iter_mut()
        .find(|profile| profile.id == "m3u-fixture").unwrap().source =
        "https://playlist.invalid/new.m3u".into();
    runtime.sync_saved_context();
    assert!(runtime.modern_catalogs.get("m3u-fixture").is_none());
    assert_eq!(runtime.next_modern_prefetch_target().unwrap().id, "m3u-fixture");
    // Classic never schedules background catalogue network work.
    runtime.saved.settings.insert("interfaceMode".into(), json!(0));
    assert!(runtime.next_modern_prefetch_target().is_none());
}

#[test]
fn background_prefetch_ready_catalogue_appears_in_merged_shelves() {
    let _lock = ott_base::testlock::serial();
    let mut app = multi_provider_fixture();
    let runtime = app.ott.as_mut().unwrap();
    let profile = prefetch_profile(runtime, "m3u-fixture");
    let saved_before = serde_json::to_value(&runtime.saved).unwrap();
    let token = runtime.begin_modern_prefetch_for_test(&profile);
    assert_eq!(runtime.view().rows[2].detail, "M3U · Loading…");
    runtime.modern_prefetch_tx.try_send(CatalogEvent::Batch(token,
        cached_provider_catalog(ProviderKind::M3u, &["m3u-live-1", "m3u-live-2"]))).unwrap();
    runtime.modern_prefetch_tx.try_send(CatalogEvent::Finished(token, Ok(()))).unwrap();
    runtime.drain_modern_prefetch();
    assert!(runtime.modern_prefetch_in_flight_profile_for_test().is_none());
    // Ready rows stay presentation-only and do not grant playback or alter saved state.
    let view = runtime.view();
    assert_eq!(view.rows[2].detail, "M3U · Ready");
    assert_eq!(view.shelves.iter().map(|shelf| shelf.title.as_str()).collect::<Vec<_>>(),
        [ott_platform::i18n::msg::ott_providers(), ott_platform::i18n::msg::browse_library_all(),
            "Films", "3D", "Home TV · All", "Home TV · News"]);
    assert_eq!(serde_json::to_value(&runtime.saved).unwrap(), saved_before);
    assert!(runtime.playing.is_none() && runtime.resolver_next.is_none());
    assert!(runtime.next_modern_prefetch_target().is_none());
}

#[test]
fn background_prefetch_reports_real_auth_empty_offline_and_cancel_outcomes() {
    use super::super::modern_shelves::FolderState;
    let _lock = ott_base::testlock::serial();
    for (case, expected) in [
        ("auth", Some(FolderState::AuthRequired)),
        ("empty", Some(FolderState::Empty)),
        ("offline", Some(FolderState::Offline)),
        ("cancel", None),
    ] {
        let mut app = multi_provider_fixture();
        let runtime = app.ott.as_mut().unwrap();
        let profile = prefetch_profile(runtime, "m3u-fixture");
        let token = runtime.begin_modern_prefetch_for_test(&profile);
        let outcome = match case {
            "auth" => CatalogEvent::Finished(token, Err("Provider authorization failed")),
            "empty" => CatalogEvent::Finished(token, Ok(())),
            "offline" => CatalogEvent::Finished(token, Err("Provider request failed or timed out")),
            _ => CatalogEvent::Finished(token, Err("Provider request cancelled")),
        };
        runtime.modern_prefetch_tx.try_send(outcome).unwrap();
        runtime.drain_modern_prefetch();
        match expected {
            Some(state) => {
                assert_eq!(runtime.modern_catalogs.get("m3u-fixture").map(|entry| entry.state),
                    Some(state), "{case}");
                let label = match state {
                    FolderState::AuthRequired => "Sign in required",
                    FolderState::Empty => "Empty",
                    FolderState::Offline => "Offline",
                    _ => unreachable!(),
                };
                assert_eq!(runtime.view().rows[2].detail, format!("M3U · {label}"), "{case}");
                assert!(runtime.view().shelves.iter().all(|shelf| !shelf.id.starts_with("provider:")),
                    "{case}: no rows for a non-ready provider");
            }
            None => {
                assert!(runtime.modern_catalogs.get("m3u-fixture").is_none(), "cancel is not an outcome");
                assert_eq!(runtime.view().rows[2].detail, "M3U · Ready");
                // Cancellation leaves the profile eligible for a later attempt.
                assert_eq!(runtime.next_modern_prefetch_target().unwrap().id, "m3u-fixture");
            }
        }
    }
}

#[test]
fn background_prefetch_ignores_stale_tokens_disabled_and_now_active_profiles() {
    let _lock = ott_base::testlock::serial();
    for case in ["token", "disabled", "resourced", "active"] {
        let mut app = multi_provider_fixture();
        let runtime = app.ott.as_mut().unwrap();
        let profile = prefetch_profile(runtime, "m3u-fixture");
        let token = runtime.begin_modern_prefetch_for_test(&profile);
        let event_token = if case == "token" { token + 7 } else { token };
        if case == "disabled" {
            runtime.saved.profiles.profiles.iter_mut()
                .find(|p| p.id == "m3u-fixture").unwrap().enabled = false;
        } else if case == "resourced" {
            runtime.saved.profiles.profiles.iter_mut()
                .find(|p| p.id == "m3u-fixture").unwrap().source =
                "https://playlist.invalid/changed.m3u".into();
            runtime.prune_modern_prefetch();
        } else if case == "active" {
            runtime.saved.profiles.active_profile = Some("m3u-fixture".into());
        }
        runtime.modern_prefetch_tx.try_send(CatalogEvent::Batch(event_token,
            cached_provider_catalog(ProviderKind::M3u, &["m3u-live-1"]))).unwrap();
        runtime.modern_prefetch_tx.try_send(CatalogEvent::Finished(event_token, Ok(()))).unwrap();
        runtime.drain_modern_prefetch();
        assert!(runtime.modern_catalogs.get("m3u-fixture").is_none(), "{case}");
        if case == "token" {
            assert_eq!(runtime.modern_prefetch_in_flight_profile_for_test().as_deref(),
                Some("m3u-fixture"));
        } else {
            assert!(runtime.modern_prefetch_in_flight_profile_for_test().is_none(), "{case}");
        }
    }
}

#[test]
fn merging_play_requires_one_retained_owner_and_never_guesses() {
    let _lock = ott_base::testlock::serial();
    let mut app = multi_provider_fixture();
    let runtime = app.ott.as_mut().unwrap();
    runtime.write_permit.revoke();
    // Unknown ids and ids owned by the active catalogue are never redirected.
    assert_eq!(super::super::modern_shelves::cached_owner(runtime, "missing"), None);
    let active_id = runtime.catalog.entries[0].id.clone();
    assert_eq!(super::super::modern_shelves::cached_owner(runtime, &active_id), None);
    let cached = cached_provider_catalog(ProviderKind::M3u, &["m3u-live-1"]);
    seed_cached(runtime, "m3u-fixture", super::super::modern_shelves::FolderState::Ready, cached.clone());
    assert_eq!(super::super::modern_shelves::cached_owner(runtime, "m3u-live-1"),
        Some(("m3u-fixture".into(), "https://playlist.invalid/list.m3u".into())));
    // A second retained owner for the same canonical id is refused, not guessed.
    runtime.saved.profiles.profiles.push(ProviderProfile {
        id: "xtream-fixture".into(), name: "Xtream".into(), kind: ProviderKind::Xtream,
        source: "https://xtream.invalid/portal".into(), source_alias: String::new(), enabled: true,
    });
    seed_cached(runtime, "xtream-fixture", super::super::modern_shelves::FolderState::Ready, cached);
    assert_eq!(super::super::modern_shelves::cached_owner(runtime, "m3u-live-1"), None);
}

#[test]
fn play_on_retained_provider_row_starts_canonical_profile_switch_and_defers_item() {
    let _lock = ott_base::testlock::serial();
    let mut app = multi_provider_fixture();
    let mut runtime = app.ott.take().unwrap();
    // Saving a profile switch validates every stored profile; the unused Local
    // fixture needs a valid path while remaining ineligible for network prefetch.
    runtime.saved.profiles.profiles.iter_mut()
        .find(|p| p.id == "local-empty").unwrap().source = "/media/library".into();
    let cached = cached_provider_catalog(ProviderKind::M3u, &["m3u-live-1"]);
    seed_cached(&mut runtime, "m3u-fixture", super::super::modern_shelves::FolderState::Ready, cached);
    runtime.write_permit.revoke();
    assert!(runtime.modern_pending_play.is_none());
    let result = handle_action(&mut runtime, &mut app, OttAction::Play("m3u-live-1".into()));
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(runtime.modern_pending_play, Some(super::super::modern_shelves::PendingPlay {
        profile_id: "m3u-fixture".into(),
        source: "https://playlist.invalid/list.m3u".into(),
        item_id: "m3u-live-1".into(),
    }));
    // The item is not played from the cached snapshot: the canonical profile
    // switch is still pending and the old active catalogue remains bound.
    assert!(runtime.resolver_next.is_none() && runtime.playing.is_none());
    assert_eq!(runtime.saved.profiles.active_profile.as_deref(), Some("portal-fixture"));
    // Another viewer action retires the deferred intent.
    handle_action(&mut runtime, &mut app, OttAction::ShowSettings).unwrap();
    assert!(runtime.modern_pending_play.is_none());
    // An unknown id is refused explicitly instead of manufacturing playback.
    let result = handle_action(&mut runtime, &mut app, OttAction::Play("no-such-item".into()));
    assert_eq!(result, Err("Video is no longer in the catalogue"));
}

#[test]
fn deferred_play_replays_only_from_the_fresh_canonical_catalogue() {
    let _lock = ott_base::testlock::serial();
    let mut app = multi_provider_fixture();
    let mut runtime = app.ott.take().unwrap();
    let profile = prefetch_profile(&runtime, "m3u-fixture");
    let pending = super::super::modern_shelves::PendingPlay {
        profile_id: profile.id.clone(),
        source: profile.source.clone(),
        item_id: "m3u-live-1".into(),
    };
    // Wrong active source: the intent is retired without playback.
    runtime.modern_pending_play = Some(pending.clone());
    super::super::modern_shelves::replay_pending_play(&mut runtime, &mut app);
    assert!(runtime.modern_pending_play.is_none());
    assert!(runtime.resolver_next.is_none() && runtime.playing.is_none());

    // Canonical switch completed: fresh active catalogue owns the item.
    runtime.saved.profiles.active_profile = Some(profile.id.clone());
    runtime.provider = ProviderKind::M3u;
    runtime.catalog = cached_provider_catalog(ProviderKind::M3u, &["m3u-live-1"]);
    runtime.catalog_owner = Some((profile.id.clone(), profile.source.clone()));
    runtime.catalog_complete = true;
    runtime.catalog_loading = false;
    runtime.catalog_revision += 1;
    runtime.write_permit.revoke();
    runtime.modern_pending_play = Some(pending.clone());
    super::super::modern_shelves::replay_pending_play(&mut runtime, &mut app);
    assert!(runtime.modern_pending_play.is_none());
    assert!(runtime.play_target.is_some() || runtime.resolver_next.is_some() || runtime.playing.is_some(),
        "canonical Play must be admitted from the fresh catalogue");

    // Fresh catalogue no longer contains the item: refuse and say so.
    let mut app = multi_provider_fixture();
    let mut runtime = app.ott.take().unwrap();
    let profile = prefetch_profile(&runtime, "m3u-fixture");
    runtime.saved.profiles.active_profile = Some(profile.id.clone());
    runtime.provider = ProviderKind::M3u;
    runtime.catalog = cached_provider_catalog(ProviderKind::M3u, &["m3u-live-other"]);
    runtime.catalog_owner = Some((profile.id.clone(), profile.source.clone()));
    runtime.catalog_complete = true;
    runtime.modern_pending_play = Some(pending);
    super::super::modern_shelves::replay_pending_play(&mut runtime, &mut app);
    assert!(runtime.modern_pending_play.is_none());
    assert_eq!(runtime.status, "This item is no longer available from its provider");
    assert!(runtime.resolver_next.is_none() && runtime.playing.is_none());
}
