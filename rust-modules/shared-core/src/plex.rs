//! Plex/local-media wire facade: JSON descriptors in, JSON receipts out. Every
//! admission and receipt decision lives in the canonical compiled core; this
//! module only converts serde values at the VM boundary. No provider transport,
//! storage or host callback enters this VM.
use super::operators::with_planner;
use super::{Error, Planner};
use rquickjs::Function;
use serde::Deserialize;
use serde_json::{json, Value};

const INPUT_BYTES: usize = 1024 * 1024;
const OUTPUT_BYTES: usize = 2 * 1024 * 1024;

impl Planner {
    /// `OttPlayCore[method](...args)` with a JSON result. `null` stays `Value::Null`.
    fn plex_call(&self, method: &str, args: Value) -> Result<Value, Error> {
        let input = serde_json::to_vec(&args).map_err(|_| Error::InvalidInput)?;
        if input.len() > INPUT_BYTES {
            return Err(Error::InvalidInput);
        }
        let result = self.context.with(|ctx| {
            let call = || -> rquickjs::Result<String> {
                let adapter: Function = ctx.eval(
                    "(function(method,args){return JSON.stringify(OttPlayCore[method].apply(OttPlayCore,args));})",
                )?;
                adapter.call((method, ctx.json_parse(input)?))
            };
            call().map_err(|_| {
                let _ = ctx.catch();
                Error::InvalidInput
            })
        })?;
        if result.len() > OUTPUT_BYTES {
            return Err(Error::InvalidResult);
        }
        serde_json::from_str(&result).map_err(|_| Error::InvalidResult)
    }
}

/// Echo of an admitted plex_queue/plex_library request, as shaped by
/// `plexRequestParse`. `accept` is always true on `Some`; unknown extra keys are
/// ignored because the descriptor is a host-facing projection, not the contract.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlexRequestDescriptor {
    pub kind: String,
    pub op: String,
    #[serde(default)]
    pub ids: Option<Vec<String>>,
    #[serde(default)]
    pub repeat: Option<String>,
    #[serde(default)]
    pub selector: Option<String>,
    #[serde(default)]
    pub shuffle: Option<bool>,
    #[serde(default)]
    pub allow_truncate: Option<bool>,
    pub state_version: u8,
}

/// `None` is the canonical rejection; `Err` is a VM/transport failure.
pub fn plex_request_parse(
    action: &str,
    params: &Value,
    runtime: &str,
) -> Result<Option<PlexRequestDescriptor>, Error> {
    let params_json = serde_json::to_string(params).map_err(|_| Error::InvalidInput)?;
    let value = with_planner(|planner| {
        planner.plex_call("plexRequestParse", json!([action, params_json, runtime]))
    })?;
    if value.is_null() {
        return Ok(None);
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(|_| Error::InvalidResult)
}

#[allow(clippy::too_many_arguments)]
pub fn plex_queue_receipt_ok(
    result: &Value,
    ok_status: bool,
    runtime: &str,
    op: &str,
    ids: Option<&[String]>,
    repeat: &str,
    state_version: u8,
) -> Result<bool, Error> {
    let result_json = serde_json::to_string(result).map_err(|_| Error::InvalidInput)?;
    let ids_json = ids
        .map(|ids| serde_json::to_string(ids).map_err(|_| Error::InvalidInput))
        .transpose()?;
    let value = with_planner(|planner| {
        planner.plex_call(
            "plexQueueReceiptOk",
            json!([
                result_json,
                ok_status,
                runtime,
                op,
                ids_json,
                repeat,
                state_version
            ]),
        )
    })?;
    value.as_bool().ok_or(Error::InvalidResult)
}

#[allow(clippy::too_many_arguments)]
pub fn plex_library_receipt_ok(
    result: &Value,
    ok_status: bool,
    runtime: &str,
    op: &str,
    library_id: Option<&str>,
    shuffle: bool,
    allow_truncate: bool,
) -> Result<bool, Error> {
    let result_json = serde_json::to_string(result).map_err(|_| Error::InvalidInput)?;
    let value = with_planner(|planner| {
        planner.plex_call(
            "plexLibraryReceiptOk",
            json!([
                result_json,
                ok_status,
                runtime,
                op,
                library_id,
                shuffle,
                allow_truncate
            ]),
        )
    })?;
    value.as_bool().ok_or(Error::InvalidResult)
}

/// Echo of an admitted plex_folders request (`plexFoldersParse` projection).
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlexFoldersDescriptor {
    pub op: String,
    pub runtime: String,
    pub context: String,
    #[serde(default)]
    pub cursor: Option<String>,
    #[serde(default)]
    pub limit: Option<u64>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub revision: Option<String>,
}

pub fn plex_folders_parse(params: &Value) -> Result<Option<PlexFoldersDescriptor>, Error> {
    let params_json = serde_json::to_string(params).map_err(|_| Error::InvalidInput)?;
    let value =
        with_planner(|planner| planner.plex_call("plexFoldersParse", json!([params_json])))?;
    if value.is_null() {
        return Ok(None);
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(|_| Error::InvalidResult)
}

#[allow(clippy::too_many_arguments)]
pub fn plex_folders_result_ok(
    result: &Value,
    ok_status: bool,
    op: &str,
    runtime: &str,
    context: &str,
    cursor: &str,
    limit: u64,
) -> Result<bool, Error> {
    let result_json = serde_json::to_string(result).map_err(|_| Error::InvalidInput)?;
    let value = with_planner(|planner| {
        planner.plex_call(
            "plexFoldersResultOk",
            json!([result_json, ok_status, op, runtime, context, cursor, limit]),
        )
    })?;
    value.as_bool().ok_or(Error::InvalidResult)
}

/// Echo of an admitted local_media request (`localMediaParse` projection).
/// `selector` is `none`, `name:<value>`, `absolute:<path>` or `handle:<token>`.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalMediaDescriptor {
    pub op: String,
    pub runtime: String,
    pub selector: String,
    #[serde(default)]
    pub include_paths: bool,
    #[serde(default)]
    pub session: bool,
    #[serde(default)]
    pub progressive: bool,
}

pub fn local_media_parse(params: &Value) -> Result<Option<LocalMediaDescriptor>, Error> {
    let params_json = serde_json::to_string(params).map_err(|_| Error::InvalidInput)?;
    let value = with_planner(|planner| planner.plex_call("localMediaParse", json!([params_json])))?;
    if value.is_null() {
        return Ok(None);
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(|_| Error::InvalidResult)
}

#[allow(clippy::too_many_arguments)]
pub fn local_media_receipt_ok(
    result: &Value,
    ok_status: bool,
    runtime: &str,
    op: &str,
    selector: &str,
    include_paths: bool,
    session: bool,
    progressive: bool,
) -> Result<bool, Error> {
    let result_json = serde_json::to_string(result).map_err(|_| Error::InvalidInput)?;
    let value = with_planner(|planner| {
        planner.plex_call(
            "localMediaReceiptOk",
            json!([
                result_json,
                ok_status,
                runtime,
                op,
                selector,
                include_paths,
                session,
                progressive
            ]),
        )
    })?;
    value.as_bool().ok_or(Error::InvalidResult)
}

/// `jsonOf` results arrive as a JSON-encoded string; decode one level.
fn nested_json(value: Value) -> Result<Value, Error> {
    match value {
        Value::String(text) => serde_json::from_str(&text).map_err(|_| Error::InvalidResult),
        other => Ok(other),
    }
}

/// Caller-seeded canonical shuffle over string ids (`localShuffleOrder`).
/// `seed` crosses as its signed 32-bit image; the core recovers the unsigned bits.
pub fn local_shuffle_order(values: &[String], seed: u32) -> Result<Option<Vec<String>>, Error> {
    let values_json = serde_json::to_string(values).map_err(|_| Error::InvalidInput)?;
    let value = with_planner(|planner| {
        planner.plex_call("localShuffleOrder", json!([values_json, seed as i32]))
    })?;
    if value.is_null() {
        return Ok(None);
    }
    serde_json::from_value(nested_json(value)?)
        .map(Some)
        .map_err(|_| Error::InvalidResult)
}

fn flag(method: &str, args: Value) -> Result<bool, Error> {
    let value = with_planner(|planner| planner.plex_call(method, args))?;
    value.as_bool().ok_or(Error::InvalidResult)
}

pub fn plex_id_valid(value: &str) -> Result<bool, Error> {
    flag("plexIdValid", json!([value]))
}
pub fn plex_runtime_valid(value: &str) -> Result<bool, Error> {
    flag("plexRuntimeValid", json!([value]))
}
pub fn plex_server_id_valid(value: &str) -> Result<bool, Error> {
    flag("plexServerIdValid", json!([value]))
}
pub fn plex_rating_key_valid(value: &str) -> Result<bool, Error> {
    flag("plexRatingKeyValid", json!([value]))
}
pub fn plex_folder_path_valid(value: &str) -> Result<bool, Error> {
    flag("plexFolderPathValid", json!([value]))
}
pub fn plex_folder_title_valid(value: &str) -> Result<bool, Error> {
    flag("plexFolderTitleValid", json!([value]))
}
pub fn local_relative_path_valid(value: &str) -> Result<bool, Error> {
    flag("localRelativePathValid", json!([value]))
}
pub fn local_video_path(value: &str) -> Result<bool, Error> {
    flag("localVideoPath", json!([value]))
}
pub fn local_label_valid(value: &str) -> Result<bool, Error> {
    flag("localLabelValid", json!([value]))
}

fn text_result(method: &str, args: Value) -> Result<Option<String>, Error> {
    let value = with_planner(|planner| planner.plex_call(method, args))?;
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_str()
        .map(str::to_owned)
        .map(Some)
        .ok_or(Error::InvalidResult)
}

/// Canonical public title shaping; the "Plex" fallback is part of the contract.
pub fn plex_public_title(value: &str, limit_bytes: usize) -> Result<String, Error> {
    text_result("plexPublicTitle", json!([value, limit_bytes]))?.ok_or(Error::InvalidResult)
}
pub fn plex_catalog_title(value: Option<&str>, limit_bytes: usize) -> Result<String, Error> {
    text_result("plexCatalogTitle", json!([value, limit_bytes]))?.ok_or(Error::InvalidResult)
}
pub fn plex_metadata_path(rating_key: &str) -> Result<Option<String>, Error> {
    text_result("plexMetadataPath", json!([rating_key]))
}
pub fn plex_metadata_rating_key(path: &str) -> Result<Option<String>, Error> {
    text_result("plexMetadataRatingKey", json!([path]))
}
pub fn plex_queue_error_message(value: &str) -> Result<Option<String>, Error> {
    text_result("plexQueueErrorMessage", json!([value]))
}
pub fn plex_library_error_code(value: &str) -> Result<Option<String>, Error> {
    text_result("plexLibraryErrorCode", json!([value]))
}
pub fn plex_playback_mime(media: &Value) -> Result<Option<String>, Error> {
    let media_json = serde_json::to_string(media).map_err(|_| Error::InvalidInput)?;
    text_result("plexPlaybackMime", json!([media_json]))
}

fn capability(method: &str) -> Result<Value, Error> {
    with_planner(|planner| planner.plex_call(method, json!([]))).and_then(nested_json)
}

/// Fixed contract advertisements (`PlexCapabilities` / `LocalMedia.capability`).
pub fn plex_capabilities_queue() -> Result<Value, Error> {
    capability("plexCapabilitiesQueue")
}
pub fn plex_capabilities_queue_repeat() -> Result<Value, Error> {
    capability("plexCapabilitiesQueueRepeat")
}
pub fn plex_capabilities_queue_state_v2() -> Result<Value, Error> {
    capability("plexCapabilitiesQueueStateV2")
}
pub fn plex_capabilities_library() -> Result<Value, Error> {
    capability("plexCapabilitiesLibrary")
}
pub fn plex_capabilities_library_truncation() -> Result<Value, Error> {
    capability("plexCapabilitiesLibraryTruncation")
}
pub fn local_media_capability() -> Result<Value, Error> {
    capability("localMediaCapability")
}
pub fn local_media_extension_capability() -> Result<Value, Error> {
    capability("localMediaExtensionCapability")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_parse_admits_and_describes_the_same_cases() {
        let params = json!({"runtime":"page-123","op":"play","ids":["11","11","12"]});
        let descriptor = plex_request_parse("plex_queue", &params, "page-123")
            .unwrap()
            .unwrap();
        assert_eq!(descriptor.kind, "queue");
        assert_eq!(descriptor.op, "play");
        assert_eq!(
            descriptor.ids.as_deref(),
            Some(&["11".to_string(), "11".into(), "12".into()][..])
        );
        assert_eq!(descriptor.state_version, 1);
        assert!(plex_request_parse("plex_queue", &params, "other")
            .unwrap()
            .is_none());
        let bad = json!({"runtime":"page-123","op":"play","ids":["0"]});
        assert!(plex_request_parse("plex_queue", &bad, "page-123")
            .unwrap()
            .is_none());
    }

    #[test]
    fn state_version_negotiation_echoes_v2() {
        let params = json!({"runtime":"page-123","op":"status","state_version":2});
        let descriptor = plex_request_parse("plex_queue", &params, "page-123")
            .unwrap()
            .unwrap();
        assert_eq!(descriptor.state_version, 2);
        assert_eq!(descriptor.op, "status");
    }

    #[test]
    fn local_media_parse_and_shuffle_match_the_canonical_rules() {
        let params = json!({"runtime":"page-123","op":"shuffle","source":"Movies","session":true});
        let descriptor = local_media_parse(&params).unwrap().unwrap();
        assert_eq!(descriptor.op, "shuffle");
        assert_eq!(descriptor.selector, "name:Movies");
        assert!(descriptor.session);
        let mut expected: Vec<String> = (0..50).map(|i| format!("id-{i:03}")).collect();
        let shuffled = local_shuffle_order(&expected, 0xDEADBEEF).unwrap().unwrap();
        // Deterministic across calls and a permutation of the input.
        assert_eq!(
            shuffled,
            local_shuffle_order(&expected, 0xDEADBEEF).unwrap().unwrap()
        );
        let mut sorted = shuffled.clone();
        sorted.sort();
        expected.sort();
        assert_eq!(sorted, expected);
    }

    #[test]
    fn capabilities_and_text_helpers_are_canonical() {
        assert_eq!(
            plex_capabilities_queue_repeat().unwrap(),
            json!({"version":1,"modes":["none","all"]})
        );
        assert_eq!(plex_public_title("  a\u{1}b  ", 512).unwrap(), "a b");
        assert!(plex_runtime_valid("page-123").unwrap());
        assert!(!plex_runtime_valid("Page_123").unwrap());
        assert!(plex_id_valid("123").unwrap());
        assert!(!plex_id_valid("0").unwrap());
    }
}
